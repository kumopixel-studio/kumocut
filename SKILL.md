---
name: kumocut
description: Use kumocut v2.0.64 (CLI, 110-tool MCP server milestone, or 6-tab kumocut-ui --web cinema workstation) as a native-multimodal-first AI video director across 10 genre presets (including semantic-B-roll explore_vlog): true NLE handle-based dissolves (zero timeline drift), speech-pause cut alignment (timeline align-cuts / timeline_align_cuts_to_speech), thin-stroke baked-text/chyron detector (media detect-text / media_detect_baked_text w/ early-intro sampling, 5/5 real-clip benchmark), smart N-act ExploreVlog markers, spatial vector overlay collision audit & auto-resolver (timeline resolve-overlays / timeline_resolve_overlays), breathing-room native ambience VO ducking (timeline duck-ambience / timeline_duck_ambience, -10 dB docu preset), consecutive static-run audit & Tier 2 anti-tripod has_vis_cand guard + short-clip VO coverage boost, auto-chapters & flush non-overlapping ChapterBar generator (timeline auto-chapters / timeline_auto_chapters), one-shot visual profile analyzer (media visual-profile / media_probe_visual_profile), trailing-track & effects FadeOut auto-clamp after smart transitions (clamp_tracks_to_timeline_duration) & Tier 2 exhausted-source temporal headroom fallback, genre-aware idempotent smart transitions & documentary L-cuts (timeline smart-transitions / timeline_smart_transitions), pure-Rust dark-studio multi-shot storyboard PNG + Markdown exporter (timeline storyboard / timeline_export_storyboard, full-bleed cover framing & max-overlap subtitle parity), consecutive same-source guard (<=3) & Lower-Third y=0.82, perceptual 8x6 RGB shot-similarity dedup (media compare-shots / media_compare_shots), YuNet solo-presenter avoidance, chronological act-grouped HypeMontage/Tvc sequencing & cut-aligned opening titles, idempotent procedural CC0 act-cut SFX (timeline auto-sfx / timeline_auto_sfx), non-overlapping multi-pass distinct-window Director selection & duplicate source-range audit (>0.50s), FFmpeg cropdetect pillarbox/letterbox framing-bar detector (media detect-bars / media_detect_framing_bars), edge-safe BlurFill CLI/MCP/UI (timeline edge-safe-reframe / timeline_edge_safe_reframe), unified 0-100 deduplicated self-healing Quality Gate (audit gate / audit fix / audit_auto_fix), 1-click creator Brand Kit (timeline apply-brand-kit / timeline_apply_brand_kit), palettegen social GIF/WebP teaser export (media export-gif / media_export_gif), subtitle overlap normalizer (timeline normalize-subtitles / timeline_normalize_subtitles), genre cinema look applier (timeline apply-look / timeline_apply_look), DocuStudio PreserveOriginal documentary core, high-contrast bilingual subtitles (atomic timeline import-bilingual) & SRT/VTT/chapters publish pack, acoustic-pause sentence snapping, cut-aligned ChapterBar & 4.8s tail absorption, talking-head auto-punch-in + J-cut smoothing, HW H.264 probe/fallback (h264_amf verified w/ honest ffmpeg_args) & proxy generator (media_make_proxies), calibrated Whisper --auto-asr viral Shorts extractor (adaptive low-key 0.28->0.14 dark-scene split, per-shot YuNet reframe w/ cut-boundary bleed guard, 33ms step-hold snaps & edge-safe BlurFill guard, hook-clause titles, holdover trim, turn-split subtitles, auto best-cached Whisper model), post-overlay master closing FadeOut, FCPXML 1.10 / CMX 3600 EDL export, optical-flow slow-mo, smart highlight selector, multi-aspect batch export (-16 LUFS default), clean raw-frame gradient thumbnail studio (3 layouts), YuNet (0.78) neural face/landmark auto-reframe, Descript-style text-based editing, broadcast vocal DSP & bar-aligned BGM auto-remix, 15 vector overlay kinds (frosted LocationStamp), 6 CC0 procedural 3D LUTs, canonical link dedup library, and compliant 4-layer provider registry.
---

