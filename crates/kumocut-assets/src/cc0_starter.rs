use std::fmt::Write as FmtWrite;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};

use crate::analyzer::{AudioAnalysis, analyze_wav};
use crate::catalog::{AssetCatalog, AssetError, AssetTier};
use crate::installer::http_agent;
use crate::manifest::LicenseKind;
use crate::splitter::{measure_lufs_f32, read_wav_f32, write_wav_f32};

pub const BIGSOUNDBANK_MP3_BASE_URL: &str = "https://bigsoundbank.com/UPLOAD/mp3";
const TARGET_LUFS: f64 = -14.0;
const PEAK_CEILING: f32 = 0.891_25; // ~ -1.0 dBFS true-peak headroom

#[derive(Debug, Clone, Copy)]
pub struct Cc0StarterSpec {
    pub bsb_id: &'static str,
    pub filename: &'static str,
    pub tags: &'static [&'static str],
    pub mood: &'static [&'static str],
    pub summary_zh: &'static str,
}

/// Curated, verified BigSoundBank `droit=libre` (CC0-1.0) real recordings for short-drama editing.
/// These are downloaded strictly on demand by the user — never committed to Git.
pub const STARTER_CC0_SFX: &[Cc0StarterSpec] = &[
    Cc0StarterSpec {
        bsb_id: "0572",
        filename: "sfx_whoosh_cinematic.wav",
        tags: &["whoosh", "transition", "action", "swoosh"],
        mood: &["dynamic", "intense"],
        summary_zh: "电影感转场呼啸声，适合镜头快速切换与登场",
    },
    Cc0StarterSpec {
        bsb_id: "1795",
        filename: "sfx_whoosh_fast.wav",
        tags: &["whoosh", "fast", "cut", "swipe"],
        mood: &["sharp", "energetic"],
        summary_zh: "短促高速转场嗖声，适合快剪与反转切镜",
    },
    Cc0StarterSpec {
        bsb_id: "0127",
        filename: "sfx_sword_slash.wav",
        tags: &["sword", "slash", "action", "sharp", "blade"],
        mood: &["danger", "action"],
        summary_zh: "利刃破空斩击声，适合动作戏与古风出剑",
    },
    Cc0StarterSpec {
        bsb_id: "2460",
        filename: "sfx_punch_heavy.wav",
        tags: &["punch", "hit", "fight", "impact"],
        mood: &["aggressive", "action"],
        summary_zh: "实打重拳击打声，适合格斗冲突高潮",
    },
    Cc0StarterSpec {
        bsb_id: "0597",
        filename: "sfx_slap_hit.wav",
        tags: &["slap", "drama", "conflict", "impact"],
        mood: &["shock", "angry"],
        summary_zh: "清脆耳光声，适合短剧打脸反转名场面",
    },
    Cc0StarterSpec {
        bsb_id: "1023",
        filename: "sfx_explosion_boom.wav",
        tags: &["boom", "explosion", "reveal", "dramatic"],
        mood: &["epic", "shock"],
        summary_zh: "低频轰鸣爆点音效，适合震撼转折与动作爆炸",
    },
    Cc0StarterSpec {
        bsb_id: "0218",
        filename: "sfx_heartbeat_tense.wav",
        tags: &["heartbeat", "tension", "suspense", "pulse"],
        mood: &["tense", "suspense"],
        summary_zh: "紧张压迫心跳声，适合对峙与悬念铺垫",
    },
    Cc0StarterSpec {
        bsb_id: "0148",
        filename: "sfx_glass_shatter.wav",
        tags: &["glass", "shatter", "shock", "break"],
        mood: &["shock", "intense"],
        summary_zh: "玻璃碎裂声，适合危机爆发与情绪破防",
    },
    Cc0StarterSpec {
        bsb_id: "1501",
        filename: "sfx_door_slam.wav",
        tags: &["door", "slam", "anger", "impact"],
        mood: &["angry", "dramatic"],
        summary_zh: "重重摔门声，适合争吵与决裂镜头",
    },
    Cc0StarterSpec {
        bsb_id: "0437",
        filename: "sfx_gunshot_tactical.wav",
        tags: &["gunshot", "action", "combat", "bang", "shot"],
        mood: &["action", "danger"],
        summary_zh: "真实手枪/战术枪声，适合枪战与围堵镜头",
    },
];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Cc0FetchItem {
    pub bsb_id: String,
    pub filename: String,
    pub path: String,
    pub skipped_existing: bool,
    pub lufs_after: Option<f64>,
    pub analysis: AudioAnalysis,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Cc0FetchReport {
    pub out_dir: String,
    pub manifest_path: String,
    pub catalog_path: String,
    pub downloaded: Vec<Cc0FetchItem>,
    pub errors: Vec<String>,
}

/// Downloads the curated BigSoundBank CC0-1.0 real SFX starter pack into `out_dir`,
/// normalizes each WAV to `-14.0 LUFS`, extracts `hit_point_sec`, writes `pack.toml`,
/// and updates `catalog.json`.
pub fn fetch_bigsoundbank_cc0_starter(
    out_dir: &Path,
    catalog_path: Option<&Path>,
) -> Result<Cc0FetchReport, AssetError> {
    fetch_bigsoundbank_cc0_starter_from_base(out_dir, catalog_path, BIGSOUNDBANK_MP3_BASE_URL)
}

/// Same as `fetch_bigsoundbank_cc0_starter` with a configurable base URL (useful for mirrors/tests).
pub fn fetch_bigsoundbank_cc0_starter_from_base(
    out_dir: &Path,
    catalog_path: Option<&Path>,
    base_url: &str,
) -> Result<Cc0FetchReport, AssetError> {
    fs::create_dir_all(out_dir)?;
    let agent = http_agent();
    let trimmed_base = base_url.trim_end_matches('/');

    let mut downloaded = Vec::new();
    let mut errors = Vec::new();

    for spec in STARTER_CC0_SFX {
        let dest = out_dir.join(spec.filename);
        let mut skipped_existing = false;

        if dest.exists() && dest.metadata().map(|m| m.len() > 1024).unwrap_or(false) {
            skipped_existing = true;
        } else {
            let url = format!("{trimmed_base}/{}.mp3", spec.bsb_id);
            match download_audio_bytes(&agent, &url) {
                Ok(bytes) => {
                    let trimmed = bytes.trim_ascii_start();
                    let looks_html = trimmed.len() >= 2
                        && (trimmed.starts_with(b"<!")
                            || trimmed
                                .get(..5)
                                .map(|p| p.eq_ignore_ascii_case(b"<html"))
                                .unwrap_or(false));
                    if bytes.len() < 128 || looks_html {
                        errors.push(format!(
                            "invalid audio response for {} ({url}, {} bytes, html={looks_html})",
                            spec.filename,
                            bytes.len()
                        ));
                        continue;
                    }
                    if bytes.len() >= 44 && &bytes[0..4] == b"RIFF" {
                        let tmp = out_dir.join(format!("{}.part", spec.filename));
                        fs::write(&tmp, &bytes)?;
                        fs::rename(&tmp, &dest)?;
                    } else {
                        let tmp_src = out_dir.join(format!("{}.src.mp3", spec.filename));
                        let tmp_wav = out_dir.join(format!("{}.part.wav", spec.filename));
                        fs::write(&tmp_src, &bytes)?;
                        let ffmpeg_res = Command::new("ffmpeg")
                            .args(["-y", "-i"])
                            .arg(&tmp_src)
                            .args(["-ar", "48000", "-ac", "2", "-c:a", "pcm_s16le"])
                            .arg(&tmp_wav)
                            .output();
                        let _ = fs::remove_file(&tmp_src);
                        match ffmpeg_res {
                            Ok(output) if output.status.success() && tmp_wav.exists() => {
                                fs::rename(&tmp_wav, &dest)?;
                            }
                            Ok(output) => {
                                let _ = fs::remove_file(&tmp_wav);
                                let stderr = String::from_utf8_lossy(&output.stderr);
                                let snippet: String = stderr.chars().take(240).collect();
                                errors.push(format!(
                                    "ffmpeg failed to transcode {} ({url}): {}",
                                    spec.filename,
                                    snippet.trim()
                                ));
                                continue;
                            }
                            Err(err) => {
                                let _ = fs::remove_file(&tmp_wav);
                                errors.push(format!(
                                    "failed to invoke ffmpeg for {} ({url}): {err}",
                                    spec.filename
                                ));
                                continue;
                            }
                        }
                    }
                }
                Err(err) => {
                    errors.push(format!(
                        "failed to download {} ({url}): {err}",
                        spec.filename
                    ));
                    continue;
                }
            }
        }

        // Normalize freshly downloaded WAVs to -14.0 LUFS with safe peak ceiling.
        let mut lufs_after = None;
        if !skipped_existing
            && let Ok((wav_spec, mut samples)) = read_wav_f32(&dest)
            && !samples.is_empty()
        {
            if let Ok(current_lufs) =
                measure_lufs_f32(&samples, wav_spec.channels, wav_spec.sample_rate)
                && current_lufs.is_finite()
                && current_lufs > -60.0
            {
                let gain_db = (TARGET_LUFS - current_lufs).clamp(-24.0, 24.0);
                let gain_lin = 10.0_f64.powf(gain_db / 20.0) as f32;
                let max_abs = samples.iter().map(|s| s.abs()).fold(0.0_f32, f32::max);
                let safe_gain = if max_abs * gain_lin > PEAK_CEILING && max_abs > 1e-6 {
                    PEAK_CEILING / max_abs
                } else {
                    gain_lin
                };
                for s in &mut samples {
                    *s = (*s * safe_gain).clamp(-1.0, 1.0);
                }
                let _ = write_wav_f32(&dest, wav_spec, &samples);
                lufs_after = measure_lufs_f32(&samples, wav_spec.channels, wav_spec.sample_rate)
                    .ok()
                    .map(|v| (v * 100.0).round() / 100.0);
            }
        } else if let Ok((wav_spec, samples)) = read_wav_f32(&dest) {
            lufs_after = measure_lufs_f32(&samples, wav_spec.channels, wav_spec.sample_rate)
                .ok()
                .map(|v| (v * 100.0).round() / 100.0);
        }

        match analyze_wav(&dest) {
            Ok(analysis) => {
                downloaded.push(Cc0FetchItem {
                    bsb_id: spec.bsb_id.to_string(),
                    filename: spec.filename.to_string(),
                    path: dest.to_string_lossy().to_string(),
                    skipped_existing,
                    lufs_after,
                    analysis,
                });
            }
            Err(err) => {
                errors.push(format!("failed to analyze {}: {err}", spec.filename));
            }
        }
    }

    if downloaded.is_empty() {
        return Err(AssetError::Http(format!(
            "failed to download any BigSoundBank CC0 SFX: {}",
            errors.join("; ")
        )));
    }

    // Write pack.toml describing only the assets present locally.
    let manifest_path = out_dir.join("pack.toml");
    let mut toml_out = String::new();
    let _ = writeln!(toml_out, "id = \"bigsoundbank-cc0-starter\"");
    let _ = writeln!(
        toml_out,
        "name = \"BigSoundBank CC0 Short-Drama Starter SFX\""
    );
    let _ = writeln!(toml_out, "version = \"0.1.0\"");
    let _ = writeln!(toml_out, "license = \"cc0\"");
    let _ = writeln!(toml_out, "redistribute_allowed = true");
    let _ = writeln!(toml_out, "ai_train_allowed = true");
    let _ = writeln!(
        toml_out,
        "description = \"Curated real recordings from BigSoundBank.com (CC0-1.0, Joseph Sardin), normalized and hit-point analyzed locally.\""
    );
    for spec in STARTER_CC0_SFX {
        if !out_dir.join(spec.filename).exists() {
            continue;
        }
        let tags_toml = spec
            .tags
            .iter()
            .map(|t| format!("\"{t}\""))
            .collect::<Vec<_>>()
            .join(", ");
        let mood_toml = spec
            .mood
            .iter()
            .map(|m| format!("\"{m}\""))
            .collect::<Vec<_>>()
            .join(", ");
        let _ = writeln!(toml_out);
        let _ = writeln!(toml_out, "[[assets]]");
        let _ = writeln!(toml_out, "path = \"{}\"", spec.filename);
        let _ = writeln!(toml_out, "asset_type = \"sfx\"");
        let _ = writeln!(toml_out, "tier = \"core\"");
        let _ = writeln!(toml_out, "tags = [{tags_toml}]");
        let _ = writeln!(toml_out, "mood = [{mood_toml}]");
        let _ = writeln!(toml_out, "summary_zh = \"{}\"", spec.summary_zh);
    }
    fs::write(&manifest_path, toml_out)?;

    let cat_path: PathBuf = catalog_path
        .map(Path::to_path_buf)
        .unwrap_or_else(|| out_dir.join("catalog.json"));
    let mut catalog = AssetCatalog::load(&cat_path)?;
    // Deduplicate entries from the same pack id when re-running fetch.
    catalog
        .entries
        .retain(|e| e.pack_id != "bigsoundbank-cc0-starter");
    catalog.import_directory(
        out_dir,
        "bigsoundbank-cc0-starter",
        LicenseKind::Cc0,
        AssetTier::Core,
    )?;
    catalog.save(&cat_path)?;

    Ok(Cc0FetchReport {
        out_dir: out_dir.to_string_lossy().to_string(),
        manifest_path: manifest_path.to_string_lossy().to_string(),
        catalog_path: cat_path.to_string_lossy().to_string(),
        downloaded,
        errors,
    })
}

fn download_audio_bytes(agent: &ureq::Agent, url: &str) -> Result<Vec<u8>, AssetError> {
    let mut resp = agent
        .get(url)
        .call()
        .map_err(|e| AssetError::Http(format!("GET {url}: {e}")))?;
    let mut bytes = Vec::new();
    resp.body_mut()
        .as_reader()
        .take(64 * 1024 * 1024)
        .read_to_end(&mut bytes)?;
    Ok(bytes)
}
