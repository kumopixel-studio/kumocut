use std::fs;
use std::path::Path;

use hound::{SampleFormat, WavSpec, WavWriter};
use tempfile::TempDir;

use kumocut_assets::{
    AssetCatalog, AssetQuery, AssetTier, AssetType, LicenseKind, analyze_wav, load_pack_manifest,
    synthesize_starter_sfx,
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
