use std::f64::consts::PI;
use std::fs::{self, File};
use std::io::{Cursor, Write};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;

use ebur128::{EbuR128, Mode};
use flate2::Compression;
use flate2::write::GzEncoder;
use hound::{SampleFormat, WavReader, WavSpec, WavWriter};
use sha2::{Digest, Sha256};
use tempfile::TempDir;
use tiny_http::{Header, Response, Server};
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

use kumocut_assets::{
    AssetCatalog, AssetError, AssetQuery, AssetTier, AssetType, LicenseKind,
    SplitVariationsOptions, analyze_wav, install_pack_from_source, load_pack_manifest,
    measure_wav_lufs, split_audio_variations, synthesize_starter_sfx,
};

fn write_test_spike_wav(path: &Path) {
    let sr = 10_000_u32;
    let spec = WavSpec {
        channels: 1,
        sample_rate: sr,
        bits_per_sample: 16,
        sample_format: SampleFormat::Int,
    };
    let mut w = WavWriter::create(path, spec).unwrap();
    // 0.30s silence + 0.05s loud burst at 0.55s + trailing silence
    for i in 0..sr {
        let t = i as f64 / sr as f64;
        let val = if (0.30..0.35).contains(&t) {
            0.05
        } else if (0.52..0.58).contains(&t) {
            0.95
        } else {
            0.0
        };
        w.write_sample((val * 32767.0) as i16).unwrap();
    }
    w.finalize().unwrap();
}

#[test]
fn synthesize_and_analyze_starter_sfx() {
    let dir = TempDir::new().unwrap();
    let files = synthesize_starter_sfx(dir.path()).unwrap();
    assert_eq!(files.len(), 4);

    for f in &files {
        assert!(f.exists());
        let analysis = analyze_wav(f).unwrap();
        assert!(analysis.duration_sec > 0.3);
        assert!(analysis.peak_dbfs > -20.0);
        assert!(analysis.hit_point_sec >= 0.0 && analysis.hit_point_sec <= analysis.duration_sec);
    }
}

#[test]
fn analyzer_detects_leading_silence_and_hit_point() {
    let dir = TempDir::new().unwrap();
    let wav = dir.path().join("spike.wav");
    write_test_spike_wav(&wav);

    let a = analyze_wav(&wav).unwrap();
    assert!((a.duration_sec - 1.0).abs() < 0.01);
    assert!(
        (a.trim_start_sec - 0.30).abs() < 0.03,
        "trim_start_sec={}",
        a.trim_start_sec
    );
    assert!(
        (a.hit_point_sec - 0.55).abs() < 0.04,
        "hit_point_sec={}",
        a.hit_point_sec
    );
}

#[test]
fn import_with_manifest_and_compliance_filtering() {
    let dir = TempDir::new().unwrap();
    let cc0_dir = dir.path().join("cc0_pack");
    let rf_dir = dir.path().join("rf_pack");
    fs::create_dir_all(&cc0_dir).unwrap();
    fs::create_dir_all(&rf_dir).unwrap();

    fs::write(
        cc0_dir.join("pack.toml"),
        r#"
id = "cc0-demo"
name = "CC0 Demo"
version = "0.1.0"
license = "cc0"
redistribute_allowed = true
ai_train_allowed = true

[[assets]]
path = "sfx_slap_impact_01.wav"
asset_type = "sfx"
tier = "core"
tags = ["slap", "drama"]
summary_zh = "耳光音效"
"#,
    )
    .unwrap();
    synthesize_starter_sfx(&cc0_dir).unwrap();
    synthesize_starter_sfx(&rf_dir).unwrap();

    let manifest = load_pack_manifest(&cc0_dir.join("pack.toml")).unwrap();
    assert_eq!(manifest.id, "cc0-demo");
    assert!(manifest.effective_redistribute_allowed());

    let mut catalog = AssetCatalog::default();
    let n1 = catalog
        .import_directory(&cc0_dir, "ignored", LicenseKind::Cc0, AssetTier::Archive)
        .unwrap();
    let n2 = catalog
        .import_directory(
            &rf_dir,
            "sonniss-local",
            LicenseKind::ProprietaryNoAiTrain,
            AssetTier::Core,
        )
        .unwrap();
    assert_eq!(n1, 4);
    assert_eq!(n2, 4);

    let all_slap = catalog.search(&AssetQuery {
        query: Some("slap".to_string()),
        asset_type: Some(AssetType::Sfx),
        ..Default::default()
    });
    assert_eq!(all_slap.len(), 2);

    let safe_only = catalog.search(&AssetQuery {
        query: Some("slap".to_string()),
        redistribute_only: true,
        ai_train_only: true,
        ..Default::default()
    });
    assert_eq!(safe_only.len(), 1);
    assert_eq!(safe_only[0].pack_id, "cc0-demo");
    assert_eq!(safe_only[0].tier, AssetTier::Core);
    assert_eq!(safe_only[0].summary_zh.as_deref(), Some("耳光音效"));
}

