use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};
use tempfile::TempDir;

use kumocut_timeline::TimedWord;

use crate::ffmpeg::{RenderError, ensure_ffmpeg, run_command};
use crate::probe::probe_media;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VoiceSegment {
    pub start_sec: f64,
    pub end_sec: f64,
    pub text: String,
    #[serde(default)]
    pub words: Vec<TimedWord>,
}

#[derive(Debug, Clone)]
pub struct VoiceSynthOptions {
    pub text: String,
    pub voice: String,
    pub rate: String,
    pub pitch: String,
    pub out_wav: PathBuf,
    pub out_vtt: Option<PathBuf>,
    /// Allow falling back to OS offline TTS (`System.Speech` on Windows) or cross-platform
    /// offline speech-cadence synthesis if `edge-tts` fails.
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
    #[serde(default)]
    pub words: Vec<TimedWord>,
}

/// Synthesizes narration to a 48 kHz stereo PCM16 WAV (plus optional VTT cue timings & word boundaries).
/// Uses `edge-tts` with `boundary="WordBoundary"` as the primary neural voice backend, falling back
/// to the `uvx edge-tts` CLI, Windows offline SAPI (on Windows), and cross-platform offline
/// speech-cadence synthesis when `allow_offline_fallback` is true.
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
    let (backend, vtt_content, words) = match edge_res {
        Ok((vtt_raw, wb_words)) => {
            let tag = if wb_words.is_empty() {
                "edge-tts".to_string()
            } else {
                "edge-tts-word".to_string()
            };
            (tag, vtt_raw, wb_words)
        }
        Err(err) if opts.allow_offline_fallback => {
            #[cfg(target_os = "windows")]
            let fb_res = run_offline_sapi_tts(opts, tmp.path())
                .map(|()| ("windows-sapi".to_string(), String::new(), Vec::new()))
                .or_else(|_| run_offline_synth_tts(opts));
            #[cfg(not(target_os = "windows"))]
            let fb_res = run_offline_synth_tts(opts);
            fb_res.map_err(|fb_err| {
                RenderError::Probe(format!(
                    "edge-tts failed ({err}) and offline TTS fallback failed ({fb_err})"
                ))
            })?
        }
        Err(err) => return Err(err),
    };

    let probe = probe_media(&opts.out_wav)?;
    let duration_sec = probe.duration_sec.max(0.0);

    let mut segments = if !words.is_empty() {
        group_words_into_segments(&words, opts.voice.to_ascii_lowercase().starts_with("zh"))
    } else {
        parse_vtt_segments(&vtt_content)
    };
    if segments.is_empty() && duration_sec > 0.05 {
        segments.push(VoiceSegment {
            start_sec: 0.0,
            end_sec: (duration_sec * 1000.0).round() / 1000.0,
            text: trimmed.to_string(),
            words: Vec::new(),
        });
    }

    let vtt_path_str = if let Some(vtt_out) = &opts.out_vtt {
        if let Some(parent) = vtt_out.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }
        let body = if vtt_content.trim().is_empty() || !words.is_empty() {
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
        words,
    })
}

