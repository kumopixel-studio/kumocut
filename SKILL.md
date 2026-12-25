---
name: kumocut
description: Use kumocut (CLI or 33-tool MCP) to probe/auto-cut/transcribe media, edit multi-track JSON timelines with overlays/keyframes/transitions/ducking/macros/vectors, manage CC0 assets, collaborate via the Tauri preview window, render via FFmpeg/wgpu, and audit audio.
---

# kumocut Agent Skill

`kumocut` is an AI-Native video editing engine designed for agent workflows and live human-in-the-loop collaboration. Always pass `--json` in CLI mode, or invoke the 33 tools over `kumocut mcp`.

## Core Workflow

1. **Probe, auto-cut, and transcribe raw media**
   - Probe: `kumocut --json probe <media>` (`media_probe`).
   - Auto-cut silence or scene cuts:
     - `kumocut --json auto-cut silence <media> --noise-db -35 --min-silence 0.35 --padding 0.08 --apply-to <project>` (`media_detect_silence` / `timeline_auto_cut`).
     - `kumocut --json auto-cut scenes <media> --threshold 0.30 --apply-to <project>` (`media_detect_scenes` / `timeline_auto_cut`).
   - Transcribe speech into subtitles:
     - `kumocut --json asr transcribe <media> --backend <mock|openai-http|whisper-cli|import> --apply-to <project>` (`asr_transcribe`).

2. **Initialize & inspect declarative timeline state**
   - Presets: `short-drama-9x16` (`1080x1920`), `landscape-16x9` (`1920x1080`), `square-1x1` (`1080x1080`).
   - Init: `kumocut --json init <project.timeline.json> --name "<title>" --preset short-drama-9x16` (`project_init`).
   - Inspect: `kumocut --json inspect <project>` (`timeline_inspect`) to get short IDs (`v1`, `ov1`, `tr1`, `duck1`, `vec1`, `m1`, `sfx1`, `bgm1`, `sub1`, `fx1`), overlap-adjusted clip spans, and validation diagnostics.

3. **Build multi-track visuals, keyframes, transitions, and director macros**
   - Clips & splitting: `timeline add-clip` (`timeline_add_clip`), `timeline split` (`timeline_split_clip`).
   - Overlays (PiP, light-leak, film-scratch, chroma-key, video-overlay): `timeline add-overlay` (`timeline_add_overlay`).
   - Keyframes (`x`, `y`, `scale`, `opacity`, `rotation-deg`, `volume-db` with `linear|ease-in|ease-out|ease-in-out`): `timeline add-keyframe` (`timeline_add_keyframe`).
   - Transitions (18 `gl-transitions` styles: `crossfade`, `wipe-left`, `glitch-slice`, `flash-cut`, `burn-black`, `spin-swirl`, etc.): `timeline add-transition` (`timeline_add_transition`).
   - Effects (10 styles: `flash-white`, `flash-red`, `shake`, `fade-in`, `fade-out`, `zoom-punch`, `vignette`, `chromatic-aberration`, `grayscale`, `blur`): `timeline add-fx` (`timeline_add_effect`).
   - Director combo macros (atomic single-undo expansion): `timeline macro --name <drama.slap_combo|drama.flashback|drama.cliffhanger_freeze|drama.wechat_reveal|drama.character_intro>` (`timeline_apply_macro`).
   - Vector UI components (`cosmic-text` + `tiny-skia`): `timeline add-vector --kind <wechat-popup|character-nameplate|fancy-caption>` (`timeline_add_vector`).

4. **Prepare license-safe audio, hit-point SFX, and sidechain ducking**
   - Split multi-take SFX into `-14 LUFS` normalized single-hit WAVs: `kumocut --json asset split-variations <audio> --out-dir <dir>` (`asset_split_variations`).
   - Install CC0/MIT/Apache-2.0/OFL-1.1 packs: `kumocut --json pack install <url-or-manifest> --dest <packs_dir> --catalog <catalog.json>` (`pack_install`).
   - Search catalog with `--redistribute-only` / `--ai-train-only`: `asset search` (`asset_search`).
   - Align SFX peak energy (`hit_point_sec`) to exact beat timestamps: `timeline add-sfx --at <sec> --hit-point <sec>` (`timeline_add_sfx`).
   - Duck BGM automatically beneath dialogue or a sidechain track: `timeline add-ducking` (`timeline_add_ducking`).

5. **Collaborate live with human editors via the Tauri preview window**
   - Every timeline mutation (`timeline_*`) updates `<project>.preview.json` and notifies any running `kumocut preview ui <project>` window to re-render immediately.
   - Read human playhead and markers (`author: "human"`): `kumocut --json preview state <project>` (`preview_state_get`).
   - Seek preview playhead: `kumocut --json preview seek <project> --frame <n>` (`preview_seek`).
   - Leave AI review markers: `kumocut --json timeline add-marker <project> --at <sec> --label "<note>"` (`timeline_add_marker`).

6. **Render, visually verify, audit audio, and iterate safely**
   - Render (`auto`, `ffmpeg`, or `gpu` backend): `kumocut --json render <project> --out <output.mp4> --backend auto` (`render_video`).
   - Low-token visual verification: `kumocut --json preview contact-sheet <output.mp4> --out <grid.jpg> --cols 4 --rows 3` (`preview_contact_sheet`).
   - Audio loudness & silence verification: `kumocut --json audit audio <output.mp4>` (`audit_audio`).
   - Atomic undo/redo & removal: `timeline undo` (`timeline_undo`), `timeline redo` (`timeline_redo`), `timeline remove --id <id>` (`timeline_remove`).

## Compliance Reminder

- Official packs and Git-committed assets MUST be **CC0-1.0**, **MIT**, **Apache-2.0**, or **OFL-1.1** (`redistribute_allowed: true`).
- `kumocut pack install` strictly rejects any pack with a non-redistributable license or `redistribute_allowed = false`.
- Never redistribute local BYOA assets (`redistribute_allowed: false`) or feed `ai_train_allowed: false` assets into training pipelines.