fn write_multi_take_wav(path: &Path) {
    let sr = 48_000_u32;
    let spec = WavSpec {
        channels: 2,
        sample_rate: sr,
        bits_per_sample: 16,
        sample_format: SampleFormat::Int,
    };
    let mut w = WavWriter::create(path, spec).unwrap();

    // Build 3 distinct ~0.60s takes at different input amplitudes separated by 0.45s silence.
    let take_specs = [
        (0.25_f64, 0.55_f64, 0.08_f64, 440.0_f64), // quiet take
        (1.25_f64, 0.60_f64, 0.25_f64, 520.0_f64), // medium take
        (2.35_f64, 0.58_f64, 0.55_f64, 660.0_f64), // loud take
    ];
    let total_sec = 3.30_f64;
    let total_frames = (total_sec * sr as f64) as usize;

    for i in 0..total_frames {
        let t = i as f64 / sr as f64;
        let mut s = 0.0_f64;
        for &(start, dur, amp, freq) in &take_specs {
            if t >= start && t < start + dur {
                let local = t - start;
                let env = if local < 0.08 {
                    local / 0.08
                } else {
                    (-((local - 0.08) * 3.5)).exp()
                };
                s += (2.0 * PI * freq * local).sin() * amp * env;
            }
        }
        let sample = (s.clamp(-1.0, 1.0) * 32767.0).round() as i16;
        w.write_sample(sample).unwrap();
        w.write_sample(sample).unwrap();
    }
    w.finalize().unwrap();
}

fn verify_wav_ebur128_global(path: &Path) -> f64 {
    let mut reader = WavReader::open(path).unwrap();
    let spec = reader.spec();
    let samples: Vec<i16> = reader.samples::<i16>().map(|s| s.unwrap()).collect();
    let mut ebu = EbuR128::new(spec.channels as u32, spec.sample_rate, Mode::I).unwrap();
    ebu.add_frames_i16(&samples).unwrap();
    ebu.loudness_global().unwrap()
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    let digest = h.finalize();
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

fn build_zip_bytes(entries: &[(&str, &[u8], Option<u32>)]) -> Vec<u8> {
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut zip = ZipWriter::new(&mut cursor);
        for &(name, data, unix_mode) in entries {
            let mut opts = SimpleFileOptions::default();
            if let Some(mode) = unix_mode {
                opts = opts.unix_permissions(mode);
            }
            zip.start_file(name, opts).unwrap();
            zip.write_all(data).unwrap();
        }
        zip.finish().unwrap();
    }
    cursor.into_inner()
}

fn build_tar_gz_bytes_with_dir(pack_dir: &Path, wrapper: Option<&str>) -> Vec<u8> {
    let gz = GzEncoder::new(Vec::new(), Compression::default());
    let mut tar = tar::Builder::new(gz);
    for entry in fs::read_dir(pack_dir).unwrap() {
        let entry = entry.unwrap();
        let path = entry.path();
        if path.is_file() {
            let name = entry.file_name();
            let archive_path = match wrapper {
                Some(w) => format!("{w}/{}", name.to_string_lossy()),
                None => name.to_string_lossy().to_string(),
            };
            tar.append_path_with_name(&path, archive_path).unwrap();
        }
    }
    let gz = tar.into_inner().unwrap();
    gz.finish().unwrap()
}

