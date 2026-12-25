use std::fs;
use std::path::{Path, PathBuf};

use ebur128::{EbuR128, Mode};
use hound::{SampleFormat, WavReader, WavSpec, WavWriter};
use serde::{Deserialize, Serialize};

use crate::analyzer::analyze_wav;
use crate::catalog::AssetError;

const SILENCE_FLOOR_DB: f64 = -96.0;
const PEAK_CEILING_LINEAR: f64 = 0.8912; // <= -1.0 dBFS (0.8912509) even after 16-bit quantization

fn default_target_lufs() -> f64 {
    -14.0
}

fn default_silence_db() -> f64 {
    -38.0
}

fn default_min_silence_sec() -> f64 {
    0.25
}

fn default_min_hit_dur_sec() -> f64 {
    0.05
}

fn default_pre_pad_sec() -> f64 {
    0.015
}

fn default_post_pad_sec() -> f64 {
    0.04
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SplitVariationsOptions {
    pub out_dir: PathBuf,
    pub prefix: String,
    #[serde(default = "default_target_lufs")]
    pub target_lufs: f64,
    #[serde(default = "default_silence_db")]
    pub silence_db: f64,
    #[serde(default = "default_min_silence_sec")]
    pub min_silence_sec: f64,
    #[serde(default = "default_min_hit_dur_sec")]
    pub min_hit_dur_sec: f64,
    #[serde(default = "default_pre_pad_sec")]
    pub pre_pad_sec: f64,
    #[serde(default = "default_post_pad_sec")]
    pub post_pad_sec: f64,
}

impl Default for SplitVariationsOptions {
    fn default() -> Self {
        Self {
            out_dir: PathBuf::from("."),
            prefix: "variation".to_string(),
            target_lufs: default_target_lufs(),
            silence_db: default_silence_db(),
            min_silence_sec: default_min_silence_sec(),
            min_hit_dur_sec: default_min_hit_dur_sec(),
            pre_pad_sec: default_pre_pad_sec(),
            post_pad_sec: default_post_pad_sec(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SplitVariationItem {
    pub index: usize,
    pub path: PathBuf,
    pub source_start_sec: f64,
    pub source_end_sec: f64,
    pub duration_sec: f64,
    pub lufs_integrated: f64,
    pub gain_db_applied: f64,
    pub hit_point_sec: f64,
    pub peak_dbfs: f64,
    pub rms_dbfs: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SplitVariationsResult {
    pub source_path: PathBuf,
    pub target_lufs: f64,
    pub variations: Vec<SplitVariationItem>,
}

fn linear_to_dbfs(amp: f64) -> f64 {
    if amp <= 1e-12 {
        SILENCE_FLOOR_DB
    } else {
        (20.0 * amp.log10()).max(SILENCE_FLOOR_DB)
    }
}

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

fn round3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

pub(crate) fn read_wav_f32(path: &Path) -> Result<(WavSpec, Vec<f32>), AssetError> {
    let mut reader = WavReader::open(path)?;
    let spec = reader.spec();
    let interleaved = match (spec.sample_format, spec.bits_per_sample) {
        (SampleFormat::Float, 32) => reader
            .samples::<f32>()
            .collect::<Result<Vec<_>, _>>()?
            .into_iter()
            .map(|s| {
                if s.is_finite() {
                    s.clamp(-1.0, 1.0)
                } else {
                    0.0
                }
            })
            .collect(),
        (SampleFormat::Int, bits) if bits > 0 && bits <= 32 => {
            let max_amp = ((1_i64 << (bits.saturating_sub(1))) as f64).max(1.0);
            reader
                .samples::<i32>()
                .collect::<Result<Vec<_>, _>>()?
                .into_iter()
                .map(|s| (s as f64 / max_amp).clamp(-1.0, 1.0) as f32)
                .collect()
        }
        (fmt, bits) => {
            return Err(AssetError::UnsupportedWavFormat { format: fmt, bits });
        }
    };
    Ok((spec, interleaved))
}

pub(crate) fn write_wav_f32(
    path: &Path,
    in_spec: WavSpec,
    samples: &[f32],
) -> Result<(), AssetError> {
    let out_spec = match (in_spec.sample_format, in_spec.bits_per_sample) {
        (SampleFormat::Float, 32) => WavSpec {
            channels: in_spec.channels.max(1),
            sample_rate: in_spec.sample_rate.max(1),
            bits_per_sample: 32,
            sample_format: SampleFormat::Float,
        },
        (SampleFormat::Int, 24) => WavSpec {
            channels: in_spec.channels.max(1),
            sample_rate: in_spec.sample_rate.max(1),
            bits_per_sample: 24,
            sample_format: SampleFormat::Int,
        },
        (SampleFormat::Int, 32) => WavSpec {
            channels: in_spec.channels.max(1),
            sample_rate: in_spec.sample_rate.max(1),
            bits_per_sample: 32,
            sample_format: SampleFormat::Int,
        },
        _ => WavSpec {
            channels: in_spec.channels.max(1),
            sample_rate: in_spec.sample_rate.max(1),
            bits_per_sample: 16,
            sample_format: SampleFormat::Int,
        },
    };

    let mut writer = WavWriter::create(path, out_spec)?;
    match (out_spec.sample_format, out_spec.bits_per_sample) {
        (SampleFormat::Float, 32) => {
            for &s in samples {
                writer.write_sample(s.clamp(-1.0, 1.0))?;
            }
        }
        (SampleFormat::Int, 24) => {
            let max_i = ((1_i64 << 23) - 1) as f64;
            for &s in samples {
                let v = (s.clamp(-1.0, 1.0) as f64 * max_i).round() as i32;
                writer.write_sample(v)?;
            }
        }
        (SampleFormat::Int, 32) => {
            let max_i = i32::MAX as f64;
            for &s in samples {
                let v = (s.clamp(-1.0, 1.0) as f64 * max_i).round() as i32;
                writer.write_sample(v)?;
            }
        }
        _ => {
            let max_i = i16::MAX as f64;
            for &s in samples {
                let v = (s.clamp(-1.0, 1.0) as f64 * max_i).round() as i16;
                writer.write_sample(v)?;
            }
        }
    }
    writer.finalize()?;
    Ok(())
}

/// Measures EBU R128 loudness in LUFS for interleaved f32 samples with explicit
/// fallback for short `< 400ms` transient hits:
/// `loudness_global` -> `loudness_shortterm` (>= 3s) -> `loudness_momentary` (>= 0.4s)
/// -> `loudness_window` -> RMS-calibrated LUFS.
pub fn measure_lufs_f32(
    interleaved: &[f32],
    channels: u16,
    sample_rate: u32,
) -> Result<f64, AssetError> {
    let ch = channels.max(1) as usize;
    let sr = sample_rate.max(1);
    let total_frames = interleaved.len() / ch;
    if total_frames == 0 {
        return Ok(SILENCE_FLOOR_DB);
    }

    let duration_sec = total_frames as f64 / sr as f64;
    let mut ebu = EbuR128::new(ch as u32, sr, Mode::I | Mode::S | Mode::M)
        .map_err(|e| AssetError::Loudness(e.to_string()))?;

    let step_frames = ((sr as f64) * 0.05).round().max(1.0) as usize;
    let step_samples = step_frames * ch;
    let mut max_shortterm = f64::NEG_INFINITY;
    let mut max_momentary = f64::NEG_INFINITY;

    for chunk in interleaved.chunks(step_samples) {
        ebu.add_frames_f32(chunk)
            .map_err(|e| AssetError::Loudness(e.to_string()))?;
        if let Ok(s) = ebu.loudness_shortterm()
            && s.is_finite()
            && s > -70.0
            && s > max_shortterm
        {
            max_shortterm = s;
        }
        if let Ok(m) = ebu.loudness_momentary()
            && m.is_finite()
            && m > -70.0
            && m > max_momentary
        {
            max_momentary = m;
        }
    }

    if let Ok(global) = ebu.loudness_global()
        && global.is_finite()
        && global > -70.0
    {
        return Ok(global);
    }
    if duration_sec >= 3.0 && max_shortterm.is_finite() && max_shortterm > -70.0 {
        return Ok(max_shortterm);
    }
    if duration_sec >= 0.4 && max_momentary.is_finite() && max_momentary > -70.0 {
        return Ok(max_momentary);
    }

    let dur_ms = ((total_frames as u64 * 1000) / sr as u64) as u32;
    if dur_ms >= 20
        && let Ok(win_lufs) = ebu.loudness_window(dur_ms.min(400))
        && win_lufs.is_finite()
        && win_lufs > -70.0
    {
        return Ok(win_lufs);
    }

    // RMS-calibrated LUFS fallback for ultra-short hits (< 20ms or below EBU gating).
    let mut channel_sum_sq = vec![0.0_f64; ch];
    for frame in interleaved.chunks_exact(ch) {
        for (c, &s) in frame.iter().enumerate() {
            let v = s as f64;
            channel_sum_sq[c] += v * v;
        }
    }
    let total_energy: f64 = channel_sum_sq.iter().map(|s| s / total_frames as f64).sum();
    if total_energy <= 1e-18 {
        Ok(SILENCE_FLOOR_DB)
    } else {
        Ok((-0.691 + 10.0 * total_energy.log10()).max(SILENCE_FLOOR_DB))
    }
}

/// Measures EBU R128 loudness in LUFS directly from a WAV file.
pub fn measure_wav_lufs(path: &Path) -> Result<f64, AssetError> {
    let (spec, samples) = read_wav_f32(path)?;
    measure_lufs_f32(&samples, spec.channels, spec.sample_rate)
}

fn soft_limit_peak(sample: f64, ceiling: f64) -> f64 {
    let abs = sample.abs();
    let knee = ceiling * 0.8;
    if abs <= knee {
        sample
    } else {
        let headroom = ceiling - knee;
        let excess = abs - knee;
        let limited = knee + headroom * (excess / headroom).tanh();
        sample.signum() * limited.min(ceiling)
    }
}

pub fn split_audio_variations(
    wav_path: &Path,
    opts: &SplitVariationsOptions,
) -> Result<SplitVariationsResult, AssetError> {
    if opts.prefix.trim().is_empty() {
        return Err(AssetError::InvalidPack(
            "split-variations prefix must not be empty".to_string(),
        ));
    }

    let (spec, interleaved) = read_wav_f32(wav_path)?;
    let channels = spec.channels.max(1) as usize;
    let sample_rate = spec.sample_rate.max(1);
    let total_frames = interleaved.len() / channels;

    if total_frames == 0 {
        return Ok(SplitVariationsResult {
            source_path: wav_path.to_path_buf(),
            target_lufs: opts.target_lufs,
            variations: Vec::new(),
        });
    }

    let win_len = ((sample_rate as f64) * 0.01).round().max(1.0) as usize;
    let mut mono = Vec::with_capacity(total_frames);
    for frame in interleaved.chunks_exact(channels) {
        let sum: f64 = frame.iter().map(|&s| s as f64).sum();
        mono.push(sum / channels as f64);
    }

    let mut active_runs: Vec<(usize, usize)> = Vec::new();
    let mut current_start: Option<usize> = None;

    for (idx, chunk) in mono.chunks(win_len).enumerate() {
        let sum_sq: f64 = chunk.iter().map(|v| v * v).sum();
        let rms = (sum_sq / chunk.len() as f64).sqrt();
        let db = linear_to_dbfs(rms);
        let frame_start = idx * win_len;
        let frame_end = ((idx + 1) * win_len).min(total_frames);

        if db >= opts.silence_db {
            if current_start.is_none() {
                current_start = Some(frame_start);
            }
        } else if let Some(start) = current_start.take() {
            active_runs.push((start, frame_start));
        }
        if frame_end == total_frames
            && let Some(start) = current_start.take()
        {
            active_runs.push((start, total_frames));
        }
    }

    // Merge islands separated by less than min_silence_sec.
    let min_silence_frames = (opts.min_silence_sec.max(0.0) * sample_rate as f64).round() as usize;
    let mut merged: Vec<(usize, usize)> = Vec::with_capacity(active_runs.len());
    for (start, end) in active_runs {
        if let Some(last) = merged.last_mut() {
            if start.saturating_sub(last.1) < min_silence_frames {
                last.1 = end;
            } else {
                merged.push((start, end));
            }
        } else {
            merged.push((start, end));
        }
    }

    // Filter islands shorter than min_hit_dur_sec.
    let min_hit_frames = (opts.min_hit_dur_sec.max(0.0) * sample_rate as f64).round() as usize;
    let kept: Vec<(usize, usize)> = merged
        .into_iter()
        .filter(|&(s, e)| e.saturating_sub(s) >= min_hit_frames)
        .collect();

    if kept.is_empty() {
        return Ok(SplitVariationsResult {
            source_path: wav_path.to_path_buf(),
            target_lufs: opts.target_lufs,
            variations: Vec::new(),
        });
    }

    fs::create_dir_all(&opts.out_dir)?;

    let pre_frames = (opts.pre_pad_sec.max(0.0) * sample_rate as f64).round() as usize;
    let post_frames = (opts.post_pad_sec.max(0.0) * sample_rate as f64).round() as usize;

    let mut variations = Vec::with_capacity(kept.len());
    for (idx, &(raw_start, raw_end)) in kept.iter().enumerate() {
        let prev_limit = if idx == 0 {
            0
        } else {
            let prev_end = kept[idx - 1].1;
            prev_end + (raw_start - prev_end) / 2
        };
        let next_limit = if idx + 1 >= kept.len() {
            total_frames
        } else {
            let next_start = kept[idx + 1].0;
            raw_end + (next_start - raw_end) / 2
        };

        let start_frame = raw_start.saturating_sub(pre_frames).max(prev_limit);
        let end_frame = (raw_end + post_frames).min(next_limit).min(total_frames);

        let slice = &interleaved[start_frame * channels..end_frame * channels];
        let in_lufs = measure_lufs_f32(slice, spec.channels, sample_rate)?;
        let gain_db = (opts.target_lufs - in_lufs).clamp(-40.0, 40.0);
        let gain_lin = 10_f64.powf(gain_db / 20.0);

        let normalized: Vec<f32> = slice
            .iter()
            .map(|&s| soft_limit_peak((s as f64) * gain_lin, PEAK_CEILING_LINEAR) as f32)
            .collect();

        let filename = format!("{}_var_{:02}.wav", opts.prefix.trim(), idx + 1);
        let out_path = opts.out_dir.join(filename);
        write_wav_f32(&out_path, spec, &normalized)?;

        let out_lufs = measure_wav_lufs(&out_path)?;
        let analysis = analyze_wav(&out_path)?;

        variations.push(SplitVariationItem {
            index: idx + 1,
            path: out_path,
            source_start_sec: round3(start_frame as f64 / sample_rate as f64),
            source_end_sec: round3(end_frame as f64 / sample_rate as f64),
            duration_sec: analysis.duration_sec,
            lufs_integrated: round2(out_lufs),
            gain_db_applied: round2(gain_db),
            hit_point_sec: analysis.hit_point_sec,
            peak_dbfs: analysis.peak_dbfs,
            rms_dbfs: analysis.rms_dbfs,
        });
    }

    Ok(SplitVariationsResult {
        source_path: wav_path.to_path_buf(),
        target_lufs: opts.target_lufs,
        variations,
    })
}
