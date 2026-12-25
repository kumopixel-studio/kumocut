use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};
use tempfile::TempDir;

use crate::ffmpeg::{RenderError, ensure_ffmpeg, run_command};
use crate::probe::probe_media;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VoiceSegment {
    pub start_sec: f64,
    pub end_sec: f64,
    pub text: String,
}

#[derive(Debug, Clone)]
pub struct VoiceSynthOptions {
    pub text: String,
    pub voice: String,
    pub rate: String,
    pub pitch: String,
    pub out_wav: PathBuf,
    pub out_vtt: Option<PathBuf>,
    /// Allow falling back to OS offline TTS (`System.Speech` on Windows) if `edge-tts` fails.
    pub allow_offline_fallback: bool,
}

impl VoiceSynthOptions {
    pub fn new(text: impl Into<String>, out_wav: impl Into<PathBuf>) -> Self {
        Self {
            text: text.into(),
            voice: "zh-CN-YunjianNeural".to_string(),
            rate: "+0%".to_string(),
            pitch: "+0Hz".to_string(),
            out_wav: out_wav.into(),
            out_vtt: None,
            allow_offline_fallback: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VoiceSynthResult {
    pub wav_path: String,
    pub vtt_path: Option<String>,
    pub duration_sec: f64,
    pub backend: String,
    pub segments: Vec<VoiceSegment>,
}

/// Synthesizes narration to a 48 kHz stereo PCM16 WAV (plus optional VTT cue timings).
/// Uses `uvx edge-tts` as the primary neural voice backend, with Windows offline SAPI fallback.
pub fn synthesize_voiceover(opts: &VoiceSynthOptions) -> Result<VoiceSynthResult, RenderError> {
    ensure_ffmpeg()?;
    let trimmed = opts.text.trim();
    if trimmed.is_empty() {
        return Err(RenderError::Timeline(
            "voiceover text cannot be empty".to_string(),
        ));
    }
    if let Some(parent) = opts.out_wav.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }

    let tmp = TempDir::new()?;
    let edge_res = run_edge_tts(opts, tmp.path());
    let (backend, vtt_content) = match edge_res {
        Ok(vtt_raw) => ("edge-tts".to_string(), vtt_raw),
        Err(err) if opts.allow_offline_fallback => {
            run_offline_sapi_tts(opts, tmp.path()).map_err(|fb_err| {
                RenderError::Probe(format!(
                    "edge-tts failed ({err}) and offline TTS fallback failed ({fb_err})"
                ))
            })?;
            ("windows-sapi".to_string(), String::new())
        }
        Err(err) => return Err(err),
    };

    let probe = probe_media(&opts.out_wav)?;
    let duration_sec = probe.duration_sec.max(0.0);

    let mut segments = parse_vtt_segments(&vtt_content);
    if segments.is_empty() && duration_sec > 0.05 {
        segments.push(VoiceSegment {
            start_sec: 0.0,
            end_sec: (duration_sec * 1000.0).round() / 1000.0,
            text: trimmed.to_string(),
        });
    }

    let vtt_path_str = if let Some(vtt_out) = &opts.out_vtt {
        if let Some(parent) = vtt_out.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }
        let body = if vtt_content.trim().is_empty() {
            format_vtt_from_segments(&segments)
        } else {
            vtt_content
        };
        fs::write(vtt_out, body)?;
        Some(vtt_out.to_string_lossy().to_string())
    } else {
        None
    };

    Ok(VoiceSynthResult {
        wav_path: opts.out_wav.to_string_lossy().to_string(),
        vtt_path: vtt_path_str,
        duration_sec,
        backend,
        segments,
    })
}

fn run_edge_tts(opts: &VoiceSynthOptions, tmp_dir: &Path) -> Result<String, RenderError> {
    let mp3_path = tmp_dir.join("tts.mp3");
    let vtt_path = tmp_dir.join("tts.vtt");
    let text_file = tmp_dir.join("tts_input.txt");
    fs::write(&text_file, opts.text.trim())?;

    let mut cmd = Command::new("uvx");
    cmd.args([
        "edge-tts",
        "--voice",
        &opts.voice,
        "--rate",
        &opts.rate,
        "--pitch",
        &opts.pitch,
        "--file",
        &text_file.to_string_lossy(),
        "--write-media",
        &mp3_path.to_string_lossy(),
        "--write-subtitles",
        &vtt_path.to_string_lossy(),
    ]);
    let out = cmd
        .output()
        .map_err(|e| RenderError::Probe(format!("failed to spawn uvx edge-tts: {e}")))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(RenderError::Probe(format!(
            "uvx edge-tts exited with {}: {}",
            out.status,
            stderr.trim()
        )));
    }
    if !mp3_path.exists() {
        return Err(RenderError::Probe(
            "edge-tts finished without producing output mp3".to_string(),
        ));
    }

    convert_to_48k_stereo_wav(&mp3_path, &opts.out_wav)?;
    let vtt_raw = fs::read_to_string(&vtt_path).unwrap_or_default();
    Ok(vtt_raw)
}