# kumocut v2.0.64 AI Director & Editor Playbook

Editing is **emotion, story progression, audio-visual continuity, and restraint** — never pasting static stickers, mismatched music, or cluttered captions onto footage. Use `kumocut` CLI/MCP end-to-end instead of shelling out to raw `ffmpeg`.

## Core Editing Philosophy — Walter Murch's Rule of Six
1. **Emotion (51%)** — Does the cut serve the true feeling of this moment?
2. **Story (23%)** — Does the incoming shot add new causal information?
3. **Rhythm (10%)** — Does the cut breathe with speech stress, pauses, or real drum transients?
4. **Eye-Trace (7%)** — Does the viewer's focal point land close to where it just was?
5. **2D Plane (5%)** — Are luminance (`ΔY`), motion vector, and framing scale smooth?
6. **3D Space (4%)** — Is spatial continuity/eyeline preserved?

## Multi-Genre Craft Matrix (10 Director Presets)

| Genre (`--genre`) | Spine & Pacing | Signature Packaging & Motion | Audio & Music Rule |
| --- | --- | --- | --- |
| `explainer` (科技测评/影视飓风风) | `voice_polish` VO + evidence cuts (`2.0–4.5s`) | `LowerThird` / `InfoCard` / `StatCallout`, clean `cover` | 1 cohesive track, duck `-11 to -15 dB` |
| `tvc` (商业广告) | `20ms` drum transients (`0.5–1.9s` tension/release) | Minimal bold lockups, `FlashExposure` / `ZoomPunchIn` | 1 driving track, `0.25–0.35s` pre-drop breath |
| `short-drama` (9:16 竖屏短剧) | 3s cold-open hook + shot/reverse-shot (`1.5–4.5s`) | `auto-reframe` / `crop_x`, `WeChatPopup` / `CharacterNameplate` | 1 underscore, duck `-10 to -12 dB` |
| `vlog` (治愈纪实/Links 风) | Unhurried breathing (`3.5–6.5s`), silk crossfades | Quiet `CinemaTracking` lines or text-free holds | **Zero music** for opening 5–7s ambience, then 1 warm score |
| `compare` (硬核对比) | Alternating thesis + metric proof | `add-split-screen` + `CompareLabel` + animated `BarChart` + bordered PiP | Clean VO + `-14.5 dB` ducked underscore |
| `hype-montage` (高燃卡点混剪) | `snap-beats --prefer-bars` + speed ramps (`1.55 -> 0.58`) | `CameraImpact` / `RgbGlitch` / `ColorPulse` / `FlashExposure` | Drop aligned via `bgm_source_in` + riser/sub-drop |
| `podcast-clip` (9:16 播客金句切片) | `director auto-edit` + punctuation-first CJK split | `AudioVisualizer` (`y=0.56, h=0.07`) + dual `QuoteCard` + `KaraokePop` | `voice_polish` + ducked warm piano bed |
| `knowledge-talk` (知识口播/科普) | Clear voice explanation + visual proof | `ChapterBar` + `StatCallout` + animated `BarChart` + clean PiP (clear of faces/headsets) | Crisp VO (`+4%`) + `-15 dB` ducked track |
| `documentary` (人文纪录片) | 5s natural ambience cold-open + L-cut (`audio_lag=1.0–1.6s`) | `FilmHalation` + `QuoteCard` + minimal bottom captions | Restrained piano bloom after natural sound |
| `explore_vlog` (探索纪实) | 5-act quest spine (`抵达→初印象→探寻→困境→落点`), `PreserveOriginal` | `LocationStamp` + `ProgressTracker` + dual-track ivory/amber ASS | Reverse ducking (`-11 dB`) preserving live ambience (`>=28%` breathing room) |