#[test]
fn split_variations_segments_and_normalizes_to_minus_14_lufs() {
    let dir = TempDir::new().unwrap();
    let src_wav = dir.path().join("multi_take.wav");
    write_multi_take_wav(&src_wav);

    let out_dir = dir.path().join("splits");
    let opts = SplitVariationsOptions {
        out_dir: out_dir.clone(),
        prefix: "drama_tone".to_string(),
        ..Default::default()
    };

    let res = split_audio_variations(&src_wav, &opts).unwrap();
    assert_eq!(res.variations.len(), 3);

    for (idx, item) in res.variations.iter().enumerate() {
        assert_eq!(item.index, idx + 1);
        assert!(item.path.exists());
        assert!(
            item.path
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("drama_tone_var_0")
        );
        assert!(
            (item.lufs_integrated - (-14.0)).abs() <= 1.5,
            "var {} lufs_integrated={} out of -14.0 ± 1.5",
            item.index,
            item.lufs_integrated
        );
        let global_lufs = verify_wav_ebur128_global(&item.path);
        assert!(
            (global_lufs - (-14.0)).abs() <= 1.5,
            "var {} independent ebur128 global={} out of -14.0 ± 1.5",
            item.index,
            global_lufs
        );
        assert!(
            item.peak_dbfs <= -0.99,
            "var {} peak_dbfs={} exceeded -1.0 dBFS ceiling",
            item.index,
            item.peak_dbfs
        );
        assert!(
            item.hit_point_sec > 0.0 && item.hit_point_sec < item.duration_sec,
            "var {} invalid hit_point_sec={} duration_sec={}",
            item.index,
            item.hit_point_sec,
            item.duration_sec
        );
    }
}