fn run_edge_tts(
    opts: &VoiceSynthOptions,
    tmp_dir: &Path,
) -> Result<(String, Vec<TimedWord>), RenderError> {
    let mp3_path = tmp_dir.join("tts.mp3");
    let vtt_path = tmp_dir.join("tts.vtt");
    let words_path = tmp_dir.join("tts_words.json");
    let text_file = tmp_dir.join("tts_input.txt");
    let py_script = tmp_dir.join("edge_word_tts.py");
    fs::write(&text_file, opts.text.trim())?;

    // Primary path: Python API with `boundary="WordBoundary"` for millisecond word timestamps.
    let script = r#"import asyncio, json, pathlib, sys
import edge_tts

async def main():
    text_path, mp3_path, words_path, voice, rate, pitch = sys.argv[1:7]
    text = pathlib.Path(text_path).read_text(encoding="utf-8").strip()
    comm = edge_tts.Communicate(text, voice, rate=rate, pitch=pitch, boundary="WordBoundary")
    words = []
    with open(mp3_path, "wb") as f:
        async for chunk in comm.stream():
            ctype = chunk.get("type")
            if ctype == "audio":
                f.write(chunk["data"])
            elif ctype == "WordBoundary":
                start = round(chunk["offset"] / 10_000_000.0, 3)
                end = round((chunk["offset"] + chunk["duration"]) / 10_000_000.0, 3)
                tok = str(chunk.get("text", "")).strip()
                if tok:
                    words.append({"text": tok, "start_sec": start, "end_sec": max(end, round(start + 0.04, 3)), "confidence": 1.0, "is_filler": False})
    pathlib.Path(words_path).write_text(json.dumps(words, ensure_ascii=False), encoding="utf-8")

asyncio.run(main())
"#;
    fs::write(&py_script, script)?;

    let py_out = Command::new("uvx")
        .args([
            "--from",
            "edge-tts",
            "python",
            &py_script.to_string_lossy(),
            &text_file.to_string_lossy(),
            &mp3_path.to_string_lossy(),
            &words_path.to_string_lossy(),
            &opts.voice,
            &opts.rate,
            &opts.pitch,
        ])
        .output();

    if let Ok(out) = py_out
        && out.status.success()
        && mp3_path.exists()
        && mp3_path.metadata().map(|m| m.len() > 0).unwrap_or(false)
    {
        let wb_words: Vec<TimedWord> = fs::read_to_string(&words_path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        convert_to_48k_stereo_wav(&mp3_path, &opts.out_wav)?;
        return Ok((String::new(), wb_words));
    }

    // Secondary fallback: standard `uvx edge-tts` CLI (sentence-level VTT cues).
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
    Ok((vtt_raw, Vec::new()))
}

/// Returns `true` when `s` ends with a dangling CJK particle, directional verb, or transitive verb
/// that should stay glued to the following noun phrase instead of breaking across subtitle cues.
pub(crate) fn is_dangling_cjk_tail(s: &str) -> bool {
    let clean = s
        .replace("**", "")
        .trim_end_matches(|c: char| c.is_whitespace() || matches!(c, '，' | ',' | '、'))
        .to_string();
    const TAILS: &[&str] = &[
        "推向",
        "走向",
        "飞向",
        "奔向",
        "通向",
        "面向",
        "前往",
        "赶往",
        "回到",
        "走进",
        "穿过",
        "拍打着",
        "拍打",
        "选择",
        "成为",
        "的",
        "和",
        "与",
        "或",
        "把",
        "被",
        "将",
        "在",
        "是",
        "让",
        "给",
        "向",
        "从",
        "对",
    ];
    TAILS.iter().any(|t| clean.ends_with(t))
}

/// Groups word-boundary tokens into crisp readable subtitle segments (~16 CJK units / ~24 Latin units)
/// while preserving exact per-word `TimedWord` timestamps, respecting natural speech pauses, and
/// merging tiny trailing orphans (e.g. `"转场"`).
pub fn group_words_into_segments(words: &[TimedWord], prefer_cjk: bool) -> Vec<VoiceSegment> {
    if words.is_empty() {
        return Vec::new();
    }
    let max_units = if prefer_cjk { 16.0 } else { 24.0 };
    let soft_units = if prefer_cjk { 5.5 } else { 10.0 };
    let mut groups: Vec<Vec<TimedWord>> = Vec::new();
    let mut cur: Vec<TimedWord> = Vec::new();
    let mut cur_units = 0.0_f64;

    let unit_len = |t: &str| -> f64 {
        t.chars()
            .map(|c| if c.is_ascii() { 0.55 } else { 1.0 })
            .sum()
    };

    for (wi, w) in words.iter().enumerate() {
        let wt = unit_len(&w.text);
        if let Some(prev) = cur.last() {
            let gap = w.start_sec - prev.end_sec;
            let ends_punct = prev
                .text
                .ends_with(['。', '！', '？', '；', '，', '.', '!', '?', ';', ',']);
            let pause_break = gap > 0.30
                || (gap > 0.14 && cur_units >= soft_units)
                || (gap >= 0.18 && cur_units >= 5.0);
            let next_gap = words
                .get(wi + 1)
                .map(|nw| nw.start_sec - w.end_sec)
                .unwrap_or(0.0);
            let w_ends_punct = w
                .text
                .ends_with(['。', '！', '？', '；', '，', '.', '!', '?', ';', ',']);
            let keep_phrase_glued = prefer_cjk
                && !pause_break
                && !(ends_punct && cur_units >= 4.0)
                && cur_units + wt <= max_units + 3.0
                && (is_dangling_cjk_tail(&prev.text) || next_gap >= 0.14 || w_ends_punct);
            if pause_break
                || (ends_punct && cur_units >= 4.0)
                || (cur_units + wt > max_units && !keep_phrase_glued)
            {
                groups.push(std::mem::take(&mut cur));
                cur_units = 0.0;
            }
        }
        cur.push(w.clone());
        cur_units += wt;
    }
    if !cur.is_empty() {
        groups.push(cur);
    }

    // Rebalance tiny orphan segments (<= 3.5 units) by pulling one word from the previous group
    // or merging into the previous group if the combined cue stays crisp (<= max_units + 3.0).
    let mut i = 1_usize;
    while i < groups.len() {
        let g_units: f64 = groups[i].iter().map(|w| unit_len(&w.text)).sum();
        let prev_units: f64 = groups[i - 1].iter().map(|w| unit_len(&w.text)).sum();
        if g_units <= 3.5 {
            if prev_units + g_units <= max_units + 3.0 {
                let tail = groups.remove(i);
                groups[i - 1].extend(tail);
                continue;
            } else if groups[i - 1].len() >= 3 {
                let moved = groups[i - 1].pop().unwrap();
                groups[i].insert(0, moved);
            }
        }
        i += 1;
    }

    groups
        .into_iter()
        .filter(|g| !g.is_empty())
        .map(|g| {
            let start = g.first().unwrap().start_sec;
            let end = g.last().unwrap().end_sec.max(start + 0.25);
            let mut text = String::new();
            for (k, w) in g.iter().enumerate() {
                if k > 0 {
                    let gap = w.start_sec - g[k - 1].end_sec;
                    let ascii_pair = w.text.is_ascii()
                        && g[k - 1].text.is_ascii()
                        && !w.text.starts_with(['.', ',', '!', '?', ';', ':']);
                    if ascii_pair || gap >= 0.16 {
                        text.push(' ');
                    }
                }
                text.push_str(&w.text);
            }
            VoiceSegment {
                start_sec: (start * 1000.0).round() / 1000.0,
                end_sec: (end * 1000.0).round() / 1000.0,
                text: text.trim().to_string(),
                words: g,
            }
        })
        .collect()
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

fn parse_rate_multiplier(rate: &str) -> f64 {
    let trimmed = rate.trim().trim_end_matches('%');
    match trimmed.parse::<f64>() {
        Ok(pct) if pct.is_finite() => (1.0 / (1.0 + pct / 100.0)).clamp(0.65, 1.50),
        _ => 1.0,
    }
}

fn split_offline_clauses(text: &str) -> Vec<String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let mut clauses = Vec::new();
    let mut cur = String::new();
    let mut chars = trimmed.chars().peekable();
    let flush = |buf: &mut String, out: &mut Vec<String>| {
        let piece = buf.trim().to_string();
        buf.clear();
        if piece.chars().any(char::is_alphanumeric) {
            out.push(piece);
        }
    };
    while let Some(c) = chars.next() {
        match c {
            '\n' => flush(&mut cur, &mut clauses),
            '。' | '！' | '？' | '；' | '，' | '!' | '?' | ';' | ',' => {
                cur.push(c);
                flush(&mut cur, &mut clauses);
            }
            '.' => {
                cur.push(c);
                if chars.peek().is_none_or(|n| n.is_whitespace()) {
                    flush(&mut cur, &mut clauses);
                }
            }
            _ => cur.push(c),
        }
    }
    flush(&mut cur, &mut clauses);
    if clauses.is_empty() {
        vec![trimmed.to_string()]
    } else {
        clauses
    }
}

fn run_offline_synth_tts(
    opts: &VoiceSynthOptions,
) -> Result<(String, String, Vec<TimedWord>), RenderError> {
    const SAMPLE_RATE: u32 = 48_000;
    const LEAD_IN_SEC: f64 = 0.08;
    const PAUSE_SEC: f64 = 0.28;
    const TAIL_SEC: f64 = 0.16;

    let clauses = split_offline_clauses(&opts.text);
    if clauses.is_empty() {
        return Err(RenderError::Timeline(
            "voiceover text cannot be empty".to_string(),
        ));
    }
    let rate_mult = parse_rate_multiplier(&opts.rate);

    let mut segments = Vec::with_capacity(clauses.len());
    let mut cursor = LEAD_IN_SEC;
    for (idx, clause) in clauses.into_iter().enumerate() {
        if idx > 0 {
            cursor += PAUSE_SEC;
        }
        let raw_dur: f64 = clause
            .chars()
            .map(|c| {
                if !c.is_ascii() && !c.is_whitespace() && c.is_alphanumeric() {
                    0.23
                } else if c.is_ascii_alphanumeric() {
                    0.075
                } else {
                    0.02
                }
            })
            .sum();
        let dur = ((raw_dur * rate_mult).clamp(0.65, 4.50) * 1000.0).round() / 1000.0;
        let start_sec = (cursor * 1000.0).round() / 1000.0;
        let end_sec = ((cursor + dur) * 1000.0).round() / 1000.0;
        cursor = end_sec;
        segments.push(VoiceSegment {
            start_sec,
            end_sec,
            text: clause,
            words: Vec::new(),
        });
    }

    let last_end = segments.last().map(|s| s.end_sec).unwrap_or(0.0);
    let total_dur = (last_end + TAIL_SEC).max(0.8);
    let total_samples = (total_dur * f64::from(SAMPLE_RATE)).round() as usize;

    let spec = hound::WavSpec {
        channels: 2,
        sample_rate: SAMPLE_RATE,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer = hound::WavWriter::create(&opts.out_wav, spec)
        .map_err(|e| RenderError::Probe(format!("failed to create offline synth WAV: {e}")))?;

    let sr_f64 = f64::from(SAMPLE_RATE);
    let two_pi = std::f64::consts::TAU;
    let fade_sec = 0.020;
    let max_amp = 0.22 * f64::from(i16::MAX);
    let mut seg_idx = 0_usize;
    let mut active_seg: Option<usize> = None;
    let mut phase = 0.0_f64;

    for sample_idx in 0..total_samples {
        let t = sample_idx as f64 / sr_f64;
        while seg_idx < segments.len() && t >= segments[seg_idx].end_sec {
            seg_idx += 1;
        }
        let sample = if let Some(seg) = segments.get(seg_idx)
            && t >= seg.start_sec
        {
            if active_seg != Some(seg_idx) {
                active_seg = Some(seg_idx);
                phase = 0.0;
            }
            let local_t = t - seg.start_sec;
            let seg_len = (seg.end_sec - seg.start_sec).max(fade_sec);
            let f0 = 155.0 + 22.0 * (two_pi * 0.85 * local_t).sin();
            phase += two_pi * f0 / sr_f64;
            let harmonic =
                0.52 * phase.sin() + 0.30 * (2.0 * phase).sin() + 0.18 * (3.5 * phase).sin();
            let fade_in = (local_t / fade_sec).clamp(0.0, 1.0);
            let fade_out = ((seg_len - local_t) / fade_sec).clamp(0.0, 1.0);
            let edge_env = fade_in.min(fade_out);
            let cadence = 0.55 + 0.45 * (two_pi * 4.2 * local_t).sin().abs();
            (harmonic * edge_env * cadence * max_amp)
                .round()
                .clamp(f64::from(i16::MIN), f64::from(i16::MAX)) as i16
        } else {
            active_seg = None;
            0_i16
        };

        writer
            .write_sample(sample)
            .and_then(|()| writer.write_sample(sample))
            .map_err(|e| RenderError::Probe(format!("failed to write offline synth WAV: {e}")))?;
    }
    writer
        .finalize()
        .map_err(|e| RenderError::Probe(format!("failed to finalize offline synth WAV: {e}")))?;

    Ok((
        "offline-synth".to_string(),
        format_vtt_from_segments(&segments),
        Vec::new(),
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
                    words: Vec::new(),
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

    #[test]
    fn offline_synth_tts_generates_multi_clause_wav_and_pauses() {
        let tmp = TempDir::new().unwrap();
        let wav_path = tmp.path().join("synth_multi.wav");
        let opts = VoiceSynthOptions::new(
            "早上抵达东京山手线，午后听着海岸线涨潮，接着赶往火箭发射场，最后在人群与鼓点里收尾。",
            &wav_path,
        );
        let (backend, vtt, words) = run_offline_synth_tts(&opts).unwrap();
        assert_eq!(backend, "offline-synth");
        assert!(words.is_empty());

        let segs = parse_vtt_segments(&vtt);
        assert_eq!(segs.len(), 4, "expected 4 clauses, got {segs:?}");
        for pair in segs.windows(2) {
            assert!(
                pair[1].start_sec - pair[0].end_sec >= 0.27,
                "expected inter-clause pause >= 0.27s: {pair:?}"
            );
        }

        let reader = hound::WavReader::open(&wav_path).unwrap();
        let spec = reader.spec();
        assert_eq!(spec.sample_rate, 48_000);
        assert_eq!(spec.channels, 2);
        assert_eq!(spec.bits_per_sample, 16);
        let samples: Vec<i16> = reader.into_samples::<i16>().map(|s| s.unwrap()).collect();
        let frame_count = samples.len() / 2;
        let dur_sec = frame_count as f64 / f64::from(spec.sample_rate);
        assert!(
            (9.0..=13.0).contains(&dur_sec),
            "expected realistic duration 9..13s, got {dur_sec:.2}s"
        );

        let mid_first = (((segs[0].start_sec + segs[0].end_sec) * 0.5) * 48_000.0) as usize;
        let clause_peak = samples[mid_first.saturating_sub(480) * 2..=(mid_first + 480) * 2]
            .iter()
            .map(|s| s.unsigned_abs())
            .max()
            .unwrap_or(0);
        assert!(
            clause_peak > 1000,
            "expected audible speech energy, got {clause_peak}"
        );

        let mid_pause = (((segs[0].end_sec + segs[1].start_sec) * 0.5) * 48_000.0) as usize;
        let pause_peak = samples[mid_pause.saturating_sub(240) * 2..=(mid_pause + 240) * 2]
            .iter()
            .map(|s| s.unsigned_abs())
            .max()
            .unwrap_or(1);
        assert_eq!(
            pause_peak, 0,
            "expected clean silence in inter-clause pause"
        );
    }

    #[test]
    fn offline_synth_tts_keeps_short_sentence_concise() {
        let tmp = TempDir::new().unwrap();
        let wav_path = tmp.path().join("synth_short.wav");
        let opts = VoiceSynthOptions::new("短句测试一下尾音收束。", &wav_path);
        let (_backend, vtt, _words) = run_offline_synth_tts(&opts).unwrap();
        let segs = parse_vtt_segments(&vtt);
        assert_eq!(segs.len(), 1);
        let reader = hound::WavReader::open(&wav_path).unwrap();
        let dur_sec = (reader.duration() as f64) / f64::from(reader.spec().sample_rate);
        assert!(
            dur_sec < 4.0,
            "expected short sentence < 4.0s, got {dur_sec:.2}s"
        );
    }
}
