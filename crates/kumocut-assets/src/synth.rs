use std::f64::consts::PI;
use std::fs;
use std::path::{Path, PathBuf};

use hound::{SampleFormat, WavSpec, WavWriter};

use crate::catalog::AssetError;

const SAMPLE_RATE: u32 = 48_000;

struct XorShift64(u64);

impl XorShift64 {
    fn next_f64(&mut self) -> f64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        ((x >> 11) as f64 / (1_u64 << 53) as f64) * 2.0 - 1.0
    }
}

fn write_stereo_wav(path: &Path, samples: &[(f64, f64)]) -> Result<(), AssetError> {
    let spec = WavSpec {
        channels: 2,
        sample_rate: SAMPLE_RATE,
        bits_per_sample: 16,
        sample_format: SampleFormat::Int,
    };
    let mut writer = WavWriter::create(path, spec)?;
    for &(l, r) in samples {
        let li = (l.clamp(-1.0, 1.0) * 32767.0).round() as i16;
        let ri = (r.clamp(-1.0, 1.0) * 32767.0).round() as i16;
        writer.write_sample(li)?;
        writer.write_sample(ri)?;
    }
    writer.finalize()?;
    Ok(())
}

/// Generates 4 original, CC0-1.0 procedural starter SFX WAV files (48kHz, 16-bit stereo).
pub fn synthesize_starter_sfx(out_dir: &Path) -> Result<Vec<PathBuf>, AssetError> {
    fs::create_dir_all(out_dir)?;
    let mut created = Vec::with_capacity(4);

    // 1. Whoosh (0.65s rising & falling filtered noise sweep peaking around 0.35s)
    let whoosh_path = out_dir.join("sfx_whoosh_01.wav");
    {
        let dur = 0.65;
        let n = (dur * SAMPLE_RATE as f64) as usize;
        let mut rng = XorShift64(0x9E37_79B9_7F4A_7C15);
        let mut lp_l = 0.0_f64;
        let mut lp_r = 0.0_f64;
        let mut buf = Vec::with_capacity(n);
        for i in 0..n {
            let t = i as f64 / SAMPLE_RATE as f64;
            let norm = t / dur;
            let env = if norm < 0.54 {
                (norm / 0.54).powi(2)
            } else {
                ((1.0 - norm) / 0.46).max(0.0).powi(2)
            };
            let cutoff = 0.02 + 0.25 * env;
            lp_l += cutoff * (rng.next_f64() - lp_l);
            lp_r += cutoff * (rng.next_f64() - lp_r);
            let pan = 0.35 + 0.65 * norm;
            buf.push((lp_l * env * 1.4 * (1.2 - pan), lp_r * env * 1.4 * pan));
        }
        write_stereo_wav(&whoosh_path, &buf)?;
        created.push(whoosh_path);
    }

    // 2. Slap / impact (0.45s crisp transient burst + low punch thud peaking near 0.05s)
    let slap_path = out_dir.join("sfx_slap_impact_01.wav");
    {
        let dur = 0.45;
        let n = (dur * SAMPLE_RATE as f64) as usize;
        let mut rng = XorShift64(0xD1B5_4A32_D192_ED03);
        let mut buf = Vec::with_capacity(n);
        for i in 0..n {
            let t = i as f64 / SAMPLE_RATE as f64;
            let t_hit = t - 0.04;
            let sample = if t_hit < 0.0 {
                0.0
            } else {
                let crack_env = (-t_hit * 52.0).exp() * (t_hit / 0.004).min(1.0);
                let body_env = (-t_hit * 18.0).exp() * (t_hit / 0.006).min(1.0);
                let freq = 180.0 * (-t_hit * 12.0).exp() + 55.0;
                let thud = (2.0 * PI * freq * t_hit).sin() * body_env * 0.65;
                let crack = rng.next_f64() * crack_env * 0.75;
                crack + thud
            };
            buf.push((sample, sample));
        }
        write_stereo_wav(&slap_path, &buf)?;
        created.push(slap_path);
    }

    // 3. Sub boom (1.20s cinematic pitch drop 120Hz -> 38Hz)
    let boom_path = out_dir.join("sfx_sub_boom_01.wav");
    {
        let dur = 1.20;
        let n = (dur * SAMPLE_RATE as f64) as usize;
        let mut phase = 0.0_f64;
        let mut buf = Vec::with_capacity(n);
        for i in 0..n {
            let t = i as f64 / SAMPLE_RATE as f64;
            let freq = 38.0 + 82.0 * (-t * 4.2).exp();
            phase += 2.0 * PI * freq / SAMPLE_RATE as f64;
            let attack = (t / 0.02).min(1.0);
            let decay = (-t * 2.8).exp();
            let s = (phase.sin() * 0.85 + (phase * 2.0).sin() * 0.12) * attack * decay;
            buf.push((s, s));
        }
        write_stereo_wav(&boom_path, &buf)?;
        created.push(boom_path);
    }

    // 4. UI ping (0.35s clean dual-harmonic chime 880Hz + 1320Hz)
    let ping_path = out_dir.join("sfx_ui_ping_01.wav");
    {
        let dur = 0.35;
        let n = (dur * SAMPLE_RATE as f64) as usize;
        let mut buf = Vec::with_capacity(n);
        for i in 0..n {
            let t = i as f64 / SAMPLE_RATE as f64;
            let attack = (t / 0.005).min(1.0);
            let decay1 = (-t * 11.0).exp();
            let decay2 = (-t * 15.0).exp();
            let s = (2.0 * PI * 880.0 * t).sin() * 0.45 * decay1 * attack
                + (2.0 * PI * 1320.0 * t).sin() * 0.25 * decay2 * attack;
            buf.push((s, s));
        }
        write_stereo_wav(&ping_path, &buf)?;
        created.push(ping_path);
    }

    Ok(created)
}