#[test]
fn split_variations_handles_short_hits_and_24bit_wav() {
    let dir = TempDir::new().unwrap();
    let wav_24 = dir.path().join("short_24bit.wav");
    let sr = 48_000_u32;
    let spec = WavSpec {
        channels: 1,
        sample_rate: sr,
        bits_per_sample: 24,
        sample_format: SampleFormat::Int,
    };
    let mut w = WavWriter::create(&wav_24, spec).unwrap();
    let max_24 = ((1_i64 << 23) - 1) as f64;
    // 2 short 180ms hits (< 400ms EBU R128 gating window) separated by 0.4s silence.
    let total = (1.1 * sr as f64) as usize;
    for i in 0..total {
        let t = i as f64 / sr as f64;
        let s = if (0.10..0.28).contains(&t) {
            (2.0 * PI * 880.0 * (t - 0.10)).sin() * 0.12
        } else if (0.70..0.88).contains(&t) {
            (2.0 * PI * 1040.0 * (t - 0.70)).sin() * 0.35
        } else {
            0.0
        };
        w.write_sample((s * max_24).round() as i32).unwrap();
    }
    w.finalize().unwrap();

    let res = split_audio_variations(
        &wav_24,
        &SplitVariationsOptions {
            out_dir: dir.path().join("out"),
            prefix: "short_ping".to_string(),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(res.variations.len(), 2);
    for item in &res.variations {
        assert!(item.lufs_integrated.is_finite());
        assert!(
            (item.lufs_integrated - (-14.0)).abs() <= 1.5,
            "short hit lufs_integrated={}",
            item.lufs_integrated
        );
        let remeasured = measure_wav_lufs(&item.path).unwrap();
        assert!((remeasured - (-14.0)).abs() <= 1.5);
        assert!(item.hit_point_sec > 0.0 && item.hit_point_sec < item.duration_sec);
    }
}

#[test]
fn installer_downloads_cc0_zip_with_sha256_and_rejects_non_redistributable() {
    let stage = TempDir::new().unwrap();
    let cc0_src = stage.path().join("cc0_src");
    let files = synthesize_starter_sfx(&cc0_src).unwrap();

    let inner_manifest = r#"
id = "remote-cc0-sfx"
name = "Remote CC0 SFX"
version = "1.0.0"
license = "cc0"
redistribute_allowed = true
ai_train_allowed = true
"#;

    let mut zip_entries: Vec<(String, Vec<u8>)> = vec![(
        "remote-cc0-sfx/pack.toml".to_string(),
        inner_manifest.as_bytes().to_vec(),
    )];
    for f in &files {
        let name = f.file_name().unwrap().to_string_lossy().to_string();
        zip_entries.push((format!("remote-cc0-sfx/{name}"), fs::read(f).unwrap()));
    }
    let refs: Vec<(&str, &[u8], Option<u32>)> = zip_entries
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_slice(), None))
        .collect();
    let cc0_zip = build_zip_bytes(&refs);
    let cc0_sha = sha256_hex(&cc0_zip);

    let remote_manifest = format!(
        r#"
id = "remote-cc0-sfx"
name = "Remote CC0 SFX"
version = "1.0.0"
license = "cc0"
redistribute_allowed = true
ai_train_allowed = true
archive_url = "/packs/remote-cc0-sfx.zip"
sha256 = "{cc0_sha}"
"#
    );

    let blocked_manifest = r#"
id = "blocked-rf-pack"
name = "Blocked RF Pack"
version = "1.0.0"
license = "proprietary-no-ai-train"
redistribute_allowed = false
ai_train_allowed = false
archive_url = "/packs/blocked-rf-pack.zip"
"#;

    let cc0_disallowed_zip = build_zip_bytes(&[(
        "pack.toml",
        br#"
id = "cc0-flag-false"
name = "Flag False"
version = "1.0.0"
license = "cc0"
redistribute_allowed = false
"#,
        None,
    )]);

    let blocked_archive_requested = Arc::new(AtomicBool::new(false));
    let blocked_flag = Arc::clone(&blocked_archive_requested);

    let server = Server::http("127.0.0.1:0").unwrap();
    let addr = server.server_addr().to_ip().unwrap();
    let base_url = format!("http://{addr}");

    let handle = thread::spawn(move || {
        // Serve up to 6 requests across the sub-checks in this test.
        for req in server.incoming_requests().take(6) {
            let url = req.url().to_string();
            match url.as_str() {
                "/packs/cc0/pack.toml" => {
                    let resp = Response::from_string(remote_manifest.clone())
                        .with_header(Header::from_bytes("Content-Type", "text/plain").unwrap());
                    let _ = req.respond(resp);
                }
                "/packs/remote-cc0-sfx.zip" => {
                    let resp = Response::from_data(cc0_zip.clone());
                    let _ = req.respond(resp);
                }
                "/packs/blocked/pack.toml" => {
                    let resp = Response::from_string(blocked_manifest);
                    let _ = req.respond(resp);
                }
                "/packs/blocked-rf-pack.zip" => {
                    blocked_flag.store(true, Ordering::SeqCst);
                    let resp = Response::from_string("should not download").with_status_code(500);
                    let _ = req.respond(resp);
                }
                "/packs/cc0-flag-false.zip" => {
                    let resp = Response::from_data(cc0_disallowed_zip.clone());
                    let _ = req.respond(resp);
                }
                _ => {
                    let _ = req.respond(Response::from_string("not found").with_status_code(404));
                }
            }
        }
    });

    // (a) Install CC0 pack via manifest URL + verify catalog registration & clean reinstall.
    let dest_root = TempDir::new().unwrap();
    let packs_dir = dest_root.path().join("packs");
    let catalog_path = dest_root.path().join("catalog.json");

    let res1 = install_pack_from_source(
        &format!("{base_url}/packs/cc0/pack.toml"),
        &packs_dir,
        Some(&catalog_path),
        AssetTier::Core,
    )
    .unwrap();
    assert_eq!(res1.pack_id, "remote-cc0-sfx");
    assert_eq!(res1.license, LicenseKind::Cc0);
    assert!(res1.redistribute_allowed);
    assert_eq!(res1.imported_count, 4);
    assert_eq!(res1.sha256.as_deref(), Some(cc0_sha.as_str()));
    assert!(packs_dir.join("remote-cc0-sfx/pack.toml").is_file());
    assert!(
        packs_dir
            .join("remote-cc0-sfx/sfx_slap_impact_01.wav")
            .is_file()
    );

    let catalog = AssetCatalog::load(&catalog_path).unwrap();
    assert_eq!(catalog.entries.len(), 4);

    // Reinstall the same pack -> catalog entries should remain deduplicated at 4.
    let res2 = install_pack_from_source(
        &format!("{base_url}/packs/cc0/pack.toml"),
        &packs_dir,
        Some(&catalog_path),
        AssetTier::Core,
    )
    .unwrap();
    assert_eq!(res2.imported_count, 4);
    let catalog_after = AssetCatalog::load(&catalog_path).unwrap();
    assert_eq!(catalog_after.entries.len(), 4);

    // (b) Reject proprietary-no-ai-train manifest BEFORE downloading archive.
    let blocked_dest = TempDir::new().unwrap();
    let blocked_packs = blocked_dest.path().join("packs");
    let err1 = install_pack_from_source(
        &format!("{base_url}/packs/blocked/pack.toml"),
        &blocked_packs,
        None,
        AssetTier::Archive,
    )
    .unwrap_err();
    assert!(
        matches!(err1, AssetError::DisallowedPackLicense { .. }),
        "unexpected error: {err1:?}"
    );
    assert!(
        !blocked_archive_requested.load(Ordering::SeqCst),
        "archive endpoint must NOT be requested when manifest fails license gate"
    );
    assert!(!blocked_packs.exists());

    // (c) Reject archive URL where license=cc0 but redistribute_allowed=false before writing dest.
    let err2 = install_pack_from_source(
        &format!("{base_url}/packs/cc0-flag-false.zip"),
        &blocked_packs,
        None,
        AssetTier::Archive,
    )
    .unwrap_err();
    assert!(
        matches!(err2, AssetError::DisallowedPackLicense { .. }),
        "unexpected error: {err2:?}"
    );
    assert!(!blocked_packs.exists());

    drop(handle);
}

