use std::fs::{self, File};
use std::io::{self, BufReader, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use flate2::read::GzDecoder;
use rustls::crypto::CryptoProvider;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tar::{Archive, EntryType};
use tempfile::Builder as TempBuilder;
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
use walkdir::WalkDir;
use zip::ZipArchive;

use crate::catalog::{AssetCatalog, AssetError, AssetTier};
use crate::manifest::{LicenseKind, PackManifest, load_pack_manifest};

const MAX_ARCHIVE_UNPACK_BYTES: u64 = 512 * 1024 * 1024; // 512 MiB safety cap
const HTTP_TIMEOUT_SECS: u64 = 30;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackInstallResult {
    pub pack_id: String,
    pub pack_name: String,
    pub version: String,
    pub license: LicenseKind,
    pub redistribute_allowed: bool,
    pub ai_train_allowed: bool,
    pub install_dir: PathBuf,
    pub imported_count: usize,
    pub catalog_path: Option<PathBuf>,
    pub sha256: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ArchiveFormat {
    Zip,
    TarGz,
}

fn is_http_url(s: &str) -> bool {
    s.starts_with("http://") || s.starts_with("https://")
}

fn url_path_without_query(url: &str) -> &str {
    let no_frag = url.split('#').next().unwrap_or(url);
    no_frag.split('?').next().unwrap_or(no_frag)
}

fn resolve_relative_url(base_url: &str, rel: &str) -> Result<String, AssetError> {
    if is_http_url(rel) {
        return Ok(rel.to_string());
    }
    let clean_base = url_path_without_query(base_url);
    let scheme_pos = clean_base
        .find("://")
        .ok_or_else(|| AssetError::InvalidPack(format!("invalid base URL '{base_url}'")))?;
    let after_scheme = &clean_base[scheme_pos + 3..];
    let origin_end = match after_scheme.find('/') {
        Some(idx) => scheme_pos + 3 + idx,
        None => clean_base.len(),
    };
    let origin = &clean_base[..origin_end];

    if rel.starts_with('/') {
        return Ok(format!("{origin}{rel}"));
    }

    let trimmed_rel = rel.strip_prefix("./").unwrap_or(rel);
    let dir_part = if origin_end == clean_base.len() {
        format!("{clean_base}/")
    } else if let Some(last_slash) = clean_base.rfind('/') {
        if last_slash >= origin_end {
            clean_base[..=last_slash].to_string()
        } else {
            format!("{clean_base}/")
        }
    } else {
        format!("{clean_base}/")
    };
    Ok(format!("{dir_part}{trimmed_rel}"))
}

fn pure_rust_crypto_provider() -> Arc<CryptoProvider> {
    static PROVIDER: OnceLock<Arc<CryptoProvider>> = OnceLock::new();
    Arc::clone(PROVIDER.get_or_init(|| Arc::new(rustls_rustcrypto::provider())))
}

pub(crate) fn http_agent() -> ureq::Agent {
    let tls_config = TlsConfig::builder()
        .provider(TlsProvider::Rustls)
        .root_certs(RootCerts::WebPki)
        .unversioned_rustls_crypto_provider(pure_rust_crypto_provider())
        .build();
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(HTTP_TIMEOUT_SECS)))
        .tls_config(tls_config)
        .build();
    config.into()
}

fn fetch_url_string(agent: &ureq::Agent, url: &str) -> Result<String, AssetError> {
    let mut resp = agent
        .get(url)
        .call()
        .map_err(|e| AssetError::Http(format!("GET {url}: {e}")))?;
    resp.body_mut()
        .read_to_string()
        .map_err(|e| AssetError::Http(format!("read body from {url}: {e}")))
}

