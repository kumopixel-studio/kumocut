use std::path::Path;

use serde::{Deserialize, Serialize};

use kumocut_timeline::{FitMode, TimelineProject};

use crate::audit::SilentSpan;
use crate::ffmpeg::{RenderError, ensure_ffmpeg, run_command};
use crate::probe::probe_media;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TimeRange {
    pub start_sec: f64,
    pub end_sec: f64,
    pub duration_sec: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SilenceCutReport {
    pub path: String,
    pub duration_sec: f64,
    pub noise_db: f64,
    pub min_silence_sec: f64,
    pub keep_padding_sec: f64,
    pub silent_spans: Vec<SilentSpan>,
    pub speech_segments: Vec<TimeRange>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SceneCutReport {
    pub path: String,
    pub duration_sec: f64,
    pub threshold: f64,
    pub cuts_sec: Vec<f64>,
    pub segments: Vec<TimeRange>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutoCutMode {
    Silence,
    Scenes,
}

pub fn detect_silence_gaps(
    media: &Path,
    noise_db: f64,
    min_silence_sec: f64,
    keep_padding_sec: f64,
) -> Result<SilenceCutReport, RenderError> {
    ensure_ffmpeg()?;
    let info = probe_media(media)?;
    let duration_sec = info.duration_sec.max(0.0);

    if duration_sec <= 0.0 {
        return Err(RenderError::Probe(format!(
            "cannot detect silence gaps on zero-duration media: {}",
            media.display()
        )));
    }

    if !info.has_audio {
        return Ok(SilenceCutReport {
            path: media.to_string_lossy().to_string(),
            duration_sec: round3(duration_sec),
            noise_db,
            min_silence_sec,
            keep_padding_sec,
            silent_spans: Vec::new(),
            speech_segments: vec![make_range(0.0, duration_sec)],
        });
    }

    let min_sil = min_silence_sec.max(0.05);
    let pad = keep_padding_sec.max(0.0);
    let filter = format!("silencedetect=noise={noise_db:.2}dB:d={min_sil:.3}");
    let args = vec![
        "-i".to_string(),
        media.to_string_lossy().to_string(),
        "-af".to_string(),
        filter,
        "-vn".to_string(),
        "-f".to_string(),
        "null".to_string(),
        "-".to_string(),
    ];
    let output = run_command("ffmpeg", &args)?;
    let stderr = String::from_utf8_lossy(&output.stderr);

    let mut silent_spans = Vec::new();
    let mut pending_start: Option<f64> = None;

    for line in stderr.lines() {
        if let Some(val) = extract_after_marker(line, "silence_start:") {
            pending_start = parse_first_float(val);
        } else if let Some(val) = extract_after_marker(line, "silence_end:") {
            let end_sec = parse_first_float(val);
            let dur_sec =
                extract_after_marker(val, "silence_duration:").and_then(parse_first_float);
            if let (Some(start), Some(end)) = (pending_start.take(), end_sec) {
                let s = start.clamp(0.0, duration_sec);
                let e = end.clamp(s, duration_sec);
                silent_spans.push(SilentSpan {
                    start_sec: round3(s),
                    end_sec: round3(e),
                    duration_sec: round3(dur_sec.unwrap_or((e - s).max(0.0))),
                });
            }
        }
    }

    // Handle trailing silence reaching EOF without an explicit silence_end line.
    if let Some(start) = pending_start.take() {
        let s = start.clamp(0.0, duration_sec);
        if duration_sec - s >= min_sil * 0.5 {
            silent_spans.push(SilentSpan {
                start_sec: round3(s),
                end_sec: round3(duration_sec),
                duration_sec: round3((duration_sec - s).max(0.0)),
            });
        }
    }

    let speech_segments = if silent_spans.is_empty() {
        vec![make_range(0.0, duration_sec)]
    } else {
        let mut raw_speech: Vec<(f64, f64)> = Vec::new();
        let mut cursor = 0.0;
        for span in &silent_spans {
            if span.start_sec > cursor + 0.02 {
                let s = (cursor - pad).max(0.0);
                let e = (span.start_sec + pad).min(duration_sec);
                if e - s > 0.05 {
                    raw_speech.push((s, e));
                }
            }
            cursor = cursor.max(span.end_sec);
        }
        if duration_sec > cursor + 0.02 {
            let s = (cursor - pad).max(0.0);
            let e = duration_sec;
            if e - s > 0.05 {
                raw_speech.push((s, e));
            }
        }

        if raw_speech.is_empty() {
            Vec::new()
        } else {
            merge_ranges(raw_speech)
        }
    };

    Ok(SilenceCutReport {
        path: media.to_string_lossy().to_string(),
        duration_sec: round3(duration_sec),
        noise_db,
        min_silence_sec: min_sil,
        keep_padding_sec: pad,
        silent_spans,
        speech_segments,
    })
}

pub fn detect_scene_cuts(media: &Path, threshold: f64) -> Result<SceneCutReport, RenderError> {
    ensure_ffmpeg()?;
    let info = probe_media(media)?;
    let duration_sec = info.duration_sec.max(0.0);
    if duration_sec <= 0.0 {
        return Err(RenderError::Probe(format!(
            "cannot detect scene cuts on zero-duration media: {}",
            media.display()
        )));
    }
    if info.video_codec.is_none() {
        return Err(RenderError::Probe(format!(
            "media file has no video stream for scene detection: {}",
            media.display()
        )));
    }

    let thr = threshold.clamp(0.01, 0.99);
    let vf = format!("select='gt(scene\\,{thr:.4})',showinfo");
    let args = vec![
        "-i".to_string(),
        media.to_string_lossy().to_string(),
        "-vf".to_string(),
        vf,
        "-an".to_string(),
        "-f".to_string(),
        "null".to_string(),
        "-".to_string(),
    ];
    let output = run_command("ffmpeg", &args)?;
    let stderr = String::from_utf8_lossy(&output.stderr);

    let mut cuts_sec = Vec::new();
    for line in stderr.lines() {
        if line.contains("Parsed_showinfo")
            && let Some(val) = extract_after_marker(line, "pts_time:")
            && let Some(t) = parse_first_float(val)
            && t > 0.05
            && t < duration_sec - 0.05
            && cuts_sec
                .last()
                .is_none_or(|&prev: &f64| (t - prev).abs() >= 0.05)
        {
            cuts_sec.push(round3(t));
        }
    }

    let mut segments = Vec::new();
    if cuts_sec.is_empty() {
        segments.push(make_range(0.0, duration_sec));
    } else {
        let mut cursor = 0.0;
        for &cut in &cuts_sec {
            if cut > cursor + 0.03 {
                segments.push(make_range(cursor, cut));
                cursor = cut;
            }
        }
        if duration_sec > cursor + 0.03 {
            segments.push(make_range(cursor, duration_sec));
        }
        if segments.is_empty() {
            segments.push(make_range(0.0, duration_sec));
        }
    }

    Ok(SceneCutReport {
        path: media.to_string_lossy().to_string(),
        duration_sec: round3(duration_sec),
        threshold: thr,
        cuts_sec,
        segments,
    })
}

/// Fast input-seeking scene cut detection inside `[start_sec, end_sec]`, returning absolute timestamps.
pub fn detect_scene_cuts_in_range(
    media: &Path,
    start_sec: f64,
    end_sec: f64,
    threshold: f64,
) -> Result<Vec<f64>, RenderError> {
    detect_scene_cuts_in_range_with_margin(media, start_sec, end_sec, threshold, 0.45)
}

/// Fast input-seeking scene cut detection inside `[start_sec, end_sec]` with configurable edge
/// margin (`min_margin_sec`, clamped to `0.05..=2.0`), returning absolute timestamps.
pub fn detect_scene_cuts_in_range_with_margin(
    media: &Path,
    start_sec: f64,
    end_sec: f64,
    threshold: f64,
    min_margin_sec: f64,
) -> Result<Vec<f64>, RenderError> {
    ensure_ffmpeg()?;
    let st = start_sec.max(0.0);
    let span = (end_sec - st).max(0.0);
    let margin = min_margin_sec.clamp(0.05, 2.0);
    if span < (margin * 2.0 + 0.05) {
        return Ok(Vec::new());
    }
    let thr = threshold.clamp(0.01, 0.99);
    let vf = format!("select='gt(scene\\,{thr:.4})',showinfo");
    let args = vec![
        "-v".to_string(),
        "info".to_string(),
        "-ss".to_string(),
        format!("{st:.3}"),
        "-t".to_string(),
        format!("{span:.3}"),
        "-i".to_string(),
        media.to_string_lossy().to_string(),
        "-vf".to_string(),
        vf,
        "-an".to_string(),
        "-f".to_string(),
        "null".to_string(),
        "-".to_string(),
    ];
    let output = run_command("ffmpeg", &args)?;
    let stderr = String::from_utf8_lossy(&output.stderr);

    let mut cuts = Vec::new();
    for line in stderr.lines() {
        if line.contains("Parsed_showinfo")
            && let Some(val) = extract_after_marker(line, "pts_time:")
            && let Some(local_t) = parse_first_float(val)
        {
            let abs_t = round3(st + local_t);
            if abs_t > st + margin
                && abs_t < end_sec - margin
                && cuts.last().is_none_or(|&prev: &f64| abs_t - prev >= 0.35)
            {
                cuts.push(abs_t);
            }
        }
    }
    Ok(cuts)
}

#[allow(clippy::too_many_arguments)]
pub fn auto_cut_into_project(
    project: &mut TimelineProject,
    media: &Path,
    mode: AutoCutMode,
    noise_db: f64,
    min_silence_sec: f64,
    keep_padding_sec: f64,
    scene_threshold: f64,
    volume: f32,
    mute: bool,
    fit_mode: FitMode,
) -> Result<Vec<String>, RenderError> {
    let ranges = match mode {
        AutoCutMode::Silence => {
            detect_silence_gaps(media, noise_db, min_silence_sec, keep_padding_sec)?.speech_segments
        }
        AutoCutMode::Scenes => detect_scene_cuts(media, scene_threshold)?.segments,
    };

    let source = media.to_string_lossy().to_string();
    let mut created_ids = Vec::with_capacity(ranges.len());
    for seg in ranges {
        if seg.end_sec <= seg.start_sec {
            continue;
        }
        let id = project
            .add_video_clip(
                source.clone(),
                seg.start_sec,
                seg.end_sec,
                volume,
                mute,
                fit_mode,
            )
            .map_err(|e| RenderError::Timeline(e.to_string()))?;
        created_ids.push(id);
    }

    Ok(created_ids)
}

fn merge_ranges(mut ranges: Vec<(f64, f64)>) -> Vec<TimeRange> {
    ranges.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut merged: Vec<(f64, f64)> = Vec::new();
    for (s, e) in ranges {
        if let Some(last) = merged.last_mut()
            && s <= last.1 + 0.01
        {
            last.1 = last.1.max(e);
            continue;
        }
        merged.push((s, e));
    }
    merged.into_iter().map(|(s, e)| make_range(s, e)).collect()
}

fn make_range(start_sec: f64, end_sec: f64) -> TimeRange {
    let s = round3(start_sec);
    let e = round3(end_sec.max(start_sec));
    TimeRange {
        start_sec: s,
        end_sec: e,
        duration_sec: round3((e - s).max(0.0)),
    }
}

fn extract_after_marker<'a>(line: &'a str, marker: &str) -> Option<&'a str> {
    let idx = line.find(marker)?;
    Some(line[idx + marker.len()..].trim())
}

fn parse_first_float(raw: &str) -> Option<f64> {
    let tok = raw.split([' ', '|', '\t']).find(|s| !s.is_empty())?;
    tok.parse::<f64>().ok()
}

/// Snaps a timestamp to the nearest detected cut boundary (or `0.0`) when within `tolerance_sec`.
pub fn snap_time_to_cuts(time_sec: f64, cuts_sec: &[f64], tolerance_sec: f64) -> f64 {
    let tol = tolerance_sec.max(0.0);
    if tol <= 0.0 {
        return time_sec;
    }
    let mut best = time_sec;
    let mut best_dist = tol + f64::EPSILON;

    if (time_sec - 0.0).abs() <= tol && (time_sec - 0.0).abs() < best_dist {
        best = 0.0;
        best_dist = time_sec.abs();
    }

    for &cut in cuts_sec {
        let dist = (cut - time_sec).abs();
        if dist <= tol && dist < best_dist {
            best = cut;
            best_dist = dist;
        }
    }
    round3(best)
}

/// Snaps `[in_sec, out_sec]` endpoints independently to the nearest cut boundaries
/// within `tolerance_sec`. Falls back to the original range if snapping would collapse it.
pub fn snap_range_to_cuts(
    in_sec: f64,
    out_sec: f64,
    cuts_sec: &[f64],
    tolerance_sec: f64,
) -> (f64, f64) {
    let s = snap_time_to_cuts(in_sec, cuts_sec, tolerance_sec);
    let e = snap_time_to_cuts(out_sec, cuts_sec, tolerance_sec);
    if e > s + 0.05 {
        (s, e)
    } else {
        (in_sec, out_sec)
    }
}

fn round3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}
