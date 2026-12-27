use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use kumocut_timeline::{
    AudioBedKind, ClipMotion, FitMode, KeyframeProperty, SubtitlePosition, TimelineProject,
    TransitionKind, VectorOverlayItem, VectorOverlayKind,
};

use crate::ffmpeg::{RenderError, ensure_ffmpeg, run_command};
use crate::probe::probe_media;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SilentSpan {
    pub start_sec: f64,
    pub end_sec: f64,
    pub duration_sec: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AudioAuditReport {
    pub path: String,
    pub mean_volume_db: Option<f64>,
    pub max_volume_db: Option<f64>,
    pub clipping_warning: bool,
    pub too_quiet_warning: bool,
    pub silent_spans: Vec<SilentSpan>,
}

pub fn audit_audio(
    path: &Path,
    silence_threshold_db: f64,
    min_silence_sec: f64,
) -> Result<AudioAuditReport, RenderError> {
    ensure_ffmpeg()?;
    if !path.exists() {
        return Err(RenderError::Probe(format!(
            "audio/media file does not exist: {}",
            path.display()
        )));
    }
    let filter =
        format!("volumedetect,silencedetect=noise={silence_threshold_db}dB:d={min_silence_sec}");
    let args = vec![
        "-i".to_string(),
        path.to_string_lossy().to_string(),
        "-af".to_string(),
        filter,
        "-vn".to_string(),
        "-f".to_string(),
        "null".to_string(),
        "-".to_string(),
    ];
    let output = run_command("ffmpeg", &args)?;
    let stderr = String::from_utf8_lossy(&output.stderr);

    let mut mean_volume_db = None;
    let mut max_volume_db = None;
    let mut silent_spans = Vec::new();
    let mut pending_start: Option<f64> = None;

    for line in stderr.lines() {
        if let Some(val) = extract_after_marker(line, "mean_volume:") {
            mean_volume_db = parse_db_token(val);
        } else if let Some(val) = extract_after_marker(line, "max_volume:") {
            max_volume_db = parse_db_token(val);
        } else if let Some(val) = extract_after_marker(line, "silence_start:") {
            pending_start = parse_first_float(val);
        } else if let Some(val) = extract_after_marker(line, "silence_end:") {
            let end_sec = parse_first_float(val);
            let dur_sec =
                extract_after_marker(val, "silence_duration:").and_then(parse_first_float);
            if let (Some(start), Some(end)) = (pending_start.take(), end_sec) {
                silent_spans.push(SilentSpan {
                    start_sec: round3(start),
                    end_sec: round3(end),
                    duration_sec: round3(dur_sec.unwrap_or((end - start).max(0.0))),
                });
            }
        }
    }

    let clipping_warning = max_volume_db.is_some_and(|db| db >= -0.5);
    let too_quiet_warning = mean_volume_db.is_some_and(|db| db < -30.0);

    Ok(AudioAuditReport {
        path: path.to_string_lossy().to_string(),
        mean_volume_db,
        max_volume_db,
        clipping_warning,
        too_quiet_warning,
        silent_spans,
    })
}

fn extract_after_marker<'a>(line: &'a str, marker: &str) -> Option<&'a str> {
    let idx = line.find(marker)?;
    Some(line[idx + marker.len()..].trim())
}

fn parse_db_token(raw: &str) -> Option<f64> {
    let tok = raw.split_whitespace().next()?;
    tok.parse::<f64>().ok()
}

