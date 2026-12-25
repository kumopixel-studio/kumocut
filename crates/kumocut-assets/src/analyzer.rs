use std::path::Path;

use hound::{SampleFormat, WavReader};
use serde::{Deserialize, Serialize};

use crate::catalog::AssetError;

const SILENCE_FLOOR_DB: f64 = -96.0;
const BASE_TRIM_THRESHOLD_DB: f64 = -40.0;
const RELATIVE_TRIM_BELOW_PEAK_DB: f64 = 30.0;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AudioAnalysis {
    pub duration_sec: f64,
    pub sample_rate: u32,
    pub channels: u16,
    pub peak_dbfs: f64,
    pub rms_dbfs: f64,
    pub trim_start_sec: f64,
    pub trim_end_sec: f64,
    pub hit_point_sec: f64,
}

fn linear_to_dbfs(amp: f64) -> f64 {
    if amp <= 1e-12 {
        SILENCE_FLOOR_DB
    } else {
        (20.0 * amp.log10()).max(SILENCE_FLOOR_DB)
    }
}

pub fn analyze_wav(path: &Path) -> Result<AudioAnalysis, AssetError> {
    let mut reader = WavReader::open(path)?;
    let spec = reader.spec();
    let channels = spec.channels.max(1);
    let sample_rate = spec.sample_rate.max(1);

    let interleaved: Vec<f32> = match (spec.sample_format, spec.bits_per_sample) {
        (SampleFormat::Float, 32) => reader
            .samples::<f32>()
            .collect::<Result<Vec<_>, _>>()?
            .into_iter()
            .map(|s| s.clamp(-1.0, 1.0))
            .collect(),
        (SampleFormat::Int, bits) if bits <= 32 => {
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

    let ch_usize = channels as usize;
    let total_frames = interleaved.len() / ch_usize;
    if total_frames == 0 {
        return Ok(AudioAnalysis {
            duration_sec: 0.0,
            sample_rate,
            channels,
            peak_dbfs: SILENCE_FLOOR_DB,
            rms_dbfs: SILENCE_FLOOR_DB,
            trim_start_sec: 0.0,
            trim_end_sec: 0.0,
            hit_point_sec: 0.0,
        });
    }

    let duration_sec = total_frames as f64 / sample_rate as f64;
    let mut mono = Vec::with_capacity(total_frames);
    let mut peak = 0.0_f64;
    let mut sum_sq = 0.0_f64;

    for frame in interleaved.chunks_exact(ch_usize) {
        let mut acc = 0.0_f64;
        for &s in frame {
            acc += s as f64;
        }
        let m = acc / ch_usize as f64;
        let abs = m.abs();
        if abs > peak {
            peak = abs;
        }
        sum_sq += m * m;
        mono.push(m);
    }

    let overall_rms = (sum_sq / total_frames as f64).sqrt();
    let peak_dbfs = linear_to_dbfs(peak);
    let rms_dbfs = linear_to_dbfs(overall_rms);

    let win_len = ((sample_rate as f64) * 0.01).round().max(1.0) as usize;
    let mut frame_rms_db = Vec::with_capacity(total_frames.div_ceil(win_len));
    let mut max_win_rms = -1.0_f64;
    let mut max_win_idx = 0_usize;

    for (idx, chunk) in mono.chunks(win_len).enumerate() {
        let c_sum_sq: f64 = chunk.iter().map(|v| v * v).sum();
        let c_rms = (c_sum_sq / chunk.len() as f64).sqrt();
        if c_rms > max_win_rms {
            max_win_rms = c_rms;
            max_win_idx = idx;
        }
        frame_rms_db.push(linear_to_dbfs(c_rms));
    }

    let threshold_db = BASE_TRIM_THRESHOLD_DB.max(peak_dbfs - RELATIVE_TRIM_BELOW_PEAK_DB);
    let first_active = frame_rms_db.iter().position(|&db| db >= threshold_db);
    let last_active = frame_rms_db.iter().rposition(|&db| db >= threshold_db);

    let (trim_start_sec, trim_end_sec) = match (first_active, last_active) {
        (Some(start_i), Some(end_i)) => {
            let start_s = (start_i * win_len) as f64 / sample_rate as f64;
            let end_s = (((end_i + 1) * win_len).min(total_frames)) as f64 / sample_rate as f64;
            (start_s, end_s)
        }
        _ => (0.0, duration_sec),
    };

    let hit_frame = (max_win_idx * win_len + win_len / 2).min(total_frames.saturating_sub(1));
    let hit_point_sec = hit_frame as f64 / sample_rate as f64;

    Ok(AudioAnalysis {
        duration_sec: round3(duration_sec),
        sample_rate,
        channels,
        peak_dbfs: round2(peak_dbfs),
        rms_dbfs: round2(rms_dbfs),
        trim_start_sec: round3(trim_start_sec),
        trim_end_sec: round3(trim_end_sec),
        hit_point_sec: round3(hit_point_sec),
    })
}

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

fn round3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}
