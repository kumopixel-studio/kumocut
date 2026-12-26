# kumocut

**AI-Native video editor & AI Director engine written in Rust (`v2.0.56`)** — CLI, **106-tool MCP server**, declarative Timeline IR, `wgpu` + WGSL GPU shader engine, `cosmic-text` + `tiny-skia` vector graphics, **10-genre AI Director** (with **Tier 2 exhausted-source temporal headroom fallback**, **perceptual 8×6 RGB shot-similarity dedup, solo-presenter avoidance, chronological act-grouped `HypeMontage`/`Tvc` sequencing, consecutive same-source guard `<=3`, cut-aligned opening Lower-Third `y=0.82` titles**, **non-overlapping multi-pass distinct-window selection**, `HypeMontage` `<=5.0s` closing-clip cap + `SlowZoomIn`, semantic B-roll matching, smart highlight selection, acoustic-pause sentence snapping, 4.8s tail absorption, cut-aligned `ChapterBar` & calibrated Whisper `--auto-asr` viral Shorts extractor w/ **adaptive low-key dark-scene cut split, hook-clause titles, holdover trimming & turn-split subtitles**), **auto-chapters generator (`timeline auto-chapters` / `timeline_auto_chapters`)**, **one-shot media visual-profile analyzer (`media visual-profile` / `media_probe_visual_profile`)**, **genre-aware idempotent Smart Transitions & documentary L-cuts (`timeline smart-transitions` / `timeline_smart_transitions`) w/ automatic trailing-track duration clamping (`clamp_tracks_to_timeline_duration`)**, **multi-shot dark-studio Storyboard PNG contact sheet + Markdown shot-list exporter (`timeline storyboard` / `timeline_export_storyboard`, incl. `export_project_storyboard_with_cover`)**, **automatic procedural CC0 act-cut SFX (`timeline auto-sfx` / `timeline_auto_sfx`)**, **perceptual shot comparison (`media compare-shots` / `media_compare_shots`)**, **FFmpeg `cropdetect` pillarbox/letterbox framing-bar detector (`media detect-bars` / `media_detect_framing_bars`)**, **unified `0–100` deduplicated self-healing Quality Gate (`audit gate` / `audit fix`) w/ duplicate source-range detection**, **subtitle overlap normalizer (`timeline normalize-subtitles`)**, **1-click creator Brand Kit (`timeline apply-brand-kit`)**, **genre-aware restrained cinema look applier (`timeline apply-look`)**, pure-Rust **YuNet neural face/landmark `auto-reframe` (w/ cut-boundary bleed guard, 1-frame multi-cam snaps & CLI/MCP/UI edge-safe `BlurFill` via `timeline edge-safe-reframe`) & talking-head `auto-punch-in`**, **Descript-style text-based editing**, broadcast vocal DSP & **bar-aligned BGM auto-remix**, **DocuStudio documentary core**, **high-contrast bilingual subtitles (w/ atomic SRT/batch import) & SRT/VTT/chapters publish pack**, **palettegen social GIF/WebP teaser export (`media export-gif`)**, **FCPXML 1.10 / CMX 3600 EDL export**, **hardware H.264 probe/fallback (`NVENC`/`QSV`/`AMF`/`VideoToolbox`) & proxy generator**, **optical-flow slow-mo (`minterpolate`)**, **multi-aspect batch export (`-16.0 LUFS` default)**, **smoothstep gradient project thumbnail studio (3 editorial layouts)**, **canonical link dedup library**, **compliant 4-layer provider registry**, dual-mode **Tauri v2 desktop + `--web` cinema workstation**, and a license-aware CC0 asset hub.

> **中文简介**：`kumocut` 是一款用 Rust 编写、专为 AI Agent 原生设计的开源视频剪辑与导演引擎。在 `v2.0.56` 中，它提供 **106 个 MCP 工具**，新增 **自动章节与 `ChapterBar` 生成 (`timeline auto-chapters` / `timeline_auto_chapters`)**、**一键媒体视觉画像预检 (`media visual-profile` / `media_probe_visual_profile`)**、**智能转场后尾轨自动裁剪 (`clamp_tracks_to_timeline_duration`，彻底修复品牌套件后转场导致 `93/100` 越界告警)**、**耗尽素材最大未用空隙回退选段**、**题材克制智能转场与纪录片 L-Cut (`timeline smart-transitions` / `timeline_smart_transitions`)**、**纯 Rust 暗场多镜头分镜表 PNG 联系表与 Markdown 镜头清单导出 (`timeline storyboard` / `timeline_export_storyboard`)**、**连切同源保护 (`<=3`) 与 Lower-Third 安全位置 (`y=0.82`)**、**8×6 RGB 感知镜头相似度去重 (`media compare-shots` / `media_compare_shots`)**、**无旁白混剪独白主持人规避与按幕序推进编排**、**切点对齐片头标题**、**程序化 CC0 转场音效自动铺设 (`timeline auto-sfx` / `timeline_auto_sfx`)**、**非重叠多轮高光窗口编排与重复素材区间审计 (`>0.50s`)**、**FFmpeg `cropdetect` 竖边/黑边检测 (`media detect-bars` / `media_detect_framing_bars`) 与边缘安全 `BlurFill` (`timeline edge-safe-reframe` / `timeline_edge_safe_reframe`)**、**统一 `0–100` 去重可自愈交付质量门禁 (`audit gate` / `audit fix` / `audit_auto_fix`)**、**一键创作者品牌套件 (`timeline apply-brand-kit` / `timeline_apply_brand_kit`)**、**社媒动图 `palettegen` GIF / 动画 WebP 导出 (`media export-gif` / `media_export_gif`)**、**字幕重叠与词级边界规整 (`timeline normalize-subtitles` / `timeline_normalize_subtitles`)**、**题材克制电影调色 (`timeline apply-look` / `timeline_apply_look`)**、**10 大 AI 导演预设品类**（含语义 B-roll 编排、声学停顿句尾吸附、`ChapterBar` 切点对齐与收尾镜头延伸的 `explore_vlog` 探索纪实）、**15 种矢量包装组件**、**6 套原创 CC0 17×17×17 `.cube` 3D LUT**、纯 Rust `tract-onnx` + MIT YuNet 神经人脸追踪（含**切点首帧串镜保护、1 帧虚拟多机位硬切与竖屏边缘极值自动 `BlurFill` 保护**）+ **口播跳剪交替推镜与 J-cut 平滑 (`auto-punch-in`)**、Descript 风格词级文字剪辑、广播级人声精修 + 小节级 BGM 自动重混、**DocuStudio 纪录片引擎**、**强描边高对比中英双语字幕（支持原子 `import-bilingual` 批量/SRT 导入）及 SRT/VTT/章节发布包导出**、**硬件 H.264 编码探测与回退（已实测 `h264_amf`）+ 代理生成 (`media_make_proxies`) + 暗场自适应分镜切分、问句 Hook 标题、短句静音裁剪与对白拆分版 Whisper `--auto-asr` 爆款竖屏切片**、**FCPXML 1.10 / CMX 3600 EDL 专业 NLE 互导**、**光流慢放**、**多画幅批量导出（默认 `-16.0 LUFS`）**、**纯原片无接缝渐变封面海报工坊（3 种版式）**，以及内置 Quality Gate 评分角标/弹窗与**一键自愈修复按钮 (`93 → 100`)**、**一键自动章节与 `#chapters-preview`**、**一键智能转场 / L-Cut（品牌套件后仍保持 `100/100`）与内联多镜头分镜表预览**、**一键转场 SFX（清爽短标签）+ `T1` 双行不重叠矢量轨 + 首帧自动解码**、**黑边/竖边 `cropdetect` 检测面板与边缘安全 `BlurFill` 按钮**、**一键品牌套件与内联社媒 GIF 预览**、一键电影调色按钮、HW 编码开关、一键代理加速、口播自动推镜、高光切片工坊（含本地 Whisper 开关）、链接去重库与一键发布包的 6 标签影院级 **`kumocut-ui --web`** 工作台。

