# kumocut

**AI-Native video editor written in Rust** — CLI, 33-tool MCP server, declarative Timeline IR, `wgpu` + WGSL GPU shader engine, `cosmic-text` vector components, Tauri v2 human-in-the-loop preview, ASR & auto-cut, and a license-aware CC0 asset hub.

> **中文简介**：`kumocut` 是一款用 Rust 编写、专为 AI Agent 原生设计的开源视频剪辑引擎（对标 `ego-browser` 为 AI 设计浏览器的理念）。它具备声明式 JSON 时间线、多轨画中画/绿幕/漏光叠加、关键帧动画、18 种短剧 GPU 转场与 10 种特效、真侧链闪避、导演宏、可插拔 ASR 与智能切分、`-14 LUFS` 音效变体清洗、`cosmic-text` 矢量弹窗/铭牌/花字，以及基于 Tauri 的人机协同实时预览窗口。

---

## Architecture (8-Crate Workspace)

- **`kumocut-timeline`**: Declarative JSON Timeline IR (`schema_version = 1`), deterministic short IDs (`v1`, `ov1`, `tr1`, `duck1`, `vec1`, `m1`, `sfx1`, `bgm1`, `sub1`, `fx1`), keyframe evaluation, 5 director combo macros (`drama.slap_combo`, `drama.flashback`, `drama.cliffhanger_freeze`, `drama.wechat_reveal`, `drama.character_intro`), atomic lockfile-protected undo/redo (`<project>.history.json`), and shared `PreviewState` (`<project>.preview.json`).
- **`kumocut-assets`**: Pure-Rust WAV DSP analyzer (`hit_point_sec`, peak/RMS dBFS), procedural CC0 starter SFX synthesizer, multi-take variation splitter normalized to `-14 LUFS` (`ebur128`), `pack.toml` catalog search, and safe remote/local CC0/MIT/Apache-2.0/OFL-1.1 pack installer (`kumocut pack install`) with SHA-256 verification and strict license gating.
- **`kumocut-render-gpu`**: Headless `wgpu` + WGSL shader rendering engine featuring 18 MIT-licensed `gl-transitions` ports, 10 post-processing effects, RGBA compositing, and automatic software adapter fallback (DX12 WARP / software Vulkan).
- **`kumocut-text`**: Pure-Rust `cosmic-text` + `tiny-skia` vector component rasterizer for short-drama `WeChatPopup`, `CharacterNameplate`, and `FancyCaption` overlays.
- **`kumocut-render`**: Runtime-isolated `ffmpeg` / `ffprobe` engine (MIT-clean with zero GPL linking) + `RenderBackend::Auto | Ffmpeg | Gpu`, multi-track PiP/blend/chroma-key compositing, keyframe animation, true `sidechaincompress` audio ducking, pluggable ASR (`mock`, `openai-http`, `whisper-cli`, `import`), silence/scene auto-cut, `preview contact-sheet`, and `audit audio`.
- **`kumocut-mcp`**: JSON-RPC 2.0 stdio server exposing **33 tools** for AI agents, automatically syncing edits to the live preview window.
- **`kumocut-ui`**: Tauri v2 collaborative preview shell (`SharedPreviewSession` + local `tiny_http` bridge) sharing the exact timeline state and `wgpu` + `cosmic-text` renderer with MCP/CLI so AI and humans can edit side-by-side.
- **`kumocut-cli`**: `kumocut` binary with `--json` output across all commands.

## Quickstart

### Prerequisites

- Rust toolchain (`1.85+`, edition `2024`; compiles on Windows without `cmake`/`clang`/`cl` in `PATH`)
- `ffmpeg` and `ffprobe` available in `PATH`
- On Linux desktop/CI: `libwebkit2gtk-4.1-dev`, `libgtk-3-dev`, `libayatana-appindicator3-dev`, `librsvg2-dev`, `pkg-config`, `patchelf`, `mesa-vulkan-drivers`, `libvulkan1`, `fonts-dejavu-core`

