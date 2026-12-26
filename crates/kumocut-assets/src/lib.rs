pub mod analyzer;
pub mod catalog;
pub mod cc0_starter;
pub mod installer;
pub mod library;
pub mod manifest;
pub mod splitter;
pub mod synth;

pub use analyzer::{AudioAnalysis, analyze_wav};
pub use catalog::{AssetCatalog, AssetEntry, AssetError, AssetQuery, AssetTier, AssetType};
pub use cc0_starter::{
    Cc0FetchItem, Cc0FetchReport, Cc0StarterSpec, STARTER_CC0_SFX, fetch_bigsoundbank_cc0_starter,
    fetch_bigsoundbank_cc0_starter_from_base,
};
pub use installer::{PackInstallResult, install_pack_from_source};
pub use library::{
    AssetLibrary, AssetLibraryEntry, AssetLibraryVersion, AssetLifecycleState, PlatformKind,
    RegisterLinkReport, compute_file_sha256, extract_canonical_work_id,
};
pub use manifest::{LicenseKind, PackAssetOverride, PackManifest, load_pack_manifest};
pub use splitter::{
    SplitVariationItem, SplitVariationsOptions, SplitVariationsResult, measure_lufs_f32,
    measure_wav_lufs, split_audio_variations,
};
pub use synth::{synthesize_cinema_luts, synthesize_cinema_sfx, synthesize_starter_sfx};