fn fetch_url_to_file(
    agent: &ureq::Agent,
    url: &str,
    dest_path: &Path,
) -> Result<String, AssetError> {
    let mut resp = agent
        .get(url)
        .call()
        .map_err(|e| AssetError::Http(format!("GET {url}: {e}")))?;
    let mut reader = resp.body_mut().as_reader();
    let mut out = File::create(dest_path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0_u8; 64 * 1024];
    let mut total: u64 = 0;

    loop {
        let n = reader
            .read(&mut buf)
            .map_err(|e| AssetError::Http(format!("stream {url}: {e}")))?;
        if n == 0 {
            break;
        }
        total += n as u64;
        if total > MAX_ARCHIVE_UNPACK_BYTES {
            return Err(AssetError::Archive(format!(
                "downloaded archive exceeds maximum allowed size ({MAX_ARCHIVE_UNPACK_BYTES} bytes)"
            )));
        }
        hasher.update(&buf[..n]);
        out.write_all(&buf[..n])?;
    }
    out.flush()?;
    Ok(hex_encode(&hasher.finalize()))
}

fn hash_file_sha256(path: &Path) -> Result<String, AssetError> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0_u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex_encode(&hasher.finalize()))
}

fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

fn verify_sha256(expected: Option<&str>, actual: &str) -> Result<(), AssetError> {
    if let Some(exp) = expected {
        let exp_norm = exp.trim().to_ascii_lowercase();
        let act_norm = actual.trim().to_ascii_lowercase();
        if exp_norm != act_norm {
            return Err(AssetError::ChecksumMismatch {
                expected: exp_norm,
                actual: act_norm,
            });
        }
    }
    Ok(())
}

fn validate_pack_id(id: &str) -> Result<(), AssetError> {
    if id.is_empty()
        || id.len() > 128
        || id == "."
        || id == ".."
        || !id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(AssetError::InvalidPack(format!(
            "pack id '{id}' must match [A-Za-z0-9_-]+ (1..=128 chars)"
        )));
    }
    Ok(())
}

fn enforce_license_gate(manifest: &PackManifest) -> Result<(), AssetError> {
    if !manifest.is_open_redistributable() {
        return Err(AssetError::DisallowedPackLicense {
            pack_id: manifest.id.clone(),
            license: manifest.license,
            redistribute_allowed: manifest.effective_redistribute_allowed(),
        });
    }
    Ok(())
}

fn validate_archive_rel_path(raw: &str) -> Result<PathBuf, AssetError> {
    if raw.is_empty() || raw.contains('\0') {
        return Err(AssetError::UnsafeArchiveEntry(raw.to_string()));
    }
    if raw.starts_with('/') || raw.starts_with('\\') {
        return Err(AssetError::UnsafeArchiveEntry(raw.to_string()));
    }
    let bytes = raw.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return Err(AssetError::UnsafeArchiveEntry(raw.to_string()));
    }

    let normalized = raw.replace('\\', "/");
    let mut rel = PathBuf::new();
    for seg in normalized.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." || seg.contains(':') {
            return Err(AssetError::UnsafeArchiveEntry(raw.to_string()));
        }
        rel.push(seg);
    }

    for comp in Path::new(raw).components() {
        match comp {
            Component::Normal(_) | Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(AssetError::UnsafeArchiveEntry(raw.to_string()));
            }
        }
    }

    Ok(rel)
}

fn detect_archive_format(path_hint: &str, file_path: &Path) -> Result<ArchiveFormat, AssetError> {
    let lower = url_path_without_query(path_hint).to_ascii_lowercase();
    if lower.ends_with(".zip") {
        return Ok(ArchiveFormat::Zip);
    }
    if lower.ends_with(".tar.gz") || lower.ends_with(".tgz") {
        return Ok(ArchiveFormat::TarGz);
    }

    let mut f = File::open(file_path)?;
    let mut magic = [0_u8; 4];
    let n = f.read(&mut magic)?;
    if n >= 2 && magic[0] == b'P' && magic[1] == b'K' {
        return Ok(ArchiveFormat::Zip);
    }
    if n >= 2 && magic[0] == 0x1f && magic[1] == 0x8b {
        return Ok(ArchiveFormat::TarGz);
    }

    Err(AssetError::Archive(format!(
        "unrecognized archive format for '{path_hint}' (expected .zip, .tar.gz, or .tgz)"
    )))
}

