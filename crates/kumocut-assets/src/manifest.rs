use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::catalog::{AssetError, AssetTier, AssetType};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum LicenseKind {
    #[serde(rename = "cc0", alias = "cc0-1.0", alias = "CC0-1.0")]
    Cc0,
    #[serde(rename = "mit", alias = "MIT")]
    Mit,
    #[serde(rename = "apache-2.0", alias = "apache2", alias = "Apache-2.0")]
    Apache2,
    #[serde(rename = "ofl-1.1", alias = "ofl", alias = "OFL-1.1")]
    Ofl,
    #[serde(rename = "proprietary-rf")]
    ProprietaryRf,
    #[serde(rename = "proprietary-no-ai-train")]
    ProprietaryNoAiTrain,
    #[default]
    #[serde(rename = "unknown")]
    Unknown,
}

impl LicenseKind {
    pub fn default_redistribute_allowed(self) -> bool {
        matches!(self, Self::Cc0 | Self::Mit | Self::Apache2 | Self::Ofl)
    }

    pub fn default_ai_train_allowed(self) -> bool {
        matches!(self, Self::Cc0 | Self::Mit | Self::Apache2 | Self::Ofl)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackAssetOverride {
    pub path: String,
    #[serde(default)]
    pub asset_type: Option<AssetType>,
    #[serde(default)]
    pub tier: Option<AssetTier>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub mood: Vec<String>,
    #[serde(default)]
    pub summary_zh: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackManifest {
    pub id: String,
    pub name: String,
    pub version: String,
    pub license: LicenseKind,
    #[serde(default)]
    pub redistribute_allowed: Option<bool>,
    #[serde(default)]
    pub ai_train_allowed: Option<bool>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub archive_url: Option<String>,
    #[serde(default)]
    pub sha256: Option<String>,
    #[serde(default)]
    pub assets: Vec<PackAssetOverride>,
}

impl PackManifest {
    pub fn effective_redistribute_allowed(&self) -> bool {
        self.redistribute_allowed
            .unwrap_or_else(|| self.license.default_redistribute_allowed())
    }

    pub fn effective_ai_train_allowed(&self) -> bool {
        self.ai_train_allowed
            .unwrap_or_else(|| self.license.default_ai_train_allowed())
    }

    pub fn is_open_redistributable(&self) -> bool {
        matches!(
            self.license,
            LicenseKind::Cc0 | LicenseKind::Mit | LicenseKind::Apache2 | LicenseKind::Ofl
        ) && self.effective_redistribute_allowed()
    }
}

pub fn load_pack_manifest(path: &Path) -> Result<PackManifest, AssetError> {
    let raw = fs::read_to_string(path)?;
    let manifest: PackManifest = toml::from_str(&raw)?;
    Ok(manifest)
}
