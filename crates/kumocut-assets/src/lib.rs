pub mod analyzer;
pub mod catalog;
pub mod installer;
pub mod manifest;
pub mod splitter;
pub mod synth;

pub use analyzer::{AudioAnalysis, analyze_wav};
pub use catalog::{AssetCatalog, AssetEntry, AssetError, AssetQuery, AssetTier, AssetType};
pub use installer::{PackInstallResult, install_pack_from_source};
pub use manifest::{LicenseKind, PackAssetOverride, PackManifest, load_pack_manifest};
pub use splitter::{
    SplitVariationItem, SplitVariationsOptions, SplitVariationsResult, measure_lufs_f32,
    measure_wav_lufs, split_audio_variations,
};
pub use synth::synthesize_starter_sfx;
