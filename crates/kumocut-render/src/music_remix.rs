use std::fs;
use std::path::Path;

use hound::{SampleFormat, WavSpec, WavWriter};
use serde::{Deserialize, Serialize};

use kumocut_timeline::VoicePolishPreset;

use crate::audit::analyze_audio_energy_with_spacing;
use crate::ffmpeg::{RenderError, ensure_ffmpeg, run_command};
use crate::probe::probe_media;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EnhanceSpeechReport {
    pub input_path: String,
    pub output_path: String,
    pub preset: String,
    pub duration_sec: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BgmRemixReport {
    pub input_path: String,
    pub output_path: String,
    pub input_duration_sec: f64,
    pub target_duration_sec: f64,
    pub output_duration_sec: f64,
    pub splice_points_sec: Vec<f64>,
    pub method: String,
}

/// Returns the FFmpeg broadcast vocal DSP filter chain for a given `VoicePolishPreset`.
pub fn voice_preset_filter(preset: VoicePolishPreset) -> &'static str {
    match preset {
        VoicePolishPreset::Standard => {
            "highpass=f=85,afftdn=nf=-25,equalizer=f=3200:t=q:w=1.2:g=2.5,acompressor=threshold=-18dB:ratio=3:attack=8:release=120"
        }
        VoicePolishPreset::PodcastStudio => {
            "highpass=f=80,adeclick,afftdn=nf=-25,deesser=i=0.35,equalizer=f=260:t=q:w=1.2:g=-2.0,equalizer=f=3200:t=q:w=1.1:g=2.4,acompressor=threshold=-20dB:ratio=3.5:attack=8:release=140,alimiter=limit=0.89"
        }
        VoicePolishPreset::VoiceIsolation => {
            "highpass=f=90,adeclick,agate=threshold=-38dB:ratio=3:attack=5:release=120,afftdn=nf=-20,deesser=i=0.4,speechnorm=e=6:r=0.0005,alimiter=limit=0.89"
        }
        VoicePolishPreset::BroadcastWarm => {
            "highpass=f=75,adeclick,afftdn=nf=-28,deesser=i=0.25,equalizer=f=140:t=q:w=1.0:g=1.6,equalizer=f=3000:t=q:w=1.2:g=2.0,acompressor=threshold=-19dB:ratio=3.0:attack=10:release=160,alimiter=limit=0.89"
        }
    }
}

/// Applies studio vocal enhancement to a standalone audio/video file, outputting 48 kHz stereo PCM16 WAV.
pub fn enhance_speech_file(
    input: &Path,
    output: &Path,
    preset: VoicePolishPreset,
) -> Result<EnhanceSpeechReport, RenderError> {
    ensure_ffmpeg()?;
    if !input.exists() {
        return Err(RenderError::Probe(format!(
            "speech input does not exist: {}",
            input.display()
        )));
    }
    if let Some(parent) = output.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }

    let filter = voice_preset_filter(preset);
    let args = vec![
        "-y".to_string(),
        "-i".to_string(),
        input.to_string_lossy().to_string(),
        "-vn".to_string(),
        "-af".to_string(),
        filter.to_string(),
        "-ar".to_string(),
        "48000".to_string(),
        "-ac".to_string(),
        "2".to_string(),
        "-c:a".to_string(),
        "pcm_s16le".to_string(),
        output.to_string_lossy().to_string(),
    ];
    run_command("ffmpeg", &args)?;
    let info = probe_media(output)?;
    let preset_name = match preset {
        VoicePolishPreset::Standard => "standard",
        VoicePolishPreset::PodcastStudio => "podcast_studio",
        VoicePolishPreset::VoiceIsolation => "voice_isolation",
        VoicePolishPreset::BroadcastWarm => "broadcast_warm",
    };

    Ok(EnhanceSpeechReport {
        input_path: input.to_string_lossy().to_string(),
        output_path: output.to_string_lossy().to_string(),
        preset: preset_name.to_string(),
        duration_sec: (info.duration_sec * 1000.0).round() / 1000.0,
    })
}

