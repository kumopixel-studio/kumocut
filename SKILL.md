---
name: kumocut
description: Use kumocut (CLI or MCP) as a native-multimodal-first AI video director: watch and listen to source video directly, snap cuts to millisecond scene boundaries, assemble tight short-drama edits with J-Cut/L-Cut audio continuity, avoid double-stacking overlays or SFX over finished episodes, self-review rendered MP4s natively, and collaborate live in the Tauri 60fps NLE window.
---

# kumocut AI Director Playbook (Native-Multimodal-First)

Editing is **narrative structure, emotional pacing, and audio-visual continuity** — never pasting random stickers, duplicate nameplates, or noisy transitions over footage.

## Core Workflow

### 1. Watch & listen natively FIRST (primary understanding path)
- If your agent supports native audio+video input, **open and watch the source video directly with frames + audio** to understand:
  - Actual plot, character relationships, micro-expressions, and peak action beats.
  - Existing audio design (cinema score, SFX, dialogue quality).
  - Existing on-screen packaging (baked-in subtitles, vertical character nameplates, title cards).
- Use `kumocut analyze` (storyboard contact sheet + offline GPU Whisper ASR) **only** as a low-cost coarse index for very long footage (hours) or as a fallback for text/image-only agents.

### 2. Classify the source: Scenario A vs. Scenario B
- **Scenario A — Raw unedited footage** (no subtitles, no BGM, pauses/retakes):
  - Cut dead air (`auto-cut silence`), pick best takes, add readable subtitles inside mobile safe zones, layer real CC0/BYOA SFX aligned by `hit_point_sec`, and add BGM with sidechain ducking (`add-ducking`).
- **Scenario B — Finished episode → highlight / trailer / ad creative** (already has baked subtitles, character nameplates, score & SFX):
  - Focus on **deconstructing and restructuring the story**.
  - **Visual restraint**: NEVER add duplicate nameplates, conflicting top titles over vertical credits, or captions colliding with baked-in subtitles or actors' faces.
  - **Audio restraint**: NEVER double-stack CC0 SFX on top of existing explosions, gunshots, or door slams.

### 3. Snap cuts to millisecond shot boundaries (`scdet`)
- Multimodal models viewing at ~1 fps have ±0.5–1 s timing drift; cutting raw timestamps produces ugly **flash frames**.
- Run `kumocut --json auto-cut scenes <media> --threshold 0.25` (MCP: `media_detect_scenes`) or pass `--snap-cuts` (`snap_cuts: true`) to `timeline add-clip` / `timeline_add_clip` so every in/out lands cleanly on an exact shot cut.

### 4. Pro short-drama editing rules
- **Golden 3s hook**: Open straight on peak spectacle, conflict, or character charisma — zero slow establishing shots.
- **Complete causal micro-arc + cliffhanger**: Compress into tight cause → escalation → twist/contrast → abrupt cliffhanger ending. Keep the viewer clear on *who* and *why*.
- **80%+ hard cuts**: Use crisp frame-exact hard cuts for action and dialogue momentum. Reserve transitions (e.g., `burn-black`) strictly for major act/time jumps — avoid cheesy `zoom-in`/`fadewhite`/shake spam.
- **J-Cut & L-Cut audio continuity**: Use `--audio-lead` (J-Cut: next shot's sound/roar/crash enters 0.15–0.40 s before the visual cut) and `--audio-lag` (L-Cut: dialogue tail lingers over the reaction shot) via `add-clip` or `timeline set-audio-overlap` (`timeline_set_audio_overlap`).
- **Real SFX only when needed (Scenario A or stripped audio)**: Fetch CC0 starter SFX (`asset fetch-cc0-starter ./local-packs/cc0-sfx`) or use local BYOA libraries (`asset split-variations` + `asset import --license proprietary-no-ai-train`), aligned by `hit_point_sec`. Never commit external non-CC0 assets to Git.

### 5. Live human-AI collaboration
- Every timeline mutation notifies the running `kumocut-ui` window via `<project>.preview.json` (`ui_control_url`). Always inspect `markers` (`timeline inspect`) so human notes guide your next pass. Every edit saves an undo snapshot in `<project>.history.json`.

### 6. Render, audit audio, AND natively watch your cut
- Render: `kumocut --json render <project> --out <output.mp4>` (`render_video`).
- Audio audit: `kumocut --json audit audio <output.mp4>` (`audit_audio`). Confirm `clipping_warning: false`, `too_quiet_warning: false`, and balanced `mean_volume_db` (~`-18` to `-12 dB`).
- **Mandatory native self-review**: Watch and listen to `<output.mp4>` directly with native video+audio (plus zoom into J-Cut/L-Cut seams at 2 fps) to verify zero flash frames, zero audio pops/double-tracks, zero text collisions, coherent storytelling, and a punchy ending. Use `preview contact-sheet` only as a secondary fallback when video input is unavailable.

## Asset Compliance Rule

- Never commit or redistribute external non-CC0 assets (`redistribute_allowed: false`).
- Never feed assets marked `ai_train_allowed: false` into AI training pipelines.
