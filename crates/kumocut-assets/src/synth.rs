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

/// Generates 6 original, CC0-1.0 theatrical cinema sound-design WAV files (48kHz, 16-bit stereo):
/// riser, deep sub-drop, soft air whoosh, heavy transition whoosh, heartbeat, and camera shutter.
pub fn synthesize_cinema_sfx(out_dir: &Path) -> Result<Vec<PathBuf>, AssetError> {
    fs::create_dir_all(out_dir)?;
    let mut created = Vec::with_capacity(6);

    // 1. Tension Riser (2.2s smooth exponential sweep peaking at ~2.05s)
    let riser_path = out_dir.join("sfx_cinema_riser_2s.wav");
    {
        let dur = 2.20;
        let n = (dur * SAMPLE_RATE as f64) as usize;
        let mut rng = XorShift64(0xA3C5_9AC3_21B7_5F19);
        let mut lp_l = 0.0_f64;
        let mut lp_r = 0.0_f64;
        let mut phase = 0.0_f64;
        let mut buf = Vec::with_capacity(n);
        for i in 0..n {
            let t = i as f64 / SAMPLE_RATE as f64;
            let norm = (t / dur).clamp(0.0, 1.0);
            let env = if norm < 0.93 {
                (norm / 0.93).powi(3)
            } else {
                ((1.0 - norm) / 0.07).max(0.0)
            };
            let freq = 65.0 * (12.0_f64).powf(norm);
            phase += 2.0 * PI * freq / SAMPLE_RATE as f64;
            let tone = (phase.sin() * 0.55 + (phase * 1.5).sin() * 0.25) * env * 0.55;
            let cutoff = 0.01 + 0.35 * norm * norm;
            lp_l += cutoff * (rng.next_f64() - lp_l);
            lp_r += cutoff * (rng.next_f64() - lp_r);
            let air_l = lp_l * env * 0.72;
            let air_r = lp_r * env * 0.72;
            buf.push((tone + air_l, tone + air_r));
        }
        write_stereo_wav(&riser_path, &buf)?;
        created.push(riser_path);
    }

    // 2. Theatrical Sub Drop (2.0s deep 95Hz -> 30Hz chest-thump impact)
    let drop_path = out_dir.join("sfx_cinema_sub_drop_01.wav");
    {
        let dur = 2.00;
        let n = (dur * SAMPLE_RATE as f64) as usize;
        let mut rng = XorShift64(0x5B2E_114F_88C1_0A37);
        let mut lp = 0.0_f64;
        let mut phase = 0.0_f64;
        let mut buf = Vec::with_capacity(n);
        for i in 0..n {
            let t = i as f64 / SAMPLE_RATE as f64;
            let freq = 30.0 + 65.0 * (-t * 3.1).exp();
            phase += 2.0 * PI * freq / SAMPLE_RATE as f64;
            let attack = (t / 0.018).min(1.0);
            let decay = (-t * 1.75).exp();
            let sub = (phase.sin() * 0.88 + (phase * 2.0).sin() * 0.14) * attack * decay;
            lp += 0.08 * (rng.next_f64() - lp);
            let boom_air = lp * (-t * 9.0).exp() * 0.55;
            let s = (sub + boom_air) * 0.92;
            buf.push((s, s));
        }
        write_stereo_wav(&drop_path, &buf)?;
        created.push(drop_path);
    }

    // 3. Soft Air Whoosh (0.55s silky gentle cut whoosh peaking near 0.26s)
    let soft_path = out_dir.join("sfx_cinema_whoosh_soft.wav");
    {
        let dur = 0.55;
        let n = (dur * SAMPLE_RATE as f64) as usize;
        let mut rng = XorShift64(0x741E_2C89_DF03_64A1);
        let mut lp_l = 0.0_f64;
        let mut lp_r = 0.0_f64;
        let mut buf = Vec::with_capacity(n);
        for i in 0..n {
            let t = i as f64 / SAMPLE_RATE as f64;
            let norm = t / dur;
            let env = (PI * norm).sin().powi(2);
            let cutoff = 0.018 + 0.16 * env;
            lp_l += cutoff * (rng.next_f64() - lp_l);
            lp_r += cutoff * (rng.next_f64() - lp_r);
            let pan = 0.25 + 0.50 * norm;
            buf.push((lp_l * env * 1.1 * (1.0 - pan), lp_r * env * 1.1 * pan));
        }
        write_stereo_wav(&soft_path, &buf)?;
        created.push(soft_path);
    }

    // 4. Heavy Dramatic Whoosh (0.85s wide cinematic transition sweep)
    let heavy_path = out_dir.join("sfx_cinema_whoosh_heavy.wav");
    {
        let dur = 0.85;
        let n = (dur * SAMPLE_RATE as f64) as usize;
        let mut rng = XorShift64(0x2F88_41C7_90DE_B531);
        let mut lp_l = 0.0_f64;
        let mut lp_r = 0.0_f64;
        let mut phase = 0.0_f64;
        let mut buf = Vec::with_capacity(n);
        for i in 0..n {
            let t = i as f64 / SAMPLE_RATE as f64;
            let norm = t / dur;
            let env = (PI * norm).sin().powf(1.6);
            let cutoff = 0.015 + 0.28 * env;
            lp_l += cutoff * (rng.next_f64() - lp_l);
            lp_r += cutoff * (rng.next_f64() - lp_r);
            let freq = 48.0 + 42.0 * env;
            phase += 2.0 * PI * freq / SAMPLE_RATE as f64;
            let body = phase.sin() * env * 0.35;
            let pan = 0.15 + 0.70 * norm;
            buf.push((
                lp_l * env * 1.45 * (1.15 - pan) + body,
                lp_r * env * 1.45 * pan + body,
            ));
        }
        write_stereo_wav(&heavy_path, &buf)?;
        created.push(heavy_path);
    }

    // 5. Warm Heartbeat (1.10s intimate lub-dub pulse for silence vacuums)
    let hb_path = out_dir.join("sfx_cinema_heartbeat.wav");
    {
        let dur = 1.10;
        let n = (dur * SAMPLE_RATE as f64) as usize;
        let mut phase1 = 0.0_f64;
        let mut phase2 = 0.0_f64;
        let mut buf = Vec::with_capacity(n);
        for i in 0..n {
            let t = i as f64 / SAMPLE_RATE as f64;
            let mut s = 0.0_f64;
            // Lub at 0.08s
            if t >= 0.08 {
                let dt = t - 0.08;
                let f = 44.0 + 26.0 * (-dt * 12.0).exp();
                phase1 += 2.0 * PI * f / SAMPLE_RATE as f64;
                let env = (dt / 0.012).min(1.0) * (-dt * 10.5).exp();
                s += phase1.sin() * env * 0.85;
            }
            // Dub at 0.36s
            if t >= 0.36 {
                let dt = t - 0.36;
                let f = 38.0 + 22.0 * (-dt * 14.0).exp();
                phase2 += 2.0 * PI * f / SAMPLE_RATE as f64;
                let env = (dt / 0.010).min(1.0) * (-dt * 13.0).exp();
                s += phase2.sin() * env * 0.62;
            }
            buf.push((s, s));
        }
        write_stereo_wav(&hb_path, &buf)?;
        created.push(hb_path);
    }

    // 6. Camera Shutter (0.18s crisp memory flash click peaking near 0.03s)
    let shutter_path = out_dir.join("sfx_cinema_shutter.wav");
    {
        let dur = 0.18;
        let n = (dur * SAMPLE_RATE as f64) as usize;
        let mut rng = XorShift64(0xE671_883B_402A_C19D);
        let mut buf = Vec::with_capacity(n);
        for i in 0..n {
            let t = i as f64 / SAMPLE_RATE as f64;
            let mut s = 0.0_f64;
            if t >= 0.025 {
                let dt = t - 0.025;
                s += rng.next_f64() * (-dt * 95.0).exp() * 0.65;
            }
            if t >= 0.072 {
                let dt = t - 0.072;
                s += rng.next_f64() * (-dt * 110.0).exp() * 0.45;
            }
            let click_body = if t >= 0.025 {
                let dt = t - 0.025;
                (2.0 * PI * 920.0 * dt).sin() * (-dt * 80.0).exp() * 0.25
            } else {
                0.0
            };
            let v = (s + click_body).clamp(-1.0, 1.0);
            buf.push((v, v));
        }
        write_stereo_wav(&shutter_path, &buf)?;
        created.push(shutter_path);
    }

    Ok(created)
}

