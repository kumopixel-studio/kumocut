use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::process::Command;

use serde::{Deserialize, Serialize};

use kumocut_timeline::TimelineProject;

use crate::ffmpeg::{RenderError, ensure_ffmpeg, run_command};
use crate::probe::probe_media;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HwEncoderKind {
    SoftwareX264,
    NvencH264,
    QsvH264,
    AmfH264,
    VideoToolboxH264,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HwEncoderInfo {
    pub kind: HwEncoderKind,
    pub codec_name: String,
    pub available: bool,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProxyClipItem {
    pub source: String,
    pub proxy_path: String,
    pub original_width: u32,
    pub proxy_width: u32,
    pub cache_hit: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProxyGenerationReport {
    pub max_width: u32,
    pub clips_rewritten: usize,
    pub items: Vec<ProxyClipItem>,
}

fn smoke_probe_encoder(codec: &str) -> bool {
    Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=c=black:s=128x128:r=30:d=0.05",
            "-frames:v",
            "1",
            "-c:v",
            codec,
            "-f",
            "null",
            "-",
        ])
        .output()
        .is_ok_and(|o| o.status.success())
}

/// Probes FFmpeg encoders and smoke-tests any listed GPU H.264 encoders with a 1-frame null encode.
pub fn detect_available_hw_encoders() -> Vec<HwEncoderInfo> {
    let mut results = Vec::new();
    let encoders_out = Command::new("ffmpeg")
        .args(["-hide_banner", "-encoders"])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default();

    for (kind, codec, label) in [
        (HwEncoderKind::NvencH264, "h264_nvenc", "NVIDIA NVENC"),
        (HwEncoderKind::QsvH264, "h264_qsv", "Intel Quick Sync"),
        (HwEncoderKind::AmfH264, "h264_amf", "AMD AMF"),
        (
            HwEncoderKind::VideoToolboxH264,
            "h264_videotoolbox",
            "Apple VideoToolbox",
        ),
    ] {
        let listed = encoders_out.contains(codec);
        if !listed {
            results.push(HwEncoderInfo {
                kind,
                codec_name: codec.to_string(),
                available: false,
                detail: format!("{label} not compiled in ffmpeg"),
            });
            continue;
        }
        let ok = smoke_probe_encoder(codec);
        results.push(HwEncoderInfo {
            kind,
            codec_name: codec.to_string(),
            available: ok,
            detail: if ok {
                format!("{label} ready (1-frame smoke passed)")
            } else {
                format!("{label} listed but driver/device unavailable")
            },
        });
    }

    results.push(HwEncoderInfo {
        kind: HwEncoderKind::SoftwareX264,
        codec_name: "libx264".to_string(),
        available: true,
        detail: "CPU software fallback always available".to_string(),
    });
    results
}

/// Picks the preferred available hardware encoder codec name, or `None` if only `libx264` is usable.
pub fn preferred_hw_h264_codec() -> Option<String> {
    detect_available_hw_encoders()
        .into_iter()
        .find(|e| e.available && e.kind != HwEncoderKind::SoftwareX264)
        .map(|e| e.codec_name)
}

/// Clones `project` and generates cached lightweight proxy MP4s for any clip wider than `max_width`.
/// Does not mutate the original `project`.
pub fn generate_project_proxies(
    project: &TimelineProject,
    proxy_dir: &Path,
    max_width: u32,
) -> Result<(TimelineProject, ProxyGenerationReport), RenderError> {
    ensure_ffmpeg()?;
    fs::create_dir_all(proxy_dir)?;
    let target_w = max_width.clamp(320, 1920);
    let mut cloned = project.clone();
    let mut cache: HashMap<String, (String, u32, bool)> = HashMap::new();
    let mut items = Vec::new();
    let mut clips_rewritten = 0_usize;

    for clip in &mut cloned.video_track {
        let src_path = Path::new(&clip.source);
        let ext = src_path
            .extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();
        if matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp" | "bmp") || !src_path.exists() {
            continue;
        }
        if let Some((proxy_str, orig_w, cache_hit)) = cache.get(&clip.source).cloned() {
            let orig_src = clip.source.clone();
            clip.source = proxy_str.clone();
            clips_rewritten += 1;
            items.push(ProxyClipItem {
                source: orig_src,
                proxy_path: proxy_str,
                original_width: orig_w,
                proxy_width: target_w,
                cache_hit,
            });
            continue;
        }
        let info = probe_media(src_path)?;
        let orig_w = info.width.unwrap_or(0);
        if orig_w <= target_w {
            continue;
        }
        let stem = src_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("clip");
        let proxy_path = proxy_dir.join(format!("{stem}_w{target_w}_proxy.mp4"));
        let cache_hit = proxy_path.exists()
            && proxy_path
                .metadata()
                .map(|m| m.len() > 1024)
                .unwrap_or(false);
        if !cache_hit {
            let _ = run_command(
                "ffmpeg",
                &[
                    "-v".to_string(),
                    "error".to_string(),
                    "-y".to_string(),
                    "-i".to_string(),
                    clip.source.clone(),
                    "-vf".to_string(),
                    format!("scale={target_w}:-2"),
                    "-c:v".to_string(),
                    "libx264".to_string(),
                    "-preset".to_string(),
                    "veryfast".to_string(),
                    "-crf".to_string(),
                    "24".to_string(),
                    "-pix_fmt".to_string(),
                    "yuv420p".to_string(),
                    "-c:a".to_string(),
                    "aac".to_string(),
                    "-b:a".to_string(),
                    "128k".to_string(),
                    proxy_path.to_string_lossy().to_string(),
                ],
            )?;
        }
        let proxy_str = proxy_path.to_string_lossy().to_string();
        let orig_src = clip.source.clone();
        cache.insert(orig_src.clone(), (proxy_str.clone(), orig_w, true));
        clip.source = proxy_str.clone();
        clips_rewritten += 1;
        items.push(ProxyClipItem {
            source: orig_src,
            proxy_path: proxy_str,
            original_width: orig_w,
            proxy_width: target_w,
            cache_hit,
        });
    }

    Ok((
        cloned,
        ProxyGenerationReport {
            max_width: target_w,
            clips_rewritten,
            items,
        },
    ))
}