---

## Architecture (8-Crate Workspace)

- **`kumocut-timeline`**: Declarative JSON Timeline IR (`schema_version = 1`), deterministic short IDs, 6 keyframe properties (`Scale`, `Opacity`, `RotationDeg`, `VolumeDb`, `CropX`, `CropY`), 3 fit modes (`Cover`, `Contain`, `BlurFill`), 7 clip motions (`SlowZoomIn/Out`, `PanLeft/Right`, `Handheld`, `ZoomPunchIn`), 7 subtitle animations (including `KaraokePop`, `CinemaTracking`, `GlowReveal`), split-screen layout helpers (`SideBySide`, `TopBottom`), audio visualizer config (`Waveform`, `SpectrumBars`), 5 short-drama director macros, atomic lockfile-protected undo/redo (`<project>.history.json`), and live `PreviewState` sync (`<project>.preview.json`).
- **`kumocut-assets`**: Pure-Rust WAV DSP analyzer (`hit_point_sec`, peak/RMS dBFS), procedural CC0 starter & cinema SFX synthesizers, `-14 LUFS` multi-take variation splitter, `pack.toml` catalog search, and safe CC0/MIT/Apache-2.0/OFL-1.1 pack installer (`kumocut pack install`) with SHA-256 verification and strict license gating.
- **`kumocut-render-gpu`**: Headless `wgpu` + WGSL shader engine with **18 MIT-licensed `gl-transitions` ports**, post-processing VFX (including `RgbGlitch`, `CameraImpact`, `ColorPulse` matched with the FFmpeg backend), RGBA compositing, and automatic software adapter fallback (DX12 WARP / software Vulkan).
- **`kumocut-text`**: Pure-Rust `cosmic-text` + `tiny-skia` vector component rasterizer supporting **15 overlay kinds** (`WeChatPopup`, `CharacterNameplate`, `FancyCaption`, `LowerThird`, `InfoCard`, `StatCallout`, `ChapterBar`, `CompareLabel`, `QuoteCard`, animated `BarChart`, `CalloutPointer`, `HighlightBox`, `ProgressTracker`, `HookTitleCard`, and frosted `LocationStamp`).
- **`kumocut-render`**: Runtime-isolated `ffmpeg` / `ffprobe` engine (MIT-clean, zero GPL linking) + `RenderBackend::Auto | Ffmpeg | Gpu`:
  - **AI Director (`director.rs`)**: `analyze_media_library`, `director_auto_edit`, `director_polish`, and `director_review_pack` across **10 genre presets** (`explainer`, `tvc`, `short-drama`, `vlog`, `compare`, `hype-montage`, `podcast-clip`, `documentary`, `knowledge-talk`, `explore-vlog`) with non-overlapping multi-pass distinct-window selection.
  - **Smart Reframe, Bars & Grade (`reframe.rs`, `social.rs`, `grade.rs`)**: YuNet neural + attention-density subject tracking (`probe_subject_trajectory`, `auto_reframe_project`, `apply_edge_safe_blur_fill`), FFmpeg `cropdetect` framing-bar detection (`detect_framing_bars`), `palettegen` GIF/WebP teaser export (`export_animated_preview`), and low-key-preserving `signalstats` color matching (`auto_grade_project`, `apply_genre_cinema_look`, `apply_brand_kit`, `evaluate_quality_gate`, `auto_fix_quality_gate`).
  - **Audio, Beats & VFX**: 20ms transient onset / BPM / bar / phrase / section detection + `snap_timeline_to_beats`, `AudioBedKind::{Voiceover, Ambience, MusicStem}` with broadcast `voice_polish` & `MainDialogue` `sidechaincompress` ducking, bordered PiP overlays, native FFmpeg `showwaves`/`showfreqs` + `colorkey` visualizers, planar **`gbrp`** optical VFX (`LightSweep`, `FilmHalation`, `RgbGlitch`, `CameraImpact`, `ColorPulse`, `GlowBloom`, `WhipBlur`, `FlashExposure`), exponential speed ramping, `edge-tts` + Windows SAPI voice synthesis, pluggable ASR, silence/scene auto-cut, and `audit cut` (incl. duplicate source-range detection) / `audit audio` critics.
