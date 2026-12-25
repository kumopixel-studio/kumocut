---
name: kumocut
description: Use kumocut (CLI or MCP) as a native-multimodal-first AI video director across all major genres (tech explainers, commercial TVCs, 9:16 vertical short dramas, cinematic healing vlogs, and annual recaps): synthesize voice spines, ingest media cleanly with zero manual ffmpeg, watch and listen natively, snap cuts to real 20ms audio onsets/BPM, match exposure with signalstats color probes, reframe 16:9→9:16 via crop_x/crop_y, add broadcast cards and procedural gbrp optical VFX, audit cut continuity, self-review lightweight watch proxies SOLO, and collaborate live in kumocut-ui.
---

# kumocut v1.0 AI Director & Editor Playbook

Editing is **emotion, story progression, audio-visual continuity, and restraint** — never pasting static PNG stickers, mismatched songs, or loud glowing subtitles onto footage. Use `kumocut` CLI/MCP end-to-end instead of shelling out to raw `ffmpeg`.

## Core Editing Philosophy — Walter Murch's Rule of Six
1. **Emotion (51%)** — Does the cut serve the true feeling of this moment?
2. **Story (23%)** — Does the incoming shot add new causal information?
3. **Rhythm (10%)** — Does the cut breathe with speech stress, pauses, or real drum transients?
4. **Eye-Trace (7%)** — Does the viewer's focal point land close to where it just was?
5. **2D Plane (5%)** — Are luminance (`ΔY`), motion vector, and framing scale smooth?
6. **3D Space (4%)** — Is spatial continuity/eyeline preserved?

## Multi-Genre Craft Matrix

| Dimension | Tech Explainer (影视飓风风) | Commercial TVC | 9:16 Vertical Short Drama | Healing Vlog (Links 风) | Annual Recap |
| --- | --- | --- | --- | --- | --- |
| **Spine** | Clear narrated voice (`voice_polish: true`) + visual evidence | Real 20ms drum transients + physical Foley | 3s cold-open hook + dialogue shot/reverse-shot | Pure natural ambience bed + whispered VO gaps | 3-act voice spine + musical climax arc |
| **Shot Length** | `2.0–4.5s` | `0.5–1.9s` (varied tension/release!) | `1.5–4.5s` (tight on conflict, hold on reveal) | `3.5–6.5s` (unhurried breathing) | Contrast `0.6–1.5s` bursts vs `3.5–5.5s` holds |
| **Music Rule** | **1 cohesive track**, duck `-11 to -15 dB` under VO | **1 driving track**, `0.25–0.35s` breath before drop | **1 subtle underscore**, duck `-10 to -12 dB` under dialogue | **ZERO music** during opening 5–7s pure ambience, then **1 warm score** blooms | **1 continuous score** with `VolumeDb` swells (NO multi-song patchwork!) |
| **Typography** | Clean white thin-outline sans (`<=14 chars`) + `LowerThird`/`InfoCard`/`StatCallout` | Minimal bold brand lockups (`2–4 words`) | Mobile safe zone (`<=13` units auto-wrapped), NEVER cover eyes or baked text | Quiet understated `Cinema` lines or text-free breathing | Clean sans captions + broadcast anchor cards + restrained closing lockup |
| **Color / Matte** | Neutral balanced exposure, NO forced 2.35 bars | Tight luminance band (`ΔY < 35`) via `probe-color` | Stable face exposure + `crop_x` single-person framing | Natural silk crossfades across dusk/night/dawn | Chronological tonal arc (`ΔY` checked by `audit cut`) |

## End-to-End v1.0 Pipeline

### 1. Ingest & Watch Sources SOLO (Zero Manual `ffmpeg`)
- CLI: `kumocut media ingest <input> --out-dir <dir> [--max-width 960 --fps 24 --crf 28]`
- MCP: `media_ingest`
- **Always watch video proxies strictly ONE file per turn** with frames + audio enabled to capture exact speech timings, facial coordinates, baked captions/watermarks, and peak moments.

### 2. Build Voice Spine & Audio Beds (v0.7+)
- Synthesize crisp narration (+ WebVTT cue timings) with `edge-tts` primary and Windows SAPI offline fallback:
  - CLI: `kumocut voice synth --text-file vo.txt --voice zh-CN-YunjianNeural --rate "+5%" --out-wav vo.wav --out-vtt vo.vtt`
  - MCP: `voice_synth`
- Attach `Voiceover`, `Ambience`, or `MusicStem` beds via `timeline add-audio-bed` (`timeline_add_audio_bed`):
  - Pass `--voice-polish` for broadcast vocal chain (`highpass 85Hz -> afftdn -> +2.5dB @ 3.2kHz -> compressor`).
  - `AudioBedKind::Voiceover` automatically mixes into the **`MainDialogue` sidechain ducking trigger**!
