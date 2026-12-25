# kumocut Architecture

## Design Philosophy

Inspired by how `ego-browser` rethinks browser automation for AI agents, `kumocut` treats video editing as a **headless, inspectable, deterministic state machine** first, with a live human-in-the-loop preview shell sharing the exact same state and GPU/vector rendering pipeline.

1. **Structured State over Screen Coordinates**: All edits operate on a plain JSON `TimelineProject` IR (`schema_version = 1`) with short deterministic IDs (`v1`, `ov1`, `tr1`, `duck1`, `vec1`, `m1`, `sfx1`, `bgm1`, `sub1`, `fx1`).
2. **Closed Perception Loop**: AI agents detect silence/scenes (`auto-cut`), transcribe speech (`asr`), render low-token timestamped contact sheets (`preview contact-sheet`), and run automated audio diagnostics (`audit audio`).
3. **Sample-Accurate Beat/Hit Alignment & Sidechain Ducking**: SFX entries store `hit_point_sec` (detected peak energy frame) and shift placement so impact peaks land on exact edit points; `DuckingRule` routes dialogue or sidechain tracks into FFmpeg `sidechaincompress` to automatically duck BGM.
4. **Pure-Rust GPU & Vector Pipeline**: `wgpu` + WGSL shaders (18 MIT `gl-transitions` ports + 10 post-processing effects) and `cosmic-text` + `tiny-skia` vector overlays share one rendering implementation across headless export (`--backend gpu`) and live Tauri preview (`kumocut-ui`).
5. **Open-Source License Isolation**: The workspace is MIT-licensed and shells out to runtime `ffmpeg`/`ffprobe` binaries instead of linking GPL encoders. Official packs allow only CC0/MIT/Apache-2.0/OFL-1.1 (`redistribute_allowed = true`), enforced by `kumocut pack install`, while local BYOA tracks `redistribute_allowed` and `ai_train_allowed` per entry in `catalog.json`.

## Crate Graph (8 Workspace Crates)

```text
kumocut-cli (binary: kumocut)
  ├── kumocut-timeline    (Timeline IR, ops, macros, markers, PreviewState, undo/redo, ASS)
  ├── kumocut-assets      (catalog, pack.toml, DSP analyzer, synth, splitter/-14 LUFS, pack installer)
  ├── kumocut-render      (FFmpeg/ffprobe, PiP/overlays/chromakey, keyframes, transitions, ducking, ASR, autocut)
  │     ├── kumocut-render-gpu  (wgpu + WGSL 18 MIT gl-transitions + 10 post-fx + RGBA compositing)
  │     └── kumocut-text        (cosmic-text + tiny-skia vector WeChat/nameplate/fancy-caption RGBA)
  ├── kumocut-mcp         (JSON-RPC 2.0 stdio server with 33 tools + live UI notify hook)
  └── kumocut-ui          (Tauri v2 collaborative preview window + SharedPreviewSession + tiny_http bridge)
```

Dependency DAG (strictly acyclic):
- `kumocut-timeline` -> pure-Rust crates only.
- `kumocut-assets` -> pure-Rust crates only (`ebur128`, `hound`, `zip` deflate, `tar`, `flate2`, `sha2`, `ureq` with Win32 SChannel / Unix `rustls`).
- `kumocut-text` -> `kumocut-timeline`, `cosmic-text`, `tiny-skia`, `image`.
- `kumocut-render-gpu` -> `kumocut-timeline`, `wgpu`, `pollster`, `bytemuck`.
- `kumocut-render` -> `kumocut-timeline`, `kumocut-render-gpu`, `kumocut-text`.
- `kumocut-ui` -> `kumocut-timeline`, `kumocut-render`, `kumocut-render-gpu`, `kumocut-text`, `tauri = "2"`, `tiny_http`.
- `kumocut-mcp` -> `kumocut-timeline`, `kumocut-assets`, `kumocut-render`.
- `kumocut-cli` -> `kumocut-timeline`, `kumocut-assets`, `kumocut-render`, `kumocut-mcp`, `kumocut-ui`.

## Timeline IR (`schema_version = 1`)

- `canvas`: output `width`, `height`, `fps`, `background_color`.
- `video_track`: ordered sequential clips (`id`, `source`, `in_sec`, `out_sec`, `volume`, `mute`, `fit_mode`, `keyframes`).
- `overlay_track`: multi-track overlays (`Pip`, `LightLeak`, `FilmScratch`, `ChromaKey`, `VideoOverlay`) with normalized coordinates, `BlendMode` (`Normal`, `Screen`, `Add`, `Multiply`, `Overlay`), `ChromaKeyConfig`, audio controls, and `keyframes`.
- `transitions`: `TimelineTransition` entries attaching any of 18 `TransitionKind` variants at `after_clip_index` with shared overlap-timing math (`effective_transition_overlap_sec`).
- `ducking`: `DuckingRule` entries connecting `MainDialogue` or `TrackId` sidechains to BGM tracks.
- `vector_overlays`: timed `VectorOverlayItem` entries (`WeChatPopup`, `CharacterNameplate`, `FancyCaption`) rasterized by `kumocut-text`.
- `markers`: collaborative `TimelineMarker` entries (`author`: `"ai"` | `"human"`).
- `sfx_track`: hit-point aligned audio hits (`id`, `source`, `at_sec`, `hit_point_sec`, `trim_start_sec`, `duration_sec`, `volume_db`, `asset_id`).
- `bgm_track`: background music spans with looping and fade in/out.
- `subtitle_track`: timed text items supporting `**keyword**` inline highlight markers and `Default` / `Punch` / `TitleCard` styles.
- `effects`: 10 timeline visual effects (`FlashWhite`, `FlashRed`, `Shake`, `FadeIn`, `FadeOut`, `ZoomPunch`, `Vignette`, `ChromaticAberration`, `Grayscale`, `Blur`).
- `lut`: optional 3D `.cube` LUT (`path`, `intensity`).

## Collaborative Preview State & Concurrency

- Undo/redo history lives in `<project_path>.history.json` (capped at 50 snapshots), keeping `.timeline.json` clean for `git diff`.
- Collaborative playback/UI state lives in `<project_path>.preview.json` (`PreviewState`: `revision`, `playhead_sec`, `playhead_frame`, `is_playing`, `fps`, `last_updated_by`, `render_dirty`, `ui_control_url`).
- Both `save_project` and `save_preview_state` acquire a sidecar lockfile (`<project_path>.lock`) and write atomically via same-directory temp file + rename.
- `SharedPreviewSession` in `kumocut-ui` binds a local `tiny_http` control bridge (`127.0.0.1:0`), receives `POST /notify` pushes from MCP/CLI mutations, re-renders frames via `render_frame_rgba` (`kumocut-render-gpu` + `kumocut-text`), and persists human seeks/markers immediately for MCP/CLI observation.

## Asset Pack Specification (`pack.toml`)

```toml
id = "example-pack"
name = "Example CC0 Pack"
version = "0.1.0"
license = "cc0" # cc0 | mit | apache-2.0 | ofl-1.1 | proprietary-rf | proprietary-no-ai-train | unknown
redistribute_allowed = true
ai_train_allowed = true
archive_url = "https://example.com/example-pack.zip" # optional for remote install
sha256 = "..."                                       # optional SHA-256 verification
description = "Optional human-readable description"

[[assets]]
path = "relative/path/to/file.wav"
asset_type = "sfx" # sfx | bgm | lut | overlay | font | other
tier = "core"      # core | archive
tags = ["impact", "slap"]
mood = ["shock"]
summary_zh = "Optional Chinese summary for short-drama workflows"
```