#[test]
fn installer_rejects_zip_slip_symlinks_and_bad_checksum() {
    let tmp = TempDir::new().unwrap();
    let dest_packs = tmp.path().join("dest_packs");

    // 1. Zip-slip traversal entry ("../evil.txt")
    let zip_slip = build_zip_bytes(&[
        (
            "pack.toml",
            br#"
id = "evil-slip"
name = "Evil"
version = "0.1.0"
license = "cc0"
"#,
            None,
        ),
        ("../evil.txt", b"pwned", None),
    ]);
    let slip_path = tmp.path().join("slip.zip");
    fs::write(&slip_path, zip_slip).unwrap();
    let err_slip = install_pack_from_source(
        slip_path.to_str().unwrap(),
        &dest_packs,
        None,
        AssetTier::Archive,
    )
    .unwrap_err();
    assert!(
        matches!(err_slip, AssetError::UnsafeArchiveEntry(_)),
        "expected UnsafeArchiveEntry, got {err_slip:?}"
    );
    assert!(!tmp.path().join("evil.txt").exists());
    assert!(!dest_packs.exists());

    // 2. Symlink entry inside zip (via ZipWriter::add_symlink)
    let zip_symlink = {
        let mut cursor = Cursor::new(Vec::new());
        {
            let mut zip = ZipWriter::new(&mut cursor);
            zip.start_file("pack.toml", SimpleFileOptions::default())
                .unwrap();
            zip.write_all(
                br#"
id = "evil-symlink"
name = "Evil Sym"
version = "0.1.0"
license = "cc0"
"#,
            )
            .unwrap();
            zip.add_symlink("link.wav", "/etc/passwd", SimpleFileOptions::default())
                .unwrap();
            zip.finish().unwrap();
        }
        cursor.into_inner()
    };
    let sym_path = tmp.path().join("symlink.zip");
    fs::write(&sym_path, zip_symlink).unwrap();
    let err_sym = install_pack_from_source(
        sym_path.to_str().unwrap(),
        &dest_packs,
        None,
        AssetTier::Archive,
    )
    .unwrap_err();
    assert!(
        matches!(err_sym, AssetError::UnsafeArchiveEntry(_)),
        "expected UnsafeArchiveEntry, got {err_sym:?}"
    );
    assert!(!dest_packs.exists());

    // 3. Tar.gz symlink entry rejected + valid tar.gz succeeds + sha256 mismatch rejected
    let tgz_sym_path = tmp.path().join("sym.tar.gz");
    {
        let f = File::create(&tgz_sym_path).unwrap();
        let gz = GzEncoder::new(f, Compression::default());
        let mut tar = tar::Builder::new(gz);
        let mut hdr = tar::Header::new_gnu();
        hdr.set_entry_type(tar::EntryType::Symlink);
        hdr.set_size(0);
        hdr.set_cksum();
        tar.append_link(&mut hdr, "bad_link", "/etc/passwd")
            .unwrap();
        tar.into_inner().unwrap().finish().unwrap();
    }
    let err_tgz_sym = install_pack_from_source(
        tgz_sym_path.to_str().unwrap(),
        &dest_packs,
        None,
        AssetTier::Archive,
    )
    .unwrap_err();
    assert!(
        matches!(err_tgz_sym, AssetError::UnsafeArchiveEntry(_)),
        "expected UnsafeArchiveEntry, got {err_tgz_sym:?}"
    );

    // Valid .tar.gz with single wrapper dir + local manifest sha256 mismatch check
    let pack_src = tmp.path().join("tgz_src");
    synthesize_starter_sfx(&pack_src).unwrap();
    fs::write(
        pack_src.join("pack.toml"),
        r#"
id = "mit-targz-pack"
name = "MIT TarGz Pack"
version = "0.2.0"
license = "mit"
"#,
    )
    .unwrap();
    let tgz_bytes = build_tar_gz_bytes_with_dir(&pack_src, Some("wrapper"));
    let tgz_path = tmp.path().join("mit-pack.tar.gz");
    fs::write(&tgz_path, &tgz_bytes).unwrap();

    let bad_manifest = tmp.path().join("bad-sha.toml");
    fs::write(
        &bad_manifest,
        r#"
id = "mit-targz-pack"
name = "MIT TarGz Pack"
version = "0.2.0"
license = "mit"
archive_url = "mit-pack.tar.gz"
sha256 = "0000000000000000000000000000000000000000000000000000000000000000"
"#,
    )
    .unwrap();
    let err_sha = install_pack_from_source(
        bad_manifest.to_str().unwrap(),
        &dest_packs,
        None,
        AssetTier::Core,
    )
    .unwrap_err();
    assert!(
        matches!(err_sha, AssetError::ChecksumMismatch { .. }),
        "expected ChecksumMismatch, got {err_sha:?}"
    );

    // Install valid .tar.gz directly
    let ok_res = install_pack_from_source(
        tgz_path.to_str().unwrap(),
        &dest_packs,
        None,
        AssetTier::Core,
    )
    .unwrap();
    assert_eq!(ok_res.pack_id, "mit-targz-pack");
    assert_eq!(ok_res.license, LicenseKind::Mit);
    assert!(
        dest_packs
            .join("mit-targz-pack/sfx_whoosh_01.wav")
            .is_file()
    );
}

