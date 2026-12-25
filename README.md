# kumocut

**AI-Native video editor & AI Director engine written in Rust** — CLI, **60-tool MCP server**, declarative Timeline IR, `wgpu` + WGSL GPU shader engine, `cosmic-text` + `tiny-skia` vector graphics, **9-genre AI Director**, dynamic subject-tracking `auto-reframe`, low-key-preserving `auto-grade`, dual-mode **Tauri v2 desktop + `--web` AI Studio**, and a license-aware CC0 asset hub.

> **中文简介**：`kumocut` 是一款用 Rust 编写、专为 AI Agent 原生设计的开源视频剪辑与导演引擎（对标 `ego-browser` 为 AI 设计浏览器的理念）。在 `v2.0` 中，它提供 **60 个 MCP 工具**、**9 大 AI 导演预设品类**（实战验证 **10 类成片**）、`auto-reframe` 横转竖滑动窗口主体追焦、`auto-grade` 暗调保影自动调色、`20ms` 瞬态 / BPM / 小节 / 乐句 / 段落节拍分析与 `snap-beats` 卡点吸附、`KaraokePop` 逐词高亮字幕、分屏 / 边框画中画 / 动态 `BarChart` / 原生 FFmpeg `AudioVisualizer` 频谱、**18 种 GPU 转场与 18 种特效**、**10 种矢量包装组件**、`edge-tts` + SAPI 配音与 `MainDialogue` 真侧链闪避，以及支持浏览器直连的 **`kumocut-ui --web` AI 剪辑工作台**。

---

## Architecture (8-Crate Workspace)

- **`kumocut-timeline`**: Declarative JSON Timeline IR (`schema_version = 1`), deterministic short IDs, 6 keyframe properties (`Scale`, `Opacity`, `RotationDeg`, `VolumeDb`, `CropX`, `CropY`), 3 fit modes (`Cover`, `Contain`, `BlurFill`), 7 clip motions (`SlowZoomIn/Out`, `PanLeft/Right`, `Handheld`, `ZoomPunchIn`), 7 subtitle animations (including `KaraokePop`, `CinemaTracking`, `GlowReveal`), split-screen layout helpers (`SideBySide`, `TopBottom`), audio visualizer config (`Waveform`, `SpectrumBars`), 5 short-drama director macros, atomic lockfile-protected undo/redo (`<project>.history.json`), and live `PreviewState` sync (`<project>.preview.json`).
- **`kumocut-assets`**: Pure-Rust WAV DSP analyzer (`hit_point_sec`, peak/RMS dBFS), procedural CC0 starter & cinema SFX synthesizers, `-14 LUFS` multi-take variation splitter, `pack.toml` catalog search, and safe CC0/MIT/Apache-2.0/OFL-1.1 pack installer (`kumocut pack install`) with SHA-256 verification and strict license gating.
- **`kumocut-render-gpu`**: Headless `wgpu` + WGSL shader engine with **18 MIT-licensed `gl-transitions` ports**, post-processing VFX (including `RgbGlitch`, `CameraImpact`, `ColorPulse` matched with the FFmpeg backend), RGBA compositing, and automatic software adapter fallback (DX12 WARP / software Vulkan).
- **`kumocut-text`**: Pure-Rust `cosmic-text` + `tiny-skia` vector component rasterizer supporting **10 overlay kinds**: `WeChatPopup`, `CharacterNameplate`, `FancyCaption`, `LowerThird`, `InfoCard`, `StatCallout`, `ChapterBar`, `CompareLabel`, `QuoteCard`, and animated `BarChart`.
- **`kumocut-render`**: Runtime-isolated `ffmpeg` / `ffprobe` engine (MIT-clean, zero GPL linking) + `RenderBackend::Auto | Ffmpeg | Gpu`:
  - **AI Director (`director.rs`)**: `analyze_media_library`, `director_auto_edit`, `director_polish`, and `director_review_pack` across **9 genre presets** (`explainer`, `tvc`, `short-drama`, `vlog`, `compare`, `hype-montage`, `podcast-clip`, `documentary`, `knowledge-talk`).
  - **Smart Reframe & Grade (`reframe.rs`, `grade.rs`)**: horizontal sliding-window attention density subject tracking (`probe_subject_trajectory`, `auto_reframe_project`) with graceful still-image skipping, and low-key-preserving `signalstats` color matching (`auto_grade_project`).
  - **Audio, Beats & VFX**: 20ms transient onset / BPM / bar / phrase / section detection + `snap_timeline_to_beats`, `AudioBedKind::{Voiceover, Ambience, MusicStem}` with broadcast `voice_polish` & `MainDialogue` `sidechaincompress` ducking, bordered PiP overlays, native FFmpeg `showwaves`/`showfreqs` + `colorkey` visualizers, planar **`gbrp`** optical VFX (`LightSweep`, `FilmHalation`, `RgbGlitch`, `CameraImpact`, `ColorPulse`, `GlowBloom`, `WhipBlur`, `FlashExposure`), exponential speed ramping, `edge-tts` + Windows SAPI voice synthesis, pluggable ASR, silence/scene auto-cut, and `audit cut` / `audit audio` critics.