*(Added in `v2.0.1`–`v2.0.64`: word-timed `KaraokePop`, Descript `transcript` edit, YuNet `auto-reframe --mode neural` (`0.78` threshold, cut-boundary bleed guard, leading no-face backfill, 33ms step-hold multi-cam snaps, edge-safe `BlurFill` CLI/MCP/UI via `timeline edge-safe-reframe` / `timeline_edge_safe_reframe`), true NLE handle-based dissolves (`timeline_delta_sec ≈ -0.01s`), speech-pause cut alignment (`timeline align-cuts` / `timeline_align_cuts_to_speech`), thin-stroke baked-text/chyron detector (`media detect-text` / `media_detect_baked_text` w/ early-intro sampling, 5/5 real-clip benchmark), smart N-act `ExploreVlog` markers, spatial vector overlay collision audit & auto-resolver (`timeline resolve-overlays` / `timeline_resolve_overlays`), breathing-room native ambience VO ducking (`timeline duck-ambience` / `timeline_duck_ambience`, `-10 dB` docu UI preset), consecutive static-run audit & Tier 2 anti-tripod `has_vis_cand` guard + short-clip VO coverage boost, auto-chapters & flush non-overlapping `ChapterBar` generator (`timeline auto-chapters` / `timeline_auto_chapters`), one-shot visual profile analyzer (`media visual-profile` / `media_probe_visual_profile`), trailing-track & `effects` (`FadeOut`) auto-clamp (`clamp_tracks_to_timeline_duration`) & Tier 2 exhausted-source temporal headroom fallback, genre-aware idempotent Smart Transitions & documentary L-cuts (`timeline smart-transitions` / `timeline_smart_transitions`, `2.2s` docu spacing), pure-Rust dark-studio multi-shot Storyboard PNG + Markdown exporter (`timeline storyboard` / `timeline_export_storyboard`, full-bleed `cover` framing & max-overlap subtitle parity, crisp 5×7 bitmap labels & amber act stripes), consecutive same-source guard (`<=3`) & Lower-Third `y=0.82`, perceptual 8×6 RGB shot-similarity dedup (`media compare-shots` / `media_compare_shots`), solo-presenter avoidance (`select_best_clip_segment_with_face_weight`), chronological act-grouped `HypeMontage`/`Tvc` sequencing & cut-aligned opening titles, idempotent procedural CC0 act-cut SFX (`timeline auto-sfx` / `timeline_auto_sfx`), FFmpeg `cropdetect=24:2:0` framing-bar detector (`media detect-bars` / `media_detect_framing_bars`), non-overlapping multi-pass Director window selection (`used_windows` + `HypeMontage` `<=5.0s` closing-clip cap / `SlowZoomIn`) & duplicate source-range audit (`>0.50s`), `timeline auto-punch-in` / `timeline_auto_punch_in` (jump-cut Scale + J-cut lead), `audio remix-bgm` / `enhance-speech`, `asset synth-luts`, `docu` suite, `library` dedup, compliant `provider` registry, source-duration clamp & bounded UI media workers, `export fcpxml|edl|srt|vtt|chapters`, high-contrast bilingual `--secondary-text` subtitles + atomic `timeline import-bilingual` / `timeline_import_bilingual`, `timeline normalize-subtitles` / `timeline_normalize_subtitles`, `timeline apply-brand-kit` / `timeline_apply_brand_kit`, acoustic-pause sentence snapping, cut-aligned `ChapterBar` & `4.8s` tail absorption, frosted `LocationStamp` border, post-overlay master closing `FadeOut`, `media probe-hw` & `--hw-accel` H.264 fallback (honest `ffmpeg_args`), `media make-proxies` / `media_make_proxies`, `media export-gif` / `media_export_gif` (`palettegen` GIF & `libwebp_anim` WebP), calibrated `director extract-shorts --auto-asr` (adaptive `0.28 -> 0.14` low-key scene-cut split, per-shot YuNet reframe, hook-clause `?`/`!` titles, short-phrase holdover trim, turn-split subtitles, `SlowZoomIn` >8.5s, `HookTitleCard` at `y=0.14`, Whisper `auto` model fallback), `audit gate` / `audit_quality_gate` (deduped `0–100` score), `audit fix` / `audit_auto_fix` (self-healing pass), `timeline apply-look` / `timeline_apply_look` (genre cinema look + optional CC0 `.cube` LUT), `--optical-flow` slow-mo, `director auto-edit --media-desc`, `director match-broll`, `render-batch` (`-16 LUFS` default), `media select-highlight`, `media thumbnail --project --layout bottom-center|bottom-left|center`, and `--web` Quality Gate badge/popover + 1-click auto-fix (`GET /audit/gate`, `POST /audit/fix`) + 1-click speech cut align (`#btn-align-cuts`, `POST /director/align-cuts`) & baked-text scanner (`#btn-detect-text`, `POST /media/detect-text`) + 1-click ambience VO ducking (`#btn-duck-ambience`, `POST /director/duck-ambience`) & overlay de-conflict (`POST /director/resolve-overlays`) + 3-row non-overlapping `T1` vector lanes (`56px`, `13px` stride) & `304px` dock clearance + 1-click auto-chapters (`#btn-auto-chapters`, `POST /director/auto-chapters`, `#chapters-preview`) + 1-click smart transitions / L-Cuts (handle-based zero drift) & inline storyboard sheet preview (`POST /director/smart-transitions`, `POST /export/storyboard`) + 1-click auto-SFX (`POST /director/auto-sfx`, clean `A1` labels), `.toast-warn` & frame-0 auto-decode + `cropdetect` framing-bar inspector & edge-safe `BlurFill` button (`POST /media/detect-bars`, `POST /director/edge-safe-reframe`) + 1-click Brand Kit & inline social GIF preview (`POST /director/brand-kit`, `POST /media/export-gif`) + 1-click cinema look (`POST /director/apply-look`) / HW pill/toggle / 1-click 640p proxy generator / auto-punch-in / Shorts studio w/ `#shorts-auto-asr` / dedup library / publish pack / `/system/hw` / delivery/poster panel — **110 MCP tools milestone**, **15 vector overlays**, **6 CC0 `.cube` LUTs**.)*

