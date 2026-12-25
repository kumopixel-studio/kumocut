---
name: kumocut
description: Use kumocut (CLI or MCP) as a native-multimodal-first AI video director: ingest media cleanly with zero manual ffmpeg, watch and listen natively, analyze music beats/climaxes, assemble entire timelines atomically with batch ops/speed/J-Cut/L-Cut, render with target LUFS mastering, self-review rendered MP4s natively, and collaborate live in the Tauri 60fps NLE window.
---

# kumocut AI Director Playbook (Native-Multimodal-First)

Editing is **narrative structure, emotional pacing, and audio-visual continuity** — never pasting random stickers, duplicate nameplates, or noisy transitions over footage. Use `kumocut` end-to-end instead of shelling out to raw `ffmpeg`.

## Core Workflow

### 1. Ingest media with `kumocut media ingest` (zero manual `ffmpeg`)
- CLI: `kumocut --json media ingest <input> --out-dir <dir> [--proxy-width 960] [--audio-mp3-preview]`
- MCP: `media_ingest`
- Normalizes `.webm` / AV1 / VP9 / high-res `.mp4` into fast H.264/AAC `.mp4` (plus optional lightweight preview proxy) and `.ogg` / `.flac` audio into 48kHz stereo PCM16 `.wav` (plus optional `.mp3` preview for native AI listening).

### 2. Watch & listen natively FIRST (primary understanding path)
- Open and watch the source video directly with native frames + audio to understand:
  - Actual plot, micro-expressions, and peak action beats.
  - Existing audio design (cinema score, SFX, dialogue quality) and packaging (baked-in subtitles, vertical nameplates, title cards).
- Use `kumocut analyze` (storyboard + offline GPU Whisper ASR) **only** for multi-hour footage indexing or text/image-only agents.
- Use `kumocut --json audit beats <bgm>` (MCP: `audit_beats`) to automatically detect the music **climax timestamp**, spaced **beat/drop peaks**, and **recommended gain dB**.

### 3. Classify the source: Scenario A vs. Scenario B
- **Scenario A — Raw unedited footage** (no subtitles, no BGM, pauses/retakes):
  - Cut dead air (`auto-cut silence`), pick best takes, add clean subtitles inside mobile safe zones, layer real CC0/BYOA SFX aligned by `hit_point_sec`, and add BGM with sidechain ducking (`add-ducking`).
- **Scenario B — Finished episode → highlight / trailer / ad creative** (already has baked subtitles, nameplates, score & SFX):
  - Focus on **deconstructing and restructuring the story**.
  - **Visual restraint**: NEVER add duplicate nameplates, conflicting top titles over vertical credits, or captions colliding with baked-in subtitles or faces.
  - **Audio restraint**: NEVER double-stack CC0 SFX over existing explosions, gunshots, or door slams.

### 4. Snap cuts, pace with `speed`, and edit atomically with `timeline batch`
- Run `kumocut --json auto-cut scenes <media> --threshold 0.25` (MCP: `media_detect_scenes`) or pass `--snap-cuts` (`snap_cuts: true`) to `add-clip` so every cut lands on exact `scdet` shot boundaries (zero flash frames).
- Build or revise an entire timeline in **one atomic save and undo snapshot**:
  - CLI: `kumocut --json timeline batch <project> --ops-file ops.json` (or `--ops '[...]'`)
  - MCP: `timeline_batch`
- Make targeted non-destructive tweaks in place without rebuilding the project:
  - `timeline set-clip` (`timeline_update_clip`): adjust `in_sec`, `out_sec`, `volume`, `mute`, `speed` (`0.25..=4.0`), `audio_lead_sec`, `audio_lag_sec`.
  - `timeline set-bgm` (`timeline_update_bgm`): adjust `start_sec`, `end_sec`, `volume_db`, `fade_in_sec`, `fade_out_sec`, `loop_audio`.
  - `timeline set-subtitle` (`timeline_update_subtitle`): adjust `text`, `start_sec`, `end_sec`, `style`, `position`.
- **Pro short-drama & recap pacing**:
  - Golden 3s hook + causal micro-arc + abrupt cliffhanger or soaring climax close.
  - 80%+ hard cuts; reserve transitions (`crossfade`, `burn-black`) strictly for major act/mood shifts.
  - Use `--audio-lead` (J-Cut) and `--audio-lag` (L-Cut) for smooth audio-visual flow.
  - Use `--speed 0.5–0.75` for dramatic slow-motion hero moments or `--speed 1.5–4.0` for energetic timelapses.

### 5. Render with master loudness normalization, audit audio, AND natively watch your cut
- Render: `kumocut --json render <project> --out <output.mp4> --target-lufs -14.0` (`render_video` with `target_lufs: -14.0`).
- Audio audit: `kumocut --json audit audio <output.mp4>` (`audit_audio`). Confirm `clipping_warning: false`, `too_quiet_warning: false`, and balanced `mean_volume_db` (~`-18` to `-12 dB`).
- **Mandatory native self-review**: Watch and listen to `<output.mp4>` directly with native video + audio to verify zero flash frames, zero audio pops/buzzes/double-tracks, clean safe-zone typography, and smooth slow-mo/J-Cut seams.

### 6. Live human-AI collaboration
- Every timeline mutation notifies the running `kumocut-ui` window via `<project>.preview.json` (`ui_control_url`). Always inspect `markers` (`timeline inspect`). Every edit saves an undo snapshot in `<project>.history.json`.

## Asset Compliance Rule

- Never commit or redistribute external non-CC0 assets (`redistribute_allowed: false`).
- Never feed assets marked `ai_train_allowed: false` into AI training pipelines.