/// Smart music remix (Premiere Remix-style): reshapes any BGM track to `target_duration_sec`
/// by splicing on musically similar bar boundaries (`4-band spectral cosine similarity`) so the
/// **authentic musical ending** lands smoothly at `target_duration_sec` with equal-power crossfades.
pub fn remix_bgm_to_duration(
    bgm_path: &Path,
    target_duration_sec: f64,
    out_wav: &Path,
) -> Result<BgmRemixReport, RenderError> {
    ensure_ffmpeg()?;
    if !bgm_path.exists() {
        return Err(RenderError::Probe(format!(
            "BGM file does not exist: {}",
            bgm_path.display()
        )));
    }
    let target = target_duration_sec.max(2.0);
    let sr = 48_000_usize;
    let channels = 2_usize;

    // Decode 48 kHz stereo f32le PCM into memory.
    let args = vec![
        "-v".to_string(),
        "error".to_string(),
        "-i".to_string(),
        bgm_path.to_string_lossy().to_string(),
        "-vn".to_string(),
        "-ac".to_string(),
        channels.to_string(),
        "-ar".to_string(),
        sr.to_string(),
        "-f".to_string(),
        "f32le".to_string(),
        "-".to_string(),
    ];
    let out = run_command("ffmpeg", &args)?;
    let raw_f32: Vec<f32> = out
        .stdout
        .as_chunks::<4>()
        .0
        .iter()
        .map(|c| f32::from_le_bytes(*c))
        .collect();
    let total_frames = raw_f32.len() / channels;
    if total_frames < sr {
        return Err(RenderError::Probe(format!(
            "BGM file is too short to remix: {}",
            bgm_path.display()
        )));
    }
    let src_dur = total_frames as f64 / sr as f64;

    if (src_dur - target).abs() <= 0.35 {
        write_stereo_wav_f32(out_wav, &raw_f32[..total_frames * 2], sr as u32)?;
        return Ok(BgmRemixReport {
            input_path: bgm_path.to_string_lossy().to_string(),
            output_path: out_wav.to_string_lossy().to_string(),
            input_duration_sec: round3(src_dur),
            target_duration_sec: round3(target),
            output_duration_sec: round3(src_dur),
            splice_points_sec: Vec::new(),
            method: "passthrough".to_string(),
        });
    }

    // Build bar grid from real beat engine (fallback to uniform 2.0s bars if track is ambient/unbeated).
    let energy = analyze_audio_energy_with_spacing(bgm_path, 0.25, 24, 0.4).ok();
    let mut bars: Vec<f64> = energy
        .as_ref()
        .map(|e| e.bars_sec.clone())
        .unwrap_or_default();
    if bars.len() < 6 {
        let step = 2.0_f64;
        bars.clear();
        let mut t = 0.0;
        while t + step < src_dur {
            bars.push(t);
            t += step;
        }
    }
    // Ensure start & end sentinels cleanly bracket the track.
    if bars.first().copied().unwrap_or(1.0) > 0.2 {
        bars.insert(0, 0.0);
    }
    if src_dur - bars.last().copied().unwrap_or(0.0) > 1.0 {
        bars.push(src_dur);
    }

    // Compute compact 4-band spectral fingerprint (sub, low, mid, high RMS) per bar.
    let mut fps: Vec<[f64; 4]> = Vec::with_capacity(bars.len().saturating_sub(1));
    for w in bars.windows(2) {
        let f0 = ((w[0] * sr as f64) as usize).min(total_frames);
        let f1 = ((w[1] * sr as f64) as usize).min(total_frames);
        fps.push(compute_bar_fingerprint(&raw_f32, f0, f1, sr));
    }

    let xfade_frames = ((0.15 * sr as f64) as usize).min(total_frames / 8);
    let mut splice_points_sec = Vec::new();
    let (mixed, method) = if src_dur > target {
        // SHORTEN: keep intro [0..bar_i], jump to outro [bar_j..src_dur] matching duration & timbre!
        let mut best_pair = (0_usize, fps.len().saturating_sub(1));
        let mut best_score = f64::NEG_INFINITY;
        for i in 1..fps.len().saturating_sub(2) {
            let t_i = bars[i];
            if t_i < 2.0 || t_i >= target - 1.5 {
                continue;
            }
            for j in (i + 1)..fps.len() {
                let tail_dur = src_dur - bars[j];
                if tail_dur < 2.0 {
                    continue;
                }
                let out_est = t_i + tail_dur;
                let err = (out_est - target).abs();
                if err > 4.5 {
                    continue;
                }
                let sim = cosine_sim(&fps[i.saturating_sub(1)], &fps[j]);
                let score = sim * 1.4 - err * 0.35;
                if score > best_score {
                    best_score = score;
                    best_pair = (i, j);
                }
            }
        }
        let (bi, bj) = best_pair;
        let frame_i = ((bars[bi] * sr as f64) as usize).clamp(xfade_frames, total_frames);
        let frame_j = ((bars[bj] * sr as f64) as usize).clamp(0, total_frames - xfade_frames);
        let mut buf = crossfade_join(
            &raw_f32[..frame_i * 2],
            &raw_f32[frame_j * 2..total_frames * 2],
            xfade_frames,
        );
        splice_points_sec.push(round3(bars[bi]));
        fit_buffer_to_target(&mut buf, target, sr);
        (buf, "shorten_bar_splice".to_string())
    } else {
        // EXTEND: keep intro, repeat highest-similarity loop body `(bar_a -> bar_b)`, land on real outro!
        let n_bars = fps.len();
        let mut best_loop = (
            1_usize.min(n_bars.saturating_sub(2)),
            n_bars.saturating_sub(2).max(2),
        );
        let mut best_sim = f64::NEG_INFINITY;
        for a in 1..n_bars.saturating_sub(2) {
            for b in (a + 2)..n_bars.saturating_sub(1) {
                let span = bars[b] - bars[a];
                if !(4.0..=24.0).contains(&span) {
                    continue;
                }
                let sim = cosine_sim(&fps[b.saturating_sub(1)], &fps[a]);
                if sim > best_sim {
                    best_sim = sim;
                    best_loop = (a, b);
                }
            }
        }
        let (ba, bb) = best_loop;
        let fa =
            ((bars[ba] * sr as f64) as usize).clamp(0, total_frames.saturating_sub(xfade_frames));
        let fb = ((bars[bb] * sr as f64) as usize).clamp(fa + xfade_frames, total_frames);
        let mut buf = raw_f32[..fb * 2].to_vec();
        let loop_slice = &raw_f32[fa * 2..fb * 2];
        let outro_slice = &raw_f32[fb * 2..total_frames * 2];
        let target_frames = (target * sr as f64) as usize;
        let outro_frames = outro_slice.len() / 2;

        while (buf.len() / 2) + outro_frames < target_frames {
            splice_points_sec.push(round3((buf.len() / 2) as f64 / sr as f64));
            buf = crossfade_join(&buf, loop_slice, xfade_frames);
            if splice_points_sec.len() >= 16 {
                break;
            }
        }
        if !outro_slice.is_empty() {
            buf = crossfade_join(&buf, outro_slice, xfade_frames.min(outro_frames));
        }
        fit_buffer_to_target(&mut buf, target, sr);
        (buf, "extend_bar_loop".to_string())
    };

    write_stereo_wav_f32(out_wav, &mixed, sr as u32)?;
    let out_dur = (mixed.len() / 2) as f64 / sr as f64;
    Ok(BgmRemixReport {
        input_path: bgm_path.to_string_lossy().to_string(),
        output_path: out_wav.to_string_lossy().to_string(),
        input_duration_sec: round3(src_dur),
        target_duration_sec: round3(target),
        output_duration_sec: round3(out_dur),
        splice_points_sec,
        method,
    })
}