/// Generates 6 original CC0-1.0 procedural 17x17x17 `.cube` 3D LUTs for film/tech/documentary grading.
pub fn synthesize_cinema_luts(out_dir: &Path) -> Result<Vec<PathBuf>, AssetError> {
    type LutGradeFn = fn(f32, f32, f32) -> (f32, f32, f32);
    type LutSpec = (&'static str, &'static str, LutGradeFn);

    fs::create_dir_all(out_dir)?;
    let n = 17_usize;
    let specs: [LutSpec; 6] = [
        (
            "kodak_2383_warm.cube",
            "Kodak 2383 Warm (CC0)",
            |r, g, b| {
                let s = |x: f32| (x * x * (3.0 - 2.0 * x)).clamp(0.0, 1.0);
                let l = 0.299 * r + 0.587 * g + 0.114 * b;
                let nr = s(r) * 1.05 + 0.015 * l;
                let ng = s(g) * 1.00 + 0.005 * (1.0 - l);
                let nb = s(b) * 0.91 + 0.025 * (1.0 - l);
                (nr.clamp(0.0, 1.0), ng.clamp(0.0, 1.0), nb.clamp(0.0, 1.0))
            },
        ),
        (
            "fuji_eterna_soft.cube",
            "Fuji Eterna Soft (CC0)",
            |r, g, b| {
                let lift = |x: f32| (0.04 + x * 0.92).powf(0.96);
                let l = 0.299 * r + 0.587 * g + 0.114 * b;
                let desat = |x: f32| l + (x - l) * 0.86;
                (
                    lift(desat(r) * 0.99).clamp(0.0, 1.0),
                    lift(desat(g) * 1.01).clamp(0.0, 1.0),
                    lift(desat(b) * 1.02).clamp(0.0, 1.0),
                )
            },
        ),
        (
            "teal_orange_blockbuster.cube",
            "Teal & Orange Blockbuster (CC0)",
            |r, g, b| {
                let l = 0.299 * r + 0.587 * g + 0.114 * b;
                let hi = l.clamp(0.0, 1.0);
                let lo = 1.0 - hi;
                let c = |x: f32| (x * x * (3.0 - 2.0 * x)).clamp(0.0, 1.0);
                let nr = c(r) + 0.06 * hi - 0.05 * lo;
                let ng = c(g) + 0.01 * lo;
                let nb = c(b) + 0.08 * lo - 0.06 * hi;
                (nr.clamp(0.0, 1.0), ng.clamp(0.0, 1.0), nb.clamp(0.0, 1.0))
            },
        ),
        (
            "tokyo_cyber_night.cube",
            "Tokyo Cyber Night (CC0)",
            |r, g, b| {
                let l = 0.299 * r + 0.587 * g + 0.114 * b;
                let nr = (r.powf(1.08) + 0.03 * l).clamp(0.0, 1.0);
                let ng = (g.powf(1.04) * 0.96 + 0.02 * (1.0 - l)).clamp(0.0, 1.0);
                let nb = (b.powf(0.90) * 1.08 + 0.04 * (1.0 - l)).clamp(0.0, 1.0);
                (nr, ng, nb)
            },
        ),
        (
            "apple_clean_tech.cube",
            "Apple Clean Tech (CC0)",
            |r, g, b| {
                let s = |x: f32| ((x - 0.5) * 1.06 + 0.5).clamp(0.0, 1.0);
                let l = 0.299 * r + 0.587 * g + 0.114 * b;
                let crisp = |x: f32| l + (s(x) - l) * 1.04;
                (
                    crisp(r).clamp(0.0, 1.0),
                    (crisp(g) * 1.01).clamp(0.0, 1.0),
                    (crisp(b) * 1.03).clamp(0.0, 1.0),
                )
            },
        ),
        (
            "bleach_bypass_drama.cube",
            "Bleach Bypass Drama (CC0)",
            |r, g, b| {
                let l = 0.299 * r + 0.587 * g + 0.114 * b;
                let lc = (l * l * (3.0 - 2.0 * l)).clamp(0.0, 1.0);
                let mix = |x: f32| (x * 0.58 + lc * 0.42).clamp(0.0, 1.0);
                (mix(r), mix(g), (mix(b) * 1.02).clamp(0.0, 1.0))
            },
        ),
    ];

    let mut created = Vec::with_capacity(specs.len());
    for (filename, title, grade_fn) in specs {
        let mut body = String::with_capacity(n * n * n * 28 + 128);
        body.push_str(&format!(
            "TITLE \"{title}\"\nLUT_3D_SIZE {n}\nDOMAIN_MIN 0.0 0.0 0.0\nDOMAIN_MAX 1.0 1.0 1.0\n"
        ));
        for bi in 0..n {
            let b = bi as f32 / (n - 1) as f32;
            for gi in 0..n {
                let g = gi as f32 / (n - 1) as f32;
                for ri in 0..n {
                    let r = ri as f32 / (n - 1) as f32;
                    let (or, og, ob) = grade_fn(r, g, b);
                    body.push_str(&format!("{or:.6} {og:.6} {ob:.6}\n"));
                }
            }
        }
        let path = out_dir.join(filename);
        fs::write(&path, body)?;
        created.push(path);
    }
    Ok(created)
}