#[test]
fn fetch_cc0_starter_from_mock_server_normalizes_and_writes_catalog() {
    use kumocut_assets::{STARTER_CC0_SFX, fetch_bigsoundbank_cc0_starter_from_base};

    let tmp = TempDir::new().unwrap();
    let sample_dir = tmp.path().join("samples");
    let synth_files = synthesize_starter_sfx(&sample_dir).unwrap();
    let sample_wav = fs::read(&synth_files[1]).unwrap(); // slap wav

    let server = Server::http("127.0.0.1:0").unwrap();
    let addr = server.server_addr().to_ip().unwrap();
    let base_url = format!("http://{addr}");

    let count = STARTER_CC0_SFX.len();
    let wav_clone = sample_wav.clone();
    let handle = thread::spawn(move || {
        for req in server.incoming_requests().take(count) {
            let url = req.url().to_string();
            if url.ends_with("0572.mp3") || url.ends_with("0597.mp3") {
                let _ = req.respond(Response::from_data(wav_clone.clone()));
            } else {
                let _ = req.respond(Response::from_string("missing").with_status_code(404));
            }
        }
    });

    let out_dir = tmp.path().join("bsb_pack");
    let catalog_path = tmp.path().join("catalog.json");
    let report =
        fetch_bigsoundbank_cc0_starter_from_base(&out_dir, Some(&catalog_path), &base_url).unwrap();
    handle.join().unwrap();

    assert_eq!(report.downloaded.len(), 2);
    assert!(report.out_dir.contains("bsb_pack"));
    assert!(Path::new(&report.manifest_path).exists());
    assert!(catalog_path.exists());

    let catalog = AssetCatalog::load(&catalog_path).unwrap();
    assert_eq!(catalog.entries.len(), 2);
    assert!(
        catalog
            .entries
            .iter()
            .all(|e| e.license == LicenseKind::Cc0 && e.redistribute_allowed)
    );
}