- **`kumocut-mcp`**: JSON-RPC 2.0 stdio server exposing **106 tools** for AI agents (including `director_*`, `timeline_auto_chapters`, `media_probe_visual_profile`, `timeline_smart_transitions`, `timeline_export_storyboard`, `media_compare_shots`, `timeline_auto_sfx`, `media_detect_framing_bars`, `timeline_edge_safe_reframe`, `timeline_auto_reframe`, `timeline_auto_grade`, `timeline_apply_brand_kit`, `media_export_gif`, `audit_quality_gate`, `audit_auto_fix`, `timeline_snap_beats`, `timeline_add_split_screen`, `timeline_add_bar_chart`, `timeline_set_audio_visualizer`, `media_track_subject`, `voice_synth`, and `audit_cut`), automatically syncing edits to the live preview session.
- **`kumocut-ui`**: Dual-mode **Tauri v2 desktop app + `--web` / `--headless` browser AI Studio** (`tiny_http` serving bundled `ui/{index.html, app.js, styles.css}` with zero `/api` prefix): **6-tab workspace** (`AI 导演`, `纪录片`, `文字剪辑`, `素材库`, `包装`, `协作`) featuring **10 genre cards + smart assistants**, `一键自动章节` (`#btn-auto-chapters` + `#chapters-preview`), `一键智能转场 / L-Cut` (auto-clamped `100/100`), inline multi-shot storyboard sheet preview (`PNG + MD`), `一键转场音效 (SFX)` w/ clean `A1` labels, stacked non-overlapping `T1` vector lanes, frame-0 auto-decode, `cropdetect` framing-bar inspector & edge-safe `BlurFill` button, live **Quality Gate** popover with 1-click auto-fix, **LUFS** target selector, **`A0 配音/环境`** track with `VP` pill, and full clip **Inspector**.
- **`kumocut-cli`**: `kumocut` binary with `--json` output across all commands and an 8 MB main-thread stack runner on Windows.

## Capabilities Snapshot (`v2.0.56`)