- **`kumocut-mcp`**: JSON-RPC 2.0 stdio server exposing **60 tools** for AI agents (including `director_*`, `timeline_auto_reframe`, `timeline_auto_grade`, `timeline_snap_beats`, `timeline_add_split_screen`, `timeline_add_bar_chart`, `timeline_set_audio_visualizer`, `media_track_subject`, `voice_synth`, and `audit_cut`), automatically syncing edits to the live preview session.
- **`kumocut-ui`**: Dual-mode **Tauri v2 desktop app + `--web` / `--headless` browser AI Studio** (`tiny_http` serving bundled `ui/{index.html, app.js, styles.css}` with zero `/api` prefix): 4-tab workspace featuring **AI 导演** (9 genre cards + smart assistants), live **Health Badge** popover with jump-to-warning, **LUFS** target selector, **`A0 配音/环境`** track with `VP` pill, and full clip **Inspector**.
- **`kumocut-cli`**: `kumocut` binary with `--json` output across all commands and an 8 MB main-thread stack runner on Windows.

## Capabilities Snapshot (`v2.0`)

| Layer | Built-in Support |
| --- | --- |
| **AI Director Genres (9 Presets)** | `explainer`, `tvc`, `short-drama`, `vlog`, `compare`, `hype-montage`, `podcast-clip`, `documentary`, `knowledge-talk` |
| **MCP Tools** | **60** JSON-RPC 2.0 tools over stdio |
| **Transitions / VFX** | **18** GPU transitions · **18** effects (incl. `LightSweep`, `FilmHalation`, `RgbGlitch`, `CameraImpact`, `ColorPulse`) |
| **Vector Graphics** | **10** `cosmic-text` + `tiny-skia` kinds (incl. `ChapterBar`, `CompareLabel`, `QuoteCard`, animated `BarChart`) |
| **Captions & Audio** | **7** subtitle animations (incl. `KaraokePop`, CJK auto-wrap) · `edge-tts` / SAPI VO · `voice_polish` · `MainDialogue` sidechain ducking · `AudioVisualizer` (`Waveform` / `SpectrumBars`) |
| **Smart Editing** | `auto-reframe` (16:9→9:16 sliding-window tracking), `auto-grade` (low-key preserving `signalstats`), `snap-beats` (20ms onset / BPM / bar / phrase / section), `add-split-screen`, bordered PiP |
| **Studio UI** | Native Tauri v2 desktop & `kumocut-ui --web` browser studio with live undo/redo, markers, Range media streaming (`206`), waveforms, thumbnails, and `audit cut` health popover |

## Verified Release Evolution (`v1.1` → `v2.0`)

