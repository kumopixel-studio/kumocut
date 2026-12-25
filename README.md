# kumocut

**AI-Native video editor written in Rust** — CLI, MCP server, declarative Timeline IR, audio hit-point alignment, contact-sheet visual self-check, and a license-aware asset hub built for AI agents.

> **中文简介**：`kumocut` 是一款用 Rust 编写、专为 AI Agent 原生设计的开源视频剪辑引擎（对标 `ego-browser` 为 AI 设计浏览器的理念）。它用声明式 JSON 时间线、短 ID、音效爆点帧级对齐（`hit_point_sec`）、极低 Token 的网格缩略图验收（`contact-sheet`）、音频响度审计以及内置 MCP 服务，让 AI 可以真正“看得见、听得清、剪得准”。

---

## Features (v0.1 MVP)

- **Declarative Timeline IR (`kumocut-timeline`)**: Human-readable & `git diff`-friendly JSON project format with short deterministic IDs (`v1`, `sfx1`, `bgm1`, `sub1`, `fx1`), clip splitting, undo/redo sidecar history, validation, and ASS subtitle generation with `**keyword**` highlight accents.
- **License-Aware Asset Hub & DSP Synth (`kumocut-assets`)**: Pure-Rust WAV analyzer (`peak_dbfs`, `rms_dbfs`, silence trimming, `hit_point_sec` peak detection), procedural CC0 starter SFX synthesizer (`whoosh`, `slap_impact`, `sub_boom`, `ui_ping`), `pack.toml` manifest support, and BYOA import with enforced `redistribute_allowed` / `ai_train_allowed` flags.
- **FFmpeg Render, Preview & Audit Engine (`kumocut-render`)**:
  - Runtime-isolated `ffmpeg` / `ffprobe` execution (keeps the repository MIT-clean with zero GPL linking).
  - Multi-clip concat (with silent-clip safety via `anullsrc`), Cover/Contain scaling, `FlashWhite` / `Shake` / `FadeIn` / `FadeOut` effects, 3D `.cube` LUTs, ASS subtitles, hit-point aligned SFX mixing, looping BGM with fades, and `alimiter` master protection.
  - **`preview contact-sheet`**: Generates timestamped frame grids (e.g. 4×3) so multimodal AI agents can verify edits with a single image token budget.
  - **`audit audio`**: Measures mean/max volume, clipping/quiet warnings, and silent spans.
- **MCP Stdio Server (`kumocut-mcp`)**: JSON-RPC 2.0 server exposing 18 structured tools for Claude Code, Cursor, Antigravity, and other MCP-compatible agents.
- **CLI-First (`kumocut-cli`)**: Every command supports `--json` for concise agent parsing.
- **Agent Skill (`SKILL.md`)**: Ready-to-load workflow instructions for AI agents.

## Quickstart

### Prerequisites

- Rust toolchain (`1.85+`, edition `2024`)
- `ffmpeg` and `ffprobe` available in `PATH`

### Build & Run

```bash
cargo build --release

# 1. Generate 4 original CC0 starter SFX WAVs locally & build a catalog
kumocut asset synth-starter ./local-packs/starter-sfx
kumocut asset import ./local-packs/starter-sfx \
  --catalog ./local-packs/catalog.json \
  --pack-id starter-sfx \
  --license cc0 \
  --tier core

# 2. Initialize a 9:16 short-drama project
kumocut --json init ./demo.timeline.json --name "ep01" --preset short-drama-9x16

# 3. Probe media, edit timeline, align SFX by hit_point_sec, and add punchy subtitles
kumocut --json probe ./input.mp4
kumocut --json timeline add-clip ./demo.timeline.json --source ./input.mp4 --in 0.0 --out 5.0
kumocut --json timeline split ./demo.timeline.json --id v1 --offset 2.5
kumocut --json timeline add-fx ./demo.timeline.json --kind flash-white --start 2.5 --duration 0.18 --opacity 0.85
kumocut --json timeline add-fx ./demo.timeline.json --kind shake --start 2.5 --duration 0.25 --intensity 12
kumocut --json timeline add-sfx ./demo.timeline.json \
  --source ./local-packs/starter-sfx/sfx_slap_impact_01.wav \
  --at 2.5 --hit-point 0.05 --volume-db -4
kumocut --json timeline add-subtitle ./demo.timeline.json \
  --start 0.5 --end 2.4 --text "Wait... you **really** did that?" --style punch

# 4. Render final MP4, generate visual contact sheet, and audit audio
kumocut --json render ./demo.timeline.json --out ./out.mp4
kumocut --json preview contact-sheet ./out.mp4 --out ./grid.jpg --cols 4 --rows 3
kumocut --json audit audio ./out.mp4
```

### Start MCP Server

```bash
kumocut mcp
```

## Asset Policy

Official repository files and starter packs only include **CC0 / MIT / OFL-1.1** assets. See [ASSETS_LICENSE.md](ASSETS_LICENSE.md) for details on importing external libraries (such as Sonniss `#GameAudioGDC`) locally via BYOA without violating redistribution or AI-training clauses.

## Roadmap

- **Phase 1 (v0.1 — Current)**: Declarative Timeline IR, undo/redo history, CC0/BYOA asset analyzer & DSP synth, FFmpeg render/probe/contact-sheet/audit engine, CLI (`--json`), MCP stdio server, `SKILL.md`.
- **Phase 2 (v0.2)**: `wgpu` + WGSL GPU shader node graph (headless + live preview), MIT `gl-transitions` ports, `cosmic-text` vector subtitles/callouts, auto scene-cut & face-avoidance probes.
- **Phase 3 (v0.3)**: Lightweight `egui` human-in-the-loop preview shell sharing the `wgpu` texture for real-time collaborative editing.

## License

MIT License — Copyright (c) 2026 KumoPixel Studio. See [LICENSE](LICENSE).