fn parse_first_float(raw: &str) -> Option<f64> {
    let tok = raw.split([' ', '|', '\t']).find(|s| !s.is_empty())?;
    tok.parse::<f64>().ok()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EnergyPoint {
    pub time_sec: f64,
    pub rms_db: f64,
    pub onset_jump_db: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AudioSection {
    pub label: String,
    pub start_sec: f64,
    pub end_sec: f64,
    pub mean_rms_db: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AudioEnergyReport {
    pub path: String,
    pub duration_sec: f64,
    pub window_sec: f64,
    pub mean_rms_db: f64,
    pub recommended_bgm_gain_db: f64,
    pub climax_sec: f64,
    pub peaks_sec: Vec<f64>,
    #[serde(default)]
    pub bpm: Option<f64>,
    #[serde(default)]
    pub onsets_sec: Vec<f64>,
    #[serde(default)]
    pub beat_grid_sec: Vec<f64>,
    #[serde(default)]
    pub bars_sec: Vec<f64>,
    #[serde(default)]
    pub phrases_sec: Vec<f64>,
    #[serde(default)]
    pub sections: Vec<AudioSection>,
    pub curve: Vec<EnergyPoint>,
}

/// Decodes audio to 16kHz mono PCM and detects energy climax, spaced beat/drop peaks,
/// and a recommended BGM gain offset toward `-14.0 dB` RMS.
pub fn analyze_audio_energy(
    path: &Path,
    window_sec: f64,
    top_peaks: usize,
) -> Result<AudioEnergyReport, RenderError> {
    analyze_audio_energy_with_spacing(path, window_sec, top_peaks, 2.0)
}

/// Same as `analyze_audio_energy`, with configurable minimum spacing between detected peaks
/// so beat-synced fast montages (e.g. `0.5s–1.2s` cuts) can extract fine-grained hits.
pub fn analyze_audio_energy_with_spacing(
    path: &Path,
    window_sec: f64,
    top_peaks: usize,
    min_spacing_sec: f64,
) -> Result<AudioEnergyReport, RenderError> {
    ensure_ffmpeg()?;
    if !path.exists() {
        return Err(RenderError::Probe(format!(
            "audio/media file does not exist: {}",
            path.display()
        )));
    }
    let sr = 16_000_usize;
    let win = window_sec.clamp(0.1, 5.0);
    let win_samples = ((sr as f64) * win).round().max(160.0) as usize;

    let args = vec![
        "-v".to_string(),
        "error".to_string(),
        "-i".to_string(),
        path.to_string_lossy().to_string(),
        "-vn".to_string(),
        "-ac".to_string(),
        "1".to_string(),
        "-ar".to_string(),
        sr.to_string(),
        "-f".to_string(),
        "f32le".to_string(),
        "-".to_string(),
    ];
    let out = run_command("ffmpeg", &args)?;
    let samples: Vec<f32> = out
        .stdout
        .as_chunks::<4>()
        .0
        .iter()
        .map(|c| f32::from_le_bytes(*c))
        .collect();
    if samples.is_empty() {
        return Err(RenderError::Probe(format!(
            "no audio samples decoded from {}",
            path.display()
        )));
    }

    let duration_sec = samples.len() as f64 / sr as f64;
    let mut curve = Vec::new();
    let mut prev_db = -60.0_f64;
    let mut active_sum_sq = 0.0_f64;
    let mut active_count = 0_usize;

    for (i, chunk) in samples.chunks(win_samples).enumerate() {
        let sum_sq: f64 = chunk.iter().map(|&s| (s as f64) * (s as f64)).sum();
        let rms = (sum_sq / chunk.len() as f64).sqrt();
        let rms_db = if rms > 1e-6 {
            (20.0 * rms.log10()).max(-60.0)
        } else {
            -60.0
        };
        if rms_db > -50.0 {
            active_sum_sq += sum_sq / chunk.len() as f64;
            active_count += 1;
        }
        let onset_jump_db = (rms_db - prev_db).max(0.0);
        prev_db = rms_db;
        curve.push(EnergyPoint {
            time_sec: round3(i as f64 * win),
            rms_db: (rms_db * 100.0).round() / 100.0,
            onset_jump_db: (onset_jump_db * 100.0).round() / 100.0,
        });
    }

    let mean_rms_db = if active_count > 0 {
        let mean_rms = (active_sum_sq / active_count as f64).sqrt();
        ((20.0 * mean_rms.max(1e-6).log10()).max(-60.0) * 100.0).round() / 100.0
    } else {
        -60.0
    };
    let recommended_bgm_gain_db =
        (((-14.0 - mean_rms_db).clamp(-18.0, 12.0)) * 100.0).round() / 100.0;

    // Sustained climax: highest 3-window moving average RMS
    let mut best_idx = 0_usize;
    let mut best_score = f64::NEG_INFINITY;
    for i in 0..curve.len() {
        let end = (i + 3).min(curve.len());
        let avg = curve[i..end].iter().map(|p| p.rms_db).sum::<f64>() / (end - i) as f64;
        if avg > best_score {
            best_score = avg;
            best_idx = i;
        }
    }
    let climax_sec = curve.get(best_idx).map(|p| p.time_sec).unwrap_or(0.0);

    // Top spaced drop/beat peaks ranked by combined onset jump + relative loudness
    let mut scored: Vec<(f64, f64)> = curve
        .iter()
        .map(|p| (p.time_sec, p.onset_jump_db + (p.rms_db + 60.0) * 0.25))
        .collect();
    scored.sort_by(|a, b| b.1.total_cmp(&a.1));

    let mut peaks_sec: Vec<f64> = Vec::new();
    let max_peaks = top_peaks.clamp(1, 48);
    let spacing = min_spacing_sec.clamp(0.25, 10.0);
    for (t, _) in scored {
        if peaks_sec.len() >= max_peaks {
            break;
        }
        if peaks_sec
            .iter()
            .all(|&existing| (existing - t).abs() >= spacing)
        {
            peaks_sec.push(round3(t));
        }
    }
    peaks_sec.sort_by(|a, b| a.total_cmp(b));

    let (bpm, onsets_sec, beat_grid_sec) = detect_onsets_and_bpm(&samples, sr, duration_sec);
    let (bars_sec, phrases_sec) = derive_bars_and_phrases(&beat_grid_sec, &onsets_sec);
    let sections = classify_audio_sections(&curve, duration_sec, climax_sec, mean_rms_db);

    Ok(AudioEnergyReport {
        path: path.to_string_lossy().to_string(),
        duration_sec: round3(duration_sec),
        window_sec: round3(win),
        mean_rms_db,
        recommended_bgm_gain_db,
        climax_sec: round3(climax_sec),
        peaks_sec,
        bpm,
        onsets_sec,
        beat_grid_sec,
        bars_sec,
        phrases_sec,
        sections,
        curve,
    })
}

fn derive_bars_and_phrases(beat_grid_sec: &[f64], onsets_sec: &[f64]) -> (Vec<f64>, Vec<f64>) {
    if beat_grid_sec.len() >= 4 {
        // Choose downbeat phase offset 0..4 maximizing alignment with detected onsets.
        let mut best_off = 0_usize;
        let mut best_score = 0_usize;
        for off in 0..4 {
            let mut hits = 0_usize;
            for &bt in beat_grid_sec.iter().skip(off).step_by(4) {
                if onsets_sec.iter().any(|&o| (o - bt).abs() <= 0.045) {
                    hits += 1;
                }
            }
            if hits > best_score {
                best_score = hits;
                best_off = off;
            }
        }
        let bars: Vec<f64> = beat_grid_sec
            .iter()
            .skip(best_off)
            .step_by(4)
            .copied()
            .map(round3)
            .collect();
        let phrases: Vec<f64> = bars.iter().step_by(2).copied().map(round3).collect();
        (bars, phrases)
    } else {
        // Rubato / orchestral fallback: derive rough phrases from widely spaced onsets (>= 2.8s).
        let mut phrases = Vec::new();
        for &o in onsets_sec {
            if phrases.last().is_none_or(|&prev| o - prev >= 2.8) {
                phrases.push(round3(o));
            }
        }
        (Vec::new(), phrases)
    }
}

fn classify_audio_sections(
    curve: &[EnergyPoint],
    duration_sec: f64,
    climax_sec: f64,
    mean_rms_db: f64,
) -> Vec<AudioSection> {
    if curve.is_empty() || duration_sec <= 1.0 {
        return Vec::new();
    }
    let chunk_dur = (duration_sec / 6.0).clamp(2.0, 10.0);
    let mut sections = Vec::new();
    let mut t = 0.0_f64;
    while t < duration_sec - 0.1 {
        let end = (t + chunk_dur).min(duration_sec);
        let pts: Vec<&EnergyPoint> = curve
            .iter()
            .filter(|p| p.time_sec >= t && p.time_sec < end)
            .collect();
        if !pts.is_empty() {
            let avg = pts.iter().map(|p| p.rms_db).sum::<f64>() / pts.len() as f64;
            let label = if climax_sec >= t && climax_sec < end {
                "climax"
            } else if t < duration_sec * 0.16 && avg < mean_rms_db + 1.5 {
                "intro"
            } else if end >= duration_sec - 0.5 && avg < mean_rms_db + 1.0 {
                "outro"
            } else if avg >= mean_rms_db + 2.0 {
                "drop"
            } else {
                "build"
            };
            sections.push(AudioSection {
                label: label.to_string(),
                start_sec: round3(t),
                end_sec: round3(end),
                mean_rms_db: round2(avg),
            });
        }
        t = end;
    }
    sections
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BeatSnapAdjustment {
    pub clip_index: usize,
    pub clip_id: String,
    pub old_cut_sec: f64,
    pub new_cut_sec: f64,
    pub shift_sec: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BeatSnapReport {
    pub bgm_path: String,
    pub source_in_sec: f64,
    pub bpm: Option<f64>,
    pub targets_used: String,
    pub snapped_count: usize,
    pub adjustments: Vec<BeatSnapAdjustment>,
}

/// Nudges video clip out-points slightly (within `±max_shift_sec`, keeping duration >= `0.35s`)
/// so cumulative cut boundaries land cleanly on real 20ms drum onsets or musical bar downbeats.
pub fn snap_timeline_to_beats(
    project: &mut TimelineProject,
    bgm_path: &Path,
    source_in_sec: f64,
    max_shift_sec: f64,
    prefer_bars: bool,
) -> Result<BeatSnapReport, RenderError> {
    let report = analyze_audio_energy_with_spacing(bgm_path, 0.25, 36, 0.35)?;
    let raw_targets = if prefer_bars && !report.bars_sec.is_empty() {
        &report.bars_sec
    } else if !report.onsets_sec.is_empty() {
        &report.onsets_sec
    } else {
        &report.peaks_sec
    };
    let targets_used = if prefer_bars && !report.bars_sec.is_empty() {
        "bars".to_string()
    } else if !report.onsets_sec.is_empty() {
        "onsets".to_string()
    } else {
        "peaks".to_string()
    };

    let targets: Vec<f64> = raw_targets
        .iter()
        .map(|&t| t - source_in_sec)
        .filter(|&t| t > 0.2)
        .collect();
    let max_shift = max_shift_sec.clamp(0.02, 0.60);
    let mut adjustments = Vec::new();
    let mut cum_t = 0.0_f64;

    let n = project.video_track.len();
    for i in 0..n {
        let overlap_before = if i > 0 {
            project
                .transitions
                .iter()
                .find(|tr| tr.after_clip_index == i - 1)
                .map(|tr| {
                    kumocut_timeline::effective_transition_overlap_sec(
                        project.video_track[i - 1].duration_sec(),
                        project.video_track[i].duration_sec(),
                        tr.duration_sec,
                    )
                })
                .unwrap_or(0.0)
        } else {
            0.0
        };
        let dur = project.video_track[i].duration_sec();
        let old_cut = (cum_t + dur - overlap_before).max(0.0);

        if i < n.saturating_sub(1)
            && !project.video_track[i].has_speed_ramp()
            && (project.video_track[i].effective_speed() - 1.0).abs() <= 1e-3
            && let Some(&nearest) = targets
                .iter()
                .min_by(|a, b| (**a - old_cut).abs().total_cmp(&(**b - old_cut).abs()))
        {
            let shift = nearest - old_cut;
            if shift.abs() > 0.01 && shift.abs() <= max_shift {
                let new_out = project.video_track[i].out_sec + shift;
                let min_out = project.video_track[i].in_sec + 0.35;
                if new_out >= min_out {
                    let clip_id = project.video_track[i].id.clone();
                    project.video_track[i].out_sec = round3(new_out);
                    adjustments.push(BeatSnapAdjustment {
                        clip_index: i,
                        clip_id,
                        old_cut_sec: round3(old_cut),
                        new_cut_sec: round3(old_cut + shift),
                        shift_sec: round3(shift),
                    });
                    cum_t = old_cut + shift;
                    continue;
                }
            }
        }
        cum_t = old_cut;
    }

    Ok(BeatSnapReport {
        bgm_path: bgm_path.to_string_lossy().to_string(),
        source_in_sec: round3(source_in_sec),
        bpm: report.bpm,
        targets_used,
        snapped_count: adjustments.len(),
        adjustments,
    })
}

/// High-pass pre-emphasized 20ms frame / 10ms hop transient detector + autocorrelation BPM grid.
fn detect_onsets_and_bpm(
    samples: &[f32],
    sr: usize,
    duration_sec: f64,
) -> (Option<f64>, Vec<f64>, Vec<f64>) {
    let win = (sr as f64 * 0.020).round() as usize; // 320 samples @ 16kHz
    let hop = (sr as f64 * 0.010).round() as usize; // 160 samples @ 16kHz
    if samples.len() < win + hop * 4 {
        return (None, Vec::new(), Vec::new());
    }

    // 1st-order high-pass pre-emphasis emphasizes drum/percussion transients over bass/pads.
    let mut hp = Vec::with_capacity(samples.len());
    let mut prev = 0.0_f32;
    for &s in samples {
        hp.push(s - 0.95 * prev);
        prev = s;
    }

    let n_frames = (samples.len() - win) / hop + 1;
    let mut log_e = Vec::with_capacity(n_frames);
    let mut raw_rms_db = Vec::with_capacity(n_frames);
    for f in 0..n_frames {
        let start = f * hop;
        let mut sum_hp = 0.0_f64;
        let mut sum_raw = 0.0_f64;
        for (&y, &x) in hp[start..start + win]
            .iter()
            .zip(&samples[start..start + win])
        {
            let yf = y as f64;
            let xf = x as f64;
            sum_hp += yf * yf;
            sum_raw += xf * xf;
        }
        let mean_hp = sum_hp / win as f64;
        log_e.push((mean_hp + 1e-9).ln());
        let rms = (sum_raw / win as f64).sqrt();
        raw_rms_db.push(if rms > 1e-6 {
            20.0 * rms.log10()
        } else {
            -90.0
        });
    }

    let mut flux = vec![0.0_f64; n_frames];
    for f in 1..n_frames {
        flux[f] = (log_e[f] - log_e[f - 1]).max(0.0);
    }

    let mut onsets_sec = Vec::new();
    let mut onset_strengths: Vec<(f64, f64)> = Vec::new();
    let mut last_onset_frame: isize = -1000;
    let min_gap_frames = 18_isize; // 0.18s minimum spacing
    let mut scratch = Vec::with_capacity(31);

    for f in 2..n_frames.saturating_sub(2) {
        let cur = flux[f];
        if cur <= 0.0 || raw_rms_db[f] <= -42.0 {
            continue;
        }
        if cur < flux[f - 1] || cur < flux[f - 2] || cur < flux[f + 1] || cur < flux[f + 2] {
            continue;
        }
        scratch.clear();
        let lo = f.saturating_sub(15);
        let hi = (f + 15).min(n_frames - 1);
        scratch.extend_from_slice(&flux[lo..=hi]);
        scratch.sort_by(|a, b| a.total_cmp(b));
        let median = scratch[scratch.len() / 2];
        if cur > median * 1.8 + 0.35 && (f as isize - last_onset_frame) >= min_gap_frames {
            let t = round3(f as f64 * (hop as f64 / sr as f64));
            onsets_sec.push(t);
            onset_strengths.push((t, cur));
            last_onset_frame = f as isize;
        }
    }

    // Autocorrelation BPM estimation across 70..=170 BPM (lags 35..=86 @ 10ms hop).
    let hop_sec = hop as f64 / sr as f64;
    let lag_min = (60.0 / 170.0 / hop_sec).round() as usize;
    let lag_max = (60.0 / 70.0 / hop_sec).round() as usize;
    let mean_flux = flux.iter().sum::<f64>() / flux.len() as f64;
    let centered: Vec<f64> = flux.iter().map(|&v| v - mean_flux).collect();
    let var: f64 = centered.iter().map(|&v| v * v).sum();
    if var <= 1e-9 || n_frames <= lag_max * 2 {
        return (None, onsets_sec, Vec::new());
    }

    let mut scores: Vec<(usize, f64)> = Vec::with_capacity(lag_max - lag_min + 1);
    for lag in lag_min..=lag_max {
        let mut acc = 0.0_f64;
        for f in 0..(n_frames - lag) {
            acc += centered[f] * centered[f + lag];
        }
        let norm = acc / var;
        scores.push((lag, norm));
    }

    let Some(&(raw_best_lag, best_conf)) = scores.iter().max_by(|a, b| a.1.total_cmp(&b.1)) else {
        return (None, onsets_sec, Vec::new());
    };
    if best_conf <= 0.15 {
        return (None, onsets_sec, Vec::new());
    }

    // Gentle octave preference toward 95..=145 BPM when within 5% of peak autocorrelation.
    let mut best_lag = raw_best_lag;
    let raw_bpm = 60.0 / (raw_best_lag as f64 * hop_sec);
    if !(95.0..=145.0).contains(&raw_bpm) {
        let threshold = best_conf * 0.95;
        if let Some(&(pref_lag, _)) = scores
            .iter()
            .filter(|(lag, score)| {
                let b = 60.0 / (*lag as f64 * hop_sec);
                (95.0..=145.0).contains(&b) && *score >= threshold
            })
            .max_by(|a, b| a.1.total_cmp(&b.1))
        {
            best_lag = pref_lag;
        }
    }

    let beat_period = best_lag as f64 * hop_sec;
    let bpm = ((60.0 / beat_period) * 10.0).round() / 10.0;

    // Anchor beat grid phase to the onset that aligns with maximum weighted onset energy.
    let mut best_phase = onsets_sec.first().copied().unwrap_or(0.0) % beat_period;
    let mut best_align = f64::NEG_INFINITY;
    for &(cand_t, _) in onset_strengths.iter().take(64) {
        let phase = cand_t % beat_period;
        let mut align = 0.0_f64;
        for &(ot, strength) in &onset_strengths {
            let rem = (ot - phase).rem_euclid(beat_period);
            let dist = rem.min(beat_period - rem);
            if dist <= 0.04 {
                align += strength * (1.0 - dist / 0.04);
            }
        }
        if align > best_align {
            best_align = align;
            best_phase = phase;
        }
    }

    let mut beat_grid_sec = Vec::new();
    let mut t = best_phase;
    while t <= duration_sec {
        if t >= 0.0 {
            beat_grid_sec.push(round3(t));
        }
        t += beat_period;
    }

    (Some(bpm), onsets_sec, beat_grid_sec)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClipColorStats {
    pub path: String,
    pub in_sec: f64,
    pub out_sec: f64,
    pub samples: usize,
    pub y_avg: f64,
    pub y_min: f64,
    pub y_max: f64,
    pub u_avg: f64,
    pub v_avg: f64,
    pub sat_avg: f64,
    pub recommended_brightness_offset: f64,
    pub recommended_contrast: f64,
}

/// Probes average luma/chroma statistics via FFmpeg `signalstats` across up to 5 frames in `[in_sec, out_sec]`.
pub fn probe_clip_color_stats(
    path: &Path,
    in_sec: f64,
    out_sec: f64,
) -> Result<ClipColorStats, RenderError> {
    ensure_ffmpeg()?;
    if !path.exists() {
        return Err(RenderError::Probe(format!(
            "media file does not exist: {}",
            path.display()
        )));
    }
    let start = in_sec.max(0.0);
    let dur = (out_sec - start).max(0.04);
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    let is_still = matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp" | "bmp");

    let args = if is_still {
        vec![
            "-v".to_string(),
            "error".to_string(),
            "-i".to_string(),
            path.to_string_lossy().to_string(),
            "-frames:v".to_string(),
            "1".to_string(),
            "-vf".to_string(),
            "signalstats,metadata=print:file=-".to_string(),
            "-an".to_string(),
            "-f".to_string(),
            "null".to_string(),
            "-".to_string(),
        ]
    } else {
        let sample_fps = if dur <= 0.35 {
            1.0 / dur
        } else {
            (5.0 / dur).clamp(0.5, 10.0)
        };
        vec![
            "-v".to_string(),
            "error".to_string(),
            "-ss".to_string(),
            format!("{start:.4}"),
            "-t".to_string(),
            format!("{dur:.4}"),
            "-i".to_string(),
            path.to_string_lossy().to_string(),
            "-vf".to_string(),
            format!("fps={sample_fps:.4},signalstats,metadata=print:file=-"),
            "-frames:v".to_string(),
            "5".to_string(),
            "-an".to_string(),
            "-f".to_string(),
            "null".to_string(),
            "-".to_string(),
        ]
    };

    let output = run_command("ffmpeg", &args)?;
    let mut combined = String::from_utf8_lossy(&output.stdout).into_owned();
    let err_txt = String::from_utf8_lossy(&output.stderr);
    if !err_txt.is_empty() {
        combined.push('\n');
        combined.push_str(&err_txt);
    }

    let mut y_avgs = Vec::new();
    let mut y_mins = Vec::new();
    let mut y_maxs = Vec::new();
    let mut u_avgs = Vec::new();
    let mut v_avgs = Vec::new();
    let mut sat_avgs = Vec::new();

    for line in combined.lines() {
        let t = line.trim();
        if let Some(v) = t
            .strip_prefix("lavfi.signalstats.YAVG=")
            .and_then(|s| s.parse::<f64>().ok())
        {
            y_avgs.push(v);
        } else if let Some(v) = t
            .strip_prefix("lavfi.signalstats.YMIN=")
            .and_then(|s| s.parse::<f64>().ok())
        {
            y_mins.push(v);
        } else if let Some(v) = t
            .strip_prefix("lavfi.signalstats.YMAX=")
            .and_then(|s| s.parse::<f64>().ok())
        {
            y_maxs.push(v);
        } else if let Some(v) = t
            .strip_prefix("lavfi.signalstats.UAVG=")
            .and_then(|s| s.parse::<f64>().ok())
        {
            u_avgs.push(v);
        } else if let Some(v) = t
            .strip_prefix("lavfi.signalstats.VAVG=")
            .and_then(|s| s.parse::<f64>().ok())
        {
            v_avgs.push(v);
        } else if let Some(v) = t
            .strip_prefix("lavfi.signalstats.SATAVG=")
            .and_then(|s| s.parse::<f64>().ok())
        {
            sat_avgs.push(v);
        }
    }

    if y_avgs.is_empty() {
        return Err(RenderError::Probe(format!(
            "signalstats produced no frames for {} [{start:.2}..{:.2}]",
            path.display(),
            start + dur
        )));
    }

    let avg = |xs: &[f64], fallback: f64| -> f64 {
        if xs.is_empty() {
            fallback
        } else {
            xs.iter().sum::<f64>() / xs.len() as f64
        }
    };
    let y_avg = round2(avg(&y_avgs, 128.0));
    let y_min = round2(avg(&y_mins, 0.0));
    let y_max = round2(avg(&y_maxs, 255.0));
    let u_avg = round2(avg(&u_avgs, 128.0));
    let v_avg = round2(avg(&v_avgs, 128.0));
    let sat_avg = round2(avg(&sat_avgs, 0.0));

    // Gentle recommendation toward balanced neutral luminance band Y=115.
    let recommended_brightness_offset = round3(((115.0 - y_avg) / 255.0).clamp(-0.25, 0.25));
    let range = (y_max - y_min).max(1.0);
    let recommended_contrast = if range < 130.0 {
        round2((165.0 / range).clamp(1.0, 1.25))
    } else {
        1.0
    };

    Ok(ClipColorStats {
        path: path.to_string_lossy().to_string(),
        in_sec: round3(start),
        out_sec: round3(start + dur),
        samples: y_avgs.len(),
        y_avg,
        y_min,
        y_max,
        u_avg,
        v_avg,
        sat_avg,
        recommended_brightness_offset,
        recommended_contrast,
    })
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CutJumpInfo {
    pub after_clip_index: usize,
    pub cut_time_sec: f64,
    pub left_clip_id: String,
    pub right_clip_id: String,
    pub y_before: f64,
    pub y_after: f64,
    pub delta_y: f64,
    pub delta_chroma: f64,
    pub softened_by_transition: bool,
    pub warning: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CutContinuityReport {
    pub audio: Option<AudioAuditReport>,
    pub cut_jumps: Vec<CutJumpInfo>,
    pub pacing_warnings: Vec<String>,
    pub subtitle_warnings: Vec<String>,
    #[serde(default)]
    pub overlay_warnings: Vec<String>,
    pub probe_warnings: Vec<String>,
}

/// Estimates the normalized screen-space bounding box `(x0, y0, x1, y1)` of a vector overlay
/// for spatial collision detection (`None` for pointer/highlight annotations).
pub fn estimate_vector_overlay_bbox(item: &VectorOverlayItem) -> Option<(f64, f64, f64, f64)> {
    let (x0, y0, x1, y1) = match &item.kind {
        VectorOverlayKind::ChapterBar { .. } => {
            (item.x - 0.44, item.y - 0.032, item.x + 0.44, item.y + 0.032)
        }
        VectorOverlayKind::LocationStamp { detail, .. } => {
            let hw = if detail.trim().is_empty() { 0.11 } else { 0.15 };
            let hh = if detail.trim().is_empty() {
                0.032
            } else {
                0.046
            };
            (item.x - hw, item.y - hh, item.x + hw, item.y + hh)
        }
        VectorOverlayKind::LowerThird { .. } | VectorOverlayKind::CharacterNameplate { .. } => {
            (item.x - 0.19, item.y - 0.05, item.x + 0.19, item.y + 0.05)
        }
        VectorOverlayKind::HookTitleCard { .. } => {
            (item.x - 0.36, item.y - 0.08, item.x + 0.36, item.y + 0.08)
        }
        VectorOverlayKind::QuoteCard { .. }
        | VectorOverlayKind::InfoCard { .. }
        | VectorOverlayKind::BarChart { .. } => {
            (item.x - 0.27, item.y - 0.11, item.x + 0.27, item.y + 0.11)
        }
        VectorOverlayKind::StatCallout { .. } | VectorOverlayKind::CompareLabel { .. } => {
            (item.x - 0.14, item.y - 0.05, item.x + 0.14, item.y + 0.05)
        }
        VectorOverlayKind::WeChatPopup { .. } | VectorOverlayKind::FancyCaption { .. } => {
            (item.x - 0.21, item.y - 0.055, item.x + 0.21, item.y + 0.055)
        }
        VectorOverlayKind::ProgressTracker { position_top, .. } => {
            if *position_top {
                (0.02, 0.0, 0.98, 0.032)
            } else {
                (0.02, 0.968, 0.98, 1.0)
            }
        }
        VectorOverlayKind::CalloutPointer { .. } | VectorOverlayKind::HighlightBox { .. } => {
            return None;
        }
    };
    Some((
        x0.clamp(0.0, 1.0),
        y0.clamp(0.0, 1.0),
        x1.clamp(0.0, 1.0),
        y1.clamp(0.0, 1.0),
    ))
}

/// Returns `true` when two vector overlays overlap substantially in both time and screen space.
pub fn vector_overlays_collide(a: &VectorOverlayItem, b: &VectorOverlayItem) -> bool {
    let time_ov = a.end_sec.min(b.end_sec) - a.start_sec.max(b.start_sec);
    if time_ov <= 0.15 {
        return false;
    }
    let (Some((ax0, ay0, ax1, ay1)), Some((bx0, by0, bx1, by1))) = (
        estimate_vector_overlay_bbox(a),
        estimate_vector_overlay_bbox(b),
    ) else {
        return false;
    };
    let ix = ax1.min(bx1) - ax0.max(bx0);
    let iy = ay1.min(by1) - ay0.max(by0);
    ix > 0.025 && iy > 0.015
}

/// Audits rendered audio health, cut-boundary luma/color jumps, shot pacing rhythm, and subtitle density.
pub fn audit_cut_continuity(
    project: &TimelineProject,
    rendered_video: Option<&Path>,
) -> Result<CutContinuityReport, RenderError> {
    let audio = match rendered_video {
        Some(p) => Some(audit_audio(p, -40.0, 0.8)?),
        None => None,
    };

    let mut cut_jumps = Vec::new();
    let mut probe_warnings = Vec::new();
    let mut pacing_warnings = Vec::new();
    let mut subtitle_warnings = Vec::new();
    let mut overlay_warnings = Vec::new();

    // Cache tail/head probes when clips share identical source/range.
    let mut tail_cache: HashMap<(String, u64, u64), ClipColorStats> = HashMap::new();
    let mut head_cache: HashMap<(String, u64, u64), ClipColorStats> = HashMap::new();

    let spans = project.inspect().video_clips;
    let clips = &project.video_track;
    let mut src_dur_cache: HashMap<String, Option<f64>> = HashMap::new();
    for (i, clip) in clips.iter().enumerate() {
        let ext = Path::new(&clip.source)
            .extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();
        if matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp" | "bmp") {
            continue;
        }
        let dur_opt = if let Some(&cached) = src_dur_cache.get(&clip.source) {
            cached
        } else {
            let probed = probe_media(Path::new(&clip.source))
                .ok()
                .map(|info| info.duration_sec);
            src_dur_cache.insert(clip.source.clone(), probed);
            probed
        };
        if let Some(src_dur) = dur_opt
            && src_dur > 0.25
            && clip.out_sec > src_dur + 0.05
        {
            probe_warnings.push(format!(
                "clip {} ({}) out_sec={:.2}s exceeds source duration {:.2}s (will be clamped during render)",
                i, clip.id, clip.out_sec, src_dur
            ));
        }
    }
    for i in 0..clips.len().saturating_sub(1) {
        let left = &clips[i];
        let right = &clips[i + 1];
        let left_tail_in = (left.out_sec - 0.20).max(left.in_sec);
        let right_head_out = (right.in_sec + 0.20).min(right.out_sec);
        let lk = (
            left.source.clone(),
            (left_tail_in * 1000.0) as u64,
            (left.out_sec * 1000.0) as u64,
        );
        let rk = (
            right.source.clone(),
            (right.in_sec * 1000.0) as u64,
            (right_head_out * 1000.0) as u64,
        );
        let left_stats = if let Some(s) = tail_cache.get(&lk) {
            Some(s.clone())
        } else {
            match probe_clip_color_stats(Path::new(&left.source), left_tail_in, left.out_sec) {
                Ok(s) => {
                    tail_cache.insert(lk, s.clone());
                    Some(s)
                }
                Err(e) => {
                    probe_warnings.push(format!("cut {i} left probe skipped: {e}"));
                    None
                }
            }
        };
        let right_stats = if let Some(s) = head_cache.get(&rk) {
            Some(s.clone())
        } else {
            match probe_clip_color_stats(Path::new(&right.source), right.in_sec, right_head_out) {
                Ok(s) => {
                    head_cache.insert(rk, s.clone());
                    Some(s)
                }
                Err(e) => {
                    probe_warnings.push(format!("cut {i} right probe skipped: {e}"));
                    None
                }
            }
        };

        if let (Some(ls), Some(rs)) = (left_stats, right_stats) {
            // Adjust raw Y by clip's configured brightness offset so graded matching reflects accurately.
            let y_before = (ls.y_avg + (left.brightness as f64) * 255.0).clamp(0.0, 255.0);
            let y_after = (rs.y_avg + (right.brightness as f64) * 255.0).clamp(0.0, 255.0);
            let delta_y = round2((y_after - y_before).abs());
            let delta_chroma =
                round2(((rs.u_avg - ls.u_avg).powi(2) + (rs.v_avg - ls.v_avg).powi(2)).sqrt());
            let softened_by_transition = project.transitions.iter().any(|t| {
                t.after_clip_index == i
                    && (matches!(t.kind, TransitionKind::BurnBlack | TransitionKind::FlashCut)
                        || (t.kind == TransitionKind::Crossfade && t.duration_sec >= 0.30))
            });
            let cut_time_sec = spans
                .get(i)
                .map(|s| round3(s.timeline_end_sec))
                .unwrap_or(0.0);
            cut_jumps.push(CutJumpInfo {
                after_clip_index: i,
                cut_time_sec,
                left_clip_id: left.id.clone(),
                right_clip_id: right.id.clone(),
                y_before: round2(y_before),
                y_after: round2(y_after),
                delta_y,
                delta_chroma,
                softened_by_transition,
                warning: !softened_by_transition && delta_y > 42.0,
            });
        }
    }

    // Pacing checks: robotic equal lengths, ultra-short flashes, overly long static shots.
    let durs: Vec<f64> = clips.iter().map(|c| c.duration_sec()).collect();
    for (i, (&d, clip)) in durs.iter().zip(clips.iter()).enumerate() {
        if d < 0.25 {
            pacing_warnings.push(format!(
                "clip {} ({}) is ultra-short ({:.2}s < 0.25s)",
                i, clip.id, d
            ));
        }
        if d > 9.0 && clip.motion == ClipMotion::None {
            pacing_warnings.push(format!(
                "clip {} ({}) is static for {:.2}s (> 9.0s with motion=none)",
                i, clip.id, d
            ));
        }
    }
    let mut run_len = 1_usize;
    for i in 1..durs.len() {
        if (durs[i] - durs[i - 1]).abs() <= 0.05 {
            run_len += 1;
        } else {
            if run_len >= 4 {
                pacing_warnings.push(format!(
                    "robotic pacing: {run_len} consecutive clips around index {} have near-identical duration (~{:.2}s)",
                    i - 1,
                    durs[i - 1]
                ));
            }
            run_len = 1;
        }
    }
    if run_len >= 4 && !durs.is_empty() {
        pacing_warnings.push(format!(
            "robotic pacing: {run_len} consecutive clips ending at index {} have near-identical duration (~{:.2}s)",
            durs.len() - 1,
            durs[durs.len() - 1]
        ));
    }

    // Duplicate source-range detection across distinct non-still video clips.
    for i in 0..clips.len() {
        let a = &clips[i];
        let ext = Path::new(&a.source)
            .extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();
        if matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp") {
            continue;
        }
        for b in &clips[(i + 1)..] {
            if a.source != b.source {
                continue;
            }
            let ov = a.out_sec.min(b.out_sec) - a.in_sec.max(b.in_sec);
            if ov > 0.50 {
                let fname = Path::new(&a.source)
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or(&a.source);
                pacing_warnings.push(format!(
                    "duplicate source range: {} & {} overlap by {:.2}s on {}",
                    a.id, b.id, ov, fname
                ));
            }
        }
    }

    // Consecutive same-source repetition check when multiple non-still sources exist.
    let is_still_src = |src: &str| {
        let ext = Path::new(src)
            .extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();
        matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp" | "bmp")
    };
    let distinct_sources: HashSet<&str> = clips
        .iter()
        .filter(|c| !is_still_src(&c.source))
        .map(|c| c.source.as_str())
        .collect();
    if distinct_sources.len() >= 2 {
        let mut r_start = 0_usize;
        while r_start < clips.len() {
            if is_still_src(&clips[r_start].source) {
                r_start += 1;
                continue;
            }
            let src = clips[r_start].source.as_str();
            let mut r_end = r_start + 1;
            let mut run_dur = clips[r_start].duration_sec();
            while r_end < clips.len()
                && !is_still_src(&clips[r_end].source)
                && clips[r_end].source == src
            {
                run_dur += clips[r_end].duration_sec();
                r_end += 1;
            }
            let r_len = r_end - r_start;
            if r_len >= 3 && run_dur >= 9.0 {
                let fname = Path::new(src)
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or(src);
                pacing_warnings.push(format!(
                    "repetitive source run: {r_len} consecutive clips ({}..{}, {run_dur:.1}s) repeat {fname}",
                    clips[r_start].id,
                    clips[r_end - 1].id
                ));
            }
            r_start = r_end;
        }
    }

    // Spatial/temporal vector overlay collision checks.
    for i in 0..project.vector_overlays.len() {
        let a = &project.vector_overlays[i];
        for b in &project.vector_overlays[(i + 1)..] {
            if vector_overlays_collide(a, b) {
                let ov_s = a.start_sec.max(b.start_sec);
                let ov_e = a.end_sec.min(b.end_sec);
                overlay_warnings.push(format!(
                    "vector overlay collision: {} overlaps {} during {:.2}–{:.2}s",
                    a.id, b.id, ov_s, ov_e
                ));
            }
        }
    }

    // Subtitle density & overlap checks.
    let is_vertical = project.canvas.height > project.canvas.width;
    let max_units = if is_vertical { 14.0 } else { 22.0 };
    let mut subs: Vec<_> = project.subtitle_track.iter().collect();
    subs.sort_by(|a, b| a.start_sec.total_cmp(&b.start_sec));
    for (idx, sub) in subs.iter().enumerate() {
        let dur = (sub.end_sec - sub.start_sec).max(0.01);
        let stripped = sub.text.replace("**", "");
        let mut total_units = 0.0_f64;
        for line in stripped.split('\n') {
            let line_units = weighted_text_units(line);
            total_units += line_units;
            if line_units > max_units {
                subtitle_warnings.push(format!(
                    "subtitle {} line exceeds {:.0} units ({:.1}): \"{}\"",
                    sub.id, max_units, line_units, line
                ));
            }
        }
        let cps = total_units / dur;
        if cps > 9.5 {
            subtitle_warnings.push(format!(
                "subtitle {} reading speed too fast ({:.1} units/s > 9.5): \"{}\"",
                sub.id, cps, stripped
            ));
        }
        if idx > 0 {
            let prev = subs[idx - 1];
            if sub.start_sec < prev.end_sec - 0.02 {
                subtitle_warnings.push(format!(
                    "subtitle {} ({:.2}s) overlaps previous {} (ends {:.2}s)",
                    sub.id, sub.start_sec, prev.id, prev.end_sec
                ));
            }
        }
    }

    Ok(CutContinuityReport {
        audio,
        cut_jumps,
        pacing_warnings,
        subtitle_warnings,
        overlay_warnings,
        probe_warnings,
    })
}

pub(crate) fn weighted_text_units(s: &str) -> f64 {
    s.chars()
        .map(|c| if c.is_ascii() { 0.55 } else { 1.0 })
        .sum()
}

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

fn round3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SubtitleContrastSample {
    pub subtitle_id: String,
    pub time_sec: f64,
    pub text_preview: String,
    pub position: String,
    pub roi_mean_luma: f64,
    pub bright_pixel_ratio: f64,
    pub legibility: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SubtitleReadabilityReport {
    pub sampled_count: usize,
    pub bright_count: usize,
    pub high_glare_count: usize,
    pub max_roi_luma: f64,
    pub recommended_scrim: bool,
    pub vertical_safe_zone_warnings: Vec<String>,
    pub samples: Vec<SubtitleContrastSample>,
}

/// Samples background luminance behind subtitles and flags `9:16` vertical UI safe-zone violations.
pub fn audit_subtitle_readability(
    project: &TimelineProject,
    max_samples: usize,
) -> Result<SubtitleReadabilityReport, RenderError> {
    let is_vertical = project.canvas.height > project.canvas.width;
    let mut vertical_safe_zone_warnings = Vec::new();
    if is_vertical {
        for item in &project.vector_overlays {
            if matches!(item.kind, VectorOverlayKind::ProgressTracker { .. }) {
                continue;
            }
            if let Some((_x0, y0, x1, y1)) = estimate_vector_overlay_bbox(item) {
                if y0 < 0.03 {
                    vertical_safe_zone_warnings.push(format!(
                        "overlay {} infringes top status bar (y0={y0:.2} < 0.03)",
                        item.id
                    ));
                }
                if y1 > 0.84 {
                    vertical_safe_zone_warnings.push(format!(
                        "overlay {} infringes bottom platform chrome (y1={y1:.2} > 0.84)",
                        item.id
                    ));
                }
                if x1 > 0.88 && y1 > 0.48 && y0 < 0.84 {
                    vertical_safe_zone_warnings.push(format!(
                        "overlay {} infringes right action rail (x1={x1:.2}, y={y0:.2}..{y1:.2})",
                        item.id
                    ));
                }
            }
        }
    }

    let subs = &project.subtitle_track;
    let clips = project.inspect().video_clips;
    if subs.is_empty() || clips.is_empty() {
        return Ok(SubtitleReadabilityReport {
            sampled_count: 0,
            bright_count: 0,
            high_glare_count: 0,
            max_roi_luma: 0.0,
            recommended_scrim: false,
            vertical_safe_zone_warnings,
            samples: Vec::new(),
        });
    }

    ensure_ffmpeg()?;
    let limit = max_samples.clamp(1, 16);
    let mut indices: Vec<usize> = if subs.len() <= limit {
        (0..subs.len()).collect()
    } else {
        (0..limit)
            .map(|i| (i * (subs.len() - 1)) / (limit - 1).max(1))
            .collect()
    };
    indices.dedup();

    let (fw, fh) = if is_vertical {
        (90_u32, 160_u32)
    } else {
        (160_u32, 90_u32)
    };
    let expected_bytes = (fw * fh * 3) as usize;
    let mut samples = Vec::new();
    let mut bright_count = 0_usize;
    let mut high_glare_count = 0_usize;
    let mut max_roi_luma = 0.0_f64;

    for idx in indices {
        let sub = &subs[idx];
        let mid_t = (sub.start_sec + sub.end_sec) * 0.5;
        let Some((ci, clip)) = clips.iter().enumerate().find(|(_, c)| {
            mid_t >= c.timeline_start_sec - 0.02 && mid_t <= c.timeline_end_sec + 0.02
        }) else {
            continue;
        };
        if !Path::new(&clip.source).exists() {
            continue;
        }
        let raw_clip = project.video_track.get(ci);
        let speed = raw_clip.map(|c| c.effective_speed()).unwrap_or(1.0);
        let in_sec = raw_clip.map(|c| c.in_sec).unwrap_or(clip.in_sec);
        let out_sec = raw_clip.map(|c| c.out_sec).unwrap_or(clip.out_sec);
        let source_t =
            (in_sec + (mid_t - clip.timeline_start_sec).max(0.0) * speed).clamp(in_sec, out_sec);

        let Ok(out) = run_command(
            "ffmpeg",
            &[
                "-v".to_string(),
                "error".to_string(),
                "-ss".to_string(),
                format!("{source_t:.3}"),
                "-i".to_string(),
                clip.source.clone(),
                "-vf".to_string(),
                format!("scale={fw}:{fh}:force_original_aspect_ratio=increase,crop={fw}:{fh}"),
                "-frames:v".to_string(),
                "1".to_string(),
                "-f".to_string(),
                "rawvideo".to_string(),
                "-pix_fmt".to_string(),
                "rgb24".to_string(),
                "-".to_string(),
            ],
        ) else {
            continue;
        };
        if !out.status.success() || out.stdout.len() < expected_bytes {
            continue;
        }
        let rgb = &out.stdout[..expected_bytes];

        let (ry0, ry1, pos_name) = match sub.position {
            SubtitlePosition::Top | SubtitlePosition::TopLeft | SubtitlePosition::TopRight => {
                (0.04_f64, 0.22_f64, "top")
            }
            SubtitlePosition::Center => (0.40_f64, 0.60_f64, "center"),
            SubtitlePosition::Bottom
            | SubtitlePosition::BottomLeft
            | SubtitlePosition::BottomRight => {
                if is_vertical {
                    (0.72_f64, 0.88_f64, "bottom")
                } else {
                    (0.78_f64, 0.96_f64, "bottom")
                }
            }
        };
        let (rx0, rx1) = match sub.position {
            SubtitlePosition::BottomLeft | SubtitlePosition::TopLeft => (0.04_f64, 0.56_f64),
            SubtitlePosition::BottomRight | SubtitlePosition::TopRight => (0.44_f64, 0.96_f64),
            _ => (0.12_f64, 0.88_f64),
        };
        let y_start = ((fh as f64 * ry0).floor() as u32).min(fh.saturating_sub(1));
        let y_end = ((fh as f64 * ry1).ceil() as u32).clamp(y_start + 1, fh);
        let x_start = ((fw as f64 * rx0).floor() as u32).min(fw.saturating_sub(1));
        let x_end = ((fw as f64 * rx1).ceil() as u32).clamp(x_start + 1, fw);

        let has_bottom_scrim = matches!(
            sub.position,
            SubtitlePosition::Bottom | SubtitlePosition::BottomLeft | SubtitlePosition::BottomRight
        ) && (project.subtitle_scrim
            || sub.style == kumocut_timeline::SubtitleStyle::Cinema
            || (project.cinema.is_some()
                && matches!(
                    sub.style,
                    kumocut_timeline::SubtitleStyle::Default
                        | kumocut_timeline::SubtitleStyle::Punch
                )));
        let scrim_frac = if is_vertical { 0.30_f64 } else { 0.24_f64 };
        let scrim_y0 = fh as f64 * (1.0 - scrim_frac);
        let scrim_span = (fh as f64 * scrim_frac).max(1.0);

        let mut sum = 0.0_f64;
        let mut bright_px = 0_usize;
        let mut count = 0_usize;
        for y in y_start..y_end {
            let scrim_att = if has_bottom_scrim && (y as f64) >= scrim_y0 {
                let t = ((y as f64 - scrim_y0) / scrim_span).clamp(0.0, 1.0);
                let alpha = if is_vertical {
                    (115.0 * t.powf(1.20)) / 255.0
                } else {
                    (120.0 * t.powf(1.22)) / 255.0
                };
                1.0 - alpha.clamp(0.0, 0.9)
            } else {
                1.0
            };
            for x in x_start..x_end {
                let off = ((y * fw + x) * 3) as usize;
                let luma = (0.2126 * rgb[off] as f64
                    + 0.7152 * rgb[off + 1] as f64
                    + 0.0722 * rgb[off + 2] as f64)
                    * scrim_att;
                sum += luma;
                if luma >= 200.0 {
                    bright_px += 1;
                }
                count += 1;
            }
        }
        let mean_luma = if count > 0 { sum / count as f64 } else { 0.0 };
        let bright_ratio = if count > 0 {
            bright_px as f64 / count as f64
        } else {
            0.0
        };
        let legibility = if mean_luma >= 195.0 || bright_ratio >= 0.55 {
            high_glare_count += 1;
            bright_count += 1;
            "high_glare"
        } else if mean_luma >= 165.0 || bright_ratio >= 0.35 {
            bright_count += 1;
            "bright_background"
        } else {
            "crisp"
        };
        if mean_luma > max_roi_luma {
            max_roi_luma = mean_luma;
        }
        samples.push(SubtitleContrastSample {
            subtitle_id: sub.id.clone(),
            time_sec: round2(mid_t),
            text_preview: sub.text.replace("**", "").chars().take(24).collect(),
            position: pos_name.to_string(),
            roi_mean_luma: round2(mean_luma),
            bright_pixel_ratio: round3(bright_ratio),
            legibility: legibility.to_string(),
        });
    }

    let recommended_scrim = bright_count > 0 || high_glare_count > 0;
    Ok(SubtitleReadabilityReport {
        sampled_count: samples.len(),
        bright_count,
        high_glare_count,
        max_roi_luma: round2(max_roi_luma),
        recommended_scrim,
        vertical_safe_zone_warnings,
        samples,
    })
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PacingRiskZone {
    pub start_sec: f64,
    pub end_sec: f64,
    pub duration_sec: f64,
    pub clip_id: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RetentionPacingReport {
    pub total_duration_sec: f64,
    pub clip_count: usize,
    pub avg_shot_len_sec: f64,
    pub min_shot_len_sec: f64,
    pub max_shot_len_sec: f64,
    pub cuts_per_min: f64,
    pub hook_ready: bool,
    pub hook_notes: Vec<String>,
    pub dynamic_clip_ratio: f64,
    pub sfx_coverage_ratio: f64,
    pub jl_cut_ratio: f64,
    pub retention_score_0_100: u32,
    pub drop_off_risks: Vec<PacingRiskZone>,
}

/// Evaluates creator-retention pacing: 3-second hook strength, average shot length,
/// cuts/min, static-hold drop-off risk zones, motion ratio, SFX cut coverage & J/L-cut flow.
pub fn audit_retention_pacing(
    project: &TimelineProject,
    max_static_hold_sec: f64,
) -> RetentionPacingReport {
    let max_hold = max_static_hold_sec.clamp(2.0, 12.0);
    let clips = project.inspect().video_clips;
    let total_dur = project.total_duration_sec().max(0.0);
    if clips.is_empty() || total_dur <= 0.05 {
        return RetentionPacingReport {
            total_duration_sec: round2(total_dur),
            clip_count: 0,
            avg_shot_len_sec: 0.0,
            min_shot_len_sec: 0.0,
            max_shot_len_sec: 0.0,
            cuts_per_min: 0.0,
            hook_ready: false,
            hook_notes: vec!["timeline has no video clips".to_string()],
            dynamic_clip_ratio: 0.0,
            sfx_coverage_ratio: 0.0,
            jl_cut_ratio: 0.0,
            retention_score_0_100: 0,
            drop_off_risks: Vec::new(),
        };
    }

    let first_cut = clips[0].timeline_end_sec;
    let has_opening_cut = first_cut <= 3.8;
    let has_opening_card = project.vector_overlays.iter().any(|v| v.start_sec <= 1.5);
    let has_immediate_speech = project.subtitle_track.iter().any(|s| s.start_sec <= 1.0);
    let has_opening_audio_hit = project.sfx_track.iter().any(|s| s.at_sec <= 1.5)
        || project.bgm_track.iter().any(|b| b.start_sec <= 0.5);
    let hook_ready =
        has_opening_cut || has_opening_card || has_immediate_speech || has_opening_audio_hit;
    let mut hook_notes = Vec::new();
    if has_opening_cut {
        hook_notes.push(format!("opening cut at {first_cut:.2}s"));
    }
    if has_opening_card {
        hook_notes.push("opening graphic card <= 1.5s".to_string());
    }
    if has_immediate_speech {
        hook_notes.push("immediate speech/subtitle <= 1.0s".to_string());
    }
    if has_opening_audio_hit {
        hook_notes.push("opening SFX/BGM cue".to_string());
    }
    if !hook_ready {
        hook_notes.push("no visual cut, card, speech, or audio cue inside opening 3s".to_string());
    }

    let mut sum_dur = 0.0_f64;
    let mut min_dur = f64::INFINITY;
    let mut max_dur = 0.0_f64;
    let mut dynamic_clips = 0_usize;
    let mut jl_clips = 0_usize;
    let mut drop_off_risks = Vec::new();

    for (i, span) in clips.iter().enumerate() {
        let dur = (span.timeline_end_sec - span.timeline_start_sec).max(0.0);
        sum_dur += dur;
        min_dur = min_dur.min(dur);
        max_dur = max_dur.max(dur);
        let raw = project.video_track.get(i);
        let is_dynamic = raw.is_some_and(|c| {
            c.motion != ClipMotion::None
                || c.keyframes.iter().any(|k| {
                    matches!(
                        k.property,
                        KeyframeProperty::Scale | KeyframeProperty::CropX
                    )
                })
                || c.has_speed_ramp()
        }) || project.vector_overlays.iter().any(|v| {
            v.start_sec > span.timeline_start_sec + 0.5 && v.start_sec < span.timeline_end_sec - 0.5
        });
        if is_dynamic {
            dynamic_clips += 1;
        }
        if raw.is_some_and(|c| c.audio_lead_sec > 0.01 || c.audio_lag_sec > 0.01) {
            jl_clips += 1;
        }
        if !is_dynamic && dur > max_hold {
            drop_off_risks.push(PacingRiskZone {
                start_sec: round2(span.timeline_start_sec),
                end_sec: round2(span.timeline_end_sec),
                duration_sec: round2(dur),
                clip_id: span.id.clone(),
                reason: format!(
                    "static hold {dur:.1}s (> {max_hold:.1}s) without motion, zoom keyframe, or pattern interrupt"
                ),
            });
        }
    }

    let n = clips.len();
    let avg_shot_len = sum_dur / n as f64;
    let internal_cuts = n.saturating_sub(1);
    let cuts_per_min = (internal_cuts as f64) * 60.0 / total_dur.max(0.1);
    let dynamic_clip_ratio = dynamic_clips as f64 / n as f64;
    let jl_cut_ratio = jl_clips as f64 / n as f64;
    let sfx_covered = (1..n)
        .filter(|&i| {
            let cut_t = clips[i].timeline_start_sec;
            project
                .sfx_track
                .iter()
                .any(|s| (s.at_sec - cut_t).abs() <= 0.75)
        })
        .count();
    let sfx_coverage_ratio = if internal_cuts > 0 {
        (sfx_covered as f64 / internal_cuts as f64).min(1.0)
    } else {
        0.0
    };

    let mut score: i32 = 100;
    if !hook_ready {
        score -= 15;
    }
    score -= ((drop_off_risks.len() as i32) * 12).min(48);
    if avg_shot_len > 8.0 && dynamic_clip_ratio < 0.5 {
        score -= 10;
    }
    if n >= 3 && sfx_coverage_ratio == 0.0 && jl_cut_ratio == 0.0 {
        score -= 8;
    }

    RetentionPacingReport {
        total_duration_sec: round2(total_dur),
        clip_count: n,
        avg_shot_len_sec: round2(avg_shot_len),
        min_shot_len_sec: round2(min_dur),
        max_shot_len_sec: round2(max_dur),
        cuts_per_min: round2(cuts_per_min),
        hook_ready,
        hook_notes,
        dynamic_clip_ratio: round2(dynamic_clip_ratio),
        sfx_coverage_ratio: round2(sfx_coverage_ratio),
        jl_cut_ratio: round2(jl_cut_ratio),
        retention_score_0_100: score.clamp(0, 100) as u32,
        drop_off_risks,
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AudioMixBalanceReport {
    pub target_lufs: f64,
    pub has_voiceover: bool,
    pub has_bgm: bool,
    pub has_unmuted_camera_audio: bool,
    pub vo_polish_ratio: f64,
    pub bgm_ducked: bool,
    pub original_audio_ducked: bool,
    pub vo_to_bgm_headroom_db: Option<f64>,
    pub max_sfx_db: Option<f64>,
    pub integrated_lufs: Option<f64>,
    pub true_peak_dbtp: Option<f64>,
    pub mix_score_0_100: u32,
    pub warnings: Vec<String>,
    pub suggestions: Vec<String>,
}

fn parse_ebur128_summary(stderr: &str) -> (Option<f64>, Option<f64>) {
    let Some(sum_idx) = stderr.rfind("Summary:") else {
        return (None, None);
    };
    let tail = &stderr[sum_idx..];
    let mut integrated = None;
    let mut true_peak = None;
    for line in tail.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("I:") {
            integrated = parse_db_token(rest.trim());
        } else if let Some(rest) = trimmed.strip_prefix("Peak:") {
            true_peak = parse_db_token(rest.trim());
        }
    }
    (integrated, true_peak)
}

/// Audits speech/BGM/SFX gain staging, sidechain ducking, voice polish, ambience attenuation,
/// and optional rendered-file EBU R128 integrated LUFS & true peak (dBTP).
pub fn audit_audio_mix_balance(
    project: &TimelineProject,
    rendered_media: Option<&Path>,
    genre: Option<crate::director::DirectorGenre>,
) -> Result<AudioMixBalanceReport, RenderError> {
    let target_lufs = genre.map(|g| g.default_target_lufs()).unwrap_or(-16.0);
    let vo_beds: Vec<_> = project
        .audio_beds
        .iter()
        .filter(|b| b.kind == AudioBedKind::Voiceover)
        .collect();
    let has_voiceover = !vo_beds.is_empty();
    let vo_polish_ratio = if vo_beds.is_empty() {
        1.0
    } else {
        let polished = vo_beds.iter().filter(|b| b.voice_polish).count();
        round2(polished as f64 / vo_beds.len() as f64)
    };
    let has_bgm = !project.bgm_track.is_empty();
    let unmuted_clips: Vec<_> = project
        .video_track
        .iter()
        .filter(|c| !c.mute && c.volume > 0.05)
        .collect();
    let has_unmuted_camera_audio = !unmuted_clips.is_empty();
    let bgm_ducked = has_bgm && !project.ducking.is_empty();
    let original_audio_ducked = project.original_duck_db.is_some_and(|d| d <= -3.0)
        || (has_unmuted_camera_audio
            && unmuted_clips.iter().all(|c| {
                c.keyframes
                    .iter()
                    .any(|k| k.property == KeyframeProperty::VolumeDb && k.value <= -3.0)
            }));

    let vo_to_bgm_headroom_db = if has_bgm && (has_voiceover || has_unmuted_camera_audio) {
        let speech_db = if has_voiceover {
            vo_beds
                .iter()
                .map(|b| b.volume_db as f64)
                .fold(f64::INFINITY, f64::min)
        } else {
            let max_vol = unmuted_clips
                .iter()
                .map(|c| c.volume as f64)
                .fold(0.05_f64, f64::max);
            20.0 * max_vol.log10()
        };
        let max_bgm_db = project
            .bgm_track
            .iter()
            .map(|b| b.volume_db as f64)
            .fold(f64::NEG_INFINITY, f64::max);
        let duck_extra = if bgm_ducked {
            project
                .ducking
                .iter()
                .map(|d| (d.duck_depth_db as f64).abs())
                .fold(0.0_f64, f64::max)
        } else {
            0.0
        };
        Some(round2(speech_db - (max_bgm_db - duck_extra)))
    } else {
        None
    };

    let max_sfx_db = project
        .sfx_track
        .iter()
        .map(|s| s.volume_db as f64)
        .reduce(f64::max)
        .map(round2);

    let (integrated_lufs, true_peak_dbtp) = if let Some(media) = rendered_media {
        ensure_ffmpeg()?;
        if !media.exists() {
            return Err(RenderError::Probe(format!(
                "rendered media file does not exist: {}",
                media.display()
            )));
        }
        let out = run_command(
            "ffmpeg",
            &[
                "-nostats".to_string(),
                "-i".to_string(),
                media.to_string_lossy().to_string(),
                "-af".to_string(),
                "ebur128=peak=true".to_string(),
                "-vn".to_string(),
                "-f".to_string(),
                "null".to_string(),
                "-".to_string(),
            ],
        )?;
        let stderr = String::from_utf8_lossy(&out.stderr);
        let (il, tp) = parse_ebur128_summary(&stderr);
        (il.map(round2), tp.map(round2))
    } else {
        (None, None)
    };

    let mut score: i32 = 100;
    let mut warnings = Vec::new();
    let mut suggestions = Vec::new();

    if has_bgm && (has_voiceover || has_unmuted_camera_audio) && !bgm_ducked {
        score -= 18;
        warnings.push("BGM is not sidechain-ducked under speech/dialogue".to_string());
        suggestions.push("Add sidechain ducking on BGM under dialogue/voiceover".to_string());
    }
    if let Some(h) = vo_to_bgm_headroom_db
        && h < 12.0
    {
        score -= 15;
        warnings.push(format!(
            "Speech-to-BGM headroom is tight ({h:.1} dB < 12.0 dB)"
        ));
        suggestions.push(
            "Lower BGM volume_db or deepen duck_depth_db for >= 14 dB speech separation"
                .to_string(),
        );
    }
    if has_voiceover && has_unmuted_camera_audio && !original_audio_ducked {
        score -= 14;
        warnings.push("Unmuted camera ambience is not ducked beneath voiceover".to_string());
        suggestions.push(
            "Enable original_duck_db or run timeline duck-ambience so camera ambience doesn't mask voiceover"
                .to_string(),
        );
    }
    if has_voiceover && vo_polish_ratio < 1.0 {
        score -= 8;
        warnings.push(format!(
            "Only {:.0}% of voiceover beds have voice_polish enabled",
            vo_polish_ratio * 100.0
        ));
        suggestions.push("Enable voice_polish on voiceover audio beds".to_string());
    }
    if let Some(sfx_db) = max_sfx_db
        && sfx_db > -4.0
    {
        score -= 10;
        warnings.push(format!("Hot SFX level detected ({sfx_db:.1} dB > -4.0 dB)"));
        suggestions
            .push("Attenuate hot SFX clips below -6 dB to preserve voice headroom".to_string());
    }
    if let Some(tp) = true_peak_dbtp
        && tp > -1.0
    {
        score -= 12;
        warnings.push(format!("True peak exceeds -1.0 dBTP ({tp:.2} dBTP)"));
        suggestions
            .push("Re-render with loudnorm target_lufs to keep true peak <= -1.0 dBTP".to_string());
    }
    if let Some(il) = integrated_lufs
        && (il - target_lufs).abs() > 2.5
    {
        score -= 10;
        warnings.push(format!(
            "Integrated loudness {il:.1} LUFS deviates from target {target_lufs:.1} LUFS"
        ));
        suggestions.push("Render with --target-lufs matching genre standard".to_string());
    }

    Ok(AudioMixBalanceReport {
        target_lufs,
        has_voiceover,
        has_bgm,
        has_unmuted_camera_audio,
        vo_polish_ratio,
        bgm_ducked,
        original_audio_ducked,
        vo_to_bgm_headroom_db,
        max_sfx_db,
        integrated_lufs,
        true_peak_dbtp,
        mix_score_0_100: score.clamp(0, 100) as u32,
        warnings,
        suggestions,
    })
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StoryCoherenceMismatch {
    pub time_sec: f64,
    pub clause_text: String,
    pub expected_concepts: Vec<String>,
    pub actual_source: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StoryCoherenceReport {
    pub clauses_total: usize,
    pub clauses_with_visual_cue: usize,
    pub matched_clauses: usize,
    pub semantic_alignment_ratio: f64,
    pub distinct_sources_used: usize,
    pub unused_candidate_sources: Vec<String>,
    pub story_score_0_100: u32,
    pub mismatches: Vec<StoryCoherenceMismatch>,
}

/// Audits whether video clips match the visual concepts mentioned in overlapping VO/subtitle clauses
/// (or markers when no subtitles exist) and detects unused candidate media files.
pub fn audit_story_coherence(
    project: &TimelineProject,
    candidate_paths: &[PathBuf],
) -> StoryCoherenceReport {
    let mut clauses: Vec<(f64, f64, String)> = Vec::new();
    if !project.subtitle_track.is_empty() {
        for sub in &project.subtitle_track {
            clauses.extend(crate::broll::split_text_into_semantic_clauses(
                &sub.text,
                sub.start_sec,
                sub.end_sec,
            ));
        }
    } else if !project.markers.is_empty() {
        let total = project.total_duration_sec().max(0.5);
        for (i, mk) in project.markers.iter().enumerate() {
            let st = mk.time_sec;
            let en = project
                .markers
                .get(i + 1)
                .map(|m| m.time_sec)
                .unwrap_or(total)
                .max(st + 0.25);
            clauses.extend(crate::broll::split_text_into_semantic_clauses(
                &mk.label, st, en,
            ));
        }
    }

    let clips = project.inspect().video_clips;
    let used_sources_full: HashSet<String> = clips.iter().map(|c| c.source.clone()).collect();
    let used_stems: HashSet<String> = clips
        .iter()
        .map(|c| {
            Path::new(&c.source)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or(&c.source)
                .to_lowercase()
        })
        .collect();
    let mut unused_candidate_sources = Vec::new();
    for cp in candidate_paths {
        let fname = cp
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_string();
        if !fname.is_empty() && !used_stems.contains(&fname.to_lowercase()) {
            unused_candidate_sources.push(fname);
        }
    }

    let mut clauses_with_visual_cue = 0_usize;
    let mut matched_clauses = 0_usize;
    let mut mismatches = Vec::new();
    for (s, e, text) in &clauses {
        let expected: Vec<String> = crate::broll::extract_bilingual_terms(text)
            .into_iter()
            .filter(|t| t.starts_with("concept_"))
            .collect();
        if expected.is_empty() {
            continue;
        }
        clauses_with_visual_cue += 1;
        let mid_t = (s + e) * 0.5;
        let active_clip = clips
            .iter()
            .find(|c| mid_t >= c.timeline_start_sec && mid_t <= c.timeline_end_sec)
            .or_else(|| {
                clips.iter().min_by(|a, b| {
                    let da = ((a.timeline_start_sec + a.timeline_end_sec) * 0.5 - mid_t).abs();
                    let db = ((b.timeline_start_sec + b.timeline_end_sec) * 0.5 - mid_t).abs();
                    da.total_cmp(&db)
                })
            });
        let (actual_name, clip_concepts): (String, HashSet<String>) = if let Some(c) = active_clip {
            let stem = Path::new(&c.source)
                .file_stem()
                .and_then(|st| st.to_str())
                .unwrap_or("");
            let fname = Path::new(&c.source)
                .file_name()
                .and_then(|st| st.to_str())
                .unwrap_or(&c.source)
                .to_string();
            let cs = crate::broll::extract_bilingual_terms(stem)
                .into_iter()
                .filter(|t| t.starts_with("concept_"))
                .collect();
            (fname, cs)
        } else {
            ("none".to_string(), HashSet::new())
        };
        if expected.iter().any(|ex| clip_concepts.contains(ex)) {
            matched_clauses += 1;
        } else {
            mismatches.push(StoryCoherenceMismatch {
                time_sec: round2(*s),
                clause_text: text.clone(),
                expected_concepts: expected,
                actual_source: actual_name,
            });
        }
    }

    let semantic_alignment_ratio = if clauses_with_visual_cue == 0 {
        1.0
    } else {
        matched_clauses as f64 / clauses_with_visual_cue as f64
    };
    let penalty = (unused_candidate_sources.len() as i32 * 8).min(20);
    let base_score = if clauses_with_visual_cue == 0 {
        100
    } else {
        (semantic_alignment_ratio * 100.0).round() as i32
    };
    StoryCoherenceReport {
        clauses_total: clauses.len(),
        clauses_with_visual_cue,
        matched_clauses,
        semantic_alignment_ratio: round2(semantic_alignment_ratio),
        distinct_sources_used: used_sources_full.len(),
        unused_candidate_sources,
        story_score_0_100: (base_score - penalty).clamp(0, 100) as u32,
        mismatches,
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VisualOverlayIssue {
    pub overlay_id: String,
    pub kind: String,
    pub code: String,
    pub time_sec: f64,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VisualOverlayAuditReport {
    pub overlays_total: usize,
    pub cross_cut_cards: usize,
    pub chapter_cut_drifts: usize,
    pub max_simultaneous_editorial_cards: usize,
    pub out_of_bounds_count: usize,
    pub overlay_score_0_100: u32,
    pub issues: Vec<VisualOverlayIssue>,
    pub suggestions: Vec<String>,
}

fn editorial_overlay_kind_name(kind: &VectorOverlayKind) -> Option<&'static str> {
    match kind {
        VectorOverlayKind::InfoCard { .. } => Some("info_card"),
        VectorOverlayKind::LowerThird { .. } => Some("lower_third"),
        VectorOverlayKind::StatCallout { .. } => Some("stat_callout"),
        VectorOverlayKind::QuoteCard { .. } => Some("quote_card"),
        VectorOverlayKind::LocationStamp { .. } => Some("location_stamp"),
        VectorOverlayKind::CompareLabel { .. } => Some("compare_label"),
        VectorOverlayKind::CalloutPointer { .. } => Some("callout_pointer"),
        VectorOverlayKind::HighlightBox { .. } => Some("highlight_box"),
        VectorOverlayKind::CharacterNameplate { .. } => Some("character_nameplate"),
        VectorOverlayKind::WeChatPopup { .. } => Some("wechat_popup"),
        _ => None,
    }
}

/// Audits visual overlay timing hygiene: out-of-bounds spans, editorial cards awkwardly crossing
/// shot cuts, `ChapterBar` step drift relative to source-change cuts, and simultaneous card density.
pub fn audit_visual_overlays(project: &TimelineProject) -> VisualOverlayAuditReport {
    let total_dur = project.total_duration_sec();
    let clips = project.inspect().video_clips;
    let mut diff_cuts: Vec<f64> = Vec::new();
    let mut diff_cut_pairs: Vec<(f64, f64)> = Vec::new();
    for i in 0..clips.len().saturating_sub(1) {
        if clips[i].source != clips[i + 1].source {
            diff_cuts.push(clips[i].timeline_end_sec);
            diff_cut_pairs.push((clips[i].timeline_end_sec, clips[i + 1].timeline_start_sec));
        }
    }

    let mut out_of_bounds_count = 0_usize;
    let mut cross_cut_cards = 0_usize;
    let mut chapter_cut_drifts = 0_usize;
    let mut issues = Vec::new();
    let mut suggestions = Vec::new();
    let mut editorial_spans: Vec<(f64, f64)> = Vec::new();

    for ov in &project.vector_overlays {
        let kind_label = editorial_overlay_kind_name(&ov.kind).unwrap_or(match &ov.kind {
            VectorOverlayKind::ChapterBar { .. } => "chapter_bar",
            VectorOverlayKind::ProgressTracker { .. } => "progress_tracker",
            VectorOverlayKind::HookTitleCard { .. } => "hook_title_card",
            _ => "overlay",
        });

        if ov.end_sec > total_dur + 0.15 || ov.start_sec < -0.05 {
            out_of_bounds_count += 1;
            issues.push(VisualOverlayIssue {
                overlay_id: ov.id.clone(),
                kind: kind_label.to_string(),
                code: "out_of_bounds".to_string(),
                time_sec: round2(ov.start_sec),
                message: format!(
                    "{kind_label} [{:.2}..{:.2}s] exceeds timeline bounds [0..{total_dur:.2}s]",
                    ov.start_sec, ov.end_sec
                ),
            });
        }

        if let Some(ed_name) = editorial_overlay_kind_name(&ov.kind) {
            editorial_spans.push((ov.start_sec, ov.end_sec));
            let crossed = diff_cuts
                .iter()
                .filter(|&&ct| ct > ov.start_sec + 0.25 && ct < ov.end_sec - 0.25)
                .count();
            let has_long_overlap_clip = clips.iter().any(|c| {
                c.timeline_end_sec > ov.start_sec + 0.1
                    && c.timeline_start_sec < ov.end_sec - 0.1
                    && (c.timeline_end_sec - c.timeline_start_sec) >= 2.0
            });
            if crossed >= 1 && (has_long_overlap_clip || crossed >= 2) {
                cross_cut_cards += 1;
                issues.push(VisualOverlayIssue {
                    overlay_id: ov.id.clone(),
                    kind: ed_name.to_string(),
                    code: "cross_cut_card".to_string(),
                    time_sec: round2(ov.start_sec),
                    message: format!(
                        "{ed_name} [{:.2}..{:.2}s] crosses {crossed} source-change cut(s)",
                        ov.start_sec, ov.end_sec
                    ),
                });
            }
        } else if let VectorOverlayKind::ChapterBar { active_index, .. } = &ov.kind
            && *active_index > 0
            && !diff_cut_pairs.is_empty()
        {
            let nearest_dist = diff_cut_pairs
                .iter()
                .map(|&(end_a, start_b)| {
                    (end_a - ov.start_sec)
                        .abs()
                        .min((start_b - ov.start_sec).abs())
                })
                .fold(f64::INFINITY, f64::min);
            if nearest_dist > 0.35 && nearest_dist <= 3.0 {
                chapter_cut_drifts += 1;
                issues.push(VisualOverlayIssue {
                    overlay_id: ov.id.clone(),
                    kind: "chapter_bar".to_string(),
                    code: "chapter_cut_drift".to_string(),
                    time_sec: round2(ov.start_sec),
                    message: format!(
                        "ChapterBar step {active_index} starts at {:.2}s ({nearest_dist:.2}s away from nearest source-change cut)",
                        ov.start_sec
                    ),
                });
            }
        }
    }

    // Sweep simultaneous editorial cards over intervals > 0.25s
    let mut edges: Vec<f64> = Vec::with_capacity(editorial_spans.len() * 2);
    for &(s, e) in &editorial_spans {
        edges.push(s);
        edges.push(e);
    }
    edges.sort_by(|a, b| a.total_cmp(b));
    let mut max_simultaneous_editorial_cards = 0_usize;
    for win in edges.windows(2) {
        let a = win[0];
        let b = win[1];
        if b - a <= 0.25 {
            continue;
        }
        let mid = (a + b) * 0.5;
        let active = editorial_spans
            .iter()
            .filter(|&&(s, e)| mid >= s && mid <= e)
            .count();
        if active > max_simultaneous_editorial_cards {
            max_simultaneous_editorial_cards = active;
        }
    }
    if max_simultaneous_editorial_cards >= 3 {
        issues.push(VisualOverlayIssue {
            overlay_id: "density".to_string(),
            kind: "editorial_cards".to_string(),
            code: "density_overload".to_string(),
            time_sec: 0.0,
            message: format!(
                "{max_simultaneous_editorial_cards} editorial cards appear simultaneously (> 2 max)"
            ),
        });
    }

    let mut penalty = 0_i32;
    penalty += (out_of_bounds_count as i32) * 15;
    penalty += ((cross_cut_cards as i32) * 12).min(36);
    penalty += ((chapter_cut_drifts as i32) * 10).min(20);
    if max_simultaneous_editorial_cards >= 3 {
        penalty += 10;
    }

    if cross_cut_cards > 0 {
        suggestions.push(
            "Run `timeline snap-overlays` to anchor editorial cards inside single shots."
                .to_string(),
        );
    }
    if chapter_cut_drifts > 0 {
        suggestions.push(
            "Run `timeline chapter-cards` to lock ChapterBar steps to source-change cuts."
                .to_string(),
        );
    }
    if out_of_bounds_count > 0 {
        suggestions.push(
            "Run `timeline auto-fix-gate` to clamp out-of-bounds overlays to timeline end."
                .to_string(),
        );
    }
    if max_simultaneous_editorial_cards >= 3 {
        suggestions.push(
            "Stagger overlapping editorial cards so at most 2 appear simultaneously.".to_string(),
        );
    }

    VisualOverlayAuditReport {
        overlays_total: project.vector_overlays.len(),
        cross_cut_cards,
        chapter_cut_drifts,
        max_simultaneous_editorial_cards,
        out_of_bounds_count,
        overlay_score_0_100: (100 - penalty).clamp(0, 100) as u32,
        issues,
        suggestions,
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AudioContinuityIssue {
    pub item_id: String,
    pub code: String,
    pub time_sec: f64,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AudioContinuityReport {
    pub clips_checked: usize,
    pub bgm_tracks_checked: usize,
    pub vo_beds_checked: usize,
    pub clip_gain_jumps: usize,
    pub bgm_fade_issues: usize,
    pub vo_overlaps: usize,
    pub continuity_score_0_100: u32,
    pub issues: Vec<AudioContinuityIssue>,
    pub suggestions: Vec<String>,
}

/// Audits timeline audio transition continuity: adjacent unmuted V1 clip gain jumps (>8 dB),
/// abrupt BGM fades or early BGM cutoffs, overlapping voiceover beds, and unmanaged camera audio
/// under voiceover.
pub fn audit_audio_continuity(project: &TimelineProject) -> AudioContinuityReport {
    let total_dur = project.total_duration_sec();
    let insp_clips = project.inspect().video_clips;
    let clips_checked = project.video_track.len();
    let bgm_tracks_checked = project.bgm_track.len();

    let mut clip_gain_jumps = 0_usize;
    let mut bgm_fade_issues = 0_usize;
    let mut vo_overlaps = 0_usize;
    let mut issues = Vec::new();
    let mut suggestions = Vec::new();

    // 1. Adjacent unmuted V1 clip gain jumps (> 8 dB) without transition or L-cut overlap
    for i in 0..project.video_track.len().saturating_sub(1) {
        let a = &project.video_track[i];
        let b = &project.video_track[i + 1];
        if a.mute || b.mute || a.volume <= 0.01 || b.volume <= 0.01 {
            continue;
        }
        let has_tr = project.transitions.iter().any(|t| t.after_clip_index == i);
        if has_tr || a.audio_lag_sec.abs() >= 0.05 || b.audio_lead_sec.abs() >= 0.05 {
            continue;
        }
        let jump_db = (20.0 * ((b.volume as f64) / (a.volume as f64)).log10()).abs();
        if jump_db > 8.0 {
            let cut_t = insp_clips.get(i).map(|c| c.timeline_end_sec).unwrap_or(0.0);
            clip_gain_jumps += 1;
            issues.push(AudioContinuityIssue {
                item_id: a.id.clone(),
                code: "clip_gain_jump".to_string(),
                time_sec: round2(cut_t),
                message: format!(
                    "Gain jump of {jump_db:.1} dB between {} ({:.2}) and {} ({:.2}) with no crossfade",
                    a.id, a.volume, b.id, b.volume
                ),
            });
        }
    }

    // 2. BGM abrupt fade-in/fade-out and early cutoff
    let mut longest_bgm_end = 0.0_f64;
    for bgm in &project.bgm_track {
        let bgm_end = bgm.end_sec.unwrap_or(total_dur);
        if bgm_end > longest_bgm_end {
            longest_bgm_end = bgm_end;
        }
        if bgm.start_sec <= 0.2 && bgm.fade_in_sec < 0.15 {
            bgm_fade_issues += 1;
            issues.push(AudioContinuityIssue {
                item_id: bgm.id.clone(),
                code: "bgm_abrupt_fade".to_string(),
                time_sec: round2(bgm.start_sec),
                message: format!(
                    "BGM '{}' has abrupt fade-in ({:.2}s < 0.15s)",
                    bgm.id, bgm.fade_in_sec
                ),
            });
        }
        if bgm_end >= total_dur - 1.5 && bgm.fade_out_sec < 0.45 {
            bgm_fade_issues += 1;
            issues.push(AudioContinuityIssue {
                item_id: bgm.id.clone(),
                code: "bgm_abrupt_fade".to_string(),
                time_sec: round2(bgm_end),
                message: format!(
                    "BGM '{}' has abrupt closing fade-out ({:.2}s < 0.45s)",
                    bgm.id, bgm.fade_out_sec
                ),
            });
        }
    }
    if bgm_tracks_checked > 0 && total_dur >= 6.0 && longest_bgm_end < total_dur - 2.0 {
        bgm_fade_issues += 1;
        issues.push(AudioContinuityIssue {
            item_id: "bgm_tail".to_string(),
            code: "bgm_early_cutoff".to_string(),
            time_sec: round2(longest_bgm_end),
            message: format!(
                "Longest BGM ends at {longest_bgm_end:.2}s (>2.0s before {total_dur:.2}s timeline end)"
            ),
        });
    }

    // 3. Overlapping Voiceover beds
    let mut vo_spans: Vec<(String, f64, f64)> = project
        .audio_beds
        .iter()
        .filter(|b| b.kind == AudioBedKind::Voiceover)
        .map(|b| (b.id.clone(), b.start_sec, b.end_sec.unwrap_or(total_dur)))
        .collect();
    let vo_beds_checked = vo_spans.len();
    vo_spans.sort_by(|a, b| a.1.total_cmp(&b.1));
    for i in 0..vo_spans.len().saturating_sub(1) {
        if vo_spans[i].2 > vo_spans[i + 1].1 + 0.05 {
            vo_overlaps += 1;
            issues.push(AudioContinuityIssue {
                item_id: vo_spans[i + 1].0.clone(),
                code: "vo_overlap".to_string(),
                time_sec: round2(vo_spans[i + 1].1),
                message: format!(
                    "Voiceover '{}' overlaps '{}' ({:.2}s > {:.2}s)",
                    vo_spans[i + 1].0,
                    vo_spans[i].0,
                    vo_spans[i].2,
                    vo_spans[i + 1].1
                ),
            });
        }
    }

    // 4. Unmanaged unmuted camera ambience under voiceover
    let has_unmuted_cam = project
        .video_track
        .iter()
        .any(|c| !c.mute && c.volume > 0.01);
    let has_cam_duck_kf = project.video_track.iter().any(|c| {
        c.keyframes
            .iter()
            .any(|k| k.property == KeyframeProperty::VolumeDb && k.value <= -3.0)
    });
    let unmanaged_ambience = vo_beds_checked > 0
        && has_unmuted_cam
        && project.original_duck_db.is_none()
        && !has_cam_duck_kf;
    if unmanaged_ambience {
        issues.push(AudioContinuityIssue {
            item_id: "ambience".to_string(),
            code: "unmanaged_ambience".to_string(),
            time_sec: 0.0,
            message: "Unmuted camera audio plays under voiceover with no original_duck_db or VolumeDb keyframes".to_string(),
        });
    }

    let mut penalty = 0_i32;
    penalty += ((clip_gain_jumps as i32) * 10).min(30);
    penalty += ((bgm_fade_issues as i32) * 10).min(30);
    penalty += (vo_overlaps as i32) * 15;
    if unmanaged_ambience {
        penalty += 12;
    }

    if clip_gain_jumps > 0 || unmanaged_ambience {
        suggestions.push(
            "Run `timeline balance-ambience` or `timeline smart-transitions` to smooth camera audio seams."
                .to_string(),
        );
    }
    if bgm_fade_issues > 0 {
        suggestions.push(
            "Run `timeline end-card` to smooth closing BGM fade-out or `audio remix-bgm` to cover the full timeline."
                .to_string(),
        );
    }
    if vo_overlaps > 0 {
        suggestions
            .push("Trim or shift overlapping Voiceover beds so speech stays clean.".to_string());
    }

    AudioContinuityReport {
        clips_checked,
        bgm_tracks_checked,
        vo_beds_checked,
        clip_gain_jumps,
        bgm_fade_issues,
        vo_overlaps,
        continuity_score_0_100: (100 - penalty).clamp(0, 100) as u32,
        issues,
        suggestions,
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClipFramingIssue {
    pub clip_id: String,
    pub code: String,
    pub time_sec: f64,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClipFramingAuditReport {
    pub clips_checked: usize,
    pub edge_intrusion_count: usize,
    pub weak_closing_shot: bool,
    pub off_center_portrait_count: usize,
    pub framing_score_0_100: u32,
    pub issues: Vec<ClipFramingIssue>,
    pub suggestions: Vec<String>,
}

/// Pure read-only framing & closing-shot audit: flags passing-edge motion intrusions,
/// weak/empty closing shots relative to earlier shots, and off-center un-reframed `9:16`
/// landscape `Cover` crops.
pub fn audit_clip_framing(
    project: &TimelineProject,
) -> Result<ClipFramingAuditReport, RenderError> {
    let insp_clips = project.inspect().video_clips;
    let is_portrait = project.canvas.height > project.canvas.width;
    let mut clips_checked = 0_usize;
    let mut edge_intrusion_count = 0_usize;
    let mut off_center_portrait_count = 0_usize;
    let mut issues = Vec::new();
    let mut suggestions = Vec::new();
    let mut clip_energies: Vec<(usize, f64)> = Vec::new();
    let mut clip_motions: Vec<(usize, f64)> = Vec::new();

    for (idx, clip) in project.video_track.iter().enumerate() {
        let p = Path::new(&clip.source);
        if !p.exists() {
            continue;
        }
        let Ok(info) = probe_media(p) else {
            continue;
        };
        if info.duration_sec <= 0.25 {
            continue;
        }
        clips_checked += 1;
        let ts = insp_clips
            .get(idx)
            .map(|c| c.timeline_start_sec)
            .unwrap_or(0.0);

        if let Some((has_intr, center_edge, center_chroma, center_motion)) =
            crate::highlight::probe_clip_edge_intrusion(p, clip.in_sec, clip.out_sec)
        {
            if has_intr {
                edge_intrusion_count += 1;
                issues.push(ClipFramingIssue {
                    clip_id: clip.id.clone(),
                    code: "edge_intrusion".to_string(),
                    time_sec: round2(ts),
                    message: format!(
                        "Clip '{}' shows transient edge-only motion (passing vehicle/object intrusion)",
                        clip.id
                    ),
                });
            }
            clip_energies.push((idx, center_edge + center_chroma * 60.0));
            clip_motions.push((idx, center_motion));
        }

        if is_portrait
            && clip.fit_mode == FitMode::Cover
            && clip.crop_x.abs() < 0.01
            && !clip
                .keyframes
                .iter()
                .any(|k| k.property == KeyframeProperty::CropX)
            && info.width > info.height
        {
            let mid_t = (clip.in_sec + clip.out_sec) * 0.5;
            if let Ok(rgba) = crate::storyboard::extract_scaled_rgba_frame(p, mid_t, 160, 90) {
                let (focal_x, _) = crate::social::estimate_focal_center(&rgba, 160, 90);
                if (focal_x - 0.5).abs() >= 0.20 {
                    off_center_portrait_count += 1;
                    issues.push(ClipFramingIssue {
                        clip_id: clip.id.clone(),
                        code: "off_center_portrait".to_string(),
                        time_sec: round2(ts),
                        message: format!(
                            "Landscape clip '{}' on 9:16 canvas has un-reframed focal_x={focal_x:.2}",
                            clip.id
                        ),
                    });
                }
            }
        }
    }

    let mut weak_closing_shot = false;
    let last_idx = project.video_track.len().saturating_sub(1);
    if project.video_track.len() >= 2
        && clip_energies.len() >= 2
        && let Some(&(_, last_energy)) = clip_energies.iter().find(|&&(i, _)| i == last_idx)
    {
        let prev_vals: Vec<f64> = clip_energies
            .iter()
            .filter(|&&(i, _)| i != last_idx)
            .map(|&(_, e)| e)
            .collect();
        let avg_prev = prev_vals.iter().sum::<f64>() / prev_vals.len().max(1) as f64;
        let last_motion = clip_motions
            .iter()
            .find(|&&(i, _)| i == last_idx)
            .map(|&(_, m)| m)
            .unwrap_or(0.0);
        let prev_motions: Vec<f64> = clip_motions
            .iter()
            .filter(|&&(i, _)| i != last_idx)
            .map(|&(_, m)| m)
            .collect();
        let avg_prev_motion = if prev_motions.is_empty() {
            0.0
        } else {
            prev_motions.iter().sum::<f64>() / prev_motions.len() as f64
        };
        let last_clip = &project.video_track[last_idx];
        let has_cam_motion = last_clip.motion != kumocut_timeline::ClipMotion::None
            || last_clip.keyframes.iter().any(|k| {
                matches!(
                    k.property,
                    KeyframeProperty::Scale | KeyframeProperty::X | KeyframeProperty::Y
                )
            });
        let static_thr = if has_cam_motion { 1.25 } else { 2.2 };
        let static_drop = last_motion < static_thr && avg_prev_motion >= 6.0;
        let raw_weak_closing = last_energy < 14.0
            || (last_energy < 24.0 && avg_prev > 1.0 && last_energy < avg_prev * 0.62)
            || static_drop;
        let dramatic_face_closeup = raw_weak_closing
            && last_energy >= 6.0
            && crate::face::default_face_model_path().exists()
            && Path::new(&last_clip.source).exists()
            && !crate::render::is_still_image_path(&last_clip.source)
            && crate::face::detect_faces_in_clip(
                Path::new(&last_clip.source),
                last_clip.in_sec,
                last_clip.out_sec,
                1.0,
                None,
            )
            .map(|frames| frames.iter().any(|fr| !fr.faces.is_empty()))
            .unwrap_or(false);
        if raw_weak_closing && !dramatic_face_closeup {
            weak_closing_shot = true;
            let ts = insp_clips
                .get(last_idx)
                .map(|c| c.timeline_start_sec)
                .unwrap_or(0.0);
            issues.push(ClipFramingIssue {
                clip_id: last_clip.id.clone(),
                code: "weak_closing_shot".to_string(),
                time_sec: round2(ts),
                message: if static_drop {
                    format!(
                        "Closing clip '{}' is static (motion={last_motion:.2} vs avg {avg_prev_motion:.2})",
                        last_clip.id
                    )
                } else {
                    format!(
                        "Closing clip '{}' has weak visual energy ({last_energy:.1} vs avg {avg_prev:.1})",
                        last_clip.id
                    )
                },
            });
        }
    }

    let penalty = (edge_intrusion_count as i32) * 20
        + if weak_closing_shot { 15 } else { 0 }
        + (off_center_portrait_count as i32) * 10;

    if edge_intrusion_count > 0 {
        suggestions.push(
            "Re-pick cleaner windows via `media select-highlight` or `timeline closing-hero` to avoid passing-edge intrusions."
                .to_string(),
        );
    }
    if weak_closing_shot {
        suggestions.push(
            "Run `timeline closing-hero` to upgrade the closing clip to a richer hero window."
                .to_string(),
        );
    }
    if off_center_portrait_count > 0 {
        suggestions.push(
            "Run `timeline auto-reframe` to center horizontal focal subjects in 9:16 Cover clips."
                .to_string(),
        );
    }

    Ok(ClipFramingAuditReport {
        clips_checked,
        edge_intrusion_count,
        weak_closing_shot,
        off_center_portrait_count,
        framing_score_0_100: (100 - penalty).clamp(0, 100) as u32,
        issues,
        suggestions,
    })
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TransitionHarmonyIssue {
    pub transition_id: String,
    pub after_clip_index: usize,
    pub code: String,
    pub time_sec: f64,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TransitionHarmonyReport {
    pub transitions_checked: usize,
    pub color_clash_count: usize,
    pub duration_issues: usize,
    pub crowded_pairs: usize,
    pub overuse_warning: bool,
    pub harmony_score_0_100: u32,
    pub issues: Vec<TransitionHarmonyIssue>,
    pub suggestions: Vec<String>,
}

/// Pure read-only audit of timeline transition harmony: chromatic/luminance crossfade clashes,
/// overly long transitions, crowded adjacent transition pairs (< 1.4s apart), and transition overuse.
pub fn audit_transition_harmony(
    project: &TimelineProject,
) -> Result<TransitionHarmonyReport, RenderError> {
    let insp = project.inspect().video_clips;
    let mut trs = project.transitions.clone();
    trs.sort_by_key(|t| t.after_clip_index);

    let transitions_checked = trs.len();
    let mut color_clash_count = 0_usize;
    let mut duration_issues = 0_usize;
    let mut crowded_pairs = 0_usize;
    let mut issues = Vec::new();
    let mut suggestions = Vec::new();
    let mut prev_cut_t: Option<f64> = None;

    for tr in &trs {
        let idx = tr.after_clip_index;
        let cut_t = insp.get(idx).map(|c| c.timeline_end_sec).unwrap_or(0.0);
        if idx + 1 < project.video_track.len() {
            let ca = &project.video_track[idx];
            let cb = &project.video_track[idx + 1];
            let min_dur = ca.duration_sec().min(cb.duration_sec()).max(0.1);
            if tr.kind == TransitionKind::Crossfade
                && crate::social::is_chromatic_transition_clash(ca, cb)
            {
                color_clash_count += 1;
                issues.push(TransitionHarmonyIssue {
                    transition_id: tr.id.clone(),
                    after_clip_index: idx,
                    code: "crossfade_color_clash".to_string(),
                    time_sec: round2(cut_t),
                    message: format!(
                        "Crossfade '{}' crosses clashing color/luma palettes between {} and {}",
                        tr.id, ca.id, cb.id
                    ),
                });
            }
            if tr.duration_sec > 1.2 || tr.duration_sec > 0.35 * min_dur {
                duration_issues += 1;
                issues.push(TransitionHarmonyIssue {
                    transition_id: tr.id.clone(),
                    after_clip_index: idx,
                    code: "transition_too_long".to_string(),
                    time_sec: round2(cut_t),
                    message: format!(
                        "Transition '{}' duration ({:.2}s) exceeds safe threshold for min clip ({min_dur:.2}s)",
                        tr.id, tr.duration_sec
                    ),
                });
            }
        }
        if let Some(prev_t) = prev_cut_t
            && (cut_t - prev_t).abs() < 1.4
        {
            crowded_pairs += 1;
            issues.push(TransitionHarmonyIssue {
                transition_id: tr.id.clone(),
                after_clip_index: idx,
                code: "adjacent_transitions_crowded".to_string(),
                time_sec: round2(cut_t),
                message: format!(
                    "Transition '{}' sits only {:.2}s after previous transition (< 1.4s)",
                    tr.id,
                    (cut_t - prev_t).abs()
                ),
            });
        }
        prev_cut_t = Some(cut_t);
    }

    let overuse_warning =
        project.video_track.len() >= 4 && trs.len() * 100 > (project.video_track.len() - 1) * 75;
    if overuse_warning {
        issues.push(TransitionHarmonyIssue {
            transition_id: "transitions_density".to_string(),
            after_clip_index: 0,
            code: "transition_overuse".to_string(),
            time_sec: 0.0,
            message: format!(
                "{} transitions across {} cuts exceeds 75% restraint cap",
                trs.len(),
                project.video_track.len() - 1
            ),
        });
    }

    let penalty = (color_clash_count as i32) * 20
        + (duration_issues as i32) * 15
        + (crowded_pairs as i32) * 12
        + if overuse_warning { 15 } else { 0 };
    if color_clash_count > 0 {
        suggestions.push(
            "Run `timeline rebalance-transitions` to upgrade clashing crossfades to clean BurnBlack dips."
                .to_string(),
        );
    }
    if duration_issues > 0 || crowded_pairs > 0 || overuse_warning {
        suggestions.push(
            "Run `timeline rebalance-transitions` to clamp long dissolves and trim redundant transitions."
                .to_string(),
        );
    }

    Ok(TransitionHarmonyReport {
        transitions_checked,
        color_clash_count,
        duration_issues,
        crowded_pairs,
        overuse_warning,
        harmony_score_0_100: (100 - penalty).clamp(0, 100) as u32,
        issues,
        suggestions,
    })
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VisualPacingIssue {
    pub clip_id: String,
    pub code: String,
    pub time_sec: f64,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VisualPacingAuditReport {
    pub cuts_checked: usize,
    pub jump_cut_count: usize,
    pub flash_clip_count: usize,
    pub abrupt_outro: bool,
    pub avg_visual_change_0_255: f64,
    pub visual_pacing_score_0_100: u32,
    pub issues: Vec<VisualPacingIssue>,
    pub suggestions: Vec<String>,
}

/// Pure read-only audit of visual cut pacing: detects sub-0.65s flash clips, same-source
/// near-identical visual jump cuts (without transition), and abrupt VO-to-end cuts lacking
/// breathing hold or closing `FadeOut`.
pub fn audit_visual_pacing(
    project: &TimelineProject,
) -> Result<VisualPacingAuditReport, RenderError> {
    let insp = project.inspect().video_clips;
    let total_dur = project.total_duration_sec();
    let mut cuts_checked = 0_usize;
    let mut jump_cut_count = 0_usize;
    let mut flash_clip_count = 0_usize;
    let mut diff_sum = 0.0_f64;
    let mut diff_cnt = 0_usize;
    let mut issues = Vec::new();
    let mut suggestions = Vec::new();

    if project.video_track.len() <= 8 {
        for (i, clip) in project.video_track.iter().enumerate() {
            let eff_dur = (clip.out_sec - clip.in_sec) / clip.effective_speed().max(0.1);
            if eff_dur < 0.65 {
                let ts = insp.get(i).map(|c| c.timeline_start_sec).unwrap_or(0.0);
                flash_clip_count += 1;
                issues.push(VisualPacingIssue {
                    clip_id: clip.id.clone(),
                    code: "flash_clip".to_string(),
                    time_sec: round2(ts),
                    message: format!(
                        "Clip '{}' duration ({eff_dur:.2}s < 0.65s) is too brief for visual comprehension",
                        clip.id
                    ),
                });
            }
        }
    }

    let boundary_scale = |clip: &kumocut_timeline::VideoClip, at_end: bool| -> f64 {
        let target_t = if at_end { clip.duration_sec() } else { 0.0 };
        clip.keyframes
            .iter()
            .filter(|k| k.property == KeyframeProperty::Scale)
            .min_by(|x, y| {
                (x.time_sec - target_t)
                    .abs()
                    .total_cmp(&(y.time_sec - target_t).abs())
            })
            .map(|k| k.value)
            .unwrap_or(1.0)
    };
    for i in 0..project.video_track.len().saturating_sub(1) {
        let a = &project.video_track[i];
        let b = &project.video_track[i + 1];
        let pa = Path::new(&a.source);
        let pb = Path::new(&b.source);
        if !pa.exists() || !pb.exists() {
            continue;
        }
        cuts_checked += 1;
        let ta = (a.out_sec - 0.12).max(a.in_sec);
        let tb = (b.in_sec + 0.12).min(b.out_sec);
        if let Ok(sim) = crate::highlight::compare_media_shots(pa, ta, pb, tb) {
            diff_sum += sim.mean_rgb_diff;
            diff_cnt += 1;
            let has_tr = project.transitions.iter().any(|t| t.after_clip_index == i);
            let has_punch_in = (boundary_scale(a, true) - boundary_scale(b, false)).abs() >= 0.08;
            if sim.mean_rgb_diff < 14.0 && a.source == b.source && !has_tr && !has_punch_in {
                let cut_t = insp.get(i).map(|c| c.timeline_end_sec).unwrap_or(0.0);
                jump_cut_count += 1;
                issues.push(VisualPacingIssue {
                    clip_id: a.id.clone(),
                    code: "visual_jump_cut".to_string(),
                    time_sec: round2(cut_t),
                    message: format!(
                        "Same-source cut {} -> {} has low visual delta ({:.1} < 14.0) with no transition",
                        a.id, b.id, sim.mean_rgb_diff
                    ),
                });
            }
        }
    }

    let mut abrupt_outro = false;
    let has_vo = project
        .audio_beds
        .iter()
        .any(|b| b.kind == AudioBedKind::Voiceover);
    if project.video_track.len() >= 2 && total_dur >= 6.0 && has_vo {
        let last_sub_end = project
            .subtitle_track
            .iter()
            .map(|s| s.end_sec)
            .fold(0.0_f64, f64::max);
        let has_closing_fade = project.effects.iter().any(|fx| {
            matches!(
                fx.kind,
                kumocut_timeline::EffectKind::FadeOut { duration_sec }
                    if duration_sec >= 0.5 && fx.start_sec + duration_sec >= total_dur - 0.35
            )
        });
        if (last_sub_end > 0.0 && total_dur - last_sub_end < 0.8) || !has_closing_fade {
            abrupt_outro = true;
            let last_id = project
                .video_track
                .last()
                .map(|c| c.id.clone())
                .unwrap_or_else(|| "end".to_string());
            issues.push(VisualPacingIssue {
                clip_id: last_id,
                code: "abrupt_outro".to_string(),
                time_sec: round2(total_dur),
                message: format!(
                    "Outro ends abruptly (tail_after_sub={:.2}s, closing_fade={has_closing_fade})",
                    if last_sub_end > 0.0 {
                        (total_dur - last_sub_end).max(0.0)
                    } else {
                        total_dur
                    }
                ),
            });
        }
    }

    let avg_visual_change_0_255 = if diff_cnt > 0 {
        round2(diff_sum / diff_cnt as f64)
    } else {
        0.0
    };
    let penalty = (jump_cut_count as i32) * 20
        + (flash_clip_count as i32) * 15
        + if abrupt_outro { 15 } else { 0 };
    if jump_cut_count > 0 {
        suggestions.push(
            "Add a punch-in crop, transition, or alternate B-roll angle across near-identical jump cuts."
                .to_string(),
        );
    }
    if flash_clip_count > 0 {
        suggestions
            .push("Extend or fold sub-0.65s flash clips into neighboring shots.".to_string());
    }
    if abrupt_outro {
        suggestions.push(
            "Run `timeline outro-hold` to append a breathing hold and smooth closing FadeOut."
                .to_string(),
        );
    }

    Ok(VisualPacingAuditReport {
        cuts_checked,
        jump_cut_count,
        flash_clip_count,
        abrupt_outro,
        avg_visual_change_0_255,
        visual_pacing_score_0_100: (100 - penalty).clamp(0, 100) as u32,
        issues,
        suggestions,
    })
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShotBoundaryIssue {
    pub clip_id: String,
    pub code: String,
    pub cut_source_sec: f64,
    pub offset_from_edge_sec: f64,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShotBoundaryAuditReport {
    pub clips_checked: usize,
    pub internal_cuts_total: usize,
    pub flash_head_count: usize,
    pub flash_tail_count: usize,
    pub boundary_score_0_100: u32,
    pub issues: Vec<ShotBoundaryIssue>,
    pub suggestions: Vec<String>,
}

/// Audits video clips for internal scene cuts straddled near clip heads or tails
/// (`0.18..=1.35s` flash heads/tails) that cause jarring 1-second flashes inside a shot.
pub fn audit_shot_boundaries(
    project: &TimelineProject,
    scene_threshold: f64,
) -> Result<ShotBoundaryAuditReport, RenderError> {
    let thr = scene_threshold.clamp(0.10, 0.70);
    let mut clips_checked = 0_usize;
    let mut internal_cuts_total = 0_usize;
    let mut flash_head_count = 0_usize;
    let mut flash_tail_count = 0_usize;
    let mut issues = Vec::new();
    let mut suggestions = Vec::new();

    for clip in &project.video_track {
        let dur = clip.out_sec - clip.in_sec;
        let path = Path::new(&clip.source);
        if crate::render::is_still_image_path(&clip.source) || !path.exists() || dur < 1.0 {
            continue;
        }
        clips_checked += 1;
        let cuts = crate::autocut::detect_scene_cuts_in_range_with_margin(
            path,
            clip.in_sec,
            clip.out_sec,
            thr,
            0.18,
        )?;
        internal_cuts_total += cuts.len();
        let mut head_cut: Option<f64> = None;
        if let Some(&first) = cuts.first() {
            let head_off = first - clip.in_sec;
            if (0.18..=1.35).contains(&head_off) && (clip.out_sec - first) >= 0.75 {
                flash_head_count += 1;
                head_cut = Some(first);
                issues.push(ShotBoundaryIssue {
                    clip_id: clip.id.clone(),
                    code: "flash_head".to_string(),
                    cut_source_sec: round2(first),
                    offset_from_edge_sec: round2(head_off),
                    message: format!(
                        "Clip '{}' straddles an internal cut at {first:.2}s ({head_off:.2}s flash head)",
                        clip.id
                    ),
                });
            }
        }
        if let Some(&last) = cuts.last() {
            let tail_off = clip.out_sec - last;
            let same_as_head = head_cut.is_some_and(|hc| (hc - last).abs() < 0.01);
            if !same_as_head && (0.18..=1.35).contains(&tail_off) && (last - clip.in_sec) >= 0.75 {
                flash_tail_count += 1;
                issues.push(ShotBoundaryIssue {
                    clip_id: clip.id.clone(),
                    code: "flash_tail".to_string(),
                    cut_source_sec: round2(last),
                    offset_from_edge_sec: round2(tail_off),
                    message: format!(
                        "Clip '{}' straddles an internal cut at {last:.2}s ({tail_off:.2}s flash tail)",
                        clip.id
                    ),
                });
            }
        }
    }

    if flash_head_count + flash_tail_count > 0 {
        suggestions.push(
            "Run `timeline clean-boundaries` to slip clip handles past internal flash heads/tails without changing timeline duration."
                .to_string(),
        );
    }
    let boundary_score_0_100 =
        100u32.saturating_sub((flash_head_count as u32) * 15 + (flash_tail_count as u32) * 15);

    Ok(ShotBoundaryAuditReport {
        clips_checked,
        internal_cuts_total,
        flash_head_count,
        flash_tail_count,
        boundary_score_0_100,
        issues,
        suggestions,
    })
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ColorConsistencyIssue {
    pub clip_id: String,
    pub code: String,
    pub time_sec: f64,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ColorConsistencyReport {
    pub clips_checked: usize,
    pub median_luma: f64,
    pub median_saturation: f64,
    pub luma_spread: f64,
    pub saturation_spread: f64,
    pub exposure_outliers: usize,
    pub saturation_clashes: usize,
    pub ungraded_multi_camera: bool,
    pub color_score_0_100: u32,
    pub issues: Vec<ColorConsistencyIssue>,
    pub suggestions: Vec<String>,
}

fn median_f64(vals: &mut [f64]) -> f64 {
    if vals.is_empty() {
        return 0.0;
    }
    vals.sort_by(|a, b| a.total_cmp(b));
    let mid = vals.len() / 2;
    if vals.len() % 2 == 1 {
        vals[mid]
    } else {
        (vals[mid - 1] + vals[mid]) * 0.5
    }
}

/// Audits multi-camera exposure and saturation consistency across non-still video clips,
/// protecting intentional low-key dark shots (`raw y_avg < 62.0`) and `BurnBlack` breaks.
pub fn audit_color_consistency(
    project: &TimelineProject,
) -> Result<ColorConsistencyReport, RenderError> {
    let insp = project.inspect().video_clips;
    let mut samples: Vec<(usize, String, f64, f64, f64, f64)> = Vec::new(); // (idx, id, ts, raw_y, eff_y, eff_sat)
    let mut distinct_sources = std::collections::HashSet::new();
    let mut any_clip_graded = false;

    for (idx, clip) in project.video_track.iter().enumerate() {
        let dur = clip.out_sec - clip.in_sec;
        let path = Path::new(&clip.source);
        if crate::render::is_still_image_path(&clip.source) || !path.exists() || dur < 0.25 {
            continue;
        }
        let Ok(st) = probe_clip_color_stats(path, clip.in_sec, clip.out_sec) else {
            continue;
        };
        let eff_y = (st.y_avg + (clip.brightness as f64) * 180.0).clamp(0.0, 255.0);
        let eff_sat = (st.sat_avg * (clip.saturation as f64).max(0.0)).clamp(0.0, 255.0);
        let ts = insp.get(idx).map(|c| c.timeline_start_sec).unwrap_or(0.0);
        distinct_sources.insert(clip.source.clone());
        if clip.brightness.abs() > 0.005 || (clip.saturation - 1.0).abs() > 0.01 {
            any_clip_graded = true;
        }
        samples.push((idx, clip.id.clone(), ts, st.y_avg, eff_y, eff_sat));
    }

    let clips_checked = samples.len();
    if clips_checked == 0 {
        return Ok(ColorConsistencyReport {
            clips_checked: 0,
            median_luma: 0.0,
            median_saturation: 0.0,
            luma_spread: 0.0,
            saturation_spread: 0.0,
            exposure_outliers: 0,
            saturation_clashes: 0,
            ungraded_multi_camera: false,
            color_score_0_100: 100,
            issues: Vec::new(),
            suggestions: Vec::new(),
        });
    }

    let mut ys: Vec<f64> = samples.iter().map(|s| s.4).collect();
    let mut sats: Vec<f64> = samples.iter().map(|s| s.5).collect();
    let median_luma = round2(median_f64(&mut ys));
    let median_saturation = round2(median_f64(&mut sats));
    let min_y = samples.iter().map(|s| s.4).fold(f64::INFINITY, f64::min);
    let max_y = samples
        .iter()
        .map(|s| s.4)
        .fold(f64::NEG_INFINITY, f64::max);
    let min_sat = samples.iter().map(|s| s.5).fold(f64::INFINITY, f64::min);
    let max_sat = samples
        .iter()
        .map(|s| s.5)
        .fold(f64::NEG_INFINITY, f64::max);
    let luma_spread = round2(max_y - min_y);
    let saturation_spread = round2(max_sat - min_sat);

    let mut exposure_outliers = 0_usize;
    let mut saturation_clashes = 0_usize;
    let mut issues = Vec::new();
    let mut suggestions = Vec::new();

    for &(idx, ref id, ts, raw_y, eff_y, eff_sat) in &samples {
        if clips_checked >= 2
            && (eff_y - median_luma).abs() > 38.0
            && !(raw_y < 62.0 && eff_y <= median_luma)
        {
            exposure_outliers += 1;
            issues.push(ColorConsistencyIssue {
                clip_id: id.clone(),
                code: "exposure_outlier".to_string(),
                time_sec: round2(ts),
                message: format!(
                    "Clip '{id}' luma={eff_y:.1} deviates from timeline median {median_luma:.1}"
                ),
            });
        }
        if eff_sat > 52.0 {
            saturation_clashes += 1;
            issues.push(ColorConsistencyIssue {
                clip_id: id.clone(),
                code: "oversaturated".to_string(),
                time_sec: round2(ts),
                message: format!(
                    "Clip '{id}' saturation={eff_sat:.1} exceeds safe natural ceiling (52.0)"
                ),
            });
        }
        let _ = idx;
    }

    for pair in samples.windows(2) {
        let (a_idx, ref a_id, _, _, _, a_sat) = pair[0];
        let (b_idx, ref b_id, b_ts, _, _, b_sat) = pair[1];
        if b_idx != a_idx + 1 {
            continue;
        }
        let separated_by_black = project
            .transitions
            .iter()
            .any(|t| t.after_clip_index == a_idx && t.kind == TransitionKind::BurnBlack);
        if !separated_by_black && (a_sat - b_sat).abs() > 24.0 {
            saturation_clashes += 1;
            issues.push(ColorConsistencyIssue {
                clip_id: b_id.clone(),
                code: "saturation_clash".to_string(),
                time_sec: round2(b_ts),
                message: format!(
                    "Adjacent cut '{a_id}' (sat={a_sat:.1}) -> '{b_id}' (sat={b_sat:.1}) clashes sharply"
                ),
            });
        }
    }

    let ungraded_multi_camera = distinct_sources.len() >= 3
        && (luma_spread > 42.0 || saturation_spread > 26.0)
        && project.cinema.is_none()
        && project.lut.is_none()
        && !any_clip_graded;
    if ungraded_multi_camera {
        issues.push(ColorConsistencyIssue {
            clip_id: samples[0].1.clone(),
            code: "ungraded_multi_camera".to_string(),
            time_sec: 0.0,
            message: format!(
                "Ungraded multi-camera edit ({} sources, luma_spread={luma_spread:.1}, sat_spread={saturation_spread:.1})",
                distinct_sources.len()
            ),
        });
    }

    let color_score_0_100 = 100u32.saturating_sub(
        (exposure_outliers as u32) * 12
            + (saturation_clashes as u32) * 12
            + if ungraded_multi_camera { 10 } else { 0 },
    );
    if color_score_0_100 < 100 {
        suggestions.push(
            "Run `timeline match-color` to gently harmonize multi-camera exposure and saturation while preserving low-key dark shots."
                .to_string(),
        );
    }

    Ok(ColorConsistencyReport {
        clips_checked,
        median_luma,
        median_saturation,
        luma_spread,
        saturation_spread,
        exposure_outliers,
        saturation_clashes,
        ungraded_multi_camera,
        color_score_0_100,
        issues,
        suggestions,
    })
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BakedTextAuditIssue {
    pub clip_id: String,
    pub code: String,
    pub time_sec: f64,
    pub source_sec: f64,
    pub zone: String,
    pub score: f32,
    pub collides_with_overlay: bool,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BakedTextAuditReport {
    pub clips_checked: usize,
    pub baked_text_clips: usize,
    pub overlay_collisions: usize,
    pub baked_text_score_0_100: u32,
    pub issues: Vec<BakedTextAuditIssue>,
    pub suggestions: Vec<String>,
}

/// Checks interior clip frames for persistent (`>=2` hits, score `>=0.62`) or strong-peak
/// (`>=0.75`) baked-in lower-third text while ignoring 1-frame diegetic signage flares.
pub(crate) fn clip_has_baked_text(
    path: &Path,
    in_sec: f64,
    out_sec: f64,
    samples_per_clip: usize,
) -> Option<(f32, &'static str, f64)> {
    let is_portrait = crate::probe::probe_media(path)
        .map(|info| info.height > info.width)
        .unwrap_or(false);
    let n = samples_per_clip.clamp(1, 5);
    let dur = out_sec - in_sec;
    let sample_ts: Vec<f64> = if n == 1 {
        vec![in_sec + 0.5 * dur]
    } else {
        (0..n)
            .map(|k| in_sec + dur * (0.08 + 0.84 * (k as f64) / ((n - 1) as f64)))
            .collect()
    };
    let mut hits = 0_usize;
    let mut best_hit: Option<(f32, &'static str, f64)> = None;
    for t in sample_ts {
        if let Ok((rgba, fw, fh)) =
            crate::storyboard::extract_native_aspect_rgba_frame(path, t, is_portrait)
        {
            let (hit, score, zone) = crate::storyboard::detect_baked_text_zone(&rgba, fw, fh);
            if hit && score >= 0.62 {
                hits += 1;
                if best_hit.is_none_or(|(bs, _, _)| score > bs) {
                    best_hit = Some((score, zone, t));
                }
            }
        }
    }
    best_hit.filter(|&(bs, _, _)| (hits >= 2 && bs >= 0.62) || bs >= 0.75)
}

/// Samples interior frames of every video clip for burned-in subtitles or lower-third chyrons
/// and flags collisions with timeline subtitles or lower-half vector overlays (`y >= 0.55`).
pub fn audit_baked_text_collisions(
    project: &TimelineProject,
    samples_per_clip: usize,
) -> Result<BakedTextAuditReport, RenderError> {
    let n = samples_per_clip.clamp(1, 5);
    let insp = project.inspect().video_clips;
    let mut clips_checked = 0_usize;
    let mut baked_text_clips = 0_usize;
    let mut overlay_collisions = 0_usize;
    let mut issues = Vec::new();
    let mut suggestions = Vec::new();

    for (idx, clip) in project.video_track.iter().enumerate() {
        let dur = clip.out_sec - clip.in_sec;
        let path = Path::new(&clip.source);
        if crate::render::is_still_image_path(&clip.source) || !path.exists() || dur < 0.4 {
            continue;
        }
        clips_checked += 1;
        let is_portrait_src = crate::probe::probe_media(path)
            .map(|info| info.height > info.width)
            .unwrap_or(false);
        let ts = insp.get(idx).map(|c| c.timeline_start_sec).unwrap_or(0.0);
        let best_hit = clip_has_baked_text(path, clip.in_sec, clip.out_sec, n);

        if let Some((score, zone, source_sec)) = best_hit {
            let hit_tl_sec =
                ts + (source_sec - clip.in_sec).max(0.0) / clip.effective_speed().max(0.1);
            let sub_overlap = project
                .subtitle_track
                .iter()
                .any(|s| s.end_sec >= hit_tl_sec - 0.65 && s.start_sec <= hit_tl_sec + 0.65);
            let vec_overlap = project.vector_overlays.iter().any(|v| {
                v.end_sec >= hit_tl_sec - 0.65 && v.start_sec <= hit_tl_sec + 0.65 && v.y >= 0.55
            });
            let collides_with_overlay = sub_overlap || vec_overlap;
            if is_portrait_src && zone == "lower_center" && !collides_with_overlay {
                continue;
            }
            baked_text_clips += 1;
            if collides_with_overlay {
                overlay_collisions += 1;
            }
            let code = if collides_with_overlay {
                "baked_text_overlay_collision"
            } else {
                "baked_text_in_window"
            };
            issues.push(BakedTextAuditIssue {
                clip_id: clip.id.clone(),
                code: code.to_string(),
                time_sec: round2(ts),
                source_sec: round2(source_sec),
                zone: zone.to_string(),
                score: (score * 100.0).round() / 100.0,
                collides_with_overlay,
                message: if collides_with_overlay {
                    format!(
                        "Clip '{}' has baked-in text ({zone}, score={score:.2}) at {source_sec:.2}s colliding with subtitle/overlay",
                        clip.id
                    )
                } else {
                    format!(
                        "Clip '{}' has baked-in text ({zone}, score={score:.2}) at {source_sec:.2}s",
                        clip.id
                    )
                },
            });
        }
    }

    let baked_text_score_0_100 =
        100u32.saturating_sub((baked_text_clips as u32) * 15 + (overlay_collisions as u32) * 10);
    if baked_text_score_0_100 < 100 {
        suggestions.push(
            "Run `timeline clean-baked-text` to slip affected clips to clean non-text windows within the same source."
                .to_string(),
        );
    }

    Ok(BakedTextAuditReport {
        clips_checked,
        baked_text_clips,
        overlay_collisions,
        baked_text_score_0_100,
        issues,
        suggestions,
    })
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EyeTraceIssue {
    pub clip_id: String,
    pub code: String,
    pub time_sec: f64,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EyeTraceAuditReport {
    pub clips_checked: usize,
    pub face_edge_clips: usize,
    pub opening_foreground_blocks: usize,
    pub eyetrace_jumps: usize,
    pub eyetrace_score_0_100: u32,
    pub issues: Vec<EyeTraceIssue>,
    pub suggestions: Vec<String>,
}

fn eval_clip_crop_x(clip: &kumocut_timeline::VideoClip, local_t: f64) -> f32 {
    let mut kfs: Vec<(f64, f32)> = clip
        .keyframes
        .iter()
        .filter(|k| k.property == KeyframeProperty::CropX)
        .map(|k| (k.time_sec, k.value as f32))
        .collect();
    if kfs.is_empty() {
        return clip.crop_x;
    }
    kfs.sort_by(|a, b| a.0.total_cmp(&b.0));
    if local_t <= kfs[0].0 {
        return kfs[0].1;
    }
    for win in kfs.windows(2) {
        if local_t <= win[1].0 {
            let span = (win[1].0 - win[0].0).max(1e-6);
            let frac = ((local_t - win[0].0) / span).clamp(0.0, 1.0) as f32;
            return win[0].1 + (win[1].1 - win[0].1) * frac;
        }
    }
    kfs.last().map(|x| x.1).unwrap_or(clip.crop_x)
}

fn band_mean_abs_luma_diff(a: &[u8], b: &[u8], w: u32, y0: u32, y1: u32) -> f64 {
    let mut sum = 0.0_f64;
    let mut cnt = 0_u64;
    let pa = a.as_chunks::<4>().0;
    let pb = b.as_chunks::<4>().0;
    let wu = w as usize;
    for y in (y0 as usize)..(y1 as usize) {
        let row = y * wu;
        for x in 0..wu {
            let i = row + x;
            if i < pa.len() && i < pb.len() {
                let la =
                    0.299 * pa[i][0] as f64 + 0.587 * pa[i][1] as f64 + 0.114 * pa[i][2] as f64;
                let lb =
                    0.299 * pb[i][0] as f64 + 0.587 * pb[i][1] as f64 + 0.114 * pb[i][2] as f64;
                sum += (la - lb).abs();
                cnt += 1;
            }
        }
    }
    if cnt == 0 { 0.0 } else { sum / cnt as f64 }
}

/// Checks whether a clip window opens with a fast-sweeping bottom-band foreground obstruction
/// (e.g. passing sedan/pedestrian hood crossing the opening 0.5s).
pub(crate) fn has_opening_foreground_obstruction(path: &Path, in_sec: f64, out_sec: f64) -> bool {
    let dur = out_sec - in_sec;
    if dur < 1.5 || !path.exists() {
        return false;
    }
    let t0 = in_sec + 0.10;
    let t1 = in_sec + 0.50;
    let t2 = in_sec + dur * 0.60;
    let t3 = in_sec + dur * 0.85;
    let (Ok(f0), Ok(f1), Ok(f2), Ok(f3)) = (
        crate::storyboard::extract_scaled_rgba_frame(path, t0, 160, 90),
        crate::storyboard::extract_scaled_rgba_frame(path, t1, 160, 90),
        crate::storyboard::extract_scaled_rgba_frame(path, t2, 160, 90),
        crate::storyboard::extract_scaled_rgba_frame(path, t3, 160, 90),
    ) else {
        return false;
    };
    let bot_open = band_mean_abs_luma_diff(&f0, &f1, 160, 65, 90);
    let mid_open = band_mean_abs_luma_diff(&f0, &f1, 160, 18, 61);
    let bot_body = band_mean_abs_luma_diff(&f2, &f3, 160, 65, 90);
    bot_open >= 22.0 && bot_open > mid_open * 2.4 && bot_open > bot_body * 2.0
}

/// Audits portrait 2-shot edge clipping, opening foreground obstructions, and hard-cut eye-trace whiplash.
pub fn audit_eyetrace_framing(
    project: &TimelineProject,
) -> Result<EyeTraceAuditReport, RenderError> {
    let can_ar = (project.canvas.width.max(1) as f32) / (project.canvas.height.max(1) as f32);
    let is_portrait = project.canvas.height > project.canvas.width;
    let has_yunet = crate::face::default_face_model_path().exists();
    let insp = project.inspect().video_clips;

    let mut clips_checked = 0_usize;
    let mut face_edge_clips = 0_usize;
    let mut opening_foreground_blocks = 0_usize;
    let mut eyetrace_jumps = 0_usize;
    let mut issues = Vec::new();
    let mut suggestions = Vec::new();
    let mut focal_pairs: Vec<(usize, String, f64, f32, f32)> = Vec::new(); // (idx, id, end_ts, cx_in, cx_out)

    for (idx, clip) in project.video_track.iter().enumerate() {
        let dur = clip.out_sec - clip.in_sec;
        let path = Path::new(&clip.source);
        if crate::render::is_still_image_path(&clip.source) || !path.exists() || dur < 0.4 {
            continue;
        }
        clips_checked += 1;
        let (ts, te) = insp
            .get(idx)
            .map(|c| (c.timeline_start_sec, c.timeline_end_sec))
            .unwrap_or((0.0, dur));
        let src_ar = probe_media(path)
            .ok()
            .and_then(|info| Some((info.width?.max(1) as f32) / (info.height?.max(1) as f32)))
            .unwrap_or(can_ar);

        // 1. Portrait 2-shot face edge clipping
        if is_portrait
            && clip.fit_mode == kumocut_timeline::FitMode::Cover
            && dur >= 0.6
            && src_ar > can_ar + 0.15
            && has_yunet
            && let Ok(frames) =
                crate::face::detect_faces_in_clip(path, clip.in_sec, clip.out_sec, 1.0, None)
        {
            let vis_w = (can_ar / src_ar).clamp(0.15, 0.99);
            let mut clipped = false;
            for fr in &frames {
                if let Some((min_x1, max_x2, _)) =
                    crate::reframe::prominent_two_shot_union(&fr.faces, vis_w * 0.85)
                {
                    let cx = eval_clip_crop_x(clip, fr.time_sec);
                    let (xl, xr) = crate::reframe::portrait_visible_x_range(cx, src_ar, can_ar);
                    if min_x1 < xl + 0.015 || max_x2 > xr - 0.015 {
                        clipped = true;
                        break;
                    }
                }
            }
            if clipped {
                face_edge_clips += 1;
                issues.push(EyeTraceIssue {
                    clip_id: clip.id.clone(),
                    code: "face_edge_clipped".to_string(),
                    time_sec: round2(ts),
                    message: format!(
                        "Portrait 2-shot '{}' clips or crowds a prominent face near crop edge",
                        clip.id
                    ),
                });
            }
        }

        // 2. Opening foreground obstruction
        if idx == 0 && has_opening_foreground_obstruction(path, clip.in_sec, clip.out_sec) {
            opening_foreground_blocks += 1;
            issues.push(EyeTraceIssue {
                clip_id: clip.id.clone(),
                code: "opening_foreground_obstruction".to_string(),
                time_sec: 0.0,
                message: format!(
                    "Opening clip '{}' has fast-moving foreground obstruction in lower band",
                    clip.id
                ),
            });
        }

        // 3. Focal horizontal entry/exit estimates computed directly inside the visible crop window
        let cropped_focal_x = |rgba: &[u8], w: u32, h: u32, local_t: f64| -> f32 {
            let (xl, xr) = if is_portrait
                && clip.fit_mode == kumocut_timeline::FitMode::Cover
                && src_ar > can_ar + 0.15
            {
                let cx = eval_clip_crop_x(clip, local_t);
                crate::reframe::portrait_visible_x_range(cx, src_ar, can_ar)
            } else {
                (0.0, 1.0)
            };
            if xl <= 0.01 && xr >= 0.99 {
                return crate::social::estimate_focal_center(rgba, w, h).0 as f32;
            }
            let x0 = ((xl * w as f32).floor() as u32).min(w.saturating_sub(8));
            let x1 = ((xr * w as f32).ceil() as u32).clamp(x0 + 8, w);
            let cw = x1 - x0;
            let mut sub = Vec::with_capacity((cw * h * 4) as usize);
            let stride = (w * 4) as usize;
            let bx0 = (x0 * 4) as usize;
            let bx1 = (x1 * 4) as usize;
            for y in 0..(h as usize) {
                let row = y * stride;
                if row + bx1 <= rgba.len() {
                    sub.extend_from_slice(&rgba[row + bx0..row + bx1]);
                }
            }
            if sub.len() == (cw * h * 4) as usize {
                crate::social::estimate_focal_center(&sub, cw, h).0 as f32
            } else {
                crate::social::estimate_focal_center(rgba, w, h).0 as f32
            }
        };
        let t_in = (clip.in_sec + 0.15).min(clip.out_sec - 0.05);
        let t_out = (clip.out_sec - 0.15).max(clip.in_sec + 0.05);
        if let (Ok(fi), Ok(fo)) = (
            crate::storyboard::extract_scaled_rgba_frame(path, t_in, 160, 90),
            crate::storyboard::extract_scaled_rgba_frame(path, t_out, 160, 90),
        ) {
            focal_pairs.push((
                idx,
                clip.id.clone(),
                te,
                cropped_focal_x(&fi, 160, 90, t_in - clip.in_sec),
                cropped_focal_x(&fo, 160, 90, t_out - clip.in_sec),
            ));
        }
    }

    for pair in focal_pairs.windows(2) {
        let (a_idx, ref a_id, a_end, _, a_out_x) = pair[0];
        let (b_idx, ref b_id, _, b_in_x, _) = pair[1];
        if b_idx != a_idx + 1 {
            continue;
        }
        let has_tr = project
            .transitions
            .iter()
            .any(|t| t.after_clip_index == a_idx);
        if !has_tr && (b_in_x - a_out_x).abs() > 0.62 {
            eyetrace_jumps += 1;
            issues.push(EyeTraceIssue {
                clip_id: b_id.clone(),
                code: "eyetrace_whiplash".to_string(),
                time_sec: round2(a_end),
                message: format!(
                    "Hard cut '{a_id}' (x={a_out_x:.2}) -> '{b_id}' (x={b_in_x:.2}) causes sharp horizontal eye-trace jump"
                ),
            });
        }
    }

    let eyetrace_score_0_100 = 100u32.saturating_sub(
        (face_edge_clips as u32) * 15
            + (opening_foreground_blocks as u32) * 15
            + (eyetrace_jumps as u32) * 10,
    );
    if eyetrace_score_0_100 < 100 {
        suggestions.push(
            "Run `timeline optimize-eyetrace` to frame 2-shots cleanly and clear opening foreground obstructions."
                .to_string(),
        );
    }

    Ok(EyeTraceAuditReport {
        clips_checked,
        face_edge_clips,
        opening_foreground_blocks,
        eyetrace_jumps,
        eyetrace_score_0_100,
        issues,
        suggestions,
    })
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SubtitleHygieneIssue {
    pub subtitle_id: String,
    pub code: String,
    pub time_sec: f64,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SubtitleHygieneReport {
    pub subtitles_checked: usize,
    pub asr_noise_count: usize,
    pub double_subtitle_count: usize,
    pub unscrimmed_glare_count: usize,
    pub hygiene_score_0_100: u32,
    pub issues: Vec<SubtitleHygieneIssue>,
    pub suggestions: Vec<String>,
}

/// Audits subtitles for Whisper stage-direction/CC noise, double-subtitle collisions against
/// burned-in `lower_center` dialogue captions, and un-scrimmed bright-background glare.
pub fn audit_subtitle_hygiene(
    project: &TimelineProject,
) -> Result<SubtitleHygieneReport, RenderError> {
    let insp = project.inspect().video_clips;
    let mut src_cache: std::collections::HashMap<String, (bool, bool, bool)> =
        std::collections::HashMap::new();
    let mut asr_noise_count = 0_usize;
    let mut double_subtitle_count = 0_usize;
    let mut unscrimmed_glare_count = 0_usize;
    let mut issues = Vec::new();
    let mut suggestions = Vec::new();

    for sub in &project.subtitle_track {
        if crate::asr::has_asr_hygiene_noise(&sub.text) {
            asr_noise_count += 1;
            issues.push(SubtitleHygieneIssue {
                subtitle_id: sub.id.clone(),
                code: "asr_bracket_noise".to_string(),
                time_sec: round2(sub.start_sec),
                message: format!(
                    "Subtitle '{}' contains ASR bracket/CC noise: {:?}",
                    sub.id, sub.text
                ),
            });
        }

        let is_bottom = matches!(
            sub.position,
            SubtitlePosition::Bottom | SubtitlePosition::BottomLeft | SubtitlePosition::BottomRight
        );
        if is_bottom && !insp.is_empty() {
            let dur = (sub.end_sec - sub.start_sec).max(0.1);
            let mid_t = (sub.start_sec + sub.end_sec) * 0.5;
            if let Some((ci, span)) = insp.iter().enumerate().find(|(_, c)| {
                mid_t >= c.timeline_start_sec - 0.02 && mid_t <= c.timeline_end_sec + 0.02
            }) && let Some(clip) = project.video_track.get(ci)
            {
                let path = Path::new(&clip.source);
                let (is_portrait, exists, natively_subtitled) =
                    *src_cache.entry(clip.source.clone()).or_insert_with(|| {
                        let ok = path.exists() && !crate::render::is_still_image_path(&clip.source);
                        let port = ok
                            && crate::probe::probe_media(path)
                                .map(|i| i.height > i.width)
                                .unwrap_or(false);
                        let native_sub = ok
                            && (crate::social::detect_media_baked_text(path, 8).is_ok_and(|det| {
                                det.dominant_zone.as_deref() == Some("lower_center")
                                    && det.hit_count >= 2
                            }) || {
                                let spans: Vec<(f64, f64)> = project
                                    .video_track
                                    .iter()
                                    .filter(|vc| {
                                        vc.source == clip.source && vc.out_sec > vc.in_sec + 0.05
                                    })
                                    .map(|vc| (vc.in_sec, vc.out_sec))
                                    .collect();
                                let total_used: f64 = spans.iter().map(|(a, b)| b - a).sum();
                                let min_sc = if port { 0.50_f32 } else { 0.72_f32 };
                                let mut hits = 0_usize;
                                if total_used >= 0.5 {
                                    let n_pts = 8_usize;
                                    for k in 0..n_pts {
                                        let mut rem =
                                            total_used * ((k as f64 + 0.5) / n_pts as f64);
                                        let mut t_pick = spans[0].0;
                                        for &(a, b) in &spans {
                                            let d = b - a;
                                            if rem <= d {
                                                t_pick = (a + rem).clamp(a, b);
                                                break;
                                            }
                                            rem -= d;
                                            t_pick = b;
                                        }
                                        if let Ok((rgba, fw, fh)) =
                                            crate::storyboard::extract_native_aspect_rgba_frame(
                                                path, t_pick, port,
                                            )
                                        {
                                            let (hit, sc, zone) =
                                                crate::storyboard::detect_baked_text_zone(
                                                    &rgba, fw, fh,
                                                );
                                            if hit && zone == "lower_center" && sc >= min_sc {
                                                hits += 1;
                                                if hits >= 2 {
                                                    break;
                                                }
                                            }
                                        }
                                    }
                                }
                                hits >= 2
                            });
                        (port, ok, native_sub)
                    });
                if exists {
                    let speed = clip.effective_speed().max(0.1);
                    let probe_src_t = |tl_t: f64| {
                        (clip.in_sec + (tl_t - span.timeline_start_sec).max(0.0) * speed)
                            .clamp(clip.in_sec, clip.out_sec)
                    };
                    let check_frame = |tl_t: f64, min_score: f32| -> Option<f32> {
                        let (rgba, fw, fh) = crate::storyboard::extract_native_aspect_rgba_frame(
                            path,
                            probe_src_t(tl_t),
                            is_portrait,
                        )
                        .ok()?;
                        let (hit, score, zone) =
                            crate::storyboard::detect_baked_text_zone(&rgba, fw, fh);
                        if hit && zone == "lower_center" && score >= min_score {
                            Some(score)
                        } else {
                            None
                        }
                    };
                    let t1 = mid_t;
                    let t2 = sub.start_sec + dur * 0.25;
                    let t3 = sub.start_sec + dur * 0.75;
                    let collision_score = if is_portrait {
                        check_frame(t1, 0.50)
                            .or_else(|| check_frame(t2, 0.50))
                            .or_else(|| check_frame(t3, 0.50))
                    } else if let Some(s1) = check_frame(t1, 0.72) {
                        check_frame(t2, 0.72)
                            .or_else(|| check_frame(t3, 0.72))
                            .map(|s2| s1.max(s2))
                    } else {
                        None
                    };
                    if let Some(score) = collision_score {
                        double_subtitle_count += 1;
                        issues.push(SubtitleHygieneIssue {
                            subtitle_id: sub.id.clone(),
                            code: "double_subtitle_collision".to_string(),
                            time_sec: round2(sub.start_sec),
                            message: format!(
                                "Subtitle '{}' collides with burned-in lower_center caption (score={score:.2})",
                                sub.id
                            ),
                        });
                    } else if natively_subtitled
                        && sub.source == kumocut_timeline::SubtitleSource::LiveDialogue
                    {
                        double_subtitle_count += 1;
                        issues.push(SubtitleHygieneIssue {
                            subtitle_id: sub.id.clone(),
                            code: "double_subtitle_collision".to_string(),
                            time_sec: round2(sub.start_sec),
                            message: format!(
                                "Subtitle '{}' is an orphan LiveDialogue ASR caption on a natively burned-in-subtitled source",
                                sub.id
                            ),
                        });
                    }
                }
            }
        }
    }

    if !project.subtitle_track.is_empty()
        && let Ok(rd) = audit_subtitle_readability(project, 12)
    {
        for sample in rd.samples {
            if sample.legibility != "bright_background" && sample.legibility != "high_glare" {
                continue;
            }
            if let Some(sub) = project
                .subtitle_track
                .iter()
                .find(|s| s.id == sample.subtitle_id)
            {
                let is_bottom = matches!(
                    sub.position,
                    SubtitlePosition::Bottom
                        | SubtitlePosition::BottomLeft
                        | SubtitlePosition::BottomRight
                );
                let has_scrim = project.subtitle_scrim
                    || sub.style == kumocut_timeline::SubtitleStyle::Cinema
                    || (project.cinema.is_some()
                        && matches!(
                            sub.style,
                            kumocut_timeline::SubtitleStyle::Default
                                | kumocut_timeline::SubtitleStyle::Punch
                        ));
                if is_bottom && !has_scrim {
                    unscrimmed_glare_count += 1;
                    issues.push(SubtitleHygieneIssue {
                        subtitle_id: sub.id.clone(),
                        code: "unscrimmed_glare_subtitle".to_string(),
                        time_sec: sample.time_sec,
                        message: format!(
                            "Subtitle '{}' sits over {} (luma={:.1}) without lower-third scrim",
                            sub.id, sample.legibility, sample.roi_mean_luma
                        ),
                    });
                }
            }
        }
    }

    let hygiene_score_0_100 = 100u32.saturating_sub(
        (asr_noise_count as u32) * 15
            + (double_subtitle_count as u32) * 20
            + (unscrimmed_glare_count as u32) * 15,
    );
    if hygiene_score_0_100 < 100 {
        suggestions.push(
            "Run `timeline heal-subtitles` to strip ASR noise, resolve double subtitles, and enable lower-third glare scrim."
                .to_string(),
        );
    }

    Ok(SubtitleHygieneReport {
        subtitles_checked: project.subtitle_track.len(),
        asr_noise_count,
        double_subtitle_count,
        unscrimmed_glare_count,
        hygiene_score_0_100,
        issues,
        suggestions,
    })
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BlankFrameIssue {
    pub clip_id: String,
    pub code: String,
    pub time_sec: f64,
    pub source_sec: f64,
    pub mean_luma: f64,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BlankFrameAuditReport {
    pub clips_checked: usize,
    pub dead_black_clips: usize,
    pub blank_leader_clips: usize,
    pub blank_tail_clips: usize,
    pub blank_frame_score_0_100: u32,
    pub issues: Vec<BlankFrameIssue>,
    pub suggestions: Vec<String>,
}

/// Audits raw source frames across every non-still video clip (ignoring rendered `FadeIn`/`FadeOut`)
/// for dead-black/dead-white clips, blank leaders, and blank tails.
pub fn audit_blank_frames(project: &TimelineProject) -> Result<BlankFrameAuditReport, RenderError> {
    let insp = project.inspect().video_clips;
    let fracs = [0.06_f64, 0.25, 0.50, 0.75, 0.94];
    let mut clips_checked = 0_usize;
    let mut dead_black_clips = 0_usize;
    let mut blank_leader_clips = 0_usize;
    let mut blank_tail_clips = 0_usize;
    let mut issues = Vec::new();
    let mut suggestions = Vec::new();

    let extract_rgb = |path: &Path, t: f64| -> Option<(Vec<u8>, f64)> {
        let out = run_command(
            "ffmpeg",
            &[
                "-v".to_string(),
                "error".to_string(),
                "-ss".to_string(),
                format!("{t:.3}"),
                "-i".to_string(),
                path.to_string_lossy().to_string(),
                "-frames:v".to_string(),
                "1".to_string(),
                "-vf".to_string(),
                "scale=96:54".to_string(),
                "-f".to_string(),
                "rawvideo".to_string(),
                "-pix_fmt".to_string(),
                "rgb24".to_string(),
                "-".to_string(),
            ],
        )
        .ok()?;
        let expected = 96_usize * 54_usize * 3_usize;
        if out.stdout.len() < expected {
            return None;
        }
        let rgb = out.stdout[..expected].to_vec();
        let px = rgb.as_chunks::<3>().0;
        let mean_y = px
            .iter()
            .map(|&[r, g, b]| 0.299 * r as f64 + 0.587 * g as f64 + 0.114 * b as f64)
            .sum::<f64>()
            / px.len().max(1) as f64;
        Some((rgb, mean_y))
    };

    for (idx, clip) in project.video_track.iter().enumerate() {
        let dur = clip.out_sec - clip.in_sec;
        let path = Path::new(&clip.source);
        if crate::render::is_still_image_path(&clip.source) || !path.exists() || dur < 0.4 {
            continue;
        }
        clips_checked += 1;
        let ts = insp.get(idx).map(|c| c.timeline_start_sec).unwrap_or(0.0);
        let mut samples: Vec<(f64, bool, f64)> = Vec::with_capacity(5);
        for f in fracs {
            let src_t = (clip.in_sec + dur * f).clamp(clip.in_sec, (clip.out_sec - 0.03).max(0.0));
            if let Some((rgb, mean_y)) = extract_rgb(path, src_t) {
                samples.push((src_t, crate::highlight::is_blank_rgb_frame(&rgb), mean_y));
            }
        }
        if samples.len() < 5 {
            continue;
        }
        let blank_count = samples.iter().filter(|s| s.1).count();
        let mid_all_blank = samples[1].1 && samples[2].1 && samples[3].1;
        if blank_count >= 3 || mid_all_blank {
            dead_black_clips += 1;
            issues.push(BlankFrameIssue {
                clip_id: clip.id.clone(),
                code: "dead_black_clip".to_string(),
                time_sec: round2(ts),
                source_sec: round2(samples[2].0),
                mean_luma: round2(samples[2].2),
                message: format!(
                    "Clip '{}' is mostly blank/dead-black ({blank_count}/5 frames, mean_y={:.1})",
                    clip.id, samples[2].2
                ),
            });
        } else if samples[0].1 {
            blank_leader_clips += 1;
            issues.push(BlankFrameIssue {
                clip_id: clip.id.clone(),
                code: "blank_leader".to_string(),
                time_sec: round2(ts),
                source_sec: round2(samples[0].0),
                mean_luma: round2(samples[0].2),
                message: format!(
                    "Clip '{}' starts on a blank/dead-black leader at {:.2}s (mean_y={:.1})",
                    clip.id, samples[0].0, samples[0].2
                ),
            });
        } else if samples[4].1 {
            blank_tail_clips += 1;
            issues.push(BlankFrameIssue {
                clip_id: clip.id.clone(),
                code: "blank_tail".to_string(),
                time_sec: round2(ts),
                source_sec: round2(samples[4].0),
                mean_luma: round2(samples[4].2),
                message: format!(
                    "Clip '{}' ends on a blank/dead-black tail at {:.2}s (mean_y={:.1})",
                    clip.id, samples[4].0, samples[4].2
                ),
            });
        }
    }

    let blank_frame_score_0_100 = 100u32.saturating_sub(
        (dead_black_clips as u32) * 25 + ((blank_leader_clips + blank_tail_clips) as u32) * 15,
    );
    if blank_frame_score_0_100 < 100 {
        suggestions.push(
            "Run `timeline clean-blanks` to trim, relocate, or drop dead-black/blank-frame clips."
                .to_string(),
        );
    }

    Ok(BlankFrameAuditReport {
        clips_checked,
        dead_black_clips,
        blank_leader_clips,
        blank_tail_clips,
        blank_frame_score_0_100,
        issues,
        suggestions,
    })
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpeechCutIssue {
    pub clip_id: String,
    pub code: String,
    pub time_sec: f64,
    pub source_sec: f64,
    pub boundary_db: f64,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpeechCutAuditReport {
    pub clips_checked: usize,
    pub truncated_heads: usize,
    pub truncated_tails: usize,
    pub abrupt_outro: bool,
    pub speech_cut_score_0_100: u32,
    pub issues: Vec<SpeechCutIssue>,
    pub suggestions: Vec<String>,
}

/// Extracts a speech-band (`220–3200 Hz`, mono `8 kHz`) 25ms RMS dBFS envelope via FFmpeg.
pub(crate) fn probe_speech_band_envelope(
    path: &Path,
    start_sec: f64,
    dur_sec: f64,
) -> Option<Vec<f64>> {
    if dur_sec < 0.05 {
        return None;
    }
    let out = run_command(
        "ffmpeg",
        &[
            "-v".to_string(),
            "error".to_string(),
            "-ss".to_string(),
            format!("{:.3}", start_sec.max(0.0)),
            "-t".to_string(),
            format!("{dur_sec:.3}"),
            "-i".to_string(),
            path.to_string_lossy().to_string(),
            "-vn".to_string(),
            "-af".to_string(),
            "highpass=f=220,lowpass=f=3200".to_string(),
            "-ar".to_string(),
            "8000".to_string(),
            "-ac".to_string(),
            "1".to_string(),
            "-f".to_string(),
            "s16le".to_string(),
            "-".to_string(),
        ],
    )
    .ok()?;
    let frame_bytes = 200_usize * 2_usize; // 25ms @ 8kHz s16le mono
    if out.stdout.len() < frame_bytes {
        return None;
    }
    let mut env = Vec::with_capacity(out.stdout.len() / frame_bytes);
    for frame in out.stdout.chunks_exact(frame_bytes) {
        let (pairs, _) = frame.as_chunks::<2>();
        let sum_sq: f64 = pairs
            .iter()
            .map(|b| {
                let s = i16::from_le_bytes(*b) as f64 / 32768.0;
                s * s
            })
            .sum();
        let rms = (sum_sq / pairs.len() as f64).sqrt();
        let db = 20.0 * rms.max(1e-6).log10();
        env.push(db);
    }
    Some(env)
}

/// Estimates `(p85_ceiling_db, p15_floor_db)` across up to `6.0s` inside `[in_sec..out_sec]`.
pub(crate) fn clip_speech_stats_db(path: &Path, in_sec: f64, out_sec: f64) -> Option<(f64, f64)> {
    let dur = (out_sec - in_sec).max(0.0);
    if dur < 0.25 {
        return None;
    }
    let probe_dur = dur.min(6.0);
    let probe_start = in_sec + (dur - probe_dur) * 0.5;
    let mut env = probe_speech_band_envelope(path, probe_start, probe_dur)?;
    if env.is_empty() {
        return None;
    }
    env.sort_by(|a, b| a.total_cmp(b));
    let idx85 = ((env.len() - 1) * 85) / 100;
    let idx15 = ((env.len() - 1) * 15) / 100;
    Some((env[idx85], env[idx15]))
}

/// Estimates the 85th-percentile speech-band ceiling (dBFS) across up to `6.0s` inside `[in_sec..out_sec]`.
pub(crate) fn clip_speech_ceiling_db(path: &Path, in_sec: f64, out_sec: f64) -> Option<f64> {
    clip_speech_stats_db(path, in_sec, out_sec).map(|(p85, _)| p85)
}

/// Pure read-only speech-boundary audit: detects mid-word dialogue heads, tails, and abrupt outros
/// where speech-band (`220–3200 Hz`) energy stays continuously high across a hard cut boundary.
pub fn audit_speech_cuts(project: &TimelineProject) -> Result<SpeechCutAuditReport, RenderError> {
    let insp = project.inspect().video_clips;
    let last_idx = project.video_track.len().saturating_sub(1);
    let vo_ranges: Vec<(f64, f64)> = project
        .audio_beds
        .iter()
        .filter(|b| b.kind == AudioBedKind::Voiceover)
        .map(|b| {
            (
                b.start_sec,
                b.end_sec.unwrap_or(project.total_duration_sec()),
            )
        })
        .collect();
    let covered_by_vo = |ts: f64, te: f64| -> bool {
        let mid = (ts + te) * 0.5;
        vo_ranges.iter().any(|&(vs, ve)| mid >= vs && mid <= ve)
    };

    let mut clips_checked = 0_usize;
    let mut truncated_heads = 0_usize;
    let mut truncated_tails = 0_usize;
    let mut abrupt_outro = false;
    let mut issues = Vec::new();
    let mut suggestions = Vec::new();

    for (idx, clip) in project.video_track.iter().enumerate() {
        let path = Path::new(&clip.source);
        if clip.mute
            || clip.volume < 0.55
            || crate::render::is_still_image_path(&clip.source)
            || !path.exists()
        {
            continue;
        }
        let (ts, te) = insp
            .get(idx)
            .map(|c| (c.timeline_start_sec, c.timeline_end_sec))
            .unwrap_or((0.0, 0.0));
        if covered_by_vo(ts, te) {
            continue;
        }
        let Ok(info) = probe_media(path) else {
            continue;
        };
        if !info.has_audio || info.duration_sec <= 0.5 {
            continue;
        }
        clips_checked += 1;
        let (active_db, floor_db) =
            clip_speech_stats_db(path, clip.in_sec, clip.out_sec).unwrap_or((-90.0, -90.0));
        if active_db < -34.0 || (active_db - floor_db) < 7.5 {
            continue;
        }
        let hot_thr = (active_db - 10.0).max(-28.0);
        let valley_thr = (active_db - 18.0).max(-42.0);

        let check_cut = |cut_t: f64| -> Option<f64> {
            let win_s = (cut_t - 1.20).max(0.0);
            let win_e = (cut_t + 0.80).min(info.duration_sec);
            let env = probe_speech_band_envelope(path, win_s, win_e - win_s)?;
            if env.len() < 12 {
                return None;
            }
            let c = (((cut_t - win_s) / 0.025).round() as usize).clamp(2, env.len() - 3);
            let pre_lo = c.saturating_sub(5);
            let pre_hi = c.saturating_sub(1);
            let post_lo = (c + 1).min(env.len() - 1);
            let post_hi = (c + 5).min(env.len() - 1);
            let v_lo = c.saturating_sub(4);
            let v_hi = (c + 4).min(env.len() - 1);

            let pre_db = env[pre_lo..=pre_hi]
                .iter()
                .copied()
                .fold(f64::NEG_INFINITY, f64::max);
            let post_db = env[post_lo..=post_hi]
                .iter()
                .copied()
                .fold(f64::NEG_INFINITY, f64::max);
            let min_valley = env[v_lo..=v_hi]
                .iter()
                .copied()
                .fold(f64::INFINITY, f64::min);
            let min_local = env.iter().copied().fold(f64::INFINITY, f64::min);
            let max_local = env.iter().copied().fold(f64::NEG_INFINITY, f64::max);
            let has_local_valley = min_local <= valley_thr
                || (max_local - min_local >= 12.0 && min_local <= active_db - 14.0);
            if has_local_valley && pre_db > hot_thr && post_db > hot_thr && min_valley > valley_thr
            {
                Some(min_valley)
            } else {
                None
            }
        };

        if clip.in_sec > 0.20
            && clip.audio_lead_sec <= 0.01
            && let Some(b_db) = check_cut(clip.in_sec)
        {
            truncated_heads += 1;
            issues.push(SpeechCutIssue {
                clip_id: clip.id.clone(),
                code: "truncated_speech_head".to_string(),
                time_sec: round2(ts),
                source_sec: round2(clip.in_sec),
                boundary_db: round2(b_db),
                message: format!(
                    "Clip '{}' starts mid-word at {:.2}s (speech valley {:.1} dB > {:.1} dB)",
                    clip.id, clip.in_sec, b_db, valley_thr
                ),
            });
        }

        if clip.out_sec < info.duration_sec - 0.20
            && clip.audio_lag_sec <= 0.01
            && let Some(b_db) = check_cut(clip.out_sec)
        {
            if idx == last_idx {
                abrupt_outro = true;
                issues.push(SpeechCutIssue {
                    clip_id: clip.id.clone(),
                    code: "abrupt_speech_outro".to_string(),
                    time_sec: round2(te),
                    source_sec: round2(clip.out_sec),
                    boundary_db: round2(b_db),
                    message: format!(
                        "Final outro clip '{}' cuts mid-syllable at {:.2}s (speech valley {:.1} dB > {:.1} dB)",
                        clip.id, clip.out_sec, b_db, valley_thr
                    ),
                });
            } else {
                truncated_tails += 1;
                issues.push(SpeechCutIssue {
                    clip_id: clip.id.clone(),
                    code: "truncated_speech_tail".to_string(),
                    time_sec: round2(te),
                    source_sec: round2(clip.out_sec),
                    boundary_db: round2(b_db),
                    message: format!(
                        "Clip '{}' ends mid-word at {:.2}s (speech valley {:.1} dB > {:.1} dB)",
                        clip.id, clip.out_sec, b_db, valley_thr
                    ),
                });
            }
        }
    }

    let speech_cut_score_0_100 = 100u32.saturating_sub(
        (truncated_heads as u32) * 15
            + (truncated_tails as u32) * 15
            + if abrupt_outro { 20 } else { 0 },
    );
    if speech_cut_score_0_100 < 100 {
        suggestions.push(
            "Run `timeline clean-speech-cuts` to snap mid-word dialogue heads, tails, and abrupt outros to clean silence valleys."
                .to_string(),
        );
    }

    Ok(SpeechCutAuditReport {
        clips_checked,
        truncated_heads,
        truncated_tails,
        abrupt_outro,
        speech_cut_score_0_100,
        issues,
        suggestions,
    })
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TitleFramingIssue {
    pub clip_id: String,
    pub code: String,
    pub time_sec: f64,
    pub title_left_x: f32,
    pub title_right_x: f32,
    pub visible_left_x: f32,
    pub visible_right_x: f32,
    pub clipped_ratio: f32,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TitleFramingAuditReport {
    pub clips_checked: usize,
    pub clipped_title_count: usize,
    pub title_framing_score_0_100: u32,
    pub issues: Vec<TitleFramingIssue>,
    pub suggestions: Vec<String>,
}

/// Detects wide horizontal typography/title-card bands whose glyphs extend far across the frame
/// while remaining vertically isolated from surrounding rows (rejecting window mullions, blinds,
/// and dense foliage). Returns normalized `(left_x, right_x)` when found.
pub(crate) fn detect_wide_horizontal_title_span(rgba: &[u8], w: u32, h: u32) -> Option<(f32, f32)> {
    let wu = w as usize;
    let hu = h as usize;
    if wu < 64 || hu < 48 || rgba.len() < wu * hu * 4 {
        return None;
    }

    let y_lo = (hu * 18) / 100;
    let y_hi = (hu * 76) / 100;
    if y_hi <= y_lo + 8 {
        return None;
    }

    let px_at = |x: usize, y: usize| -> (u8, u8, u8, f32) {
        let o = (y * wu + x) * 4;
        let r = rgba[o];
        let g = rgba[o + 1];
        let b = rgba[o + 2];
        let luma = 0.299 * r as f32 + 0.587 * g as f32 + 0.114 * b as f32;
        (r, g, b, luma)
    };

    const COLS: usize = 16;
    let mut best_span: Option<(f32, f32)> = None;
    let mut best_width = 0.0_f32;

    for bright_mode in [true, false] {
        let is_ink = |r: u8, g: u8, b: u8, luma: f32| -> bool {
            if bright_mode {
                luma >= 185.0 || r.max(g).max(b) >= 195
            } else {
                luma <= 65.0
            }
        };

        let mut row_strokes = vec![0_u32; hu];
        let mut row_col_mask = vec![0_u16; hu];
        let mut row_col_hits = vec![[0_u16; COLS]; hu];

        let scan_start = y_lo.saturating_sub(16);
        let scan_end = (y_hi + 16).min(hu);
        for y in scan_start..scan_end {
            let mut x = 2_usize;
            let x_lim = wu.saturating_sub(2);
            while x < x_lim {
                let (r, g, b, luma) = px_at(x, y);
                if !is_ink(r, g, b, luma) {
                    x += 1;
                    continue;
                }
                let rx0 = x;
                let mut peak_luma = luma;
                x += 1;
                while x < x_lim {
                    let (nr, ng, nb, nl) = px_at(x, y);
                    if !is_ink(nr, ng, nb, nl) {
                        break;
                    }
                    if (bright_mode && nl > peak_luma) || (!bright_mode && nl < peak_luma) {
                        peak_luma = nl;
                    }
                    x += 1;
                }
                let rx1 = x;
                let rw = rx1 - rx0;
                if (1..=6).contains(&rw) && rx0 >= 2 && rx1 + 2 <= wu {
                    let left_ext = if bright_mode {
                        px_at(rx0 - 1, y).3.min(px_at(rx0 - 2, y).3)
                    } else {
                        px_at(rx0 - 1, y).3.max(px_at(rx0 - 2, y).3)
                    };
                    let right_ext = if bright_mode {
                        px_at(rx1, y).3.min(px_at(rx1 + 1, y).3)
                    } else {
                        px_at(rx1, y).3.max(px_at(rx1 + 1, y).3)
                    };
                    let edge_ok = if bright_mode {
                        peak_luma - left_ext >= 55.0 && peak_luma - right_ext >= 55.0
                    } else {
                        left_ext - peak_luma >= 55.0 && right_ext - peak_luma >= 55.0
                    };
                    if edge_ok {
                        let mid_x = (rx0 + rx1) / 2;
                        let col = (mid_x * COLS / wu).min(COLS - 1);
                        row_strokes[y] += 1;
                        row_col_mask[y] |= 1_u16 << col;
                        row_col_hits[y][col] = row_col_hits[y][col].saturating_add(1);
                    }
                }
            }
        }

        // Group vertical text bands allowing a 1-row gap.
        let mut y = y_lo;
        while y < y_hi {
            if row_strokes[y] < 4 || row_col_mask[y].count_ones() < 3 {
                y += 1;
                continue;
            }
            let by0 = y;
            let mut by1 = y;
            let mut gap = 0_usize;
            y += 1;
            while y < y_hi {
                if row_strokes[y] >= 4 && row_col_mask[y].count_ones() >= 3 {
                    by1 = y;
                    gap = 0;
                } else {
                    gap += 1;
                    if gap > 1 {
                        break;
                    }
                }
                y += 1;
            }

            let band_h = by1 - by0 + 1;
            if !(6..=44).contains(&band_h) {
                continue;
            }

            let active_thr = ((band_h / 4) as u16).max(3);
            let mut col_hits = [0_u16; COLS];
            for row_hits in &row_col_hits[by0..=by1] {
                for (c, &v) in row_hits.iter().enumerate() {
                    col_hits[c] = col_hits[c].saturating_add(v);
                }
            }

            let up0 = by0.saturating_sub(14);
            let up1 = by0.saturating_sub(2);
            let dn0 = (by1 + 2).min(hu);
            let dn1 = (by1 + 14).min(hu);

            let mut active_cols = Vec::new();
            let mut quiet_cols = Vec::new();
            for (c, &bh) in col_hits.iter().enumerate() {
                if bh < active_thr {
                    continue;
                }
                active_cols.push(c);
                let up_hits: u16 = if up1 > up0 {
                    row_col_hits[up0..up1].iter().map(|r| r[c]).sum()
                } else {
                    0
                };
                let dn_hits: u16 = if dn1 > dn0 {
                    row_col_hits[dn0..dn1].iter().map(|r| r[c]).sum()
                } else {
                    0
                };
                if up_hits <= 2 && dn_hits <= 2 {
                    quiet_cols.push(c);
                }
            }

            if active_cols.is_empty() || quiet_cols.len() < 4 {
                continue;
            }
            if (quiet_cols.len() as f32) / (active_cols.len() as f32) < 0.65 {
                continue;
            }
            let min_c = quiet_cols[0];
            let max_c = quiet_cols[quiet_cols.len() - 1];
            let q_left = min_c as f32 / COLS as f32;
            let q_right = (max_c + 1) as f32 / COLS as f32;
            let width = q_right - q_left;
            if width >= 0.35 && width > best_width {
                best_width = width;
                best_span = Some((q_left, q_right));
            }
        }
    }

    best_span
}

/// Pure read-only title-card framing audit (Pillar #15): detects wide horizontal landscape
/// title/credit cards whose typography gets sliced off by `FitMode::Cover` on narrower canvases.
pub fn audit_title_framing(
    project: &TimelineProject,
) -> Result<TitleFramingAuditReport, RenderError> {
    let insp = project.inspect().video_clips;
    let can_ar = (project.canvas.width.max(1) as f32) / (project.canvas.height.max(1) as f32);
    let has_yunet = crate::face::default_face_model_path().exists();

    let mut clips_checked = 0_usize;
    let mut clipped_title_count = 0_usize;
    let mut issues = Vec::new();
    let mut suggestions = Vec::new();

    for (idx, clip) in project.video_track.iter().enumerate() {
        let path = Path::new(&clip.source);
        if clip.fit_mode != FitMode::Cover || !path.exists() {
            continue;
        }
        let is_still = crate::render::is_still_image_path(&clip.source);
        let Ok(info) = probe_media(path) else {
            continue;
        };
        let (Some(w), Some(h)) = (info.width, info.height) else {
            continue;
        };
        let src_ar = (w.max(1) as f32) / (h.max(1) as f32);
        if src_ar <= can_ar + 0.25 {
            continue;
        }
        clips_checked += 1;

        // Skip medium/close-up talking heads (prominent faces are not graphic title cards).
        if !is_still
            && has_yunet
            && crate::face::detect_faces_in_clip(path, clip.in_sec, clip.out_sec, 1.0, None)
                .map(|frames| {
                    frames.iter().any(|fr| {
                        fr.faces
                            .iter()
                            .any(|f| f.score >= 0.75 && (f.bbox_norm[3] - f.bbox_norm[1]) >= 0.18)
                    })
                })
                .unwrap_or(false)
        {
            continue;
        }

        let dur = (clip.out_sec - clip.in_sec).max(0.1);
        let samples: Vec<f64> = if is_still {
            vec![0.0]
        } else {
            [0.20_f64, 0.45, 0.70]
                .into_iter()
                .map(|f| {
                    (clip.in_sec + dur * f)
                        .clamp(clip.in_sec, (clip.out_sec - 0.05).max(clip.in_sec))
                })
                .collect()
        };

        let ts = insp.get(idx).map(|c| c.timeline_start_sec).unwrap_or(0.0);

        for sample_t in samples {
            let Ok(rgba) = crate::storyboard::extract_scaled_rgba_frame(path, sample_t, 320, 180)
            else {
                continue;
            };
            let Some((q_left, q_right)) = detect_wide_horizontal_title_span(&rgba, 320, 180) else {
                continue;
            };
            let local_t = if is_still {
                0.0
            } else {
                (sample_t - clip.in_sec).max(0.0)
            };
            let cx = eval_clip_crop_x(clip, local_t);
            let (xl, xr) = crate::reframe::portrait_visible_x_range(cx, src_ar, can_ar);
            let clipped_left = (xl - q_left).max(0.0);
            let clipped_right = (q_right - xr).max(0.0);
            let span_w = (q_right - q_left).max(0.01);
            let clipped_ratio = (clipped_left + clipped_right) / span_w;
            if clipped_ratio >= 0.15 && (q_left < xl - 0.03 || q_right > xr + 0.03) {
                clipped_title_count += 1;
                issues.push(TitleFramingIssue {
                    clip_id: clip.id.clone(),
                    code: "wide_title_clipped".to_string(),
                    time_sec: round2(ts + local_t),
                    title_left_x: (q_left * 1000.0).round() / 1000.0,
                    title_right_x: (q_right * 1000.0).round() / 1000.0,
                    visible_left_x: (xl * 1000.0).round() / 1000.0,
                    visible_right_x: (xr * 1000.0).round() / 1000.0,
                    clipped_ratio: (clipped_ratio * 1000.0).round() / 1000.0,
                    message: format!(
                        "Clip '{}' wide title [{q_left:.2}..{q_right:.2}] is {:.0}% clipped by Cover crop [{xl:.2}..{xr:.2}]",
                        clip.id,
                        clipped_ratio * 100.0
                    ),
                });
                break;
            }
        }
    }

    let title_framing_score_0_100 = 100u32.saturating_sub((clipped_title_count as u32) * 20);
    if title_framing_score_0_100 < 100 {
        suggestions.push(
            "Run `timeline fix-title-framing` to switch clipped wide title-card clips to BlurFill so full typography stays legible."
                .to_string(),
        );
    }

    Ok(TitleFramingAuditReport {
        clips_checked,
        clipped_title_count,
        title_framing_score_0_100,
        issues,
        suggestions,
    })
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DialogueOverlapIssue {
    pub clip_id: String,
    pub neighbor_clip_id: String,
    pub code: String,
    pub time_sec: f64,
    pub overlap_sec: f64,
    pub clash_ms: u32,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DialogueOverlapAuditReport {
    pub boundaries_checked: usize,
    pub j_cut_clashes: usize,
    pub l_cut_clashes: usize,
    pub overlap_score_0_100: u32,
    pub issues: Vec<DialogueOverlapIssue>,
    pub suggestions: Vec<String>,
}

/// Pure read-only Pillar #16 audit: detects J-cut / L-cut boundaries where BOTH clips carry
/// active dynamic speech simultaneously (`>= 75ms`, skipping ambient noise / rain beds & VO).
pub fn audit_dialogue_overlaps(
    project: &TimelineProject,
) -> Result<DialogueOverlapAuditReport, RenderError> {
    let insp = project.inspect().video_clips;
    let vo_ranges: Vec<(f64, f64)> = project
        .audio_beds
        .iter()
        .filter(|b| b.kind == AudioBedKind::Voiceover)
        .map(|b| {
            (
                b.start_sec,
                b.end_sec.unwrap_or(project.total_duration_sec()),
            )
        })
        .collect();
    let covered_by_vo =
        |cut_t: f64| -> bool { vo_ranges.iter().any(|&(vs, ve)| cut_t >= vs && cut_t <= ve) };

    let mut boundaries_checked = 0_usize;
    let mut j_cut_clashes = 0_usize;
    let mut l_cut_clashes = 0_usize;
    let mut issues = Vec::new();
    let mut suggestions = Vec::new();

    for i in 1..project.video_track.len() {
        let prev = &project.video_track[i - 1];
        let cur = &project.video_track[i];
        let cut_t = insp.get(i).map(|c| c.timeline_start_sec).unwrap_or(0.0);
        if covered_by_vo(cut_t) {
            continue;
        }
        if prev.mute
            || cur.mute
            || prev.volume < 0.55
            || cur.volume < 0.55
            || crate::render::is_still_image_path(&prev.source)
            || crate::render::is_still_image_path(&cur.source)
        {
            continue;
        }
        let lead = cur.audio_lead_sec;
        let lag = prev.audio_lag_sec;
        if lead <= 0.01 && lag <= 0.01 {
            continue;
        }
        let prev_path = Path::new(&prev.source);
        let cur_path = Path::new(&cur.source);
        if !prev_path.exists() || !cur_path.exists() {
            continue;
        }
        let (Ok(prev_info), Ok(cur_info)) = (probe_media(prev_path), probe_media(cur_path)) else {
            continue;
        };
        if !prev_info.has_audio || !cur_info.has_audio {
            continue;
        }
        boundaries_checked += 1;

        let (Some((prev_p85, prev_p15)), Some((cur_p85, cur_p15))) = (
            clip_speech_stats_db(prev_path, prev.in_sec, prev.out_sec),
            clip_speech_stats_db(cur_path, cur.in_sec, cur.out_sec),
        ) else {
            continue;
        };
        // Require real dynamic speech on BOTH sides (preserves ambient rain / room-tone J-cuts).
        if prev_p85 < -34.0 || (prev_p85 - prev_p15) < 7.5 {
            continue;
        }
        if cur_p85 < -34.0 || (cur_p85 - cur_p15) < 7.5 {
            continue;
        }
        let prev_hot = (prev_p85 - 10.0).max(-28.0);
        let cur_hot = (cur_p85 - 10.0).max(-28.0);

        if lead > 0.01 {
            let ov = lead
                .min((prev.out_sec - prev.in_sec).max(0.0))
                .min(cur.in_sec.max(0.0));
            if ov >= 0.075
                && let (Some(env_prev), Some(env_cur)) = (
                    probe_speech_band_envelope(prev_path, (prev.out_sec - ov).max(0.0), ov),
                    probe_speech_band_envelope(cur_path, (cur.in_sec - ov).max(0.0), ov),
                )
            {
                let n = env_prev.len().min(env_cur.len());
                let clash_frames = (0..n)
                    .filter(|&k| env_prev[k] > prev_hot && env_cur[k] > cur_hot)
                    .count();
                if clash_frames >= 3 {
                    let clash_ms = (clash_frames as u32) * 25;
                    j_cut_clashes += 1;
                    issues.push(DialogueOverlapIssue {
                        clip_id: cur.id.clone(),
                        neighbor_clip_id: prev.id.clone(),
                        code: "j_cut_speech_clash".to_string(),
                        time_sec: round2(cut_t),
                        overlap_sec: round2(ov),
                        clash_ms,
                        message: format!(
                            "J-cut into '{}' ({lead:.2}s) clashes with active speech tail of '{}' ({clash_ms}ms)",
                            cur.id, prev.id
                        ),
                    });
                }
            }
        }

        if lag > 0.01 {
            let ov = lag
                .min((prev_info.duration_sec - prev.out_sec).max(0.0))
                .min((cur.out_sec - cur.in_sec).max(0.0));
            if ov >= 0.075
                && let (Some(env_prev), Some(env_cur)) = (
                    probe_speech_band_envelope(prev_path, prev.out_sec, ov),
                    probe_speech_band_envelope(cur_path, cur.in_sec, ov),
                )
            {
                let n = env_prev.len().min(env_cur.len());
                let clash_frames = (0..n)
                    .filter(|&k| env_prev[k] > prev_hot && env_cur[k] > cur_hot)
                    .count();
                if clash_frames >= 3 {
                    let clash_ms = (clash_frames as u32) * 25;
                    l_cut_clashes += 1;
                    issues.push(DialogueOverlapIssue {
                        clip_id: prev.id.clone(),
                        neighbor_clip_id: cur.id.clone(),
                        code: "l_cut_speech_clash".to_string(),
                        time_sec: round2(cut_t),
                        overlap_sec: round2(ov),
                        clash_ms,
                        message: format!(
                            "L-cut from '{}' ({lag:.2}s) clashes with active speech head of '{}' ({clash_ms}ms)",
                            prev.id, cur.id
                        ),
                    });
                }
            }
        }
    }

    let overlap_score_0_100 = 100u32.saturating_sub(((j_cut_clashes + l_cut_clashes) as u32) * 20);
    if overlap_score_0_100 < 100 {
        suggestions.push(
            "Run `timeline clean-dialogue-overlaps` to trim colliding J-cut / L-cut dialogue overlaps cleanly."
                .to_string(),
        );
    }

    Ok(DialogueOverlapAuditReport {
        boundaries_checked,
        j_cut_clashes,
        l_cut_clashes,
        overlap_score_0_100,
        issues,
        suggestions,
    })
}