#[test]
fn synthesize_and_analyze_cinema_sfx_pack() {
    use kumocut_assets::synthesize_cinema_sfx;

    let dir = TempDir::new().unwrap();
    let files = synthesize_cinema_sfx(dir.path()).unwrap();
    assert_eq!(files.len(), 6);
    for f in &files {
        assert!(f.exists());
        let a = analyze_wav(f).unwrap();
        assert!(a.duration_sec > 0.1);
        assert!(a.peak_dbfs > -20.0);
        assert!(a.hit_point_sec >= 0.0 && a.hit_point_sec <= a.duration_sec);
    }
}

#[test]
fn synthesize_cinema_luts_generates_six_valid_17x17x17_cubes() {
    use kumocut_assets::synthesize_cinema_luts;

    let dir = TempDir::new().unwrap();
    let files = synthesize_cinema_luts(dir.path()).unwrap();
    assert_eq!(files.len(), 6);

    let expected_names = [
        "kodak_2383_warm.cube",
        "fuji_eterna_soft.cube",
        "teal_orange_blockbuster.cube",
        "tokyo_cyber_night.cube",
        "apple_clean_tech.cube",
        "bleach_bypass_drama.cube",
    ];
    for name in expected_names {
        let p = dir.path().join(name);
        assert!(p.is_file(), "missing LUT file {name}");
        let body = fs::read_to_string(&p).unwrap();
        assert!(body.contains("LUT_3D_SIZE 17"));
        let triplet_lines = body
            .lines()
            .filter(|l| l.split_whitespace().count() == 3 && l.as_bytes()[0].is_ascii_digit())
            .count();
        assert_eq!(triplet_lines, 17 * 17 * 17, "bad LUT row count in {name}");
    }
}

