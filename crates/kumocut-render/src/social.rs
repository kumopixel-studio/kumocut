use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::ffmpeg::{RenderError, ensure_ffmpeg, run_command};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GifExportOptions {
    pub start_sec: f64,
    pub duration_sec: f64,
    pub width: u32,
    pub fps: u32,
}

impl Default for GifExportOptions {
    fn default() -> Self {
        Self {
            start_sec: 0.0,
            duration_sec: 3.5,
            width: 480,
            fps: 12,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GifExportReport {
    pub output_path: String,
    pub format: String,
    pub width: u32,
    pub fps: u32,
    pub start_sec: f64,
    pub duration_sec: f64,
    pub size_bytes: u64,
}

/// Exports a short, crisp animated social teaser (`palettegen`+`paletteuse` `.gif` or animated `.webp`).
pub fn export_animated_preview(
    media: &Path,
    output: &Path,
    opts: &GifExportOptions,
) -> Result<GifExportReport, RenderError> {
    if !media.exists() {
        return Err(RenderError::Probe(format!(
            "media file does not exist: {}",
            media.display()
        )));
    }
    ensure_ffmpeg()?;
    if let Some(parent) = output.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }

    let start = opts.start_sec.max(0.0);
    let dur = opts.duration_sec.clamp(0.5, 15.0);
    let width = opts.width.clamp(160, 1080);
    let fps = opts.fps.clamp(5, 24);
    let is_webp = output
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("webp"));

    let mut args = vec![
        "-v".to_string(),
        "error".to_string(),
        "-ss".to_string(),
        format!("{start:.3}"),
        "-t".to_string(),
        format!("{dur:.3}"),
        "-i".to_string(),
        media.to_string_lossy().to_string(),
    ];

    if is_webp {
        args.extend([
            "-vf".to_string(),
            format!("fps={fps},scale={width}:-2:flags=lanczos"),
            "-an".to_string(),
            "-c:v".to_string(),
            "libwebp_anim".to_string(),
            "-loop".to_string(),
            "0".to_string(),
            "-q:v".to_string(),
            "75".to_string(),
            "-y".to_string(),
            output.to_string_lossy().to_string(),
        ]);
    } else {
        args.extend([
            "-vf".to_string(),
            format!(
                "fps={fps},scale={width}:-2:flags=lanczos,split[s0][s1];[s0]palettegen=stats_mode=diff[p];[s1][p]paletteuse=dither=bayer:bayer_scale=3"
            ),
            "-an".to_string(),
            "-loop".to_string(),
            "0".to_string(),
            "-y".to_string(),
            output.to_string_lossy().to_string(),
        ]);
    }

    let out = run_command("ffmpeg", &args)?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).to_string();
        return Err(RenderError::CommandFailed {
            program: "ffmpeg".to_string(),
            code: out.status.code(),
            stderr,
        });
    }

    let size_bytes = fs::metadata(output).map(|m| m.len()).unwrap_or(0);
    Ok(GifExportReport {
        output_path: output.to_string_lossy().to_string(),
        format: if is_webp { "webp" } else { "gif" }.to_string(),
        width,
        fps,
        start_sec: (start * 100.0).round() / 100.0,
        duration_sec: (dur * 100.0).round() / 100.0,
        size_bytes,
    })
}