*(Annual recap and standalone 16:9→9:16 smart-reframe pipelines are also verified using combinations of these primitives.)*

## End-to-End v2.0 Pipeline

### 1. Fast Path: AI Director Engine (`director.rs`, 4 CLI Commands / 4 MCP Tools)
- Analyze library: `kumocut --json director analyze <media...>` (`director_analyze`)
- One-command edit:
  `kumocut --json director auto-edit <project> --genre <preset> --media <m1> --media <m2> [--voice-file vo.txt] [--bgm bgm.wav] [--bgm-source-in 0.0] [--title "..."] [--chapters "A,B,C"]`
  (`director_auto_edit`)
- Auto-polish (reframe + low-key-preserving grade + seam softening):
  `kumocut --json director polish <project>` (`director_polish`)
- Generate review bundle:
  `kumocut --json director review-pack <project>` (`director_review_pack`)

### 2. Ingest & Watch Sources SOLO (Zero Manual `ffmpeg`)
- `kumocut media ingest <input> --out-dir <dir> [--max-width 960 --fps 24 --crf 28]` (`media_ingest`)
- **Always watch video proxies strictly ONE file per turn** with frames + audio enabled to record exact speech timings, focal coordinates, baked text/watermarks, and peak moments.

### 3. Build Voice Spine & Audio Beds
- `kumocut voice synth --text-file vo.txt --voice zh-CN-YunxiNeural --rate "+4%" --out-wav vo.wav --out-vtt vo.vtt` (`voice_synth`; `edge-tts` primary, Windows SAPI fallback).
- Attach `Voiceover`, `Ambience`, or `MusicStem` via `timeline add-audio-bed` (`timeline_add_audio_bed`) with `--voice-polish` so speech automatically drives **`MainDialogue` sidechain ducking**.
- Add `BgmClip` `VolumeDb` keyframes for swells and pre-drop silence breaths.
- For documentary L-cuts / J-cuts, use `timeline set-audio-overlap` (`--audio-lag`).

