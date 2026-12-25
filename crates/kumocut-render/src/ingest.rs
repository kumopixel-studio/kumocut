use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::ffmpeg::{RenderError, ensure_ffmpeg, run_command};
use crate::probe::{MediaProbeInfo, probe_media};

#[derive(Debug, Clone)]
pub struct IngestOptions {
    pub max_width: u32,
    pub fps: Option<f64>,
    pub crf: u8,
    pub proxy_width: Option<u32>,
    pub audio_mp3_preview: bool,
}

impl Default for IngestOptions {
    fn default() -> Self {
        Self {
            max_width: 1920,
            fps: Some(30.0),
            crf: 21,
            proxy_width: None,
            audio_mp3_preview: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IngestResult {
    pub input: String,
    pub kind: String,
    pub output: String,
    pub proxy_output: Option<String>,
    pub probe_before: MediaProbeInfo,
    pub probe_after: MediaProbeInfo,
}

/// Normalizes arbitrary downloaded media (`.webm`, AV1, VP9, `.ogg`, `.flac`, high-res `.mp4`)
/// into fast, editing-ready H.264/AAC `.mp4` (with optional lightweight proxy) or 48kHz PCM16 `.wav`
/// (with optional `.mp3` preview for native AI listening).
pub fn ingest_media(
    input: &Path,
    out_dir: &Path,
    opts: &IngestOptions,
) -> Result<IngestResult, RenderError> {
    ensure_ffmpeg()?;
    if !input.is_file() {
        return Err(RenderError::Probe(format!(
            "media file does not exist: {}",
            input.display()
        )));
    }
    fs::create_dir_all(out_dir)?;

    let probe_before = probe_media(input)?;
    let stem = input
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("media");

    if probe_before.video_codec.is_some() {
        let out_path = out_dir.join(format!("{stem}.mp4"));
        let max_w = opts.max_width.clamp(160, 7680);
        let mut vf_parts = vec![format!("scale='min({max_w},iw)':-2")];
        if let Some(fps) = opts.fps
            && fps.is_finite()
            && fps > 0.0
        {
            vf_parts.push(format!("fps={:.4}", fps.clamp(1.0, 120.0)));
        }

        let mut args = vec![
            "-y".to_string(),
            "-i".to_string(),
            input.to_string_lossy().to_string(),
            "-vf".to_string(),
            vf_parts.join(","),
            "-c:v".to_string(),
            "libx264".to_string(),
            "-preset".to_string(),
            "veryfast".to_string(),
            "-crf".to_string(),
            opts.crf.clamp(10, 40).to_string(),
            "-pix_fmt".to_string(),
            "yuv420p".to_string(),
        ];
        if probe_before.has_audio {
            args.extend([
                "-c:a".to_string(),
                "aac".to_string(),
                "-ar".to_string(),
                "48000".to_string(),
                "-ac".to_string(),
                "2".to_string(),
                "-b:a".to_string(),
                "160k".to_string(),
            ]);
        } else {
            args.push("-an".to_string());
        }
        args.extend([
            "-movflags".to_string(),
            "+faststart".to_string(),
            out_path.to_string_lossy().to_string(),
        ]);
        run_command("ffmpeg", &args)?;

        let proxy_output = if let Some(pw) = opts.proxy_width {
            let proxy_path = out_dir.join(format!("{stem}_proxy.mp4"));
            let pw_clamped = pw.clamp(160, 1920);
            let mut p_vf = vec![format!("scale='min({pw_clamped},iw)':-2")];
            if let Some(fps) = opts.fps
                && fps.is_finite()
                && fps > 0.0
            {
                p_vf.push(format!("fps={:.4}", fps.clamp(1.0, 60.0)));
            }
            let mut p_args = vec![
                "-y".to_string(),
                "-i".to_string(),
                out_path.to_string_lossy().to_string(),
                "-vf".to_string(),
                p_vf.join(","),
                "-c:v".to_string(),
                "libx264".to_string(),
                "-preset".to_string(),
                "ultrafast".to_string(),
                "-crf".to_string(),
                "26".to_string(),
                "-pix_fmt".to_string(),
                "yuv420p".to_string(),
            ];
            if probe_before.has_audio {
                p_args.extend([
                    "-c:a".to_string(),
                    "aac".to_string(),
                    "-ar".to_string(),
                    "44100".to_string(),
                    "-ac".to_string(),
                    "2".to_string(),
                    "-b:a".to_string(),
                    "128k".to_string(),
                ]);
            } else {
                p_args.push("-an".to_string());
            }
            p_args.extend([
                "-movflags".to_string(),
                "+faststart".to_string(),
                proxy_path.to_string_lossy().to_string(),
            ]);
            run_command("ffmpeg", &p_args)?;
            Some(proxy_path.to_string_lossy().to_string())
        } else {
            None
        };

        let probe_after = probe_media(&out_path)?;
        Ok(IngestResult {
            input: input.to_string_lossy().to_string(),
            kind: "video".to_string(),
            output: out_path.to_string_lossy().to_string(),
            proxy_output,
            probe_before,
            probe_after,
        })
    } else if probe_before.has_audio {
        let out_wav = out_dir.join(format!("{stem}.wav"));
        let wav_args = vec![
            "-y".to_string(),
            "-i".to_string(),
            input.to_string_lossy().to_string(),
            "-vn".to_string(),
            "-ar".to_string(),
            "48000".to_string(),
            "-ac".to_string(),
            "2".to_string(),
            "-c:a".to_string(),
            "pcm_s16le".to_string(),
            out_wav.to_string_lossy().to_string(),
        ];
        run_command("ffmpeg", &wav_args)?;

        let proxy_output = if opts.audio_mp3_preview {
            let preview_mp3 = out_dir.join(format!("{stem}_preview.mp3"));
            let mp3_args = vec![
                "-y".to_string(),
                "-i".to_string(),
                out_wav.to_string_lossy().to_string(),
                "-ar".to_string(),
                "44100".to_string(),
                "-ac".to_string(),
                "2".to_string(),
                "-b:a".to_string(),
                "160k".to_string(),
                preview_mp3.to_string_lossy().to_string(),
            ];
            run_command("ffmpeg", &mp3_args)?;
            Some(preview_mp3.to_string_lossy().to_string())
        } else {
            None
        };

        let probe_after = probe_media(&out_wav)?;
        Ok(IngestResult {
            input: input.to_string_lossy().to_string(),
            kind: "audio".to_string(),
            output: out_wav.to_string_lossy().to_string(),
            proxy_output,
            probe_before,
            probe_after,
        })
    } else {
        Err(RenderError::Probe(format!(
            "media file has neither video nor audio streams: {}",
            input.display()
        )))
    }
}