fn copy_bounded(
    src: &mut dyn Read,
    dest: &mut File,
    total_written: &mut u64,
) -> Result<(), AssetError> {
    let mut buf = [0_u8; 64 * 1024];
    loop {
        let n = src.read(&mut buf)?;
        if n == 0 {
            break;
        }
        *total_written += n as u64;
        if *total_written > MAX_ARCHIVE_UNPACK_BYTES {
            return Err(AssetError::Archive(format!(
                "unpacked archive exceeds safety limit ({MAX_ARCHIVE_UNPACK_BYTES} bytes)"
            )));
        }
        dest.write_all(&buf[..n])?;
    }
    Ok(())
}

fn extract_zip_safely(archive_path: &Path, extract_dir: &Path) -> Result<(), AssetError> {
    let file = File::open(archive_path)?;
    let mut archive =
        ZipArchive::new(BufReader::new(file)).map_err(|e| AssetError::Archive(e.to_string()))?;
    let mut total_written: u64 = 0;

    for idx in 0..archive.len() {
        let mut entry = archive
            .by_index(idx)
            .map_err(|e| AssetError::Archive(e.to_string()))?;
        let raw_name = entry
            .name()
            .map_err(|e| AssetError::UnsafeArchiveEntry(e.to_string()))?
            .into_owned();

        if entry.is_symlink() {
            return Err(AssetError::UnsafeArchiveEntry(format!(
                "symlink rejected: {raw_name}"
            )));
        }
        if let Some(mode) = entry.unix_mode()
            && (mode & 0o170000) == 0o120000
        {
            return Err(AssetError::UnsafeArchiveEntry(format!(
                "unix symlink mode rejected: {raw_name}"
            )));
        }

        let rel = validate_archive_rel_path(&raw_name)?;
        if entry.enclosed_name().is_none() {
            return Err(AssetError::UnsafeArchiveEntry(raw_name));
        }
        if rel.as_os_str().is_empty() {
            continue;
        }

        let target = extract_dir.join(&rel);
        if entry.is_dir() {
            fs::create_dir_all(&target)?;
        } else {
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent)?;
            }
            let mut out = File::create(&target)?;
            copy_bounded(&mut entry, &mut out, &mut total_written)?;
            out.flush()?;
        }
    }

    Ok(())
}

fn extract_tar_gz_safely(archive_path: &Path, extract_dir: &Path) -> Result<(), AssetError> {
    let file = File::open(archive_path)?;
    let gz = GzDecoder::new(BufReader::new(file));
    let mut archive = Archive::new(gz);
    let mut total_written: u64 = 0;

    let entries = archive
        .entries()
        .map_err(|e| AssetError::Archive(e.to_string()))?;
    for entry_res in entries {
        let mut entry = entry_res.map_err(|e| AssetError::Archive(e.to_string()))?;
        let raw_path = entry
            .path()
            .map_err(|e| AssetError::Archive(e.to_string()))?
            .to_string_lossy()
            .to_string();

        let entry_type = entry.header().entry_type();
        match entry_type {
            EntryType::Symlink | EntryType::Link => {
                return Err(AssetError::UnsafeArchiveEntry(format!(
                    "symlink/hardlink rejected: {raw_path}"
                )));
            }
            EntryType::Block | EntryType::Char | EntryType::Fifo => {
                return Err(AssetError::UnsafeArchiveEntry(format!(
                    "special device/fifo rejected: {raw_path}"
                )));
            }
            EntryType::XHeader | EntryType::XGlobalHeader | EntryType::GNULongName => continue,
            EntryType::Directory => {
                let rel = validate_archive_rel_path(&raw_path)?;
                if !rel.as_os_str().is_empty() {
                    fs::create_dir_all(extract_dir.join(rel))?;
                }
            }
            EntryType::Regular | EntryType::Continuous => {
                let rel = validate_archive_rel_path(&raw_path)?;
                if rel.as_os_str().is_empty() {
                    return Err(AssetError::UnsafeArchiveEntry(raw_path));
                }
                let target = extract_dir.join(&rel);
                if let Some(parent) = target.parent() {
                    fs::create_dir_all(parent)?;
                }
                let mut out = File::create(&target)?;
                copy_bounded(&mut entry, &mut out, &mut total_written)?;
                out.flush()?;
            }
            _ => {
                return Err(AssetError::UnsafeArchiveEntry(format!(
                    "unsupported tar entry type ({entry_type:?}): {raw_path}"
                )));
            }
        }
    }

    Ok(())
}