### Build & Run

```bash
cargo build --release

# 1. Generate 4 original CC0 starter SFX WAVs, split multi-take variations (-14 LUFS), or install a CC0 pack
kumocut asset synth-starter ./local-packs/starter-sfx
kumocut asset split-variations ./multi_take.wav --out-dir ./local-packs/splits --prefix slap
kumocut pack install https://example.com/cc0-pack/pack.toml --dest ./local-packs --catalog ./local-packs/catalog.json --tier core
kumocut asset import ./local-packs/starter-sfx \
  --catalog ./local-packs/catalog.json \
  --pack-id starter-sfx \
  --license cc0 \
  --tier core

# 2. Initialize a 9:16 short-drama project
kumocut --json init ./demo.timeline.json --name "ep01" --preset short-drama-9x16

# 3. Auto-cut & transcribe raw footage
kumocut --json auto-cut scenes ./raw.mp4 --threshold 0.30 --apply-to ./demo.timeline.json
kumocut --json auto-cut silence ./raw.mp4 --noise-db -35 --min-silence 0.35
kumocut --json asr transcribe ./raw.mp4 --backend mock --apply-to ./demo.timeline.json --style punch

# 4. Add overlays, keyframes, transitions, sidechain ducking, director macros, & vector components
kumocut --json timeline add-overlay ./demo.timeline.json --source ./leak.mp4 --kind light-leak --in 0 --out 2 --at 0.5 --blend screen --opacity 0.5 --mute
kumocut --json timeline add-keyframe ./demo.timeline.json --id ov1 --time 0.0 --property opacity --value 0.2 --easing ease-in
kumocut --json timeline add-transition ./demo.timeline.json --after-index 0 --kind glitch-slice --duration 0.4
kumocut --json timeline add-bgm ./demo.timeline.json --source ./bgm.wav --volume-db -14
kumocut --json timeline add-ducking ./demo.timeline.json --target-bgm-id bgm1 --sidechain main --threshold-db -28 --ratio 6 --depth-db -12
kumocut --json timeline macro ./demo.timeline.json --name drama.slap_combo --at 1.5 --sfx ./local-packs/starter-sfx/sfx_slap_impact_01.wav --hit-point 0.05 --text "How **dare** you!"
kumocut --json timeline add-vector ./demo.timeline.json --kind wechat-popup --start 0.2 --end 1.4 --sender "Boss" --message "Meet me now." --theme dark

# 5. Collaborative human-in-the-loop Tauri preview & marker/seek sync
kumocut preview ui ./demo.timeline.json
kumocut --json preview seek ./demo.timeline.json --frame 45
kumocut --json timeline add-marker ./demo.timeline.json --at 1.5 --label "Slap peak" --author ai
kumocut --json preview state ./demo.timeline.json

# 6. Render final MP4 (FFmpeg or wgpu GPU backend), inspect contact sheet, and audit audio
kumocut --json render ./demo.timeline.json --out ./out.mp4 --backend auto
kumocut --json preview contact-sheet ./out.mp4 --out ./grid.jpg --cols 4 --rows 3
kumocut --json audit audio ./out.mp4
```

### Start MCP Server (33 Tools)

```bash
kumocut mcp
```

## Asset Policy

Official repository files and starter packs only include **CC0-1.0 / MIT / Apache-2.0 / OFL-1.1** assets (`redistribute_allowed = true`). Non-redistributable commercial or royalty-free libraries (such as Sonniss `#GameAudioGDC`, Pixabay, Mixkit) are never committed to Git or bundled in official packs; they can only be imported locally via BYOA (`kumocut asset import`) with `redistribute_allowed = false` and `ai_train_allowed = false`. See [ASSETS_LICENSE.md](ASSETS_LICENSE.md) for details.

## License

MIT License — Copyright (c) 2026 KumoPixel Studio. See [LICENSE](LICENSE).