### 4. Beat Engine, Smart Reframe & Low-Key-Preserving Grade
- **Beats / Bars / Phrases / Sections**:
  - `kumocut --json audit beats <bgm.wav> --window 0.25 --top 36 --min-spacing 0.35` (`audit_beats`)
  - `kumocut --json timeline snap-beats <project> --bgm <bgm.wav> --source-in <s> --max-shift 0.25 [--prefer-bars]` (`timeline_snap_beats`)
- **Dynamic 16:9 → 9:16 Subject Tracking**:
  - `kumocut --json media track-subject <clip.mp4> --in <s> --out <e> --sample-fps 4` (`media_track_subject`)
  - `kumocut --json timeline auto-reframe <project> --sample-fps 4 --dynamic true` (`timeline_auto_reframe`)
  - Uses horizontal sliding-window attention density (skin/motion weighted) and gracefully skips still `.jpg`/`.png` inserts.
- **Exposure & Low-Key Matching**:
  - `kumocut --json media probe-color <clip.mp4> --in <s> --out <e>` (`media_probe_color`)
  - `kumocut --json timeline auto-grade <project> --soften-seams true` (`timeline_auto_grade`)
  - Clamps median target luminance to `48.0..=125.0` so night/noir scenes stay rich instead of turning muddy gray.

### 5. Composition, Vector Cards, Visualizers & Planar `gbrp` VFX
- **Split-Screen & Bordered PiP**:
  - `timeline add-split-screen <project> --left-source a.mp4 --right-source b.mp4 --at 0 --duration 4.5 --layout side-by-side|top-bottom --border-width 4 --left-label "..." --right-label "..."` (`timeline_add_split_screen`)
  - `OverlayClip` supports `fit_mode` (`cover`/`contain`) plus `border_width`/`border_color` for clean B-roll PiP frames.
- **15 Vector Components (`cosmic-text` + `tiny-skia`)**:
  - `WeChatPopup`, `CharacterNameplate`, `FancyCaption`, `LowerThird`, `InfoCard`, `StatCallout`, `ChapterBar`, `CompareLabel`, `QuoteCard`, animated `BarChart` (`timeline add-bar-chart`, `timeline_add_bar_chart`), `CalloutPointer`, `HighlightBox`, `ProgressTracker`, `HookTitleCard`, and frosted `LocationStamp`.
- **Native FFmpeg `AudioVisualizer`**:
  - `timeline set-audio-visualizer <project> --style waveform|spectrum-bars --x 0.10 --y 0.56 --width 0.80 --height 0.07 --color "#38BDF8" --opacity 0.78` (`timeline_set_audio_visualizer`). Leave clear vertical headroom above subtitles!
- **7 Subtitle Animations**: `KaraokePop`, `CinemaTracking`, `GlowReveal`, `SlideUp`, `KineticPop`, `Typewriter`, `None`. Automatic CJK wrapping at `13.0` (`9:16`) / `21.0` (`16:9`) units preserves `**highlight**` spans.
- **18 Effects (planar `gbrp` blend — zero magenta cast!)**:
  - Optical & beat VFX: `LightSweep`, `FilmHalation`, `RgbGlitch`, `CameraImpact`, `ColorPulse`, `GlowBloom`, `WhipBlur`, `FlashExposure`, `Shake`, `ZoomPunch`, `FadeIn`, `FadeOut`, `FlashWhite`, `FlashRed`, `Vignette`, `ChromaticAberration`, `Grayscale`, `Blur`.
