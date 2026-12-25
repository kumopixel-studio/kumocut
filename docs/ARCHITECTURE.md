# kumocut Architecture

## Design Philosophy

Inspired by how `ego-browser` rethinks browser automation for AI agents, `kumocut` treats video editing as a **headless, inspectable, deterministic state machine** first, with human preview layered on top later.

1. **Structured State over Screen Coordinates**: All edits operate on a plain JSON `TimelineProject` IR with short deterministic IDs (`v1`, `sfx1`, `bgm1`, `sub1`, `fx1`).
2. **Closed Perception Loop**: AI agents probe source media, render low-token timestamped contact sheets (`preview contact-sheet`), and run automated audio diagnostics (`audit audio`).
3. **Sample-Accurate Beat/Hit Alignment**: SFX entries store `hit_point_sec` (detected peak energy frame). Placement automatically computes `max(0, at_sec - hit_point_sec)` and leading trim offset so impact peaks land on exact edit points.
4. **Open-Source License Isolation**: The workspace is MIT-licensed and shells out to runtime `ffmpeg`/`ffprobe` binaries instead of linking GPL encoders. Media licensing is tracked per asset inside `catalog.json`.

## Crate Graph

```text
kumocut-cli (binary: kumocut)
  ├── kumocut-mcp (JSON-RPC 2.0 stdio server)
  │     ├── kumocut-timeline (pure Rust Timeline IR, ops, validation, undo/redo, ASS)
  │     ├── kumocut-assets   (pack.toml, WAV DSP analyzer, CC0 synth, catalog search)
  │     └── kumocut-render   (ffmpeg/ffprobe wrapper, contact sheet, audit, render)
  ├── kumocut-timeline
  ├── kumocut-assets
  └── kumocut-render
```

## Timeline IR (`schema_version = 1`)

- `canvas`: output `width`, `height`, `fps`, `background_color`.
- `video_track`: ordered sequential clips (`id`, `source`, `in_sec`, `out_sec`, `volume`, `mute`, `fit_mode`).
- `sfx_track`: aligned audio hits (`id`, `source`, `at_sec`, `hit_point_sec`, `trim_start_sec`, `duration_sec`, `volume_db`, `asset_id`).
- `bgm_track`: background music spans (`id`, `source`, `start_sec`, `end_sec`, `volume_db`, `loop_audio`, `fade_in_sec`, `fade_out_sec`, `asset_id`).
- `subtitle_track`: timed text items supporting `**keyword**` inline highlight markers and `Default` / `Punch` / `TitleCard` styles.
- `effects`: timeline-level effects (`FlashWhite`, `Shake`, `FadeIn`, `FadeOut`).
- `lut`: optional 3D `.cube` LUT (`path`, `intensity`).

Undo/redo history lives in a sidecar file (`<project_path>.history.json`, capped at 50 snapshots) so the primary `.timeline.json` stays clean for `git diff`.

## Asset Pack Specification (`pack.toml`)

```toml
id = "example-pack"
name = "Example CC0 Pack"
version = "0.1.0"
license = "cc0" # cc0 | mit | apache-2.0 | ofl-1.1 | proprietary-rf | proprietary-no-ai-train | unknown
redistribute_allowed = true
ai_train_allowed = true
description = "Optional human-readable description"

[[assets]]
path = "relative/path/to/file.wav"
asset_type = "sfx" # sfx | bgm | lut | overlay | font | other
tier = "core"      # core | archive
tags = ["impact", "slap"]
mood = ["shock"]
summary_zh = "Optional Chinese summary for short-drama workflows"
```

## Phase 2 & 3 Roadmap

- **GPU Rendering (`kumocut-render-gpu`)**: `wgpu` + WGSL shader graph unifying headless export and real-time preview; MIT `gl-transitions` ports.
- **Native Typography (`kumocut-text`)**: `cosmic-text` + `tiny-skia`/`vello` rasterization for animated short-drama callouts and chat bubbles.
- **Interactive Shell (`kumocut-ui`)**: Lightweight `egui` window sharing the `wgpu` texture so humans can watch AI edits live, pause, adjust clips, and hand control back.