Every milestone was dogfooded on real footage and self-reviewed end-to-end with audio + frames:

- **`v1.1` (`793a6c5`)** — Multi-platform style study (`market_editing_atlas`), `KaraokePop`, bar/phrase/section beat analysis, `snap-beats`, `ChapterBar` / `CompareLabel` / `QuoteCard`.
- **`v1.2` (`d512a8b`)** — Dynamic `CropX`/`CropY` keyframes, sliding-window `auto-reframe`, low-key-preserving `auto-grade`. Verified on raw 16:9 two-shot footage converted to 9:16 with zero manual crop/brightness (`cuts=8`, **0 audit warnings**).
- **`v1.3` (`bab111e`)** — Bordered PiP, `add-split-screen`, animated `BarChart`, native FFmpeg `AudioVisualizer`, `RgbGlitch` / `CameraImpact` / `ColorPulse`. Verified on a 16:9 rocket comparison film & a beat-snapped hype montage (both **0 audit warnings**).
- **`v1.4` (`63a1d66`)** — `director.rs` engine (9 genres, 60 MCP tools) + permanent Windows 8 MB CLI stack runner. Verified on a one-command `podcast-clip` auto-edit (`6 -> 1` warnings after refining punctuation-first CJK splitting and still-image skipping).
- **`v1.5` (`8ea93d2`)** — Dual-mode `kumocut-ui --web` AI Studio with `AI 导演` tab, clickable Health Badge, `A0` lane, and upgraded Inspector (`ui_sync_tests 6/6`, visually QA'd in Chromium with 0 console errors).
- **`v1.6`–`v1.8`** — End-to-end dogfood films for `knowledge-talk` (科普口播) and `documentary` (人文纪录片 with 5.2 s natural ambience cold-open & L-cut), both passing `audit cut` with **0 warnings**.

## Quickstart

### Prerequisites

- Rust toolchain (`1.85+`, edition `2024`; compiles on Windows without `cmake`/`clang`/`cl` in `PATH`)
- `ffmpeg` and `ffprobe` available in `PATH`
- Optional for `edge-tts` narration: Python `edge-tts` CLI (automatically falls back to Windows SAPI when unavailable)
- Linux desktop/CI deps for Tauri/Vulkan: `libwebkit2gtk-4.1-dev`, `libgtk-3-dev`, `libayatana-appindicator3-dev`, `librsvg2-dev`, `pkg-config`, `patchelf`, `mesa-vulkan-drivers`, `libvulkan1`, `fonts-dejavu-core`

### Build

```bash
cargo build --release -p kumocut-cli -p kumocut-ui
```

### 1. One-Command AI Director Auto-Edit

```bash
# Inspect raw media library before editing
kumocut --json director analyze ./clip1.mp4 ./clip2.mp4

# Build a complete 9:16 podcast clip or 16:9 explainer in one command
kumocut --json director auto-edit ./podcast.timeline.json \
  --genre podcast-clip \
  --media ./clip1.mp4 --media ./clip2.mp4 \
  --voice-file ./script.txt \
  --bgm ./bgm.wav \
  --title "Core Takeaway"

# Auto-polish (reframe + grade + seam softening) & audit
kumocut --json director polish ./podcast.timeline.json
kumocut --json render ./podcast.timeline.json --out ./out.mp4 --target-lufs -16.0
kumocut --json audit cut ./podcast.timeline.json --video ./out.mp4
```

### 2. Smart Editing Commands (`v1.1`–`v1.5`)

```bash
# Dynamic 16:9 -> 9:16 subject tracking & low-key-preserving auto-grade
kumocut --json media track-subject ./raw.mp4 --in 0 --out 5 --sample-fps 4
kumocut --json timeline auto-reframe ./project.json --sample-fps 4 --dynamic true
kumocut --json timeline auto-grade ./project.json --soften-seams true

# Snap cuts to real 20ms drum transients / bars
kumocut --json audit beats ./bgm.wav --window 0.25 --top 36 --min-spacing 0.35
kumocut --json timeline snap-beats ./project.json --bgm ./bgm.wav --source-in 38.0 --max-shift 0.25 --prefer-bars

# Split-screen, animated BarChart, and live AudioVisualizer
kumocut --json timeline add-split-screen ./project.json \
  --left-source ./a.mp4 --right-source ./b.mp4 \
  --at 0 --duration 4.5 --layout side-by-side --border-width 4 \
  --left-label "Saturn V" --right-label "Starship"

kumocut --json timeline add-bar-chart ./project.json \
  --start 8 --end 14 --title "LEO Payload (t)" \
  --items "Saturn V:140,SLS:95,Starship:150" --theme dark

kumocut --json timeline set-audio-visualizer ./project.json \
  --style spectrum-bars --x 0.10 --y 0.56 --width 0.80 --height 0.07 --color "#38BDF8" --opacity 0.78

# Launch collaborative desktop UI or browser-mode AI Studio
kumocut preview ui ./project.json
kumocut-ui --web --project ./project.json
```

### 3. Launch MCP Server (60 Tools)

```bash
kumocut mcp
```

### 4. Asset Hub & Starter Packs

```bash
kumocut asset synth-starter ./local-packs/starter-sfx
kumocut asset split-variations ./multi_take.wav --out-dir ./local-packs/splits --prefix slap
kumocut pack install https://example.com/cc0-pack/pack.toml --dest ./local-packs --catalog ./local-packs/catalog.json --tier core
kumocut asset import ./local-packs/starter-sfx \
  --catalog ./local-packs/catalog.json \
  --pack-id starter-sfx \
  --license cc0 \
  --tier core
```

## `kumocut-ui --web` HTTP API

All routes are served directly at `http://127.0.0.1:<port>/` (**no `/api` prefix**):

- **Static UI**: `GET /`, `/index.html`, `/app.js`, `/styles.css`
- **Read / Media**: `GET /state`, `GET /audit/cut`, `GET /media?path=...` (HTTP `206` byte-range streaming), `GET /waveform?path=...`, `GET /thumb?path=...`, `GET /vector-meta`, `GET /vector-png`
- **AI Director**: `POST /director/auto-edit`, `/director/auto-reframe`, `/director/auto-grade`, `/director/snap-beats`, `/director/polish`
- **Timeline / Session**: `POST /notify`, `/seek`, `/marker`, `/undo`, `/redo`, `/split`, `/clip/update`, `/subtitle/add`, `/effect/add`, `/transition/add`, `/demo-clip`, `/remove`, `/export`

## Honest Scope & Known Limitations (`v2.0`)

- **Heuristic tracking, not neural detection**: `auto-reframe` uses skin/motion/edge sliding-window attention density rather than a neural face/pose tracker (works cleanly on clear subjects, can lag on occluded multi-person scenes).
- **No word-level transcript timeline deletion**: Unlike Descript, deleting text words does not yet cut the underlying video timeline automatically; subtitle-to-voice timing is sentence/cue level via WebVTT or ASR.
- **Local-first asset model**: There is no built-in cloud stock video or template marketplace; users bring local media or CC0 packs via `kumocut pack install` / BYOA import.
- **Third-party social platform access**: No scraping, DRM bypass, or CORS workaround is included.

## Asset Policy

Official repository files and starter packs only include **CC0-1.0 / MIT / Apache-2.0 / OFL-1.1** assets (`redistribute_allowed = true`). Non-redistributable commercial or royalty-free libraries (such as Sonniss `#GameAudioGDC`, Pixabay, Mixkit) are never committed to Git or bundled in official packs; import them strictly locally via BYOA (`kumocut asset import`). See [ASSETS_LICENSE.md](ASSETS_LICENSE.md) for details.

## License

MIT License — Copyright (c) 2026 KumoPixel Studio. See [LICENSE](LICENSE).