- **18 GPU Transitions**: `Crossfade`, `Wipe*`, `Slide*`, `ZoomIn`, `RadialWipe`, `CircleOpen/Close`, `Pixelize`, `DirectionalBlur`, `GlitchSlice`, `FlashCut`, `BurnBlack`, `DreamyDissolve`, `SpinSwirl`.
- **7 Clip Motions**: `None`, `SlowZoomIn`, `SlowZoomOut`, `PanLeft`, `PanRight`, `Handheld`, `ZoomPunchIn` + exponential speed ramping (`--speed` / `--speed-end`).

### 6. Render, `audit cut` & SOLO Self-Review
- `kumocut --json render <project> --out <out.mp4> --target-lufs -16.0` (use `-14.5` for punchy TVC/hype edits).
- `kumocut --json audit cut <project> --video <out.mp4>` (`audit_cut`): checks audio clipping/silence, cut `ΔY` jumps (`>42` unless softened), robotic equal-length monotony, flash cuts, static holds, and subtitle density/CPS/overlaps. Target **0 warnings**.
- **Mandatory SOLO Self-Review**: ingest a lightweight proxy (`960px` 16:9 or `640px` 9:16, `--crf 28 --fps 24`), watch EVERY second with frames + audio, log honest timestamped issues in `critique.md`, and refine `v1 -> v2`.

### 7. Dual-Mode Collaboration (`kumocut-ui` Desktop & `--web` Studio)
- Desktop: `kumocut preview ui <project>`
- Browser AI Studio: `kumocut-ui --web --project <project>` (prints `UI_URL=http://127.0.0.1:<port>/`).
- Direct HTTP routes (**no `/api` prefix**): `/state`, `/audit/cut`, `/audit/gate`, `/audit/fix`, `/providers`, `/system/hw`, `/library`, `/library/register`, `/media/make-proxies`, `/media/detect-bars`, `/media/detect-text`, `/media/export-gif`, `/director/auto-punch-in`, `/director/edge-safe-reframe`, `/director/auto-sfx`, `/director/duck-ambience`, `/director/resolve-overlays`, `/director/align-cuts`, `/director/smart-transitions`, `/director/auto-chapters`, `/director/brand-kit`, `/director/apply-look`, `/export/storyboard`, `/export/publish`, `/export/nle`, `/export/batch`, `/media/thumbnail`, `/director/extract-shorts`, `/media?path=...` (`206` Range), `/waveform?path=...`, `/thumb?path=...`, `/vector-meta`, `/vector-png`, `/director/{auto-edit,auto-reframe,auto-grade,snap-beats,polish}`, `/undo`, `/redo`, `/split`, `/clip/update`, `/subtitle/add`, `/effect/add`, `/transition/add`, `/demo-clip`, `/remove`, `/export`, `/seek`, `/marker`, `/notify`.
- Every CLI/MCP mutation syncs via `<project>.preview.json` and records atomic undo snapshots in `<project>.history.json`.

## Compliance & Engineering Guardrails
- Never commit or redistribute non-CC0 assets (`redistribute_allowed: false`); keep all scratch/rendered media outside the Git repository.
- On FFmpeg 9.1, always route `blend` filters through planar **`format=gbrp`** (never packed `rgb24`).
- `kumocut-render` automatically externalizes long graphs via `-/filter_complex <file>` to avoid Windows 32 KB command-line limits, and `kumocut-cli` runs on an 8 MB main-thread stack on Windows.
- Be honest about limits: `auto-reframe` combines YuNet neural face tracking (when `face_detection_yunet_2023mar.onnx` is cached) with heuristic fallback, CPU `minterpolate` optical flow is slower on long 1080p clips, FCPXML/EDL exports structure/dissolves/markers/lanes rather than proprietary GPU shader plugins, and there is no built-in stock marketplace.