fn compute_bar_fingerprint(stereo: &[f32], f0: usize, f1: usize, sr: usize) -> [f64; 4] {
    if f1 <= f0 {
        return [0.0; 4];
    }
    let dt = 1.0 / sr as f64;
    let alpha = |fc: f64| -> f64 {
        let rc = 1.0 / (2.0 * std::f64::consts::PI * fc);
        dt / (rc + dt)
    };
    let a_sub = alpha(120.0);
    let a_low = alpha(500.0);
    let a_mid = alpha(2500.0);
    let (mut lp1, mut lp2, mut lp3) = (0.0_f64, 0.0_f64, 0.0_f64);
    let (mut e0, mut e1, mut e2, mut e3) = (0.0_f64, 0.0_f64, 0.0_f64, 0.0_f64);
    let count = (f1 - f0) as f64;
    for f in f0..f1 {
        let mono = (stereo[f * 2] as f64 + stereo[f * 2 + 1] as f64) * 0.5;
        lp1 += a_sub * (mono - lp1);
        lp2 += a_low * (mono - lp2);
        lp3 += a_mid * (mono - lp3);
        let b0 = lp1;
        let b1 = lp2 - lp1;
        let b2 = lp3 - lp2;
        let b3 = mono - lp3;
        e0 += b0 * b0;
        e1 += b1 * b1;
        e2 += b2 * b2;
        e3 += b3 * b3;
    }
    [
        (e0 / count).sqrt(),
        (e1 / count).sqrt(),
        (e2 / count).sqrt(),
        (e3 / count).sqrt(),
    ]
}