fn extract_archive_safely(
    archive_path: &Path,
    path_hint: &str,
    extract_dir: &Path,
) -> Result<(), AssetError> {
    match detect_archive_format(path_hint, archive_path)? {
        ArchiveFormat::Zip => extract_zip_safely(archive_path, extract_dir),
        ArchiveFormat::TarGz => extract_tar_gz_safely(archive_path, extract_dir),
    }
}

fn find_pack_root(extract_dir: &Path) -> Result<PathBuf, AssetError> {
    if extract_dir.join("pack.toml").is_file() {
        return Ok(extract_dir.to_path_buf());
    }

    let mut top_dirs = Vec::new();
    let mut top_files = Vec::new();
    for item in fs::read_dir(extract_dir)? {
        let item = item?;
        let name = item.file_name();
        let name_str = name.to_string_lossy();
        if name_str == "__MACOSX" || name_str == ".DS_Store" {
            continue;
        }
        let ft = item.file_type()?;
        if ft.is_dir() {
            top_dirs.push(item.path());
        } else if ft.is_file() {
            top_files.push(item.path());
        }
    }

    if top_files.is_empty() && top_dirs.len() == 1 && top_dirs[0].join("pack.toml").is_file() {
        return Ok(top_dirs.remove(0));
    }

    Err(AssetError::InvalidPack(
        "pack archive must contain pack.toml at root or inside a single top-level directory"
            .to_string(),
    ))
}

fn copy_dir_contents(src_dir: &Path, dst_dir: &Path) -> Result<(), AssetError> {
    for entry in WalkDir::new(src_dir).follow_links(false) {
        let entry = entry?;
        let path = entry.path();
        let rel = path
            .strip_prefix(src_dir)
            .map_err(|e| AssetError::InvalidPack(e.to_string()))?;
        if rel.as_os_str().is_empty() {
            continue;
        }
        if entry.file_type().is_symlink() {
            return Err(AssetError::UnsafeArchiveEntry(
                rel.to_string_lossy().to_string(),
            ));
        }
        let target = dst_dir.join(rel);
        if entry.file_type().is_dir() {
            fs::create_dir_all(&target)?;
        } else if entry.file_type().is_file() {
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::copy(path, &target)?;
        }
    }
    Ok(())
}

fn rename_with_windows_retry(from: &Path, to: &Path) -> io::Result<()> {
    let mut last_err = None;
    for attempt in 0..8 {
        match fs::rename(from, to) {
            Ok(()) => return Ok(()),
            Err(err) if err.kind() == io::ErrorKind::PermissionDenied && attempt < 7 => {
                last_err = Some(err);
                std::thread::sleep(Duration::from_millis(25 * (attempt as u64 + 1)));
            }
            Err(err) => return Err(err),
        }
    }
    Err(last_err.unwrap_or_else(|| io::Error::other("rename failed")))
}

fn atomic_install_dir(
    pack_root: &Path,
    dest_packs_dir: &Path,
    pack_id: &str,
) -> Result<PathBuf, AssetError> {
    fs::create_dir_all(dest_packs_dir)?;

    let staging = TempBuilder::new()
        .prefix(".kumocut-stage-")
        .tempdir_in(dest_packs_dir)?;
    copy_dir_contents(pack_root, staging.path())?;
    let staging_path = staging.keep();

    let target_dir = dest_packs_dir.join(pack_id);
    if target_dir.exists() {
        let backup_holder = TempBuilder::new()
            .prefix(".kumocut-backup-")
            .tempdir_in(dest_packs_dir)?;
        let backup_dir = backup_holder.keep();
        // Remove empty placeholder so target_dir can be renamed onto backup_dir.
        let _ = fs::remove_dir(&backup_dir);

        if let Err(e) = rename_with_windows_retry(&target_dir, &backup_dir) {
            let _ = fs::remove_dir_all(&staging_path);
            return Err(AssetError::Io(e));
        }

        if let Err(e) = rename_with_windows_retry(&staging_path, &target_dir) {
            let _ = rename_with_windows_retry(&backup_dir, &target_dir);
            let _ = fs::remove_dir_all(&staging_path);
            return Err(AssetError::Io(e));
        }

        let _ = fs::remove_dir_all(&backup_dir);
    } else if let Err(e) = rename_with_windows_retry(&staging_path, &target_dir) {
        let _ = fs::remove_dir_all(&staging_path);
        return Err(AssetError::Io(e));
    }

    Ok(target_dir)
}