#[test]
fn v207_asset_library_canonical_ids_dedup_lifecycle_and_export() {
    use kumocut_assets::{
        AssetLibrary, AssetLifecycleState, PlatformKind, extract_canonical_work_id,
    };

    // Explicitly verify all 3 user Douyin reference Work IDs across URL shapes
    assert_eq!(
        extract_canonical_work_id(
            "https://www.douyin.com/user/MS4wLjABAAAAQfPiU0ly7ONS_lg0HXyvX7H2YlwC5qFJqXidR_oIgPKAhJ1iiszrW4H47IKUE9Aq?from_tab_name=main&vid=7706331588564503843"
        ),
        (
            PlatformKind::Douyin,
            "douyin:7706331588564503843".to_string()
        )
    );
    assert_eq!(
        extract_canonical_work_id(
            "https://www.douyin.com/user/MS4wLjABAAAAvPyh13DykQDm_qf52h1vslUoW-GoRn0Sdi0mVNv6m9VWkZhq7ioNOZ91vxu6gf8l?modal_id=7652280260511272226"
        ),
        (
            PlatformKind::Douyin,
            "douyin:7652280260511272226".to_string()
        )
    );
    assert_eq!(
        extract_canonical_work_id("https://www.douyin.com/video/7718077859868232996"),
        (
            PlatformKind::Douyin,
            "douyin:7718077859868232996".to_string()
        )
    );

    // Bilibili & YouTube
    assert_eq!(
        extract_canonical_work_id("https://www.bilibili.com/video/BV13MNFz1EE6/?spm_id_from=333"),
        (PlatformKind::Bilibili, "bilibili:BV13MNFz1EE6".to_string())
    );
    assert_eq!(
        extract_canonical_work_id("https://www.youtube.com/watch?v=C0jOKDJtK9s&t=42s"),
        (PlatformKind::YouTube, "youtube:C0jOKDJtK9s".to_string())
    );
    assert_eq!(
        extract_canonical_work_id("https://youtu.be/C0jOKDJtK9s"),
        (PlatformKind::YouTube, "youtube:C0jOKDJtK9s".to_string())
    );
    assert_eq!(
        extract_canonical_work_id("https://www.youtube.com/shorts/C0jOKDJtK9s"),
        (PlatformKind::YouTube, "youtube:C0jOKDJtK9s".to_string())
    );

    let dir = TempDir::new().unwrap();
    let sample_file = dir.path().join("demo.bin");
    fs::write(&sample_file, b"identical-content-payload").unwrap();
    let sample_copy = dir.path().join("demo_copy.bin");
    fs::write(&sample_copy, b"identical-content-payload").unwrap();

    let mut lib = AssetLibrary::default();
    let r1 = lib
        .register_link(
            "https://www.douyin.com/video/7652280260511272226",
            Some("Las Vegas Mole People".to_string()),
            Some(&sample_file),
            vec!["docu".to_string()],
            None,
        )
        .unwrap();
    assert!(!r1.deduped);

    // Duplicate via ?modal_id=... URL shape collapses to same canonical_work_id
    let r2 = lib
        .register_link(
            "https://www.douyin.com/user/abc?modal_id=7652280260511272226",
            None,
            None,
            vec!["las_vegas".to_string()],
            None,
        )
        .unwrap();
    assert!(r2.deduped);
    assert_eq!(r2.match_reason.as_deref(), Some("canonical_work_id"));
    assert_eq!(r2.entry_id, r1.entry_id);

    // Duplicate via identical file SHA-256 collapses to same entry
    let r3 = lib
        .register_link(
            "https://www.youtube.com/watch?v=AAAAAAAAAAA",
            None,
            Some(&sample_copy),
            vec![],
            None,
        )
        .unwrap();
    assert!(r3.deduped);
    assert_eq!(r3.match_reason.as_deref(), Some("sha256"));
    assert_eq!(r3.entry_id, r1.entry_id);

    // Lifecycle transitions & versioning
    assert_eq!(AssetLifecycleState::ALL.len(), 9);
    lib.set_state(&r1.entry_id, AssetLifecycleState::Narrated)
        .unwrap();
    let v2 = lib
        .record_version(&r1.entry_id, Some(&sample_file), Some("re-graded".into()))
        .unwrap();
    assert_eq!(v2, 2);

    let csv = lib.export_csv();
    assert!(csv.contains("douyin:7652280260511272226"));
    assert!(csv.contains("narrated"));
    let json = lib.export_json().unwrap();
    assert!(json.contains("las_vegas"));

    let lib_path = dir.path().join("library.json");
    lib.save(&lib_path).unwrap();
    let loaded = AssetLibrary::load(&lib_path).unwrap();
    assert_eq!(loaded.entries.len(), 1);
    assert_eq!(loaded.entries[0].versions.len(), 2);
}