- Use `BgmClip` `VolumeDb` keyframes (`timeline add-keyframe --property volume-db`) for outro swells and pre-drop silence breaths.

### 3. Measure Real 20ms Beat Onsets & Color Exposure (v0.8+)
- **Beats / BPM / 20ms Onsets**:
  - CLI: `kumocut --json audit beats <bgm.wav> --window 0.25 --top 36 --min-spacing 0.35`
  - MCP: `audit_beats`
  - Returns `bpm`, `onsets_sec` (high-pass pre-emphasized 20ms frame / 10ms hop transient detector), `beat_grid_sec`, `climax_sec`, and `recommended_bgm_gain_db`. Align TVC/montage hard cuts and SFX hits strictly to `onsets_sec` (avoid `xfade` overlaps when you need ±0ms cumulative beat lock!).
- **Exposure & Chroma Matching**:
  - CLI: `kumocut media probe-color <clip.mp4> --in <s> --out <e>`
  - MCP: `media_probe_color`
  - Reads FFmpeg `signalstats` (`YAVG/YMIN/YMAX/UAVG/VAVG/SATAVG`) and returns `recommended_brightness_offset` + `recommended_contrast` so adjacent cuts stay in a smooth luminance world.

### 4. Compose Timelines Atomically (`timeline batch` & Smart Framing v0.9+)
- **Focal-point reframing (`crop_x`, `crop_y` in `-1.0..=1.0`)**: convert 16:9 two-shots into crisp 9:16 vertical shot/reverse-shot close-ups via `--crop-x -0.60` / `+0.60` on `add-clip` / `set-clip` (`timeline_add_clip` / `timeline_update_clip`).
- **Aspect-ratio rescue**: use `--fit-mode blur-fill` for 2.4:1 ultra-wide inserts inside 16:9 frames, and `OverlayClip.fit_mode` (`--fit-mode cover|contain`) on overlays so images never stretch.
- **Motions**: `slow-zoom-in`, `slow-zoom-out`, `pan-left`, `pan-right`, `handheld` (organic multi-sine micro-drift), `zoom-punch-in` (0.28s ease-out impact snap).
- **Speed ramping**: `--speed` + `--speed-end` (`0.25..=4.0` exponential ramp).
- **Broadcast vector cards**: `timeline add-vector --kind lower-third|info-card|stat-callout` (`--title/--subtitle`, `--heading/--body/--badge`, `--value/--label/--badge`).
- **Procedural optical VFX (planar `gbrp` screen blend — zero magenta cast!)**:
  - `timeline add-fx --kind light-sweep --start <s> --duration <d> --intensity 0.24 --angle-deg 25`
  - `timeline add-fx --kind film-halation --start <s> --duration <d> --intensity 0.26`
  - Plus `glow-bloom`, `whip-blur`, `flash-exposure`, `shake`, `fade-in`, `fade-out`.
- **Automatic CJK-aware subtitle wrapping**: subtitles without manual `\n` auto-wrap cleanly at `13.0` units (`9:16`) or `21.0` units (`16:9`) while preserving `**highlight**` spans. Keep spoken lines `<=14` chars/cue for clean readability.

### 5. Render, Run `audit cut`, & Self-Review Watch Proxies SOLO
- Render with loudness mastering: `kumocut render <project> --out <out.mp4> --target-lufs -16.0` (or `-14.5` for punchy TVCs).
- Automated continuity & quality critic:
  - CLI: `kumocut audit cut <project> --video <out.mp4>`
  - MCP: `audit_cut`
  - Verifies audio clipping/quietness, cut-boundary `ΔY` luma jumps (`>42` flagged unless softened by `Crossfade >=0.3s`, `BurnBlack`, or `FlashCut`), robotic equal-length monotony (`>=4` near-identical clips), ultra-short flashes, overly long static shots, and subtitle density/CPS/overlaps. Aim for **0 warnings**.
- **Mandatory SOLO Self-Review**: ingest a lightweight `960px` (`16:9`) or `640px` (`9:16`) watch proxy (`--crf 28 --fps 24`), watch EVERY second with frames + audio, log honest timestamped flaws in `critique.md`, and iterate `v1 -> v2` until the film truly holds up.

### 6. Live Human-AI Collaboration (`kumocut-ui`)
- Every CLI/MCP mutation notifies the running `kumocut-ui` window via `<project>.preview.json`. Always inspect user `markers` and preserve atomic undo snapshots in `<project>.history.json`.

## Asset Compliance & Safety Rules
- Never commit or redistribute external non-CC0 assets (`redistribute_allowed: false`).
- Keep all downloaded/generated/rendered scratch media outside the Git repository.
- When working with `blend` filters on FFmpeg 9.1, always route through planar **`format=gbrp`** (never packed `rgb24`).
- Remember: `kumocut-render`'s `maybe_externalize_filter_complex()` automatically uses `-/filter_complex <file>` to avoid Windows 32KB command-line limits.