fn stage_extracted_archive(
    archive_path: &Path,
    path_hint: &str,
    expected_sha256: Option<&str>,
    actual_sha256: &str,
    expected_manifest: Option<&PackManifest>,
) -> Result<(tempfile::TempDir, PathBuf, PackManifest), AssetError> {
    verify_sha256(expected_sha256, actual_sha256)?;

    let extract_tmp = tempfile::tempdir()?;
    extract_archive_safely(archive_path, path_hint, extract_tmp.path())?;

    let pack_root = if let Some(ext_manifest) = expected_manifest {
        if extract_tmp.path().join("pack.toml").is_file() {
            extract_tmp.path().to_path_buf()
        } else if let Ok(root) = find_pack_root(extract_tmp.path()) {
            root
        } else {
            // Archive omitted pack.toml while manifest URL supplied it.
            let toml_str = toml::to_string_pretty(ext_manifest)
                .map_err(|e| AssetError::InvalidPack(e.to_string()))?;
            fs::write(extract_tmp.path().join("pack.toml"), toml_str)?;
            extract_tmp.path().to_path_buf()
        }
    } else {
        find_pack_root(extract_tmp.path())?
    };

    let manifest = load_pack_manifest(&pack_root.join("pack.toml"))?;
    validate_pack_id(&manifest.id)?;
    enforce_license_gate(&manifest)?;

    if let Some(ext_manifest) = expected_manifest
        && manifest.id != ext_manifest.id
    {
        return Err(AssetError::InvalidPack(format!(
            "manifest id '{}' does not match archive pack.toml id '{}'",
            ext_manifest.id, manifest.id
        )));
    }

    Ok((extract_tmp, pack_root, manifest))
}

