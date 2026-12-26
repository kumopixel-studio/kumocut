use std::fmt::Write as _;
use std::fs;
use std::io::Read;
use std::path::Path;
use std::str::FromStr;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::catalog::AssetError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PlatformKind {
    Douyin,
    Bilibili,
    YouTube,
    Local,
    #[default]
    Other,
}

impl PlatformKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Douyin => "douyin",
            Self::Bilibili => "bilibili",
            Self::YouTube => "youtube",
            Self::Local => "local",
            Self::Other => "other",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AssetLifecycleState {
    #[default]
    Discovered,
    Ingesting,
    Ingested,
    Transcribed,
    Planned,
    Narrated,
    Rendered,
    Exported,
    Archived,
}

impl AssetLifecycleState {
    pub const ALL: [Self; 9] = [
        Self::Discovered,
        Self::Ingesting,
        Self::Ingested,
        Self::Transcribed,
        Self::Planned,
        Self::Narrated,
        Self::Rendered,
        Self::Exported,
        Self::Archived,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Discovered => "discovered",
            Self::Ingesting => "ingesting",
            Self::Ingested => "ingested",
            Self::Transcribed => "transcribed",
            Self::Planned => "planned",
            Self::Narrated => "narrated",
            Self::Rendered => "rendered",
            Self::Exported => "exported",
            Self::Archived => "archived",
        }
    }
}

