use std::collections::HashMap;
use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};
use thiserror::Error;
use walkdir::WalkDir;

use crate::analyzer::{AudioAnalysis, analyze_wav};
use crate::manifest::{LicenseKind, load_pack_manifest};

pub const CATALOG_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Error)]
pub enum AssetError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("TOML error: {0}")]
    Toml(#[from] toml::de::Error),
    #[error("WAV error: {0}")]
    Wav(#[from] hound::Error),
    #[error("walkdir error: {0}")]
    WalkDir(#[from] walkdir::Error),
    #[error("unsupported WAV format: {format:?} {bits}-bit")]
    UnsupportedWavFormat {
        format: hound::SampleFormat,
        bits: u16,
    },
    #[error("ebur128 loudness error: {0}")]
    Loudness(String),
    #[error("HTTP request error: {0}")]
    Http(String),
    #[error("archive error: {0}")]
    Archive(String),
    #[error("unsafe archive entry rejected: {0}")]
    UnsafeArchiveEntry(String),
    #[error(
        "disallowed pack license '{license:?}' (redistribute_allowed={redistribute_allowed}) for pack '{pack_id}'"
    )]
    DisallowedPackLicense {
        pack_id: String,
        license: LicenseKind,
        redistribute_allowed: bool,
    },
    #[error("SHA-256 checksum mismatch: expected {expected}, got {actual}")]
    ChecksumMismatch { expected: String, actual: String },
    #[error("invalid pack: {0}")]
    InvalidPack(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AssetType {
    Sfx,
    Bgm,
    Lut,
    Overlay,
    Font,
    #[default]
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AssetTier {
    Core,
    #[default]
    Archive,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AssetEntry {
    pub id: String,
    pub name: String,
    pub path: String,
    pub pack_id: String,
    pub asset_type: AssetType,
    pub tier: AssetTier,
    pub license: LicenseKind,
    pub redistribute_allowed: bool,
    pub ai_train_allowed: bool,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub mood: Vec<String>,
    #[serde(default)]
    pub summary_zh: Option<String>,
    #[serde(default)]
    pub analysis: Option<AudioAnalysis>,
}

#[derive(Debug, Clone, Default)]
pub struct AssetQuery {
    pub query: Option<String>,
    pub asset_type: Option<AssetType>,
    pub tier: Option<AssetTier>,
    pub redistribute_only: bool,
    pub ai_train_only: bool,
    pub max_duration_sec: Option<f64>,
    pub limit: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AssetCatalog {
    pub schema_version: u32,
    #[serde(default)]
    pub next_id: u32,
    #[serde(default)]
    pub entries: Vec<AssetEntry>,
}

impl Default for AssetCatalog {
    fn default() -> Self {
        Self {
            schema_version: CATALOG_SCHEMA_VERSION,
            next_id: 1,
            entries: Vec::new(),
        }
    }
}

impl AssetCatalog {
    pub fn load(path: &Path) -> Result<Self, AssetError> {
        if !path.exists() {
            return Ok(Self::default());
        }
        let raw = fs::read_to_string(path)?;
        let catalog = serde_json::from_str(&raw)?;
        Ok(catalog)
    }

    pub fn save(&self, path: &Path) -> Result<(), AssetError> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }
        let json = serde_json::to_string_pretty(self)?;
        fs::write(path, json)?;
        Ok(())
    }

    pub fn import_directory(
        &mut self,
        dir: &Path,
        pack_id: &str,
        license: LicenseKind,
        tier: AssetTier,
    ) -> Result<usize, AssetError> {
        let manifest_path = dir.join("pack.toml");
        let manifest = if manifest_path.exists() {
            Some(load_pack_manifest(&manifest_path)?)
        } else {
            None
        };

        let eff_pack_id = manifest
            .as_ref()
            .map(|m| m.id.as_str())
            .unwrap_or(pack_id)
            .to_string();
        let eff_license = manifest.as_ref().map(|m| m.license).unwrap_or(license);
        let eff_redistribute = manifest
            .as_ref()
            .map(|m| m.effective_redistribute_allowed())
            .unwrap_or_else(|| eff_license.default_redistribute_allowed());
        let eff_ai_train = manifest
            .as_ref()
            .map(|m| m.effective_ai_train_allowed())
            .unwrap_or_else(|| eff_license.default_ai_train_allowed());

        let mut overrides = HashMap::new();
        if let Some(m) = &manifest {
            for ov in &m.assets {
                overrides.insert(ov.path.replace('\\', "/"), ov);
            }
        }

        let mut imported = 0_usize;
        for entry in WalkDir::new(dir).follow_links(false) {
            let entry = entry?;
            if !entry.file_type().is_file() {
                continue;
            }
            let path = entry.path();
            let ext = path
                .extension()
                .and_then(|e| e.to_str())
                .map(|s| s.to_ascii_lowercase())
                .unwrap_or_default();

            let detected_type = match ext.as_str() {
                "wav" | "mp3" | "flac" => {
                    let lower_path = path.to_string_lossy().to_ascii_lowercase();
                    if lower_path.contains("bgm") || lower_path.contains("music") {
                        AssetType::Bgm
                    } else {
                        AssetType::Sfx
                    }
                }
                "cube" => AssetType::Lut,
                "ttf" | "otf" => AssetType::Font,
                "webm" | "mp4" => AssetType::Overlay,
                _ => continue,
            };

            let rel = path
                .strip_prefix(dir)
                .unwrap_or(path)
                .to_string_lossy()
                .replace('\\', "/");
            let ov = overrides.get(&rel);

            let analysis = if ext == "wav" {
                Some(analyze_wav(path)?)
            } else {
                None
            };

            let asset_type = ov.and_then(|o| o.asset_type).unwrap_or(detected_type);
            let entry_tier = ov.and_then(|o| o.tier).unwrap_or(tier);
            let name = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("asset")
                .to_string();

            let mut tags = infer_tags(path, dir);
            let mut mood = Vec::new();
            let mut summary_zh = None;
            if let Some(o) = ov {
                for t in &o.tags {
                    if !tags.contains(t) {
                        tags.push(t.clone());
                    }
                }
                mood = o.mood.clone();
                summary_zh = o.summary_zh.clone();
            }

            let abs_str = path
                .canonicalize()
                .unwrap_or_else(|_| path.to_path_buf())
                .to_string_lossy()
                .to_string();

            let id = format!("a{}", self.next_id);
            self.next_id += 1;
            self.entries.push(AssetEntry {
                id,
                name,
                path: abs_str,
                pack_id: eff_pack_id.clone(),
                asset_type,
                tier: entry_tier,
                license: eff_license,
                redistribute_allowed: eff_redistribute,
                ai_train_allowed: eff_ai_train,
                tags,
                mood,
                summary_zh,
                analysis,
            });
            imported += 1;
        }

        Ok(imported)
    }

    pub fn search(&self, q: &AssetQuery) -> Vec<&AssetEntry> {
        let needle = q
            .query
            .as_deref()
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty());
        let limit = if q.limit == 0 { 50 } else { q.limit };

        self.entries
            .iter()
            .filter(|e| {
                if let Some(at) = q.asset_type
                    && e.asset_type != at
                {
                    return false;
                }
                if let Some(tier) = q.tier
                    && e.tier != tier
                {
                    return false;
                }
                if q.redistribute_only && !e.redistribute_allowed {
                    return false;
                }
                if q.ai_train_only && !e.ai_train_allowed {
                    return false;
                }
                if let Some(max_dur) = q.max_duration_sec
                    && let Some(analysis) = &e.analysis
                    && analysis.duration_sec > max_dur
                {
                    return false;
                }
                if let Some(ref text) = needle {
                    let in_name = e.name.to_ascii_lowercase().contains(text);
                    let in_path = e.path.to_ascii_lowercase().contains(text);
                    let in_tags = e.tags.iter().any(|t| t.to_ascii_lowercase().contains(text));
                    let in_mood = e.mood.iter().any(|m| m.to_ascii_lowercase().contains(text));
                    let in_summary = e
                        .summary_zh
                        .as_deref()
                        .is_some_and(|s| s.to_ascii_lowercase().contains(text));
                    if !(in_name || in_path || in_tags || in_mood || in_summary) {
                        return false;
                    }
                }
                true
            })
            .take(limit)
            .collect()
    }
}

fn infer_tags(path: &Path, root: &Path) -> Vec<String> {
    let mut tags = Vec::new();
    let rel = path.strip_prefix(root).unwrap_or(path);
    for comp in rel.components() {
        let s = comp.as_os_str().to_string_lossy();
        let stem = Path::new(s.as_ref())
            .file_stem()
            .and_then(|x| x.to_str())
            .unwrap_or(s.as_ref());
        for tok in stem.split(['_', '-', ' ', '.']) {
            let clean = tok.trim().to_ascii_lowercase();
            if clean.len() >= 2
                && !clean.chars().all(|c| c.is_ascii_digit())
                && !tags.contains(&clean)
            {
                tags.push(clean);
            }
        }
    }
    tags
}