pub fn install_pack_from_source(
    source_url_or_path: &str,
    dest_packs_dir: &Path,
    catalog_path: Option<&Path>,
    tier: AssetTier,
) -> Result<PackInstallResult, AssetError> {
    let source = source_url_or_path.trim();
    if source.is_empty() {
        return Err(AssetError::InvalidPack(
            "source URL or path must not be empty".to_string(),
        ));
    }

    let (_stage_guard, pack_root, manifest, archive_sha256) = if is_http_url(source) {
        let agent = http_agent();
        let path_lower = url_path_without_query(source).to_ascii_lowercase();
        if path_lower.ends_with(".toml") {
            let raw_toml = fetch_url_string(&agent, source)?;
            let ext_manifest: PackManifest = toml::from_str(&raw_toml)?;
            validate_pack_id(&ext_manifest.id)?;
            // Enforce license gate BEFORE downloading the archive.
            enforce_license_gate(&ext_manifest)?;

            let archive_rel = ext_manifest.archive_url.as_deref().ok_or_else(|| {
                AssetError::InvalidPack(
                    "remote pack.toml manifest must specify 'archive_url'".to_string(),
                )
            })?;
            let archive_url = resolve_relative_url(source, archive_rel)?;

            let dl_dir = tempfile::tempdir()?;
            let dl_file = dl_dir.path().join("pack_archive");
            let actual_sha = fetch_url_to_file(&agent, &archive_url, &dl_file)?;
            let (extract_tmp, pack_root, manifest) = stage_extracted_archive(
                &dl_file,
                &archive_url,
                ext_manifest.sha256.as_deref(),
                &actual_sha,
                Some(&ext_manifest),
            )?;
            (Some(extract_tmp), pack_root, manifest, Some(actual_sha))
        } else {
            let dl_dir = tempfile::tempdir()?;
            let dl_file = dl_dir.path().join("pack_archive");
            let actual_sha = fetch_url_to_file(&agent, source, &dl_file)?;
            let (extract_tmp, pack_root, manifest) =
                stage_extracted_archive(&dl_file, source, None, &actual_sha, None)?;
            // If pack.toml itself declared sha256 on an archive source, verify it.
            verify_sha256(manifest.sha256.as_deref(), &actual_sha)?;
            (Some(extract_tmp), pack_root, manifest, Some(actual_sha))
        }
    } else {
        let local_path = Path::new(source);
        if !local_path.exists() {
            return Err(AssetError::InvalidPack(format!(
                "local pack source does not exist: {source}"
            )));
        }

        if local_path.is_dir() {
            let manifest_path = local_path.join("pack.toml");
            if !manifest_path.is_file() {
                return Err(AssetError::InvalidPack(format!(
                    "directory '{}' does not contain pack.toml",
                    local_path.display()
                )));
            }
            let manifest = load_pack_manifest(&manifest_path)?;
            validate_pack_id(&manifest.id)?;
            enforce_license_gate(&manifest)?;
            (None, local_path.to_path_buf(), manifest, None)
        } else {
            let ext = local_path
                .extension()
                .and_then(|e| e.to_str())
                .map(|s| s.to_ascii_lowercase())
                .unwrap_or_default();
            if ext == "toml" {
                let ext_manifest = load_pack_manifest(local_path)?;
                validate_pack_id(&ext_manifest.id)?;
                enforce_license_gate(&ext_manifest)?;

                if let Some(ref archive_ref) = ext_manifest.archive_url {
                    if is_http_url(archive_ref) {
                        let agent = http_agent();
                        let dl_dir = tempfile::tempdir()?;
                        let dl_file = dl_dir.path().join("pack_archive");
                        let actual_sha = fetch_url_to_file(&agent, archive_ref, &dl_file)?;
                        let (extract_tmp, pack_root, manifest) = stage_extracted_archive(
                            &dl_file,
                            archive_ref,
                            ext_manifest.sha256.as_deref(),
                            &actual_sha,
                            Some(&ext_manifest),
                        )?;
                        (Some(extract_tmp), pack_root, manifest, Some(actual_sha))
                    } else {
                        let base_dir = local_path.parent().unwrap_or_else(|| Path::new("."));
                        let archive_path = base_dir.join(archive_ref);
                        if !archive_path.is_file() {
                            return Err(AssetError::InvalidPack(format!(
                                "archive_url '{}' not found relative to {}",
                                archive_ref,
                                local_path.display()
                            )));
                        }
                        let actual_sha = hash_file_sha256(&archive_path)?;
                        let (extract_tmp, pack_root, manifest) = stage_extracted_archive(
                            &archive_path,
                            &archive_path.to_string_lossy(),
                            ext_manifest.sha256.as_deref(),
                            &actual_sha,
                            Some(&ext_manifest),
                        )?;
                        (Some(extract_tmp), pack_root, manifest, Some(actual_sha))
                    }
                } else {
                    let dir = local_path.parent().unwrap_or_else(|| Path::new("."));
                    (None, dir.to_path_buf(), ext_manifest, None)
                }
            } else {
                let actual_sha = hash_file_sha256(local_path)?;
                let (extract_tmp, pack_root, manifest) =
                    stage_extracted_archive(local_path, source, None, &actual_sha, None)?;
                verify_sha256(manifest.sha256.as_deref(), &actual_sha)?;
                (Some(extract_tmp), pack_root, manifest, Some(actual_sha))
            }
        }
    };

    let install_dir = atomic_install_dir(&pack_root, dest_packs_dir, &manifest.id)?;

    let imported_count = if let Some(cat_path) = catalog_path {
        let mut catalog = AssetCatalog::load(cat_path)?;
        catalog.entries.retain(|e| e.pack_id != manifest.id);
        let count = catalog.import_directory(&install_dir, &manifest.id, manifest.license, tier)?;
        catalog.save(cat_path)?;
        count
    } else {
        0
    };

    Ok(PackInstallResult {
        pack_id: manifest.id.clone(),
        pack_name: manifest.name.clone(),
        version: manifest.version.clone(),
        license: manifest.license,
        redistribute_allowed: manifest.effective_redistribute_allowed(),
        ai_train_allowed: manifest.effective_ai_train_allowed(),
        install_dir,
        imported_count,
        catalog_path: catalog_path.map(|p| p.to_path_buf()),
        sha256: archive_sha256,
    })
}