impl FromStr for AssetLifecycleState {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().replace('-', "_").as_str() {
            "discovered" => Ok(Self::Discovered),
            "ingesting" => Ok(Self::Ingesting),
            "ingested" => Ok(Self::Ingested),
            "transcribed" => Ok(Self::Transcribed),
            "planned" => Ok(Self::Planned),
            "narrated" => Ok(Self::Narrated),
            "rendered" => Ok(Self::Rendered),
            "exported" => Ok(Self::Exported),
            "archived" => Ok(Self::Archived),
            other => Err(format!("unknown asset lifecycle state '{other}'")),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AssetLibraryVersion {
    pub version: u32,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub sha256: Option<String>,
    #[serde(default)]
    pub note: Option<String>,
    pub recorded_at_epoch_sec: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AssetLibraryEntry {
    pub id: String,
    pub source_url: String,
    pub platform: PlatformKind,
    pub canonical_work_id: String,
    pub title: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub state: AssetLifecycleState,
    #[serde(default)]
    pub sha256: Option<String>,
    #[serde(default)]
    pub local_path: Option<String>,
    #[serde(default)]
    pub versions: Vec<AssetLibraryVersion>,
    #[serde(default)]
    pub notes: Option<String>,
    pub created_at_epoch_sec: u64,
    pub updated_at_epoch_sec: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RegisterLinkReport {
    pub deduped: bool,
    pub match_reason: Option<String>,
    pub entry_id: String,
    pub canonical_work_id: String,
    pub platform: PlatformKind,
    pub sha256: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AssetLibrary {
    pub schema_version: u32,
    #[serde(default)]
    pub next_id: u32,
    #[serde(default)]
    pub entries: Vec<AssetLibraryEntry>,
}

impl Default for AssetLibrary {
    fn default() -> Self {
        Self {
            schema_version: 1,
            next_id: 1,
            entries: Vec::new(),
        }
    }
}

fn now_epoch_sec() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn take_digits_after(haystack: &str, needle: &str) -> Option<String> {
    let mut rest = haystack;
    while let Some(pos) = rest.find(needle) {
        let after = &rest[pos + needle.len()..];
        let digits: String = after.chars().take_while(|c| c.is_ascii_digit()).collect();
        if digits.len() >= 10 {
            return Some(digits);
        }
        rest = after;
    }
    None
}

fn extract_bv_id(s: &str) -> Option<String> {
    let bytes = s.as_bytes();
    if bytes.len() < 12 {
        return None;
    }
    for i in 0..=bytes.len() - 12 {
        if bytes[i] == b'B'
            && bytes[i + 1] == b'V'
            && bytes[i + 2..i + 12]
                .iter()
                .all(|b| b.is_ascii_alphanumeric())
        {
            return Some(s[i..i + 12].to_string());
        }
    }
    None
}

fn extract_youtube_id(s: &str) -> Option<String> {
    for needle in ["v=", "youtu.be/", "/shorts/", "/embed/"] {
        if let Some(pos) = s.find(needle) {
            let after = &s[pos + needle.len()..];
            let id: String = after
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
                .collect();
            if id.len() == 11 {
                return Some(id);
            }
        }
    }
    None
}

/// Extracts a normalized platform + canonical Work ID from Douyin, Bilibili, YouTube URLs,
/// local file paths, or generic URLs so cross-tab/share-link duplicates collapse to one record.
pub fn extract_canonical_work_id(input: &str) -> (PlatformKind, String) {
    let raw = input.trim();
    let lower = raw.to_ascii_lowercase();

    if lower.contains("douyin.com") || lower.contains("iesdouyin.com") {
        for key in [
            "modal_id=",
            "?vid=",
            "&vid=",
            "/video/",
            "/note/",
            "/slides/",
        ] {
            if let Some(id) = take_digits_after(raw, key) {
                return (PlatformKind::Douyin, format!("douyin:{id}"));
            }
        }
    }

    if (lower.contains("bilibili.com") || lower.contains("b23.tv"))
        && let Some(bv) = extract_bv_id(raw)
    {
        return (PlatformKind::Bilibili, format!("bilibili:{bv}"));
    }

    if (lower.contains("youtube.com") || lower.contains("youtu.be"))
        && let Some(yt) = extract_youtube_id(raw)
    {
        return (PlatformKind::YouTube, format!("youtube:{yt}"));
    }

    if !lower.starts_with("http://") && !lower.starts_with("https://") {
        let norm = raw.replace('\\', "/").to_ascii_lowercase();
        return (PlatformKind::Local, format!("local:{norm}"));
    }

    let stripped = raw.split('#').next().unwrap_or(raw).trim_end_matches('/');
    (PlatformKind::Other, format!("url:{stripped}"))
}

/// Computes SHA-256 hex digest of a local file without loading the full file into memory.
pub fn compute_file_sha256(path: &Path) -> Result<String, AssetError> {
    let mut f = fs::File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = [0_u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

fn csv_escape(field: &str) -> String {
    if field.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", field.replace('"', "\"\""))
    } else {
        field.to_string()
    }
}

impl AssetLibrary {
    pub fn load(path: &Path) -> Result<Self, AssetError> {
        if !path.exists() {
            return Ok(Self::default());
        }
        let raw = fs::read_to_string(path)?;
        let stripped = raw.strip_prefix('\u{feff}').unwrap_or(&raw);
        let lib: Self = serde_json::from_str(stripped)?;
        Ok(lib)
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

    pub fn register_link(
        &mut self,
        source_url: &str,
        title: Option<String>,
        local_path: Option<&Path>,
        tags: Vec<String>,
        notes: Option<String>,
    ) -> Result<RegisterLinkReport, AssetError> {
        let (platform, canonical_work_id) = extract_canonical_work_id(source_url);
        let sha256 = match local_path {
            Some(p) if p.is_file() => Some(compute_file_sha256(p)?),
            _ => None,
        };
        let local_str = local_path.map(|p| p.to_string_lossy().to_string());
        let now = now_epoch_sec();

        if let Some(existing) = self
            .entries
            .iter_mut()
            .find(|e| e.canonical_work_id == canonical_work_id)
        {
            existing.updated_at_epoch_sec = now;
            if existing.local_path.is_none() && local_str.is_some() {
                existing.local_path = local_str.clone();
            }
            if existing.sha256.is_none() && sha256.is_some() {
                existing.sha256 = sha256.clone();
            }
            for t in tags {
                if !existing.tags.contains(&t) {
                    existing.tags.push(t);
                }
            }
            return Ok(RegisterLinkReport {
                deduped: true,
                match_reason: Some("canonical_work_id".to_string()),
                entry_id: existing.id.clone(),
                canonical_work_id,
                platform,
                sha256,
            });
        }

        if let Some(ref digest) = sha256
            && let Some(existing) = self
                .entries
                .iter_mut()
                .find(|e| e.sha256.as_deref() == Some(digest.as_str()))
        {
            existing.updated_at_epoch_sec = now;
            return Ok(RegisterLinkReport {
                deduped: true,
                match_reason: Some("sha256".to_string()),
                entry_id: existing.id.clone(),
                canonical_work_id: existing.canonical_work_id.clone(),
                platform: existing.platform,
                sha256,
            });
        }

        let id = format!("lib{}", self.next_id);
        self.next_id = self.next_id.saturating_add(1);
        let init_title = title
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| canonical_work_id.clone());
        let versions = if local_str.is_some() || sha256.is_some() {
            vec![AssetLibraryVersion {
                version: 1,
                path: local_str.clone(),
                sha256: sha256.clone(),
                note: Some("initial ingest".to_string()),
                recorded_at_epoch_sec: now,
            }]
        } else {
            Vec::new()
        };

        self.entries.push(AssetLibraryEntry {
            id: id.clone(),
            source_url: source_url.trim().to_string(),
            platform,
            canonical_work_id: canonical_work_id.clone(),
            title: init_title,
            tags,
            state: if local_str.is_some() {
                AssetLifecycleState::Ingested
            } else {
                AssetLifecycleState::Discovered
            },
            sha256: sha256.clone(),
            local_path: local_str,
            versions,
            notes,
            created_at_epoch_sec: now,
            updated_at_epoch_sec: now,
        });

        Ok(RegisterLinkReport {
            deduped: false,
            match_reason: None,
            entry_id: id,
            canonical_work_id,
            platform,
            sha256,
        })
    }

    pub fn record_version(
        &mut self,
        entry_id: &str,
        path: Option<&Path>,
        note: Option<String>,
    ) -> Result<u32, AssetError> {
        let Some(entry) = self.entries.iter_mut().find(|e| e.id == entry_id) else {
            return Err(AssetError::Io(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                format!("library entry not found: {entry_id}"),
            )));
        };
        let next_ver = entry.versions.last().map(|v| v.version + 1).unwrap_or(1);
        let sha256 = match path {
            Some(p) if p.is_file() => Some(compute_file_sha256(p)?),
            _ => None,
        };
        let path_str = path.map(|p| p.to_string_lossy().to_string());
        let now = now_epoch_sec();
        if path_str.is_some() {
            entry.local_path = path_str.clone();
        }
        if sha256.is_some() {
            entry.sha256 = sha256.clone();
        }
        entry.updated_at_epoch_sec = now;
        entry.versions.push(AssetLibraryVersion {
            version: next_ver,
            path: path_str,
            sha256,
            note,
            recorded_at_epoch_sec: now,
        });
        Ok(next_ver)
    }

    pub fn set_state(
        &mut self,
        entry_id: &str,
        state: AssetLifecycleState,
    ) -> Result<(), AssetError> {
        let Some(entry) = self.entries.iter_mut().find(|e| e.id == entry_id) else {
            return Err(AssetError::Io(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                format!("library entry not found: {entry_id}"),
            )));
        };
        entry.state = state;
        entry.updated_at_epoch_sec = now_epoch_sec();
        Ok(())
    }

    pub fn list_filtered(
        &self,
        platform: Option<PlatformKind>,
        state: Option<AssetLifecycleState>,
        query: Option<&str>,
    ) -> Vec<&AssetLibraryEntry> {
        let q = query.map(|s| s.trim().to_ascii_lowercase());
        self.entries
            .iter()
            .filter(|e| platform.is_none_or(|p| e.platform == p))
            .filter(|e| state.is_none_or(|st| e.state == st))
            .filter(|e| {
                q.as_deref().is_none_or(|needle| {
                    needle.is_empty()
                        || e.title.to_ascii_lowercase().contains(needle)
                        || e.canonical_work_id.to_ascii_lowercase().contains(needle)
                        || e.source_url.to_ascii_lowercase().contains(needle)
                        || e.tags
                            .iter()
                            .any(|t| t.to_ascii_lowercase().contains(needle))
                })
            })
            .collect()
    }

    pub fn export_csv(&self) -> String {
        let mut out = String::from(
            "id,platform,canonical_work_id,title,state,sha256,versions,source_url,local_path\n",
        );
        for e in &self.entries {
            let _ = writeln!(
                out,
                "{},{},{},{},{},{},{},{},{}",
                csv_escape(&e.id),
                e.platform.as_str(),
                csv_escape(&e.canonical_work_id),
                csv_escape(&e.title),
                e.state.as_str(),
                csv_escape(e.sha256.as_deref().unwrap_or("")),
                e.versions.len(),
                csv_escape(&e.source_url),
                csv_escape(e.local_path.as_deref().unwrap_or("")),
            );
        }
        out
    }

    pub fn export_json(&self) -> Result<String, AssetError> {
        Ok(serde_json::to_string_pretty(self)?)
    }
}