#[cfg(target_os = "windows")]
fn run_offline_sapi_tts(opts: &VoiceSynthOptions, tmp_dir: &Path) -> Result<(), RenderError> {
    let raw_wav = tmp_dir.join("sapi_raw.wav");
    let text_file = tmp_dir.join("sapi_text.txt");
    fs::write(&text_file, opts.text.trim())?;

    let is_zh = opts.voice.to_ascii_lowercase().starts_with("zh")
        || opts
            .text
            .chars()
            .any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c));
    let voice_hint = if is_zh { "zh-CN" } else { "en-US" };

    let script = format!(
        "Add-Type -AssemblyName System.Speech; \
         $s = New-Object System.Speech.Synthesis.SpeechSynthesizer; \
         $v = $s.GetInstalledVoices() | Where-Object {{ $_.VoiceInfo.Culture.Name -eq '{voice_hint}' }} | Select-Object -First 1; \
         if ($v) {{ $s.SelectVoice($v.VoiceInfo.Name) }}; \
         $txt = [System.IO.File]::ReadAllText('{}', [System.Text.Encoding]::UTF8); \
         $s.SetOutputToWaveFile('{}'); \
         $s.Speak($txt); \
         $s.Dispose();",
        text_file.to_string_lossy().replace('\'', "''"),
        raw_wav.to_string_lossy().replace('\'', "''"),
    );

    let out = Command::new("powershell")
        .args(["-NoProfile", "-Command", &script])
        .output()
        .map_err(|e| RenderError::Probe(format!("failed to invoke Windows SAPI TTS: {e}")))?;
    if !out.status.success() || !raw_wav.exists() {
        return Err(RenderError::Probe(format!(
            "SAPI TTS failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    convert_to_48k_stereo_wav(&raw_wav, &opts.out_wav)
}

#[cfg(not(target_os = "windows"))]
fn run_offline_sapi_tts(_opts: &VoiceSynthOptions, _tmp_dir: &Path) -> Result<(), RenderError> {
    Err(RenderError::Probe(
        "offline SAPI TTS fallback is only available on Windows".to_string(),
    ))
}

fn convert_to_48k_stereo_wav(input: &Path, output: &Path) -> Result<(), RenderError> {
    let args = vec![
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
        output.to_string_lossy().to_string(),
    ];
    run_command("ffmpeg", &args)?;
    Ok(())
}

/// Parses WebVTT timestamp cues (both `.` and `,` decimal separators) into `VoiceSegment`s.
pub fn parse_vtt_segments(raw: &str) -> Vec<VoiceSegment> {
    let mut segments = Vec::new();
    let lines: Vec<&str> = raw.lines().collect();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i].trim();
        if let Some((left, right)) = line.split_once("-->")
            && let (Some(st), Some(en)) = (parse_ts(left.trim()), parse_ts(right.trim()))
            && en > st
        {
            i += 1;
            let mut text_parts = Vec::new();
            while i < lines.len() && !lines[i].trim().is_empty() {
                text_parts.push(lines[i].trim());
                i += 1;
            }
            let text = text_parts.join(" ").trim().to_string();
            if !text.is_empty() {
                segments.push(VoiceSegment {
                    start_sec: (st * 1000.0).round() / 1000.0,
                    end_sec: (en * 1000.0).round() / 1000.0,
                    text,
                });
            }
        }
        i += 1;
    }
    segments
}

fn parse_ts(raw: &str) -> Option<f64> {
    let token = raw.split_whitespace().next()?.replace(',', ".");
    let parts: Vec<&str> = token.split(':').collect();
    match parts.as_slice() {
        [h, m, s] => Some(
            h.parse::<f64>().ok()? * 3600.0
                + m.parse::<f64>().ok()? * 60.0
                + s.parse::<f64>().ok()?,
        ),
        [m, s] => Some(m.parse::<f64>().ok()? * 60.0 + s.parse::<f64>().ok()?),
        _ => None,
    }
}

fn format_vtt_from_segments(segments: &[VoiceSegment]) -> String {
    let mut out = String::from("WEBVTT\n\n");
    for seg in segments {
        out.push_str(&format!(
            "{} --> {}\n{}\n\n",
            fmt_vtt_ts(seg.start_sec),
            fmt_vtt_ts(seg.end_sec),
            seg.text
        ));
    }
    out
}

fn fmt_vtt_ts(sec: f64) -> String {
    let ms = (sec.max(0.0) * 1000.0).round() as u64;
    let h = ms / 3_600_000;
    let m = (ms % 3_600_000) / 60_000;
    let s = (ms % 60_000) / 1000;
    let rem = ms % 1000;
    format!("{h:02}:{m:02}:{s:02}.{rem:03}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_vtt_handles_edge_tts_and_srt_commas() {
        let sample = "WEBVTT\n\n00:00:00.120 --> 00:00:02.450\n你好世界\n\n00:00:02,600 --> 00:00:05,100\n第二句\n";
        let segs = parse_vtt_segments(sample);
        assert_eq!(segs.len(), 2);
        assert!((segs[0].start_sec - 0.12).abs() < 1e-4);
        assert_eq!(segs[0].text, "你好世界");
        assert!((segs[1].end_sec - 5.1).abs() < 1e-4);
    }
}