| Layer | Built-in Support |
| --- | --- |
| **AI Director Genres (10 Presets)** | `explainer`, `tvc`, `short-drama`, `vlog`, `compare`, `hype-montage`, `podcast-clip`, `documentary`, `knowledge-talk`, `explore-vlog` (**Tier 2 exhausted-source temporal headroom fallback, 8×6 RGB perceptual shot-similarity dedup, solo-presenter avoidance, chronological act-grouped sequencing, consecutive same-source guard `<=3`, cut-aligned opening Lower-Third `y=0.82` titles**, **non-overlapping multi-pass distinct-window selection**, `HypeMontage` `<=5.0s` closing-clip cap + `SlowZoomIn`, semantic B-roll matching, acoustic-pause sentence-final cut snapping, 4.8s tail clip absorption, cut-aligned `ChapterBar` snapping `±2.5s`, zero trailing stubs, safe-zone de-confliction & highlight window picking) |
| **MCP Tools** | **106** JSON-RPC 2.0 tools over stdio (incl. `timeline_auto_chapters` #105, `media_probe_visual_profile` #106, `timeline_smart_transitions` #103, `timeline_export_storyboard` #104, `media_compare_shots` #101, `timeline_auto_sfx` #102, `media_detect_framing_bars` #99, `timeline_edge_safe_reframe` #100, `media_make_proxies`, `media_export_gif`, `timeline_import_bilingual`, `timeline_auto_punch_in`, `audit_quality_gate`, `timeline_apply_look`, `timeline_apply_brand_kit`, `audit_auto_fix`, `timeline_normalize_subtitles`) |
| **Transitions / VFX / LUTs** | **18** GPU transitions · **18** effects (post-overlay master closing `FadeOut`) · **6** procedural CC0 `17x17x17` `.cube` 3D LUTs (`kodak_2383_warm`, `fuji_eterna_soft`, `teal_orange_blockbuster`, `tokyo_cyber_night`, `apple_clean_tech`, `bleach_bypass_drama`) |
| **Vector Graphics** | **15** `cosmic-text` + `tiny-skia` kinds (incl. `CalloutPointer`, `HighlightBox`, `ProgressTracker`, `HookTitleCard`, `LocationStamp` frosted dark pill + crisp border, `BarChart`, `QuoteCard`, `ChapterBar`, `CompareLabel`) |
| **Neural, Punch-In & Text Editing** | Pure-Rust `tract-onnx` + MIT YuNet (`face_detection_yunet_2023mar.onnx`, `0.78` threshold) active-speaker tracking · **talking-head `auto-punch-in` + J-cut smoothing** · Descript-style word-timed filler/pause trimming & Paper Edit · `edge-tts` WordBoundary + FFmpeg 9.1 Whisper JSONL |
| **Studio Audio** | `VoicePolishPreset::{Standard, PodcastStudio, VoiceIsolation, BroadcastWarm}` · `rubberband` pitch-safe speed · pink-filtered `room_tone_db` · bar-aligned `remix-bgm` · acyclic reverse ducking (`original_duck_db`) |
| **DocuStudio Core** | `PreserveOriginal` / `HighlightRecut` modes · `ProtectedZone` · dual-track ivory/champagne-amber ASS subtitles (`Outline=2, Shadow=3`) + high-contrast bilingual `secondary_text` (`\bord3.0` / `\bord2.5`) + atomic `import-bilingual` (SRT / batch lines) · SHA-256 hash-cached single-segment narration · lock & fact-check audit · 6-file bundle |
| **Pro NLE, HW & Delivery (`v2.0.9`–`v2.0.56`)** | Source-duration overshoot audit & `xfade`-safe render clamping (`clamp_tracks_to_timeline_duration`) · **auto-chapters & `ChapterBar` generator** (`timeline auto-chapters` / `timeline_auto_chapters`) · **one-shot visual profile analyzer** (`media visual-profile` / `media_probe_visual_profile`) · **multi-shot Storyboard PNG + Markdown exporter** (`timeline storyboard` / `timeline_export_storyboard`, incl. `export_project_storyboard_with_cover`) · **genre-aware Smart Transitions & documentary L-cuts** (`timeline smart-transitions` / `timeline_smart_transitions`) · **procedural CC0 act-cut SFX** (`timeline auto-sfx` / `timeline_auto_sfx`) · **perceptual 8×6 RGB shot-similarity compare** (`media compare-shots` / `media_compare_shots`) · **duplicate source-range audit (`>0.50s`)** · **`cropdetect` framing-bar detector** (`media detect-bars` / `media_detect_framing_bars`) · **edge-safe `BlurFill` reframe** (`timeline edge-safe-reframe` / `timeline_edge_safe_reframe`) · **Quality Gate `0–100` (deduped) & self-healing** (`audit gate` / `audit fix` / `audit_auto_fix`) · **subtitle normalizer** (`timeline normalize-subtitles` / `timeline_normalize_subtitles`) · **1-click creator Brand Kit** (`timeline apply-brand-kit` / `timeline_apply_brand_kit`) · **genre cinema look applier** (`timeline apply-look` / `timeline_apply_look`) · **palettegen social GIF/WebP teaser export** (`media export-gif` / `media_export_gif`) · **FCPXML 1.10**, **CMX 3600 EDL**, **SRT / VTT / chapters** publish pack · **HW H.264 probe & fallback** (`h264_nvenc`/`h264_qsv`/`h264_amf`/`h264_videotoolbox` -> `libx264`, `--hw-accel`, honest `ffmpeg_args`) · **proxy generator** (`media make-proxies` / `media_make_proxies`) · **calibrated viral Shorts extractor** (`director extract-shorts --auto-asr`, adaptive `0.28 -> 0.14` low-key scene-cut split, per-shot YuNet reframe w/ cut-boundary bleed guard, 33ms step-hold snap & edge-safe `BlurFill` helper, hook-clause `?`/`!` titles, holdover trim, turn-split subtitles, `SlowZoomIn` >8.5s, `HookTitleCard` at `y=0.14`, Whisper `auto` model fallback) · **optical-flow slow-mo (`minterpolate`)** · bilingual CJK+ASCII B-roll matcher · **multi-aspect batch export** (`-16.0 LUFS` default) · **smart highlight selector** (`media select-highlight`) · **clean raw-frame gradient thumbnail studio** (`media thumbnail --project --layout bottom-center\|bottom-left\|center`) |
| **Library & Providers** | Canonical Work ID (Douyin/Bilibili/YouTube) + SHA-256 link dedup · 9-state lifecycle · CSV/JSON export · compliant 4-layer Provider/Account registry (env/keychain refs & `CODEX_HOME` only — zero secret copying/rotation) |
| **Cinema Studio UI** | Native Tauri v2 desktop & `kumocut-ui --web` 6-tab workstation (`AI 导演`, `纪录片`, `文字剪辑`, `素材库`, `包装`, `协作`) with **Quality Gate `0–100` score badge, popover & 1-click auto-fix button** (`GET /audit/gate`, `POST /audit/fix`, live `93 -> 100` heal), **1-click auto-chapters & `#chapters-preview`** (`POST /director/auto-chapters`), **1-click smart transitions / L-Cuts (stays `100/100` post-brand) & inline multi-shot storyboard sheet preview** (`POST /director/smart-transitions`, `POST /export/storyboard`), **1-click auto-SFX (`POST /director/auto-sfx`, clean `A1` labels), stacked non-overlapping `T1` vector lanes (`14px` gap), `.toast-warn` & frame-0 auto-decode**, **`cropdetect` framing-bar inspector & edge-safe `BlurFill` button** (`POST /media/detect-bars`, `POST /director/edge-safe-reframe`), **1-click Brand Kit & inline social GIF teaser preview** (`POST /director/brand-kit`, `POST /media/export-gif`), **1-click genre cinema look button** (`POST /director/apply-look`), A-B preview toggle, protected-zone bands, narration editor, Provider status pill, **HW encoder badge & export toggle** (`/system/hw`), **1-click 640p proxy generator** (`/media/make-proxies`), **talking-head auto-punch-in button** (`/director/auto-punch-in`), **clickable Shorts studio w/ `#shorts-auto-asr` toggle** (`/director/extract-shorts`), **thumbnail layout picker**, **cross-platform link dedup form** (`/library`, `/library/register`), **one-click publish pack** (`/export/publish` + `#chapters-preview`), delivery/poster panel (`FCPXML`/`EDL`/`批量多画幅`/`生成高清封面`), Inspector `光流慢放` toggle & bounded concurrent media worker pool (max `4` FFmpeg workers) |

## Verified Release Evolution (`v1.1` → `v2.0.56`)

- **`v1.1`–`v2.0` (`5a3f1da`)** — 9-genre AI Director, 18 transitions/VFX, 10 vector overlays, 60 MCP tools, live `--web` Studio.
- **`v2.0.1` (`bff00c5`)** — Word-timed `TimedWord` IR, `edge-tts` `WordBoundary`, FFmpeg 9.1 Whisper JSONL, real `KaraokePop`.
- **`v2.0.2` (`a055550`)** — Descript-style text-based editing (`20.46s -> 8.48s`, `58.6%` saved), MCP `63`.
- **`v2.0.3` (`d5c0721`)** — Pure-Rust `tract-onnx` YuNet neural face/landmark tracking & active-speaker hard-cut reframing (`0` warnings), MCP `65`.
- **`v2.0.4` (`adb275e`)** — Broadcast vocal DSP presets, `rubberband` pitch-safe speed, `room_tone_db`, smart bar-aligned `remix-bgm` (`128.64s -> 28.00s`), MCP `67`.
- **`v2.0.5` (`9409b6e`)** — 5 retention/docu vector components, safe card edge clamping, 6 CC0 `.cube` LUTs, DocuStudio cinema palette, `文字剪辑` UI tab, MCP `70`.
- **`v2.0.6` (`bdbfa71`)** — DocuStudio IR, dual-track ivory/amber ASS, acyclic reverse ducking, `docu.rs` hash-cached narration & 6-file bundle, `ExploreVlog` 10th genre (`video=audio=23.70s`, `0 err / 0 warn`, `45.2%` breathing room), MCP `75`.
- **`v2.0.7` (`fb854fe`)** — Canonical Work ID + SHA-256 link dedup library & compliant 4-layer provider/account registry, MCP `79`.
- **`v2.0.8` (`8d9f68e`)** — 6-tab DocuStudio cinema workstation UI (`纪录片` tab, A-B preview toggle, protected-zone bands, narration editor, Provider pill) & updated docs.
- **`v2.0.9` (`8730ebb`)** — Source-duration overshoot audit warning & `xfade`-safe render clamping, hardened daylight `Cinema` ASS outline (`Outline=2, Shadow=3`), bounded concurrent UI media worker pool (max `4`).
- **`v2.0.10` (`93a9651`)** — Pure-Rust **FCPXML 1.10** & **CMX 3600 EDL** pro NLE interoperability (`export fcpxml` / `export edl`), MCP `81`.
- **`v2.0.11` (`3d186f6`)** — Motion-compensated **optical-flow slow-mo** (`minterpolate`), bilingual CJK+ASCII semantic **B-roll matcher**, and **multi-aspect batch export** (`render-batch`), MCP `83`.
- **`v2.0.12` (`1968f81`)** — High-retention **thumbnail poster studio** (`media thumbnail`: Laplacian sharpness + contrast + midtone balance + optional YuNet face bonus + `HookTitleCard`), Wave 3 `ExploreVlog` showcase dogfood & updated docs, MCP `84`.
- **`v2.0.13` (`dba8db4`)** — Semantic B-roll auto-edit (`--media-desc`, strict non-overlapping beat windows), zero trailing clip stubs (`<0.90s` folded), `LocationStamp` safe-zone offset (`y=0.22`), `ExploreVlog` `Cinema` + `AiNarration` subtitles & balanced `0.45` camera audio, `-16.0 LUFS` default on `render-batch`.
- **`v2.0.14` (`b02dd2f`)** — Smoothstep vertical gradient scrim (zero seam), clean raw-frame `media thumbnail --project`, and fast input-seeking **highlight selector** (`highlight.rs` / `media select-highlight`, wired into `director_auto_edit`), MCP `85`.
- **`v2.0.15` (`12d0499`)** — `kumocut-ui --web` delivery & poster panel (`POST /export/nle`, `POST /export/batch`, `POST /media/thumbnail`), Inspector `光流慢放` toggle, image MIME mapping, duplicate `Content-Length` fix verified via live `ego-browser` QA (`1280x720` live preview).
- **`v2.0.16` (`d43a132`)** — Wave 4 `ExploreVlog v2` visual re-verification (`0` warnings across cuts/pacing/subtitles/probe, `mean=-19.5 dB / max=-1.5 dB`, clean raw-frame gradient poster) & updated docs, MCP `85`.
- **`v2.0.17` (`851bb8b`)** — `LocationStamp` frosted dark backdrop + crisp border, YuNet threshold raised `0.55 -> 0.78`, tail `VolumeDb` fade-out keyframe, bilingual `SubtitleItem.secondary_text` ASS + CLI `--secondary-text`, `export srt|vtt|chapters`, MCP `87`.
- **`v2.0.18` (`4d06687`)** — Hardware H.264 encoder probe & fallback (`hw.rs`, `--hw-accel`), proxy generator (`media make-proxies`), and viral Shorts extractor (`shorts.rs`, `director extract-shorts`), MCP `89`.
- **`v2.0.19` (`bda7551`)** — `kumocut-ui --web` cross-platform link dedup library tab (`GET /library`, `POST /library/register`), one-click publish pack (`POST /export/publish` + `#chapters-preview`), `GET /system/hw` probe route & 60Hz `rafLoop` provider-poll fix (live `ego-browser` QA verified).
- **`v2.0.20` (`5a1bcae`)** — Real-user `11月9日.mp4` Shorts extraction (`short_1`/`short_2` 9:16 timelines), `h264_amf` live HW render verification, bilingual `ExploreVlog` showcase (`0` warnings, `face_count=0` YuNet `0.78`, frosted `LocationStamp` verified, SRT/VTT/chapters pack), SOLO self-review `critique.md` & updated docs, MCP `89`.
- **`v2.0.21` (`b238b8c`)** — High-contrast bilingual ASS overrides (`\bord3.0`/`\bord2.5` + `\3c&H080A0C&`), Director closing-clip extension & clause-boundary cut snapping, tail `VolumeDb` fade guard lowered `2.0s -> 0.8s`, post-overlay master closing `FadeOut` (`[vfadeout_master]`), and honest `ffmpeg_args` reporting on HW encode.
- **`v2.0.22` (`95fa0c3`)** — Percentile-relative (`p10..p95`) window-mean RMS calibration + optional local Whisper `--auto-asr` in `shorts.rs`, editorial `ThumbnailLayout` (`BottomCenter`/`BottomLeft`/`Center`), CLI `--layout`/`--auto-asr`, and MCP `media_make_proxies`, MCP **`90`**.
- **`v2.0.23` (`80963ad`)** — `kumocut-ui --web` topbar `#hw-status-pill` & `#export-hw-accel` toggle, `POST /director/extract-shorts` + clickable Shorts studio, and `#thumb-layout` picker (live `ego-browser` QA verified: `HW: h264_amf`, `E=0.70`, `bottom_left` `1280x720`, zero overflow).
- **`v2.0.24` (`74d81b6`)** — Wave 6 bilingual documentary v3 (`0` warnings, `reported_cv=h264_amf`, `masterAfterAss=True`), `bottom-left` NASA crawler poster (`face_count=0`), real-user `11月9日.mp4` `--auto-asr` Shorts (`E=0.706` vs `0.597`, `hook_score=0.35`, 4 `KaraokePop` subs), SOLO watch `critique.md` & updated docs, MCP `90`.
- **`v2.0.25` (`8cb52f6`)** — Acoustic-pause sentence-final cut snapping, `4.8s` closing-clip tail absorption (zero wrap-around), and Shorts `make_short_title` short-fragment guard (skips `<2`-char fragments like `"那..."`).
- **`v2.0.26` (`034ab0b`)** — Atomic `apply_bilingual_translations` / `import_bilingual_srt`, talking-head jump-cut `auto_punch_in_project` (`Scale` punch-in alternation + J-cut lead), CLI `timeline import-bilingual` / `timeline auto-punch-in`, MCP **`92`** (`timeline_import_bilingual`, `timeline_auto_punch_in`).
- **`v2.0.27` (`feda953`)** — `kumocut-ui --web` 1-click 640p proxy generator (`POST /media/make-proxies`), talking-head `auto-punch-in` button (`POST /director/auto-punch-in`), `#shorts-auto-asr` toggle & `.tab-body` scroll padding polish (live `ego-browser` QA verified cache-hit proxy status & zero overflow).
- **`v2.0.28` (`fcd87bd`)** — Wave 7 dual-genre showcase: 4-clip bilingual documentary v4 (zero wrap-around, golden-hour SLS rocket rollout synced to Sentence 2, atomic 6-line import, `0` warnings, peaceful ocean coda) + end-to-end rendered 9:16 real-user `11月9日.mp4` Short (`h264_amf`, Rank #2 `"官李是誰"`), dual SOLO watch `critique.md` & updated docs, MCP `92`.
- **`v2.0.29` (`03997b1`)** — Fast input-seeking `detect_scene_cuts_in_range` (`autocut.rs`), scene-split per-shot YuNet reframing + `SlowZoomIn` (`> 8.5s`) + `HookTitleCard` at `y=0.14` + `split_turn_subtitles` (`?`/`？`/`!`/`！`/`。`) in `shorts.rs`, and cut-aligned `ChapterBar` snapping (`±2.5s`) in `director.rs`.
- **`v2.0.30` (`8895e04`)** — Unified pre-delivery **Quality Gate (`0–100`)** (`evaluate_quality_gate`, `audit gate` / `audit_quality_gate`) and restrained **genre cinema look applier** (`apply_genre_cinema_look`, `timeline apply-look` / `timeline_apply_look`), MCP **`94`**.
- **`v2.0.31` (`21b47f2`)** — `kumocut-ui --web` `GET /audit/gate`, `POST /director/apply-look`, `#btn-dir-look` (`一键电影调色`), and unified Quality Gate score badge/popover (live `ego-browser` QA verified `⚠ 1 告警 · 93分`, honest gate warnings & zero overflow).
- **`v2.0.32` (`48d9823`)** — Adaptive low-key dark-scene cut fallback (`0.28 -> 0.14` when `cuts.is_empty()` & `dur >= 5.0s`) splitting real candlelit `11月9日.mp4` `short_1` into **3 independent shots** (`v1/v2/v3`, `short_2` into 2), rendered via `h264_amf`, **`audit gate` `100/100` (`0` warnings)**, SOLO-watched `v2032_short1_proxy.mp4` & updated docs, MCP `94`.
- **`v2.0.33` (`7d1dc77`)** — Cut-boundary frame-0 reframe bleed guard & leading no-face backfill (`reframe.rs`), 33ms step-hold keyframes before virtual multi-cam snaps, dramatic `?`/`!` hook-clause `make_short_title`, short-phrase silence holdover cap, and Whisper `auto` best-cached model selection (`shorts.rs`).
- **`v2.0.34` (`93897fa`)** — `normalize_subtitles` (`interop.rs`, wired into `director.rs` & `shorts.rs`), self-healing `auto_fix_quality_gate` (`grade.rs`), CLI `timeline normalize-subtitles` / `audit fix`, MCP **`96`** (`timeline_normalize_subtitles`, `audit_auto_fix`).
- **`v2.0.35` (`bcb1f92`)** — `kumocut-ui --web` `POST /audit/fix` and `#btn-audit-fix` inside `#health-popover` (live `ego-browser` QA verified `⚠ 1 告警 · 93分` → `✓ 0 告警 · 100分`, `Quality Gate: 100/100 (PASS)`, zero overflow).
- **`v2.0.36` (`e439ba9`)** — Wave 9 precision Shorts v4 (`11月9日.mp4`, 3 shots, `v2` seeded cleanly at `-0.954` w/ `4.634s -> 4.667s` 1-frame snap, crisp `"這是你?"` `HookTitleCard`, `sub3` trimmed `3.96s -> 1.52s` uncluttering the `00:09` coffin reveal, `h264_amf`, `audit gate` **`100/100`**), CLI `audit fix` docu `93 -> 100`, SOLO-watched `v2036_short1_proxy.mp4`, `critique.md` & updated docs, MCP `96`.
- **`v2.0.37` (`c8ae5a0`)** — Deduplicated Quality Gate subtitle-overlap penalties (`93/100` exact) in `grade.rs` and added `apply_edge_safe_blur_fill` (`reframe.rs`) upgrading extreme edge-clamped portrait `Cover` clips (`|crop_x| >= thr`) to `BlurFill`.
- **`v2.0.38` (`242e5ee`)** — Added `social.rs` (`palettegen`/`paletteuse` GIF & `libwebp_anim` WebP teaser export), idempotent `apply_brand_kit` (`grade.rs`), CLI `media export-gif` / `timeline apply-brand-kit`, MCP **`98`** (`media_export_gif`, `timeline_apply_brand_kit`).
- **`v2.0.39` (`98e2216`)** — `kumocut-ui --web` `POST /director/brand-kit`, `POST /media/export-gif`, `image/gif` MIME mapping, `#brand-name-input`, `#btn-apply-brand-kit`, `#btn-export-gif` & inline GIF preview (live `ego-browser` QA verified `480x360` GIF preview, `✓ 0 告警 · 100分`, zero overflow).
- **`v2.0.40` (`eca6c62`)** — Wave 10 branded **`Artemis II 2026`** `hype-montage` showcase (`11` clips, `29.24s`, `teal_orange`, `KumoCut 2026` badge, `room_tone_db=-46.0`, `h264_amf`, **`audit gate` `100/100`**), `v2040_teaser.gif` (`480px`, `12fps`, `4.0s`), `v2040_poster.png` (`bottom-left`), SOLO watch `critique.md` & updated docs, MCP `98`.
- **`v2.0.41` (`61cf56f`)** — Non-overlapping multi-pass Director window diversity (`used_windows` / `hl_cache`, closing-clip `safe_min_in`/`safe_max_out` clamp + `add_out`/`pull` guard), `HypeMontage` `<=5.0s` closing-clip cap with `SlowZoomIn` (`>3.5s`), and duplicate source-range detection (`>0.50s` overlap) in `audit_cut_continuity`.
- **`v2.0.42` (`573748b`)** — **100 MCP tools milestone (`98 -> 100`)!** Added FFmpeg `cropdetect=24:2:0` pillarbox/letterbox detector (`media detect-bars` / `media_detect_framing_bars` #99) in `social.rs` and edge-safe `BlurFill` CLI/MCP (`timeline edge-safe-reframe` / `timeline_edge_safe_reframe` #100).
- **`v2.0.43` (`03b11ae`)** — `kumocut-ui --web` `POST /media/detect-bars` & `POST /director/edge-safe-reframe`, `#btn-detect-bars` + `#bars-status` (`素材库`) and `#btn-edge-safe` (`AI 导演`), live `ego-browser` QA verified (`art2_orion_liftoff_cam.mp4` pillarbox flagged `crop=626:608:294:0`, zero overflow).
- **`v2.0.44` (`352fc16`)** — Wave 11 clean non-overlapping **`Artemis II 2026` v2** `hype-montage` showcase (`12` clips, `29.41s`, `30s–105s` separation, `v11` capped at `5.00s` + `slow_zoom_in`, zero pillarbox/baked-text clips, `h264_amf`, **`audit gate` `100/100`** / `0` duplicate warnings), SOLO watch `critique.md`, and **100 MCP tools milestone docs**.
- **`v2.0.45` (`1e047a1`)** — Perceptual 8×6 RGB grid shot-similarity dedup (`compute_rgb_grid_signature`, `shot_signature_distance`, `compare_media_shots`), YuNet lone-presenter avoidance (`select_best_clip_segment_with_face_weight` `< 0`), chronological act-grouped sequencing for wordless `HypeMontage`/`Tvc`, and cut-aligned opening `LowerThird` titles.
- **`v2.0.46` (`bd23160`)** — Idempotent procedural CC0 act-cut SFX engine (`auto_sfx_project` in `social.rs`, moving `kumocut-assets` to `kumocut-render` dependencies), CLI `timeline auto-sfx` / `media compare-shots`, MCP **`102`** (`media_compare_shots`, `timeline_auto_sfx`).
- **`v2.0.47` (`2eac01e`)** — `kumocut-ui --web` `POST /director/auto-sfx` + `#btn-auto-sfx`, stacked non-overlapping `T1` vector lanes (`42px` row, `14px` gap), `.toast-warn`, and frame-0 auto-decode (`liveVideo.load()`); live `ego-browser` QA verified (`readyState=4`, `vecVerticalGap=14px`, `sfxCount=4`, zero overflow).
- **`v2.0.48` (`9f366d4`)** — Wave 12 chronological **`Artemis II 2026` v3** `hype-montage` showcase (`Rollout → Ignition [1× tripod-deduped!] → Mission Control → Hug/Orbit → Navy Recovery`, zero silent host, cut-aligned title `0.15–2.40s`, `4` hit-point-aligned procedural SFX, `h264_amf`, **`audit gate` `100/100`**), SOLO watch `critique.md`, and updated docs (`102` MCP tools).
- **`v2.0.49` (`973e032`)** — Soft consecutive same-source guard (`<=3`) in `director.rs`, true Lower-Third opening title placement (`norm_y = 0.82`), and genre-aware idempotent Smart Transitions & documentary L-cuts (`apply_smart_transitions` in `social.rs`: `Crossfade 0.45s` + L-cut, `DirectionalBlur`/`FlashCut 0.18s`).
- **`v2.0.50` (`c4ac7b3`)** — Pure-Rust dark-studio multi-shot visual Storyboard PNG contact sheet + Markdown shot-list exporter (`export_project_storyboard` w/ crisp 5×7 bitmap font & amber act stripes), CLI `timeline smart-transitions` / `timeline storyboard`, MCP **`104`** (`timeline_smart_transitions` #103, `timeline_export_storyboard` #104).
- **`v2.0.51` (`8def0b1`)** — `kumocut-ui --web` `POST /director/smart-transitions` & `POST /export/storyboard`, `#btn-smart-transitions`, `#btn-export-storyboard` + inline `1180×634` storyboard preview, clean `A1` SFX labels (`whoosh_heavy`/`sub_drop_01`), live `ego-browser` QA verified (`readyState=4`, `leftOverflowX=false`).
- **`v2.0.52` (`70bb7ce`)** — Wave 13 cross-genre bilingual **`ExploreVlog` v5** showcase (`Tokyo + Pacific Ocean`, `2` `Crossfade 0.45s`, `2` L-cuts, `2` `-20dB` soft whooshes, `7` `edge-tts-word` bilingual subs, `storyboard_sheet.png`, `h264_amf`, **`audit gate` `100/100`**), SOLO watch + storyboard `critique.md`, and updated docs (`104` MCP tools).
- **`v2.0.53` (`14ddc46`)** — Added `clamp_tracks_to_timeline_duration` in `grade.rs` (wired into `apply_smart_transitions` & `auto_fix_quality_gate`, eliminating post-brand-kit overshoot warnings) and Tier 2 exhausted-source temporal headroom fallback (`max_unused_gap`) in `director.rs`.
- **`v2.0.54` (`33e79e3`)** — Added `auto_generate_chapters`, one-shot `probe_media_visual_profile`, and `export_project_storyboard_with_cover` in `social.rs`; CLI `timeline auto-chapters` / `media visual-profile`; MCP **`106`** (`timeline_auto_chapters` #105, `media_probe_visual_profile` #106).
- **`v2.0.55` (`c2e5d58`)** — `kumocut-ui --web` `POST /director/auto-chapters`, `#btn-auto-chapters` & `#chapters-preview` (`ui_sync_tests 20/20`); live `ego-browser` QA verified post-brand `#btn-smart-transitions` stays **`✓ 0 告警 · 100分`** and `#btn-auto-chapters` populates 3 markers/`ChapterBar`s with zero overflow.
- **`v2.0.56`** — Wave 14 zero-manual-edit bilingual **`ExploreVlog` v6** showcase (`Tokyo Rail → Meiji-dori → Pacific Tide`, `media visual-profile` pre-flight, `Brand Kit -> Smart Transitions -> Auto Chapters -> Auto SFX`, `5` disjoint clips, `h264_amf`, **`audit gate` `100/100`**), storyboard + SOLO watch `critique.md` (caught `ChapterBar` vs Brand Kit watermark collision, `v2` VO sync drift & 3× static-tripod ocean shots for Wave 15), and updated docs (`106` MCP tools).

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

### 3. Launch MCP Server (106 Tools)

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
- **Read / Media**: `GET /state`, `GET /audit/cut`, `GET /audit/gate`, `GET /providers`, `GET /system/hw`, `GET /library`, `GET /media?path=...` (HTTP `206` Range + image MIME types), `GET /waveform?path=...`, `GET /thumb?path=...`, `GET /vector-meta`, `GET /vector-png`
- **Library & Pro Delivery**: `POST /library/register`, `POST /media/make-proxies`, `POST /media/detect-bars`, `POST /media/export-gif`, `POST /director/auto-punch-in`, `POST /director/edge-safe-reframe`, `POST /director/auto-sfx`, `POST /director/smart-transitions`, `POST /director/auto-chapters`, `POST /director/brand-kit`, `POST /director/apply-look`, `POST /director/extract-shorts`, `POST /export/storyboard`, `POST /export/publish` (`SRT`+`VTT`+chapters), `POST /export/nle` (`fcpxml`/`edl`), `POST /export/batch` (`16x9`/`9x16`/`1x1`, `-16 LUFS` default), `POST /media/thumbnail` (clean raw-frame gradient poster w/ `layout`), `POST /audit/fix`
- **Transcript & Studio Audio**: `GET /transcript`, `POST /transcript/trim-fillers`, `POST /transcript/apply`, `POST /director/remix-bgm`, `POST /director/enhance-speech`
- **DocuStudio**: `GET /docu/state`, `POST /docu/plan-gaps`, `POST /docu/narration/update`, `POST /docu/narration/synth`, `POST /docu/narration/lock`, `GET /docu/audit`, `POST /docu/export-bundle`
- **AI Director**: `POST /director/auto-edit`, `/director/auto-reframe`, `/director/auto-grade`, `/director/snap-beats`, `/director/polish`
- **Timeline / Session**: `POST /notify`, `/seek`, `/marker`, `/undo`, `/redo`, `/split`, `/clip/update`, `/subtitle/add`, `/effect/add`, `/transition/add`, `/demo-clip`, `/remove`, `/export`

## Honest Scope & Known Limitations (`v2.0.56`)

- **Quality Gate blind spots (logged for Wave 15)**: `audit gate` currently does not detect spatial overlap between `T1` vector overlays (e.g., full-width top `ChapterBar` colliding with top-right `LocationStamp` Brand Kit watermark), perceptual repetition across consecutive non-overlapping sub-windows of one locked-off tripod shot, or VO sentence spillover past a short B-roll clip cut.
- **UI `T1` vector lane cap**: Currently stacks up to 2 sub-rows; 3 simultaneous overlapping overlays (`LowerThird` + `LocationStamp` + `ChapterBar`) share row 1 until Wave 15 expands stacking to 3 sub-rows.
- **Storyboard thumbnail framing**: `storyboard_sheet.png` renders raw source aspect frames (pillarboxing 4:3 inputs) rather than matching `fit_mode: "cover"` output crops.

- **Local Whisper model size**: Default `ggml-base.bin` (148 MB) can produce occasional homophones on dramatic ancient-Chinese dialogue or footsteps hallucinations; supply `--asr-model small` for higher accuracy.
- **CPU `minterpolate` cost**: Motion-compensated optical-flow slow-mo runs after scaling to canvas size, but long 1080p clips still encode significantly slower than frame-duplicated slow-mo on CPU-only hosts.
- **FCPXML/EDL round-trip scope**: Export covers primary spine, dissolves, markers/protected zones, subtitles, and audio lanes; custom WGSL shader effects, procedural vector cards, and keyframe speed ramps are rendered into MP4 rather than mapped to proprietary NLE plugins.
- **Local-first & strictly compliant**: No cloud stock marketplace, no CLI token copying or quota-evasion rotation, and no login/CAPTCHA/DRM/CORS bypass.

## Asset Policy

Official repository files and starter packs only include **CC0-1.0 / MIT / Apache-2.0 / OFL-1.1** assets (`redistribute_allowed = true`). Non-redistributable commercial or royalty-free libraries (such as Sonniss `#GameAudioGDC`, Pixabay, Mixkit) are never committed to Git or bundled in official packs; import them strictly locally via BYOA (`kumocut asset import`). See [ASSETS_LICENSE.md](ASSETS_LICENSE.md) for details.

## License

MIT License — Copyright (c) 2026 KumoPixel Studio. See [LICENSE](LICENSE).