fn cosine_sim(a: &[f64; 4], b: &[f64; 4]) -> f64 {
    let dot: f64 = a.iter().zip(b.iter()).map(|(x, y)| x * y).sum();
    let na = a.iter().map(|x| x * x).sum::<f64>().sqrt();
    let nb = b.iter().map(|x| x * x).sum::<f64>().sqrt();
    if na < 1e-8 || nb < 1e-8 {
        0.5
    } else {
        dot / (na * nb)
    }
}

fn crossfade_join(left: &[f32], right: &[f32], xfade_frames: usize) -> Vec<f32> {
    let lf = left.len() / 2;
    let rf = right.len() / 2;
    let xf = xfade_frames.min(lf).min(rf);
    let total_frames = lf + rf - xf;
    let mut out = Vec::with_capacity(total_frames * 2);
    out.extend_from_slice(&left[..(lf - xf) * 2]);
    for i in 0..xf {
        let t = i as f32 / xf.max(1) as f32;
        let g_l = (t * std::f32::consts::FRAC_PI_2).cos();
        let g_r = (t * std::f32::consts::FRAC_PI_2).sin();
        let li = (lf - xf + i) * 2;
        let ri = i * 2;
        out.push(left[li] * g_l + right[ri] * g_r);
        out.push(left[li + 1] * g_l + right[ri + 1] * g_r);
    }
    out.extend_from_slice(&right[xf * 2..]);
    out
}

fn fit_buffer_to_target(buf: &mut Vec<f32>, target_sec: f64, sr: usize) {
    let target_frames = (target_sec * sr as f64).round() as usize;
    let cur_frames = buf.len() / 2;
    if cur_frames > target_frames {
        buf.truncate(target_frames * 2);
        // Apply a smooth 0.35s tail fade so shortened audio never clicks off.
        let fade_f = ((0.35 * sr as f64) as usize).min(target_frames);
        for i in 0..fade_f {
            let g = 1.0 - (i as f32 / fade_f.max(1) as f32);
            let idx = (target_frames - fade_f + i) * 2;
            buf[idx] *= g;
            buf[idx + 1] *= g;
        }
    } else if cur_frames < target_frames {
        buf.resize(target_frames * 2, 0.0);
    }
}

fn write_stereo_wav_f32(path: &Path, stereo: &[f32], sample_rate: u32) -> Result<(), RenderError> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }
    let spec = WavSpec {
        channels: 2,
        sample_rate,
        bits_per_sample: 16,
        sample_format: SampleFormat::Int,
    };
    let mut writer = WavWriter::create(path, spec)
        .map_err(|e| RenderError::Probe(format!("create WAV: {e}")))?;
    for &s in stereo {
        let clamped = (s * 0.95).clamp(-0.98, 0.98);
        let q = (clamped * i16::MAX as f32).round() as i16;
        writer
            .write_sample(q)
            .map_err(|e| RenderError::Probe(format!("write WAV sample: {e}")))?;
    }
    writer
        .finalize()
        .map_err(|e| RenderError::Probe(format!("finalize WAV: {e}")))?;
    Ok(())
}

fn round3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}
