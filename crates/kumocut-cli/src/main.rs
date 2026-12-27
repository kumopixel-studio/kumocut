use std::fs;
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use clap::{Args, Parser, Subcommand, ValueEnum};
use serde_json::json;
use tempfile::TempDir;

use kumocut_assets::{
    AssetCatalog, AssetLibrary, AssetLifecycleState, AssetQuery, AssetTier, AssetType, LicenseKind,
    PlatformKind, SplitVariationsOptions, analyze_wav, fetch_bigsoundbank_cc0_starter,
    install_pack_from_source, split_audio_variations, synthesize_cinema_luts,
    synthesize_cinema_sfx, synthesize_starter_sfx,
};
use kumocut_mcp::run_stdio_server;
use kumocut_render::{
    AccountAuthMode, AccountProfile, AnalyzeOptions, AsrBackend, AsrOptions, AsrTranscript,
    AutoCutMode, BrandKitOptions, BrollBeatQuery, BrollCandidate, ContactSheetOptions,
    DirectorAutoEditOptions, DirectorGenre, FfmpegWhisperBackend, GifExportOptions, IngestOptions,
    MockAsrBackend, OpenAiWhisperHttpBackend, ProviderRegistry, ReframeMode, RenderBackend,
    RenderOptions, TextEditOptions, ThumbnailLayout, TranscriptImportBackend, VoiceSynthOptions,
    WhisperCliBackend, align_cuts_to_speech, analyze_audio_energy_with_spacing,
    analyze_media_library, analyze_video, apply_brand_kit, apply_breathing_end_card,
    apply_choreographed_speed_ramps, apply_dialogue_j_cuts, apply_edge_safe_blur_fill,
    apply_focal_ken_burns, apply_genre_cinema_look, apply_outro_breathing_hold,
    apply_smart_transitions_with_l_cut, apply_text_edits, apply_transcript_to_project, audit_audio,
    audit_audio_continuity, audit_audio_mix_balance, audit_baked_text_collisions,
    audit_blank_frames, audit_clip_framing, audit_color_consistency, audit_cut_continuity,
    audit_dialogue_overlaps, audit_documentary, audit_eyetrace_framing, audit_publish_readiness,
    audit_retention_pacing, audit_shot_boundaries, audit_speech_cuts, audit_story_coherence,
    audit_subtitle_hygiene, audit_subtitle_readability, audit_title_framing,
    audit_transition_harmony, audit_visual_overlays, audit_visual_pacing, auto_balance_audio_mix,
    auto_cut_into_project, auto_fix_quality_gate, auto_generate_chapters, auto_grade_project,
    auto_punch_in_project, auto_reframe_project, auto_reframe_project_with_mode, auto_sfx_project,
    balance_live_ambience, build_chapter_cards, build_cold_open_hook, build_editable_transcript,
    build_editable_transcript_from_subtitles, build_short_project_from_candidate,
    build_social_delivery_pack, clean_baked_text_windows, clean_blank_frames,
    clean_dialogue_overlaps, clean_shot_boundaries, clean_speech_cuts, compare_media_shots,
    detect_available_hw_encoders, detect_faces_in_clip, detect_framing_bars,
    detect_media_baked_text, detect_scene_cuts, detect_silence_gaps, director_auto_edit,
    director_master_finish, director_polish, director_review_pack, download_face_model,
    download_whisper_model, duck_clip_ambience_for_voiceover, emphasize_subtitle_keywords,
    enhance_speech_file, ensure_ffmpeg, evaluate_quality_gate, export_animated_preview,
    export_documentary_bundle, export_multi_aspect, export_project_storyboard,
    extract_viral_shorts, fix_title_framing, fix_vertical_safe_zones, generate_contact_sheet,
    generate_project_proxies, heal_subtitle_hygiene, ingest_media, inject_climax_stings,
    inject_music_breath_dropouts, inject_pattern_interrupts, inject_riser_impact_combos,
    match_broll_to_script, match_shot_color_consistency, optimize_eyetrace_framing,
    parse_chapter_list, plan_documentary_gaps, polish_subtitles, probe_clip_color_stats,
    probe_media, probe_media_visual_profile, probe_provider_account, probe_subject_trajectory,
    rebalance_genre_transitions, rebalance_subtitle_phrasing, remix_bgm_to_duration,
    render_project, render_project_thumbnail_poster_with_layout,
    render_thumbnail_poster_with_layout, reposition_overlays_for_subject,
    resolve_vector_overlay_collisions, resolve_whisper_model_path, select_best_clip_segment,
    shape_pacing_curve, smooth_cut_luminance_seams, snap_dialogue_cuts_to_silence,
    snap_overlays_to_cuts, snap_range_to_cuts, snap_timeline_to_beats, spot_vector_sfx,
    sync_broll_to_vo, synth_narration_segment, synthesize_voiceover, transcribe_media,
    try_auto_transcribe_for_shorts, upgrade_closing_hero_shot,
};
use kumocut_timeline::{
    AudioBedKind, AudioBedParams, AudioVisualizerConfig, AudioVisualizerStyle, BarChartItem,
    BlendMode, ChromaKeyConfig, CinemaLook, CinemaStyleConfig, ClipMotion, DuckingParams,
    EasingKind, EffectKind, FancyCaptionPreset, FitMode, Keyframe, KeyframeProperty, LutConfig,
    MacroParams, NameplateAlign, OverlayKind, OverlayLayer, OverlayParams, ProjectPreset,
    SidechainSource, SplitScreenLayout, SubtitleAnimation, SubtitlePosition, SubtitleStyle,
    TimelineBatchOp, TimelineProject, TransitionKind, VectorOverlayKind, VoicePolishPreset,
    WeChatTheme, apply_bilingual_translations, apply_macro, export_chapters_text, export_edl,
    export_fcpxml, export_srt, export_vtt, import_bilingual_srt, load_or_init_preview_state,
    load_project, mutate_preview_state_locked, normalize_subtitles, push_undo_snapshot, redo,
    save_project, touch_preview_state, undo, validate_project, with_project_lock,
};

#[derive(Debug, Parser)]
#[command(
    name = "kumocut",
    version,
    about = "AI-Native video editor written in Rust — CLI, MCP, declarative timeline, GPU/vector render, and collaborative UI."
)]
struct Cli {
    /// Emit structured JSON output for AI agents and scripts.
    #[arg(long, global = true)]
    json: bool,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum CliPreset {
    #[value(name = "short-drama-9x16")]
    ShortDrama9x16,
    #[value(name = "landscape-16x9")]
    Landscape16x9,
    #[value(name = "square-1x1")]
    Square1x1,
}

impl From<CliPreset> for ProjectPreset {
    fn from(v: CliPreset) -> Self {
        match v {
            CliPreset::ShortDrama9x16 => Self::ShortDrama9x16,
            CliPreset::Landscape16x9 => Self::Landscape16x9,
            CliPreset::Square1x1 => Self::Square1x1,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum CliFitMode {
    Cover,
    Contain,
    BlurFill,
}

impl From<CliFitMode> for FitMode {
    fn from(v: CliFitMode) -> Self {
        match v {
            CliFitMode::Cover => Self::Cover,
            CliFitMode::Contain => Self::Contain,
            CliFitMode::BlurFill => Self::BlurFill,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum CliAudioBedKind {
    Voiceover,
    Ambience,
    MusicStem,
}

impl From<CliAudioBedKind> for AudioBedKind {
    fn from(v: CliAudioBedKind) -> Self {
        match v {
            CliAudioBedKind::Voiceover => Self::Voiceover,
            CliAudioBedKind::Ambience => Self::Ambience,
            CliAudioBedKind::MusicStem => Self::MusicStem,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum CliSubtitleStyle {
    Default,
    Punch,
    TitleCard,
    Cinema,
    Quote,
    CornerMeta,
    ChapterTitle,
    KineticBig,
}

impl From<CliSubtitleStyle> for SubtitleStyle {
    fn from(v: CliSubtitleStyle) -> Self {
        match v {
            CliSubtitleStyle::Default => Self::Default,
            CliSubtitleStyle::Punch => Self::Punch,
            CliSubtitleStyle::TitleCard => Self::TitleCard,
            CliSubtitleStyle::Cinema => Self::Cinema,
            CliSubtitleStyle::Quote => Self::Quote,
            CliSubtitleStyle::CornerMeta => Self::CornerMeta,
            CliSubtitleStyle::ChapterTitle => Self::ChapterTitle,
            CliSubtitleStyle::KineticBig => Self::KineticBig,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum CliSubtitleAnimation {
    None,
    CinemaTracking,
    GlowReveal,
    SlideUp,
    KineticPop,
    Typewriter,
    KaraokePop,
}

impl From<CliSubtitleAnimation> for SubtitleAnimation {
    fn from(v: CliSubtitleAnimation) -> Self {
        match v {
            CliSubtitleAnimation::None => Self::None,
            CliSubtitleAnimation::CinemaTracking => Self::CinemaTracking,
            CliSubtitleAnimation::GlowReveal => Self::GlowReveal,
            CliSubtitleAnimation::SlideUp => Self::SlideUp,
            CliSubtitleAnimation::KineticPop => Self::KineticPop,
            CliSubtitleAnimation::Typewriter => Self::Typewriter,
            CliSubtitleAnimation::KaraokePop => Self::KaraokePop,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum CliOverlayLayer {
    UnderCinema,
    OverCinema,
    OverSubtitles,
}

impl From<CliOverlayLayer> for OverlayLayer {
    fn from(v: CliOverlayLayer) -> Self {
        match v {
            CliOverlayLayer::UnderCinema => Self::UnderCinema,
            CliOverlayLayer::OverCinema => Self::OverCinema,
            CliOverlayLayer::OverSubtitles => Self::OverSubtitles,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum CliSubtitlePosition {
    Bottom,
    Center,
    Top,
    BottomLeft,
    BottomRight,
    TopLeft,
    TopRight,
}

impl From<CliSubtitlePosition> for SubtitlePosition {
    fn from(v: CliSubtitlePosition) -> Self {
        match v {
            CliSubtitlePosition::Bottom => Self::Bottom,
            CliSubtitlePosition::Center => Self::Center,
            CliSubtitlePosition::Top => Self::Top,
            CliSubtitlePosition::BottomLeft => Self::BottomLeft,
            CliSubtitlePosition::BottomRight => Self::BottomRight,
            CliSubtitlePosition::TopLeft => Self::TopLeft,
            CliSubtitlePosition::TopRight => Self::TopRight,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum CliClipMotion {
    None,
    SlowZoomIn,
    SlowZoomOut,
    PanLeft,
    PanRight,
    Handheld,
    ZoomPunchIn,
}

impl From<CliClipMotion> for ClipMotion {
    fn from(v: CliClipMotion) -> Self {
        match v {
            CliClipMotion::None => Self::None,
            CliClipMotion::SlowZoomIn => Self::SlowZoomIn,
            CliClipMotion::SlowZoomOut => Self::SlowZoomOut,
            CliClipMotion::PanLeft => Self::PanLeft,
            CliClipMotion::PanRight => Self::PanRight,
            CliClipMotion::Handheld => Self::Handheld,
            CliClipMotion::ZoomPunchIn => Self::ZoomPunchIn,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum CliCinemaLook {
    None,
    CinematicWarm,
    TealOrange,
    Filmic,
    Nostalgic,
    CoolNight,
}

impl From<CliCinemaLook> for CinemaLook {
    fn from(v: CliCinemaLook) -> Self {
        match v {
            CliCinemaLook::None => Self::None,
            CliCinemaLook::CinematicWarm => Self::CinematicWarm,
            CliCinemaLook::TealOrange => Self::TealOrange,
            CliCinemaLook::Filmic => Self::Filmic,
            CliCinemaLook::Nostalgic => Self::Nostalgic,
            CliCinemaLook::CoolNight => Self::CoolNight,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum CliEffectKind {
    FlashWhite,
    FlashRed,
    Shake,
    FadeIn,
    FadeOut,
    ZoomPunch,
    Vignette,
    ChromaticAberration,
    Grayscale,
    Blur,
    GlowBloom,
    WhipBlur,
    FlashExposure,
    LightSweep,
    FilmHalation,
    RgbGlitch,
    CameraImpact,
    ColorPulse,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum CliOverlayKind {
    Pip,
    LightLeak,
    FilmScratch,
    ChromaKey,
    VideoOverlay,
}

impl From<CliOverlayKind> for OverlayKind {
    fn from(v: CliOverlayKind) -> Self {
        match v {
            CliOverlayKind::Pip => Self::Pip,
            CliOverlayKind::LightLeak => Self::LightLeak,
            CliOverlayKind::FilmScratch => Self::FilmScratch,
            CliOverlayKind::ChromaKey => Self::ChromaKey,
            CliOverlayKind::VideoOverlay => Self::VideoOverlay,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum CliBlendMode {
    Normal,
    Screen,
    Add,
    Multiply,
    Overlay,
}

impl From<CliBlendMode> for BlendMode {
    fn from(v: CliBlendMode) -> Self {
        match v {
            CliBlendMode::Normal => Self::Normal,
            CliBlendMode::Screen => Self::Screen,
            CliBlendMode::Add => Self::Add,
            CliBlendMode::Multiply => Self::Multiply,
            CliBlendMode::Overlay => Self::Overlay,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum CliKeyframeProperty {
    X,
    Y,
    Scale,
    Opacity,
    RotationDeg,
    VolumeDb,
    CropX,
    CropY,
}

impl From<CliKeyframeProperty> for KeyframeProperty {
    fn from(v: CliKeyframeProperty) -> Self {
        match v {
            CliKeyframeProperty::X => Self::X,
            CliKeyframeProperty::Y => Self::Y,
            CliKeyframeProperty::Scale => Self::Scale,
            CliKeyframeProperty::Opacity => Self::Opacity,
            CliKeyframeProperty::RotationDeg => Self::RotationDeg,
            CliKeyframeProperty::VolumeDb => Self::VolumeDb,
            CliKeyframeProperty::CropX => Self::CropX,
            CliKeyframeProperty::CropY => Self::CropY,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum CliEasingKind {
    Linear,
    EaseIn,
    EaseOut,
    EaseInOut,
}

impl From<CliEasingKind> for EasingKind {
    fn from(v: CliEasingKind) -> Self {
        match v {
            CliEasingKind::Linear => Self::Linear,
            CliEasingKind::EaseIn => Self::EaseIn,
            CliEasingKind::EaseOut => Self::EaseOut,
            CliEasingKind::EaseInOut => Self::EaseInOut,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum CliTransitionKind {
    Crossfade,
    WipeLeft,
    WipeRight,
    WipeUp,
    WipeDown,
    SlideLeft,
    SlideRight,
    ZoomIn,
    RadialWipe,
    CircleOpen,
    CircleClose,
    Pixelize,
    DirectionalBlur,
    GlitchSlice,
    FlashCut,
    BurnBlack,
    DreamyDissolve,
    SpinSwirl,
}

impl From<CliTransitionKind> for TransitionKind {
    fn from(v: CliTransitionKind) -> Self {
        match v {
            CliTransitionKind::Crossfade => Self::Crossfade,
            CliTransitionKind::WipeLeft => Self::WipeLeft,
            CliTransitionKind::WipeRight => Self::WipeRight,
            CliTransitionKind::WipeUp => Self::WipeUp,
            CliTransitionKind::WipeDown => Self::WipeDown,
            CliTransitionKind::SlideLeft => Self::SlideLeft,
            CliTransitionKind::SlideRight => Self::SlideRight,
            CliTransitionKind::ZoomIn => Self::ZoomIn,
            CliTransitionKind::RadialWipe => Self::RadialWipe,
            CliTransitionKind::CircleOpen => Self::CircleOpen,
            CliTransitionKind::CircleClose => Self::CircleClose,
            CliTransitionKind::Pixelize => Self::Pixelize,
            CliTransitionKind::DirectionalBlur => Self::DirectionalBlur,
            CliTransitionKind::GlitchSlice => Self::GlitchSlice,
            CliTransitionKind::FlashCut => Self::FlashCut,
            CliTransitionKind::BurnBlack => Self::BurnBlack,
            CliTransitionKind::DreamyDissolve => Self::DreamyDissolve,
            CliTransitionKind::SpinSwirl => Self::SpinSwirl,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum CliMacroName {
    #[value(name = "drama.slap_combo")]
    SlapCombo,
    #[value(name = "drama.flashback")]
    Flashback,
    #[value(name = "drama.cliffhanger_freeze")]
    CliffhangerFreeze,
    #[value(name = "drama.wechat_reveal")]
    WechatReveal,
    #[value(name = "drama.character_intro")]
    CharacterIntro,
}

impl CliMacroName {
    fn as_str(self) -> &'static str {
        match self {
            Self::SlapCombo => "drama.slap_combo",
            Self::Flashback => "drama.flashback",
            Self::CliffhangerFreeze => "drama.cliffhanger_freeze",
            Self::WechatReveal => "drama.wechat_reveal",
            Self::CharacterIntro => "drama.character_intro",
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum CliWeChatTheme {
    Light,
    Dark,
}

impl From<CliWeChatTheme> for WeChatTheme {
    fn from(v: CliWeChatTheme) -> Self {
        match v {
            CliWeChatTheme::Light => Self::Light,
            CliWeChatTheme::Dark => Self::Dark,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum CliNameplateAlign {
    Left,
    Right,
}

impl From<CliNameplateAlign> for NameplateAlign {
    fn from(v: CliNameplateAlign) -> Self {
        match v {
            CliNameplateAlign::Left => Self::Left,
            CliNameplateAlign::Right => Self::Right,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum CliFancyCaptionPreset {
    GoldImpact,
    NeonShock,
    SweetPink,
    DangerRed,
}

impl From<CliFancyCaptionPreset> for FancyCaptionPreset {
    fn from(v: CliFancyCaptionPreset) -> Self {
        match v {
            CliFancyCaptionPreset::GoldImpact => Self::GoldImpact,
            CliFancyCaptionPreset::NeonShock => Self::NeonShock,
            CliFancyCaptionPreset::SweetPink => Self::SweetPink,
            CliFancyCaptionPreset::DangerRed => Self::DangerRed,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum CliVectorKind {
    WechatPopup,
    CharacterNameplate,
    FancyCaption,
    LowerThird,
    InfoCard,
    StatCallout,
    ChapterBar,
    CompareLabel,
    QuoteCard,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum CliAsrBackend {
    Mock,
    OpenaiHttp,
    WhisperCli,
    FfmpegWhisper,
    Import,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum CliRenderBackend {
    Auto,
    Ffmpeg,
    Gpu,
}

impl From<CliRenderBackend> for RenderBackend {
    fn from(v: CliRenderBackend) -> Self {
        match v {
            CliRenderBackend::Auto => Self::Auto,
            CliRenderBackend::Ffmpeg => Self::Ffmpeg,
            CliRenderBackend::Gpu => Self::Gpu,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum CliLicense {
    Cc0,
    Mit,
    Apache2,
    Ofl,
    ProprietaryRf,
    ProprietaryNoAiTrain,
    Unknown,
}

impl From<CliLicense> for LicenseKind {
    fn from(v: CliLicense) -> Self {
        match v {
            CliLicense::Cc0 => Self::Cc0,
            CliLicense::Mit => Self::Mit,
            CliLicense::Apache2 => Self::Apache2,
            CliLicense::Ofl => Self::Ofl,
            CliLicense::ProprietaryRf => Self::ProprietaryRf,
            CliLicense::ProprietaryNoAiTrain => Self::ProprietaryNoAiTrain,
            CliLicense::Unknown => Self::Unknown,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum CliTier {
    Core,
    Archive,
}

impl From<CliTier> for AssetTier {
    fn from(v: CliTier) -> Self {
        match v {
            CliTier::Core => Self::Core,
            CliTier::Archive => Self::Archive,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum CliAssetType {
    Sfx,
    Bgm,
    Lut,
    Overlay,
    Font,
    Other,
}

impl From<CliAssetType> for AssetType {
    fn from(v: CliAssetType) -> Self {
        match v {
            CliAssetType::Sfx => Self::Sfx,
            CliAssetType::Bgm => Self::Bgm,
            CliAssetType::Lut => Self::Lut,
            CliAssetType::Overlay => Self::Overlay,
            CliAssetType::Font => Self::Font,
            CliAssetType::Other => Self::Other,
        }
    }
}

#[derive(Debug, Subcommand)]
enum Commands {
    /// Initialize a new declarative timeline project JSON file.
    Init {
        project: PathBuf,
        #[arg(long, default_value = "untitled")]
        name: String,
        #[arg(long, value_enum, default_value_t = CliPreset::ShortDrama9x16)]
        preset: CliPreset,
    },
    /// Inspect a timeline project and show validation diagnostics.
    Inspect { project: PathBuf },
    /// Probe media file properties via ffprobe.
    Probe { media: PathBuf },
    /// Analyze a video into shots, optional offline Whisper transcript, baked-subtitle detection, numbered storyboard.jpg, and dossier.json.
    Analyze(Box<AnalyzeArgs>),
    /// Timeline editing operations.
    Timeline {
        #[command(subcommand)]
        action: Box<TimelineCommands>,
    },
    /// License-aware asset analysis, variation splitting, starter DSP synthesis, and catalog search.
    Asset {
        #[command(subcommand)]
        action: Box<AssetCommands>,
    },
    /// Install open-source (CC0/MIT/Apache-2.0/OFL-1.1) asset packs from URLs or local manifests/archives.
    Pack {
        #[command(subcommand)]
        action: Box<PackCommands>,
    },
    /// Pluggable ASR speech recognition (mock, openai-http, whisper-cli, import).
    Asr {
        #[command(subcommand)]
        action: Box<AsrCommands>,
    },
    /// Automatic silence gap and scene cut detection & timeline assembly.
    AutoCut {
        #[command(subcommand)]
        action: Box<AutoCutCommands>,
    },
    /// Preview utilities, shared state control, and collaborative Tauri UI window.
    Preview {
        #[command(subcommand)]
        action: Box<PreviewCommands>,
    },
    /// Audio quality, silence, and music beat/energy climax diagnostics.
    Audit {
        #[command(subcommand)]
        action: Box<AuditCommands>,
    },
    /// Normalize arbitrary media (.webm, AV1, .ogg, .flac) into editing-ready H.264 MP4 or 48kHz WAV.
    Media {
        #[command(subcommand)]
        action: Box<MediaCommands>,
    },
    /// Synthesize narration voiceover (48kHz WAV + VTT cue timings) via edge-tts with offline SAPI fallback.
    Voice {
        #[command(subcommand)]
        action: Box<VoiceCommands>,
    },
    /// High-level AI Director workflows (library analysis, 1-click auto-edit, polish, review pack).
    Director {
        #[command(subcommand)]
        action: Box<DirectorCommands>,
    },
    /// Descript/Premiere-style text-based editing (inspect tokens, trim fillers/pauses, reorder).
    Transcript {
        #[command(subcommand)]
        action: Box<TranscriptCommands>,
    },
    /// Studio audio tools (smart BGM auto-remix to exact duration & broadcast voice enhancement).
    Audio {
        #[command(subcommand)]
        action: Box<AudioCommands>,
    },
    /// DocuStudio documentary tools (gap planning, hash-cached narration, locking, audit & delivery bundle).
    Docu {
        #[command(subcommand)]
        action: Box<DocuCommands>,
    },
    /// Asset link history & canonical Work ID / SHA-256 deduplication library.
    Library {
        #[command(subcommand)]
        action: Box<LibraryCommands>,
    },
    /// Compliant 4-layer AI provider / account registry (env/keychain refs & CODEX_HOME only).
    Provider {
        #[command(subcommand)]
        action: Box<ProviderCommands>,
    },
    /// Export a timeline project to professional NLE interchange formats (FCPXML 1.10, CMX 3600 EDL).
    Export {
        #[command(subcommand)]
        action: Box<ExportCommands>,
    },
    /// Render a timeline project into an MP4 video via FFmpeg or GPU shader pipeline.
    Render(Box<RenderArgs>),
    /// Render a timeline project across multiple aspect-ratio presets (e.g. 16x9, 9x16, 1x1) with auto-reframe.
    RenderBatch(Box<RenderBatchArgs>),
    /// Start the MCP JSON-RPC 2.0 server over stdio.
    Mcp,
}

#[derive(Debug, Args)]
struct AnalyzeArgs {
    media: PathBuf,
    #[arg(long)]
    out_dir: PathBuf,
    #[arg(long, default_value_t = 24)]
    max_shots: usize,
    #[arg(long, default_value_t = 0.30)]
    scene_threshold: f64,
    #[arg(long, default_value = "zh")]
    language: String,
    #[arg(long, default_value = "base")]
    asr_model: String,
    #[arg(long)]
    no_asr: bool,
    #[arg(long)]
    cpu_asr: bool,
}

#[derive(Debug, Args)]
struct RenderArgs {
    project: PathBuf,
    #[arg(long)]
    out: PathBuf,
    #[arg(long, default_value_t = 20)]
    crf: u8,
    #[arg(long, default_value = "veryfast")]
    preset: String,
    #[arg(long)]
    font_name: Option<String>,
    #[arg(long, value_enum, default_value_t = CliRenderBackend::Auto)]
    backend: CliRenderBackend,
    #[arg(long, allow_hyphen_values = true)]
    target_lufs: Option<f64>,
    #[arg(long)]
    hw_accel: bool,
}

#[derive(Debug, Subcommand)]
enum TimelineCommands {
    AddClip(Box<AddClipArgs>),
    SetClip(Box<SetClipArgs>),
    SetBgm(Box<SetBgmArgs>),
    SetSubtitle(Box<SetSubtitleArgs>),
    /// Apply a JSON array of declarative TimelineBatchOp edits in ONE atomic save and undo snapshot.
    Batch(Box<BatchArgs>),
    SetAudioOverlap {
        project: PathBuf,
        #[arg(long)]
        id: String,
        #[arg(long, default_value_t = 0.0)]
        audio_lead: f64,
        #[arg(long, default_value_t = 0.0)]
        audio_lag: f64,
    },
    Split {
        project: PathBuf,
        #[arg(long)]
        id: String,
        #[arg(long)]
        offset: f64,
    },
    AddSfx(Box<AddSfxArgs>),
    AddBgm(Box<AddBgmArgs>),
    AddAudioBed(Box<AddAudioBedArgs>),
    AddSubtitle(Box<AddSubtitleArgs>),
    AddFx(Box<AddFxArgs>),
    AddOverlay(Box<AddOverlayArgs>),
    AddKeyframe(Box<AddKeyframeArgs>),
    AddTransition {
        project: PathBuf,
        #[arg(long)]
        after_index: usize,
        #[arg(long, value_enum)]
        kind: CliTransitionKind,
        #[arg(long)]
        duration: f64,
    },
    AddDucking(Box<AddDuckingArgs>),
    Macro(Box<MacroArgs>),
    AddVector(Box<AddVectorArgs>),
    /// Snap cumulative video cut boundaries onto real 20ms drum onsets or musical bar downbeats.
    SnapBeats {
        project: PathBuf,
        #[arg(long)]
        bgm: PathBuf,
        #[arg(long, default_value_t = 0.0)]
        source_in: f64,
        #[arg(long, default_value_t = 0.25)]
        max_shift: f64,
        #[arg(long)]
        prefer_bars: bool,
    },
    /// Automatically track primary subjects and apply CropX/CropY smart-reframe keyframes to Cover clips.
    AutoReframe {
        project: PathBuf,
        #[arg(long, default_value_t = 3.0)]
        sample_fps: f64,
        #[arg(long, default_value_t = true, action = clap::ArgAction::Set)]
        dynamic: bool,
        #[arg(long, default_value = "auto")]
        mode: String,
    },
    /// Smooth same-source jump cuts with alternating Scale punch-ins and short J-cut audio leads.
    AutoPunchIn {
        project: PathBuf,
        #[arg(long, default_value_t = 1.12)]
        scale: f64,
        #[arg(long, default_value_t = 0.10)]
        j_cut: f64,
    },
    /// Import bilingual SRT cues or atomically attach secondary translation lines onto existing subtitles.
    ImportBilingual {
        project: PathBuf,
        #[arg(long)]
        srt: Option<PathBuf>,
        #[arg(long)]
        lines_file: Option<PathBuf>,
        #[arg(long = "line")]
        lines: Vec<String>,
        #[arg(long, value_enum, default_value_t = CliSubtitleStyle::Cinema)]
        style: CliSubtitleStyle,
        #[arg(long, value_enum, default_value_t = CliSubtitlePosition::Bottom)]
        position: CliSubtitlePosition,
    },
    /// Automatically match exposure and contrast across clips (and soften unavoidable dark/bright seams).
    AutoGrade {
        project: PathBuf,
        #[arg(long)]
        target_y: Option<f64>,
        #[arg(long, default_value_t = true, action = clap::ArgAction::Set)]
        soften_seams: bool,
    },
    /// Apply a restrained genre-appropriate CinemaStyleConfig (and optional matching CC0 `.cube` LUT).
    ApplyLook {
        project: PathBuf,
        #[arg(long, default_value = "explore-vlog")]
        genre: String,
        #[arg(long)]
        lut_dir: Option<PathBuf>,
    },
    /// Normalize subtitles (remove empties, sort, clamp bounds, enforce min gap, clamp TimedWords).
    NormalizeSubtitles {
        project: PathBuf,
        #[arg(long, default_value_t = 0.02)]
        min_gap_sec: f64,
        #[arg(long, default_value_t = 0.0)]
        max_duration_sec: f64,
    },
    /// Apply a cohesive 1-click creator Brand Kit (cinema look, LUT, subtitle styling, corner badge & room tone).
    ApplyBrandKit {
        project: PathBuf,
        #[arg(long, default_value = "explore-vlog")]
        genre: String,
        #[arg(long)]
        brand_name: Option<String>,
        #[arg(long, default_value = "top-right")]
        badge_corner: String,
        #[arg(long, value_enum)]
        subtitle_style: Option<CliSubtitleStyle>,
        #[arg(long, value_enum)]
        subtitle_animation: Option<CliSubtitleAnimation>,
        #[arg(long)]
        lut_dir: Option<PathBuf>,
        #[arg(long, default_value_t = true, action = clap::ArgAction::Set)]
        room_tone: bool,
    },
    /// Upgrade extreme edge-clamped 9:16 Cover clips to BlurFill so off-center subjects are never cropped out.
    EdgeSafeReframe {
        project: PathBuf,
        #[arg(long, default_value_t = 0.85)]
        threshold: f32,
    },
    /// Automatically place hit-point-aligned procedural CC0 whoosh/sub-drop SFX on major act cuts.
    AutoSfx {
        project: PathBuf,
        #[arg(long, default_value = "hype-montage")]
        genre: String,
        #[arg(long)]
        sfx_dir: Option<PathBuf>,
        #[arg(long, default_value_t = 4)]
        max_hits: usize,
    },
    /// Apply restrained, idempotent genre-appropriate transitions and optional documentary L-cuts at act boundaries.
    SmartTransitions {
        project: PathBuf,
        #[arg(long, default_value = "explore-vlog")]
        genre: String,
        #[arg(long, default_value_t = 4)]
        max_transitions: usize,
        #[arg(long, default_value_t = true, action = clap::ArgAction::Set)]
        l_cuts: bool,
        #[arg(long)]
        l_cut_sec: Option<f64>,
    },
    /// Export a dark-studio multi-shot storyboard PNG contact sheet and Markdown shot-list table.
    Storyboard {
        project: PathBuf,
        #[arg(long)]
        out_dir: Option<PathBuf>,
        #[arg(long, default_value_t = 4)]
        cols: u32,
        #[arg(long, default_value_t = 320)]
        tile_width: u32,
    },
    /// Automatically derive act chapters, markers, and optional cut-aligned ChapterBar overlays.
    AutoChapters {
        project: PathBuf,
        #[arg(long, default_value_t = true, action = clap::ArgAction::Set)]
        chapter_bar: bool,
        #[arg(long, default_value_t = 6)]
        max_chapters: usize,
    },
    /// Automatically separate colliding movable vector overlays (e.g. Brand Kit badge vs ChapterBar).
    ResolveOverlays {
        project: PathBuf,
    },
    /// Add smooth breathing-room VolumeDb ducking keyframes on native clip ambience under active speech.
    DuckAmbience {
        project: PathBuf,
        #[arg(long, default_value_t = -7.5, allow_hyphen_values = true)]
        duck_db: f64,
        #[arg(long, default_value_t = 0.85)]
        min_breath_sec: f64,
    },
    /// Gently nudge internal video cuts onto nearby sentence-end or speech-pause boundaries.
    AlignCuts {
        project: PathBuf,
        #[arg(long, default_value_t = 1.4)]
        max_shift: f64,
    },
    /// Nudge vector overlays into platform safe zones (9:16 top/bottom/right chrome) and resolve collisions.
    FixSafeZones {
        project: PathBuf,
    },
    /// Inject subtle motion or midpoint Scale push-in pattern interrupts into long static clips.
    PatternInterrupts {
        project: PathBuf,
        #[arg(long, default_value = "explainer")]
        genre: String,
        #[arg(long)]
        max_hold: Option<f64>,
    },
    /// Prepend a 1.2s-3.0s climax cold-open hook clip with ZoomPunchIn + FlashCut and shift anchored tracks.
    ColdOpenHook {
        project: PathBuf,
        #[arg(long, default_value_t = 2.0)]
        hook_sec: f64,
        #[arg(long)]
        sfx_dir: Option<PathBuf>,
        #[arg(long)]
        teaser_text: Option<String>,
    },
    /// Idempotently balance speech/BGM/SFX gain staging, voice polish, sidechain ducking & ambience attenuation.
    AutoMix {
        project: PathBuf,
        #[arg(long, default_value = "explainer")]
        genre: String,
    },
    /// Apply handle-safe idempotent dialogue J-cuts ("声音先入", audio_lead_sec) across internal cuts.
    ApplyJCuts {
        project: PathBuf,
        #[arg(long)]
        lead_sec: Option<f64>,
        #[arg(long, default_value = "short-drama")]
        genre: String,
    },
    /// Snap unmuted clip in/out boundaries onto acoustic silence pauses ("不切字 · 气口对齐").
    SnapDialogueCuts {
        project: PathBuf,
        #[arg(long, default_value_t = -34.0, allow_hyphen_values = true)]
        noise_db: f64,
        #[arg(long, default_value_t = 0.18)]
        min_silence_sec: f64,
        #[arg(long, default_value_t = 0.90)]
        max_shift_sec: f64,
    },
    /// Inject pre-hit music breath dropouts ("音乐抽离 / 情绪爆点留白") via additive VolumeDb keyframes.
    MusicBreath {
        project: PathBuf,
        #[arg(long, default_value_t = 0.45)]
        breath_sec: f64,
        #[arg(long, default_value_t = -26.0, allow_hyphen_values = true)]
        drop_db: f64,
        #[arg(long, default_value_t = 2)]
        max_drops: usize,
    },
    /// Highlight one focal keyword per subtitle with **keyword** markdown ("爆款重点词异色放大").
    EmphasizeSubtitles {
        project: PathBuf,
        #[arg(long, default_value = "explainer")]
        genre: String,
        #[arg(long = "keyword")]
        keywords: Vec<String>,
    },
    /// Layer hit-point-locked Riser + Sub-Drop impact SFX combos at climax cuts.
    RiserImpacts {
        project: PathBuf,
        #[arg(long)]
        sfx_dir: PathBuf,
        #[arg(long, default_value = "hype-montage")]
        genre: String,
        #[arg(long, default_value_t = 2)]
        max_combos: usize,
    },
    /// Unified 1-click climax stings ("高潮三联爆发": BGM breath + Riser + Sub-Drop + optional visual FX).
    ClimaxStings {
        project: PathBuf,
        #[arg(long)]
        sfx_dir: PathBuf,
        #[arg(long, default_value = "hype-montage")]
        genre: String,
        #[arg(long, default_value_t = 2)]
        max_stings: usize,
        #[arg(long, default_value_t = false)]
        no_visual_fx: bool,
    },
    /// Apply idempotent choreographed speed ramps onto eligible non-dialogue clips (>= 1.8s).
    SpeedRamps {
        project: PathBuf,
        #[arg(long, default_value = "hype-montage")]
        genre: String,
        #[arg(long, default_value_t = 3)]
        max_ramps: usize,
    },
    /// Spot restrained procedural CC0 foley onto vector overlay entry times (idempotent).
    SpotVectorSfx {
        project: PathBuf,
        #[arg(long)]
        sfx_dir: PathBuf,
        #[arg(long, allow_hyphen_values = true)]
        volume_db: Option<f32>,
        #[arg(long, default_value_t = 0.8)]
        min_spacing: f64,
    },
    /// Shape an emotional pacing curve (accelerando or wave; zero duration drift when VO is present).
    PacingCurve {
        project: PathBuf,
        #[arg(long, default_value = "accelerando")]
        curve: String,
    },
    /// Snap editorial vector overlays to nearby shot cuts and re-align coupled tactile SFX (idempotent).
    SnapOverlays {
        project: PathBuf,
        #[arg(long, default_value_t = 3.2)]
        max_snap: f64,
    },
    /// Clean Chinese ASR artifacts, apply optional glossary replacements, and align subtitle starts to speech onsets.
    PolishSubtitles {
        project: PathBuf,
        #[arg(long = "replace")]
        replace: Vec<String>,
        #[arg(long)]
        glossary_file: Option<PathBuf>,
        #[arg(long, default_value_t = true, action = clap::ArgAction::Set)]
        align_speech: bool,
    },
    /// Genre-aware luminance-seam smoother (narrative handle-safe dissolves vs high-energy brightness nudge/flash).
    SmoothSeams {
        project: PathBuf,
        #[arg(long, default_value = "documentary")]
        genre: String,
        #[arg(long, default_value_t = 45.0)]
        min_delta_y: f64,
    },
    /// Re-align video clip sources to spoken VO/subtitle semantic clauses (idempotent).
    SyncBroll {
        project: PathBuf,
        #[arg(long)]
        media: Vec<PathBuf>,
        #[arg(long)]
        media_desc: Vec<String>,
    },
    /// Build cut-aligned stepping ChapterBar overlays, markers, and optional bottom ProgressTracker (idempotent).
    ChapterCards {
        project: PathBuf,
        #[arg(long)]
        chapters: Option<String>,
        #[arg(long, default_value_t = true, action = clap::ArgAction::Set)]
        progress_bar: bool,
        #[arg(long)]
        accent: Option<String>,
    },
    /// Append an idempotent breathing closing HookTitleCard with FadeOut and smoothed BGM fade-out.
    EndCard {
        project: PathBuf,
        #[arg(long)]
        headline: String,
        #[arg(long)]
        subheadline: Option<String>,
        #[arg(long)]
        badge: Option<String>,
        #[arg(long, default_value_t = 2.6)]
        duration: f64,
        #[arg(long)]
        accent: Option<String>,
    },
    /// Measure live camera audio RMS and idempotently balance loud clips + deepen original_duck_db under VO.
    BalanceAmbience {
        project: PathBuf,
        #[arg(long, default_value_t = -24.0, allow_hyphen_values = true)]
        target_db: f64,
    },
    /// Idempotently reposition editorial overlay cards off busy focal subjects into calm regions.
    DodgeSubjects {
        project: PathBuf,
    },
    /// Idempotently repair dangling CJK subtitle splits and merge tiny orphan cues.
    FixPhrasing {
        project: PathBuf,
    },
    /// Idempotently apply alternating focal-point Ken Burns Scale/X/Y keyframes on Cover clips (>= 2.0s).
    FocalKenBurns {
        project: PathBuf,
        #[arg(long, default_value_t = 1.08)]
        max_scale: f64,
    },
    /// Zero-drift, story-locked upgrade of a weak or edge-intruded closing shot to a richer hero window.
    ClosingHero {
        project: PathBuf,
        #[arg(long, default_value_t = 1.8)]
        min_hold_sec: f64,
    },
    /// Idempotently rebalance transitions (upgrade clashing crossfades to BurnBlack, clamp long dissolves, enforce restraint).
    RebalanceTransitions {
        project: PathBuf,
        #[arg(long, default_value = "documentary")]
        genre: String,
    },
    /// Idempotently append a silent visual outro breathing hold and smooth closing FadeOut.
    OutroHold {
        project: PathBuf,
        #[arg(long, default_value_t = 0.6)]
        extra_hold_sec: f64,
        #[arg(long, default_value_t = 1.1)]
        fade_sec: f64,
    },
    /// Zero-drift idempotent cleaner that slips clip handles past internal flash heads or tails.
    CleanBoundaries {
        project: PathBuf,
        #[arg(long, default_value_t = 0.24)]
        threshold: f64,
    },
    /// Gently harmonize multi-camera exposure and saturation while preserving low-key dark shots.
    MatchColor {
        project: PathBuf,
        #[arg(long, default_value_t = 0.65)]
        strength: f64,
    },
    /// Slip clip handles off burned-in subtitles or lower-third chyrons to clean same-source windows.
    CleanBakedText {
        project: PathBuf,
        #[arg(long, default_value_t = 3)]
        samples: usize,
    },
    /// Frame portrait 2-shots cleanly via exact crop_x and clear opening foreground obstructions.
    OptimizeEyetrace {
        project: PathBuf,
    },
    /// Clean ASR bracket/CC noise, suppress/lift double subtitles over burned-in text, and enable glare scrim.
    HealSubtitles {
        project: PathBuf,
    },
    /// Trim, relocate, or drop clips sitting on dead-black/dead-white blank slates.
    CleanBlanks {
        project: PathBuf,
    },
    /// Snap mid-word dialogue clip heads, tails, and abrupt outros to clean speech-band silence valleys.
    CleanSpeechCuts {
        project: PathBuf,
    },
    /// Preserve wide horizontal landscape title/credit cards on portrait canvases by upgrading clipped Cover clips to BlurFill.
    FixTitleFraming {
        project: PathBuf,
    },
    /// Trim colliding J-cut / L-cut simultaneous active dialogue overlaps cleanly.
    CleanDialogueOverlaps {
        project: PathBuf,
    },
    /// Add a synchronized 2-panel split-screen overlay pair (side-by-side or top-bottom) with optional CompareLabel.
    AddSplitScreen {
        project: PathBuf,
        #[arg(long)]
        left_source: String,
        #[arg(long)]
        right_source: String,
        #[arg(long, default_value_t = 0.0)]
        left_in: f64,
        #[arg(long, default_value_t = 0.0)]
        right_in: f64,
        #[arg(long, default_value_t = 0.0)]
        at: f64,
        #[arg(long)]
        duration: f64,
        #[arg(long, default_value = "side-by-side")]
        layout: String,
        #[arg(long, default_value_t = 4)]
        border_width: u32,
        #[arg(long)]
        border_color: Option<String>,
        #[arg(long)]
        left_label: Option<String>,
        #[arg(long)]
        right_label: Option<String>,
        #[arg(long)]
        accent_color: Option<String>,
    },
    /// Add an animated horizontal BarChart vector overlay.
    AddBarChart {
        project: PathBuf,
        #[arg(long)]
        start: f64,
        #[arg(long)]
        end: f64,
        #[arg(long, default_value_t = 0.5)]
        x: f64,
        #[arg(long, default_value_t = 0.52)]
        y: f64,
        #[arg(long)]
        title: String,
        /// Semicolon-separated items: `Label:Value:ValueText[:#Hex]`
        #[arg(long)]
        items: String,
        #[arg(long, default_value = "#38BDF8")]
        accent_color: String,
        #[arg(long, value_enum, default_value_t = CliWeChatTheme::Dark)]
        theme: CliWeChatTheme,
    },
    /// Add an animated CalloutPointer arrow + label badge pointing at a normalized target coordinate.
    AddCallout {
        project: PathBuf,
        #[arg(long)]
        start: f64,
        #[arg(long)]
        end: f64,
        #[arg(long, default_value_t = 0.30)]
        x: f64,
        #[arg(long, default_value_t = 0.30)]
        y: f64,
        #[arg(long)]
        target_x: f32,
        #[arg(long)]
        target_y: f32,
        #[arg(long)]
        label: String,
        #[arg(long, default_value = "")]
        sublabel: String,
        #[arg(long, default_value = "#2DD4BF")]
        accent_color: String,
        #[arg(long, value_enum, default_value_t = CliWeChatTheme::Dark)]
        theme: CliWeChatTheme,
    },
    /// Add an animated dashed HighlightBox focus rectangle with optional tag label.
    AddHighlightBox {
        project: PathBuf,
        #[arg(long)]
        start: f64,
        #[arg(long)]
        end: f64,
        #[arg(long)]
        box_x: f32,
        #[arg(long)]
        box_y: f32,
        #[arg(long)]
        box_w: f32,
        #[arg(long)]
        box_h: f32,
        #[arg(long)]
        label: Option<String>,
        #[arg(long, default_value = "#D6A35D")]
        accent_color: String,
    },
    /// Add a minimal retention ProgressTracker bar across the video.
    AddProgressTracker {
        project: PathBuf,
        #[arg(long)]
        start: f64,
        #[arg(long)]
        end: f64,
        #[arg(long)]
        total_duration: f64,
        #[arg(long)]
        label: Option<String>,
        #[arg(long, default_value = "#2DD4BF")]
        accent_color: String,
        #[arg(long, default_value_t = true)]
        top: bool,
    },
    /// Add a full-bleed editorial HookTitleCard overlay for strong 0–3s openings.
    AddHookCard {
        project: PathBuf,
        #[arg(long)]
        start: f64,
        #[arg(long)]
        end: f64,
        #[arg(long, default_value_t = 0.5)]
        x: f64,
        #[arg(long, default_value_t = 0.36)]
        y: f64,
        #[arg(long)]
        headline: String,
        #[arg(long, default_value = "")]
        subheadline: String,
        #[arg(long, default_value = "")]
        badge: String,
        #[arg(long, default_value = "#D6A35D")]
        accent_color: String,
    },
    /// Add a restrained documentary LocationStamp corner card.
    AddLocationStamp {
        project: PathBuf,
        #[arg(long)]
        start: f64,
        #[arg(long)]
        end: f64,
        #[arg(long, default_value_t = 0.06)]
        x: f64,
        #[arg(long, default_value_t = 0.12)]
        y: f64,
        #[arg(long)]
        location: String,
        #[arg(long, default_value = "")]
        detail: String,
        #[arg(long)]
        coords_or_time: Option<String>,
        #[arg(long, default_value = "#D6A35D")]
        accent_color: String,
    },
    /// Enable or clear the native FFmpeg AudioVisualizer (waveform, spectrum-bars, or none).
    SetAudioVisualizer {
        project: PathBuf,
        #[arg(long)]
        style: String,
        #[arg(long, default_value_t = 0.10)]
        x: f32,
        #[arg(long, default_value_t = 0.76)]
        y: f32,
        #[arg(long, default_value_t = 0.80)]
        width: f32,
        #[arg(long, default_value_t = 0.10)]
        height: f32,
        #[arg(long, default_value = "#38BDF8")]
        color: String,
        #[arg(long, default_value_t = 0.85)]
        opacity: f32,
    },
    AddMarker(Box<AddMarkerArgs>),
    SetLut {
        project: PathBuf,
        #[arg(long)]
        path: Option<String>,
        #[arg(long, default_value_t = 1.0)]
        intensity: f32,
    },
    SetCinema(Box<SetCinemaArgs>),
    Remove {
        project: PathBuf,
        #[arg(long)]
        id: String,
    },
    Undo {
        project: PathBuf,
    },
    Redo {
        project: PathBuf,
    },
    Validate {
        project: PathBuf,
    },
}

#[derive(Debug, Args)]
struct SetCinemaArgs {
    project: PathBuf,
    #[arg(long, value_enum, default_value_t = CliCinemaLook::None)]
    look: CliCinemaLook,
    #[arg(long)]
    letterbox: Option<f64>,
    #[arg(long, default_value_t = 0.0)]
    vignette: f32,
    #[arg(long, default_value_t = 0.0)]
    grain: f32,
    #[arg(long)]
    clear: bool,
}

#[derive(Debug, Args)]
struct RenderBatchArgs {
    project: PathBuf,
    #[arg(long)]
    out_dir: PathBuf,
    #[arg(long, default_value = "16x9,9x16,1x1")]
    presets: String,
    #[arg(long, default_value_t = 20)]
    crf: u8,
    #[arg(long, default_value = "veryfast")]
    preset: String,
    #[arg(long)]
    font_name: Option<String>,
    #[arg(long, value_enum, default_value_t = CliRenderBackend::Auto)]
    backend: CliRenderBackend,
    #[arg(long, allow_hyphen_values = true)]
    target_lufs: Option<f64>,
    #[arg(long)]
    no_lufs: bool,
    #[arg(long)]
    hw_accel: bool,
}

#[derive(Debug, Args)]
struct AddClipArgs {
    project: PathBuf,
    #[arg(long)]
    source: String,
    #[arg(long = "in")]
    in_sec: f64,
    #[arg(long = "out")]
    out_sec: f64,
    #[arg(long, default_value_t = 1.0)]
    volume: f32,
    #[arg(long)]
    mute: bool,
    #[arg(long, value_enum, default_value_t = CliFitMode::Cover)]
    fit_mode: CliFitMode,
    #[arg(long, default_value_t = 0.0)]
    audio_lead: f64,
    #[arg(long, default_value_t = 0.0)]
    audio_lag: f64,
    #[arg(long, default_value_t = 1.0)]
    speed: f64,
    #[arg(long)]
    speed_end: Option<f64>,
    #[arg(long, value_enum, default_value_t = CliClipMotion::None)]
    motion: CliClipMotion,
    #[arg(long, default_value_t = 0.0, allow_hyphen_values = true)]
    brightness: f32,
    #[arg(long, default_value_t = 1.0)]
    contrast: f32,
    #[arg(long, default_value_t = 1.0)]
    saturation: f32,
    #[arg(long, default_value_t = 0.0, allow_hyphen_values = true)]
    crop_x: f32,
    #[arg(long, default_value_t = 0.0, allow_hyphen_values = true)]
    crop_y: f32,
    #[arg(long)]
    snap_cuts: bool,
    #[arg(long)]
    optical_flow: bool,
    #[arg(long, default_value_t = 0.25)]
    snap_threshold: f64,
    #[arg(long, default_value_t = 0.40)]
    snap_tolerance: f64,
}

#[derive(Debug, Args)]
struct SetClipArgs {
    project: PathBuf,
    #[arg(long)]
    id: String,
    #[arg(long = "in")]
    in_sec: Option<f64>,
    #[arg(long = "out")]
    out_sec: Option<f64>,
    #[arg(long)]
    volume: Option<f32>,
    #[arg(long)]
    mute: Option<bool>,
    #[arg(long)]
    speed: Option<f64>,
    #[arg(long)]
    speed_end: Option<f64>,
    #[arg(long)]
    clear_speed_end: bool,
    #[arg(long, value_enum)]
    motion: Option<CliClipMotion>,
    #[arg(long, allow_hyphen_values = true)]
    brightness: Option<f32>,
    #[arg(long)]
    contrast: Option<f32>,
    #[arg(long)]
    saturation: Option<f32>,
    #[arg(long, allow_hyphen_values = true)]
    crop_x: Option<f32>,
    #[arg(long, allow_hyphen_values = true)]
    crop_y: Option<f32>,
    #[arg(long)]
    audio_lead: Option<f64>,
    #[arg(long)]
    audio_lag: Option<f64>,
    #[arg(long)]
    optical_flow: Option<bool>,
}

#[derive(Debug, Args)]
struct SetBgmArgs {
    project: PathBuf,
    #[arg(long)]
    id: String,
    #[arg(long)]
    source_in: Option<f64>,
    #[arg(long)]
    start: Option<f64>,
    #[arg(long)]
    end: Option<f64>,
    #[arg(long)]
    clear_end: bool,
    #[arg(long, allow_hyphen_values = true)]
    volume_db: Option<f32>,
    #[arg(long)]
    fade_in: Option<f64>,
    #[arg(long)]
    fade_out: Option<f64>,
    #[arg(long)]
    loop_audio: Option<bool>,
}

#[derive(Debug, Args)]
struct SetSubtitleArgs {
    project: PathBuf,
    #[arg(long)]
    id: String,
    #[arg(long)]
    text: Option<String>,
    #[arg(long)]
    start: Option<f64>,
    #[arg(long)]
    end: Option<f64>,
    #[arg(long, value_enum)]
    style: Option<CliSubtitleStyle>,
    #[arg(long, value_enum)]
    position: Option<CliSubtitlePosition>,
    #[arg(long, value_enum)]
    animation: Option<CliSubtitleAnimation>,
    #[arg(long)]
    fade_in_ms: Option<u32>,
    #[arg(long)]
    fade_out_ms: Option<u32>,
    #[arg(long)]
    secondary_text: Option<String>,
}

#[derive(Debug, Args)]
struct BatchArgs {
    project: PathBuf,
    #[arg(long)]
    ops: Option<String>,
    #[arg(long)]
    ops_file: Option<PathBuf>,
}

#[derive(Debug, Args)]
struct AddSubtitleArgs {
    project: PathBuf,
    #[arg(long)]
    start: f64,
    #[arg(long)]
    end: f64,
    #[arg(long)]
    text: String,
    #[arg(long, value_enum, default_value_t = CliSubtitleStyle::Default)]
    style: CliSubtitleStyle,
    #[arg(long, value_enum, default_value_t = CliSubtitlePosition::Bottom)]
    position: CliSubtitlePosition,
    #[arg(long, value_enum, default_value_t = CliSubtitleAnimation::None)]
    animation: CliSubtitleAnimation,
    #[arg(long)]
    fade_in_ms: Option<u32>,
    #[arg(long)]
    fade_out_ms: Option<u32>,
    #[arg(long)]
    secondary_text: Option<String>,
}

#[derive(Debug, Args)]
struct AddKeyframeArgs {
    project: PathBuf,
    #[arg(long)]
    id: String,
    #[arg(long)]
    time: f64,
    #[arg(long, value_enum)]
    property: CliKeyframeProperty,
    #[arg(long, allow_hyphen_values = true)]
    value: f64,
    #[arg(long, value_enum, default_value_t = CliEasingKind::Linear)]
    easing: CliEasingKind,
}

#[derive(Debug, Args)]
struct AddMarkerArgs {
    project: PathBuf,
    #[arg(long)]
    at: f64,
    #[arg(long)]
    label: String,
    #[arg(long, default_value = "ai")]
    author: String,
    #[arg(long)]
    color: Option<String>,
    #[arg(long)]
    note: Option<String>,
}

#[derive(Debug, Args)]
struct AddSfxArgs {
    project: PathBuf,
    #[arg(long)]
    source: String,
    #[arg(long)]
    at: f64,
    #[arg(long, default_value_t = 0.0)]
    hit_point: f64,
    #[arg(long, default_value_t = 0.0)]
    trim_start: f64,
    #[arg(long)]
    duration: Option<f64>,
    #[arg(long, default_value_t = -6.0, allow_hyphen_values = true)]
    volume_db: f32,
    #[arg(long)]
    asset_id: Option<String>,
}

#[derive(Debug, Args)]
struct AddBgmArgs {
    project: PathBuf,
    #[arg(long)]
    source: String,
    #[arg(long, default_value_t = 0.0)]
    source_in: f64,
    #[arg(long, default_value_t = 0.0)]
    start: f64,
    #[arg(long)]
    end: Option<f64>,
    #[arg(long, default_value_t = -18.0, allow_hyphen_values = true)]
    volume_db: f32,
    #[arg(long, default_value_t = true)]
    loop_audio: bool,
    #[arg(long, default_value_t = 0.3)]
    fade_in: f64,
    #[arg(long, default_value_t = 0.5)]
    fade_out: f64,
    #[arg(long)]
    asset_id: Option<String>,
}

#[derive(Debug, Args)]
struct AddFxArgs {
    project: PathBuf,
    #[arg(long, value_enum)]
    kind: CliEffectKind,
    #[arg(long)]
    start: f64,
    #[arg(long)]
    duration: f64,
    #[arg(long, default_value_t = 0.85)]
    opacity: f32,
    #[arg(long)]
    intensity: Option<f32>,
    #[arg(long, default_value_t = 1.18)]
    scale: f32,
    #[arg(long, default_value_t = 6.0)]
    radius: f32,
    #[arg(long, default_value_t = 25.0, allow_hyphen_values = true)]
    angle_deg: f32,
}

#[derive(Debug, Args)]
struct AddOverlayArgs {
    project: PathBuf,
    #[arg(long)]
    source: String,
    #[arg(long, value_enum, default_value_t = CliOverlayKind::Pip)]
    kind: CliOverlayKind,
    #[arg(long, value_enum, default_value_t = CliOverlayLayer::UnderCinema)]
    layer: CliOverlayLayer,
    #[arg(long = "in")]
    in_sec: f64,
    #[arg(long = "out")]
    out_sec: f64,
    #[arg(long, alias = "timeline-start", default_value_t = 0.0)]
    at: f64,
    #[arg(long, default_value_t = 0.0)]
    x: f64,
    #[arg(long, default_value_t = 0.0)]
    y: f64,
    #[arg(long, default_value_t = 1.0)]
    width: f64,
    #[arg(long, default_value_t = 1.0)]
    height: f64,
    #[arg(long, value_enum)]
    fit_mode: Option<CliFitMode>,
    #[arg(long, default_value_t = 1.0)]
    opacity: f32,
    #[arg(long, default_value_t = 0.0)]
    fade_in: f64,
    #[arg(long, default_value_t = 0.0)]
    fade_out: f64,
    #[arg(long, alias = "blend-mode", value_enum, default_value_t = CliBlendMode::Normal)]
    blend: CliBlendMode,
    #[arg(long)]
    chroma_color: Option<String>,
    #[arg(long, default_value_t = 0.25)]
    chroma_similarity: f32,
    #[arg(long, default_value_t = 0.10)]
    chroma_blend: f32,
    #[arg(long, default_value_t = 1.0)]
    volume: f32,
    #[arg(long)]
    mute: bool,
    #[arg(long, default_value_t = 0)]
    border_width: u32,
    #[arg(long)]
    border_color: Option<String>,
}

#[derive(Debug, Args)]
struct AddDuckingArgs {
    project: PathBuf,
    #[arg(long)]
    target_bgm_id: Option<String>,
    #[arg(long)]
    sidechain: Option<String>,
    #[arg(long)]
    sidechain_track_id: Option<String>,
    #[arg(long, default_value_t = -28.0, allow_hyphen_values = true)]
    threshold_db: f32,
    #[arg(long, default_value_t = 6.0)]
    ratio: f32,
    #[arg(long, default_value_t = 20.0)]
    attack_ms: f64,
    #[arg(long, default_value_t = 250.0)]
    release_ms: f64,
    #[arg(long = "depth-db", alias = "duck-depth-db", default_value_t = -12.0, allow_hyphen_values = true)]
    depth_db: f32,
}

#[derive(Debug, Args)]
struct MacroArgs {
    project: PathBuf,
    #[arg(long, value_enum)]
    name: CliMacroName,
    #[arg(long)]
    at: Option<f64>,
    #[arg(long)]
    start: Option<f64>,
    #[arg(long)]
    end: Option<f64>,
    #[arg(long)]
    duration: Option<f64>,
    #[arg(long, alias = "sfx-source")]
    sfx: Option<String>,
    #[arg(long, alias = "hit-point-sec")]
    hit_point: Option<f64>,
    #[arg(long)]
    text: Option<String>,
    #[arg(long)]
    sender: Option<String>,
    #[arg(long)]
    time_label: Option<String>,
    #[arg(long)]
    avatar_initials: Option<String>,
    #[arg(long)]
    unread: Option<u32>,
    #[arg(long, alias = "character-name")]
    character: Option<String>,
    #[arg(long, alias = "role-title")]
    role: Option<String>,
    #[arg(long, alias = "lut-path")]
    lut: Option<String>,
    #[arg(long, value_enum)]
    theme: Option<CliWeChatTheme>,
    #[arg(long, value_enum)]
    align: Option<CliNameplateAlign>,
    #[arg(long)]
    accent_color: Option<String>,
}

#[derive(Debug, Args)]
struct AddVectorArgs {
    project: PathBuf,
    #[arg(long, value_enum)]
    kind: CliVectorKind,
    #[arg(long)]
    start: f64,
    #[arg(long)]
    end: f64,
    #[arg(long, default_value_t = 0.5)]
    x: f64,
    #[arg(long, default_value_t = 0.5)]
    y: f64,
    #[arg(long)]
    sender: Option<String>,
    #[arg(long)]
    message: Option<String>,
    #[arg(long)]
    time_label: Option<String>,
    #[arg(long)]
    avatar_initials: Option<String>,
    #[arg(long)]
    unread: Option<u32>,
    #[arg(long, value_enum, default_value_t = CliWeChatTheme::Light)]
    theme: CliWeChatTheme,
    #[arg(long, alias = "character-name")]
    character: Option<String>,
    #[arg(long, alias = "role-title")]
    role: Option<String>,
    #[arg(long, default_value = "#F59E0B")]
    accent_color: String,
    #[arg(long, value_enum, default_value_t = CliNameplateAlign::Left)]
    align: CliNameplateAlign,
    #[arg(long)]
    text: Option<String>,
    #[arg(long, value_enum, default_value_t = CliFancyCaptionPreset::GoldImpact)]
    preset: CliFancyCaptionPreset,
    #[arg(long, default_value_t = 64.0)]
    font_size: f32,
    #[arg(long, value_enum, default_value_t = CliSubtitlePosition::Bottom)]
    position: CliSubtitlePosition,
    #[arg(long)]
    title: Option<String>,
    #[arg(long)]
    subtitle: Option<String>,
    #[arg(long)]
    heading: Option<String>,
    #[arg(long)]
    body: Option<String>,
    #[arg(long)]
    badge: Option<String>,
    #[arg(long)]
    value: Option<String>,
    #[arg(long)]
    label: Option<String>,
    /// Comma-separated chapter names for `chapter-bar`.
    #[arg(long)]
    chapters: Option<String>,
    #[arg(long, default_value_t = 0)]
    active_index: usize,
    #[arg(long)]
    left_label: Option<String>,
    #[arg(long)]
    right_label: Option<String>,
    #[arg(long)]
    quote: Option<String>,
    #[arg(long)]
    author: Option<String>,
}

#[derive(Debug, Subcommand)]
enum VoiceCommands {
    /// Synthesize speech into 48kHz stereo WAV (+ optional WebVTT cues).
    Synth(Box<VoiceSynthArgs>),
}

#[derive(Debug, Args)]
struct VoiceSynthArgs {
    #[arg(long)]
    text: Option<String>,
    #[arg(long)]
    text_file: Option<PathBuf>,
    #[arg(long, default_value = "zh-CN-YunjianNeural")]
    voice: String,
    #[arg(long, default_value = "+0%", allow_hyphen_values = true)]
    rate: String,
    #[arg(long, default_value = "+0Hz", allow_hyphen_values = true)]
    pitch: String,
    #[arg(long)]
    out_wav: PathBuf,
    #[arg(long)]
    out_vtt: Option<PathBuf>,
    #[arg(long)]
    no_fallback: bool,
}

#[derive(Debug, Args)]
struct AddAudioBedArgs {
    project: PathBuf,
    #[arg(long)]
    source: String,
    #[arg(long, value_enum, default_value_t = CliAudioBedKind::Voiceover)]
    kind: CliAudioBedKind,
    #[arg(long, default_value_t = 0.0)]
    source_in: f64,
    #[arg(long, default_value_t = 0.0)]
    start: f64,
    #[arg(long)]
    end: Option<f64>,
    #[arg(long, default_value_t = 0.0, allow_hyphen_values = true)]
    volume_db: f32,
    #[arg(long)]
    loop_audio: bool,
    #[arg(long, default_value_t = 0.05)]
    fade_in: f64,
    #[arg(long, default_value_t = 0.12)]
    fade_out: f64,
    #[arg(long)]
    voice_polish: bool,
}

#[derive(Debug, Subcommand)]
enum AssetCommands {
    /// Synthesize 4 original CC0 starter SFX WAV files (whoosh, slap, sub boom, ui ping).
    SynthStarter { dir: PathBuf },
    /// Synthesize 6 original CC0 theatrical cinema SFX WAV files (riser, sub-drop, soft/heavy whoosh, heartbeat, shutter).
    SynthCinema { dir: PathBuf },
    /// Synthesize 6 original CC0 procedural 17x17x17 `.cube` 3D LUTs for film/tech/documentary grading.
    SynthLuts { dir: PathBuf },
    /// Download real curated BigSoundBank CC0-1.0 SFX, normalize to -14 LUFS, extract hit points, and build catalog.json.
    FetchCc0Starter {
        dir: PathBuf,
        #[arg(long)]
        catalog: Option<PathBuf>,
    },
    /// Analyze a WAV file (peak/RMS dBFS, silence trim bounds, hit_point_sec).
    Analyze { wav: PathBuf },
    /// Split a multi-take audio file into single-hit WAV variations normalized to -14 LUFS.
    SplitVariations(Box<SplitVariationsArgs>),
    /// Import a local directory into a JSON asset catalog (supports pack.toml manifests).
    Import {
        dir: PathBuf,
        #[arg(long)]
        catalog: PathBuf,
        #[arg(long)]
        pack_id: String,
        #[arg(long, value_enum)]
        license: CliLicense,
        #[arg(long, value_enum, default_value_t = CliTier::Archive)]
        tier: CliTier,
    },
    /// Search an asset catalog with optional license compliance filters.
    Search(Box<AssetSearchArgs>),
}

#[derive(Debug, Args)]
struct SplitVariationsArgs {
    audio: PathBuf,
    #[arg(long)]
    out_dir: PathBuf,
    #[arg(long)]
    prefix: Option<String>,
    #[arg(long, default_value_t = -14.0, allow_hyphen_values = true)]
    target_lufs: f64,
    #[arg(long, default_value_t = -38.0, allow_hyphen_values = true)]
    silence_db: f64,
    #[arg(long, default_value_t = 0.25)]
    min_silence: f64,
    #[arg(long, default_value_t = 0.05)]
    min_hit_dur: f64,
}

#[derive(Debug, Args)]
struct AssetSearchArgs {
    #[arg(long)]
    catalog: PathBuf,
    #[arg(long)]
    query: Option<String>,
    #[arg(long, value_enum)]
    asset_type: Option<CliAssetType>,
    #[arg(long, value_enum)]
    tier: Option<CliTier>,
    #[arg(long)]
    redistribute_only: bool,
    #[arg(long)]
    ai_train_only: bool,
    #[arg(long)]
    max_duration: Option<f64>,
    #[arg(long, default_value_t = 25)]
    limit: usize,
}

#[derive(Debug, Subcommand)]
enum PackCommands {
    /// Fetch, verify license & checksum, and install a CC0/MIT/Apache-2.0/OFL-1.1 asset pack.
    Install {
        source: String,
        #[arg(long)]
        dest: PathBuf,
        #[arg(long)]
        catalog: Option<PathBuf>,
        #[arg(long, value_enum, default_value_t = CliTier::Archive)]
        tier: CliTier,
    },
}

#[derive(Debug, Subcommand)]
enum AsrCommands {
    /// Transcribe media speech into timestamped segments and optionally apply to timeline subtitles.
    Transcribe(Box<AsrTranscribeArgs>),
    /// Download a whisper.cpp GGML model (tiny, base, small, medium) for offline GPU FFmpeg Whisper ASR.
    DownloadModel {
        #[arg(long, default_value = "base")]
        model: String,
        #[arg(long)]
        dest_dir: Option<PathBuf>,
    },
}

#[derive(Debug, Args)]
struct AsrTranscribeArgs {
    media: PathBuf,
    #[arg(long, value_enum, default_value_t = CliAsrBackend::Mock)]
    backend: CliAsrBackend,
    #[arg(long)]
    endpoint: Option<String>,
    #[arg(long)]
    api_key: Option<String>,
    #[arg(long)]
    model: Option<String>,
    #[arg(long)]
    language: Option<String>,
    #[arg(long)]
    prompt: Option<String>,
    #[arg(long)]
    cli_bin: Option<String>,
    #[arg(long)]
    transcript: Option<PathBuf>,
    #[arg(long)]
    out: Option<PathBuf>,
    #[arg(long)]
    apply_to: Option<PathBuf>,
    #[arg(long, value_enum, default_value_t = CliSubtitleStyle::Default)]
    style: CliSubtitleStyle,
    #[arg(long, value_enum, default_value_t = CliSubtitlePosition::Bottom)]
    position: CliSubtitlePosition,
}

#[derive(Debug, Subcommand)]
enum AutoCutCommands {
    /// Detect silent gaps and output speech segments (optionally applying cuts into a project).
    Silence(Box<AutoCutSilenceArgs>),
    /// Detect visual scene cuts and output segments (optionally applying cuts into a project).
    Scenes(Box<AutoCutScenesArgs>),
}

#[derive(Debug, Args)]
struct AutoCutSilenceArgs {
    media: PathBuf,
    #[arg(long, default_value_t = -35.0, allow_hyphen_values = true)]
    noise_db: f64,
    #[arg(long, default_value_t = 0.35)]
    min_silence: f64,
    #[arg(long, default_value_t = 0.08)]
    padding: f64,
    #[arg(long)]
    apply_to: Option<PathBuf>,
    #[arg(long, default_value_t = 1.0)]
    volume: f32,
    #[arg(long)]
    mute: bool,
    #[arg(long, value_enum, default_value_t = CliFitMode::Cover)]
    fit_mode: CliFitMode,
}

#[derive(Debug, Args)]
struct AutoCutScenesArgs {
    media: PathBuf,
    #[arg(long, default_value_t = 0.30)]
    threshold: f64,
    #[arg(long)]
    apply_to: Option<PathBuf>,
    #[arg(long, default_value_t = 1.0)]
    volume: f32,
    #[arg(long)]
    mute: bool,
    #[arg(long, value_enum, default_value_t = CliFitMode::Cover)]
    fit_mode: CliFitMode,
}

#[derive(Debug, Subcommand)]
enum PreviewCommands {
    /// Generate a timestamped frame grid image for low-token visual review.
    ContactSheet(Box<ContactSheetArgs>),
    /// Read the shared collaborative PreviewState sidecar plus timeline markers.
    State { project: PathBuf },
    /// Seek the shared collaborative preview playhead by frame or time and notify any running UI.
    Seek {
        project: PathBuf,
        #[arg(long)]
        frame: Option<u64>,
        #[arg(long)]
        time: Option<f64>,
    },
    /// Launch the Tauri v2 collaborative preview window for human-in-the-loop editing.
    Ui { project: PathBuf },
}

#[derive(Debug, Args)]
struct ContactSheetArgs {
    media: PathBuf,
    #[arg(long)]
    out: PathBuf,
    #[arg(long, default_value_t = 0.0)]
    start: f64,
    #[arg(long)]
    end: Option<f64>,
    #[arg(long, default_value_t = 4)]
    cols: u32,
    #[arg(long, default_value_t = 3)]
    rows: u32,
    #[arg(long, default_value_t = 320)]
    width: u32,
    #[arg(long)]
    no_timestamps: bool,
}

#[derive(Debug, Subcommand)]
enum MediaCommands {
    /// Normalize video (.webm, AV1, VP9, .mp4) to H.264/AAC MP4 (+ optional proxy) or audio (.ogg, .flac) to 48kHz WAV.
    Ingest {
        input: PathBuf,
        #[arg(long)]
        out_dir: PathBuf,
        #[arg(long, default_value_t = 1920)]
        max_width: u32,
        #[arg(long, default_value_t = 30.0)]
        fps: f64,
        #[arg(long, default_value_t = 21)]
        crf: u8,
        #[arg(long)]
        proxy_width: Option<u32>,
        #[arg(long)]
        audio_mp3_preview: bool,
    },
    /// Probe clip average luma/chroma statistics via FFmpeg signalstats for exposure matching.
    ProbeColor {
        media: PathBuf,
        #[arg(long = "in", default_value_t = 0.0)]
        in_sec: f64,
        #[arg(long = "out", default_value_t = 1.0)]
        out_sec: f64,
    },
    /// Track primary subject centroid trajectory (skin + edges + motion + headroom prior).
    TrackSubject {
        media: PathBuf,
        #[arg(long = "in", default_value_t = 0.0)]
        in_sec: f64,
        #[arg(long = "out", default_value_t = 3.0)]
        out_sec: f64,
        #[arg(long, default_value_t = 3.0)]
        sample_fps: f64,
    },
    /// Download the MIT-licensed OpenCV Zoo YuNet ONNX face detection model (~233 KB).
    DownloadFaceModel {
        #[arg(long)]
        dest_dir: Option<PathBuf>,
    },
    /// Detect faces, 5 facial landmarks, track IDs, and mouth-motion activity using pure-Rust YuNet.
    DetectFaces {
        media: PathBuf,
        #[arg(long = "in", default_value_t = 0.0)]
        in_sec: f64,
        #[arg(long = "out", default_value_t = 3.0)]
        out_sec: f64,
        #[arg(long, default_value_t = 3.0)]
        sample_fps: f64,
        #[arg(long)]
        model_path: Option<PathBuf>,
    },
    /// Score candidate frames (sharpness, contrast, optional YuNet face bonus) and render a HookTitleCard thumbnail poster.
    /// Pass either `media` OR `--project` (clean raw-frame mode with zero burned subtitles/overlays).
    Thumbnail {
        media: Option<PathBuf>,
        #[arg(long)]
        project: Option<PathBuf>,
        #[arg(long, short = 'o')]
        out: PathBuf,
        #[arg(long)]
        headline: String,
        #[arg(long, default_value = "")]
        subheadline: String,
        #[arg(long, default_value = "")]
        badge: String,
        #[arg(long, default_value = "#F59E0B")]
        accent: String,
        #[arg(long)]
        time: Option<f64>,
        #[arg(long, default_value_t = 1280)]
        width: u32,
        #[arg(long, default_value_t = 720)]
        height: u32,
        #[arg(long, default_value_t = 8)]
        samples: usize,
        #[arg(long, default_value = "bottom-center")]
        layout: String,
    },
    /// Score candidate time windows inside a clip by sharpness, contrast, motion, and optional YuNet face bonus.
    SelectHighlight {
        media: PathBuf,
        #[arg(long, default_value_t = 4.0)]
        duration: f64,
        #[arg(long, default_value_t = 6)]
        windows: usize,
        #[arg(long)]
        no_face_bonus: bool,
    },
    /// Probe hardware H.264 encoders (NVENC/QSV/AMF/VideoToolbox) via 1-frame smoke tests.
    ProbeHw,
    /// Generate cached proxy MP4s for clips wider than `--max-width` without mutating the master project.
    MakeProxies {
        project: PathBuf,
        #[arg(long)]
        out_dir: PathBuf,
        #[arg(long)]
        out_project: PathBuf,
        #[arg(long, default_value_t = 960)]
        max_width: u32,
    },
    /// Export a palettegen social GIF or animated WebP teaser from a video.
    ExportGif {
        media: PathBuf,
        #[arg(long)]
        out: PathBuf,
        #[arg(long, default_value_t = 0.0)]
        start_sec: f64,
        #[arg(long, default_value_t = 3.5)]
        duration_sec: f64,
        #[arg(long, default_value_t = 480)]
        width: u32,
        #[arg(long, default_value_t = 12)]
        fps: u32,
    },
    /// Detect baked pillarbox/letterbox framing bars with FFmpeg cropdetect.
    DetectBars {
        media: PathBuf,
        #[arg(long, default_value_t = 4.0)]
        sample_sec: f64,
    },
    /// Compare two video timestamps perceptually using an 8x6 RGB grid signature.
    CompareShots {
        media_a: PathBuf,
        #[arg(long, default_value_t = 0.0)]
        time_a: f64,
        media_b: PathBuf,
        #[arg(long, default_value_t = 0.0)]
        time_b: f64,
    },
    /// One-shot visual pre-flight profile (bars, lighting mood, camera stability, face check & look/fit recs).
    VisualProfile { media: PathBuf },
    /// Sample lower-third zones to detect burned-in subtitles or chyron badges before editing.
    DetectText {
        media: PathBuf,
        #[arg(long, default_value_t = 4)]
        samples: usize,
    },
}

#[derive(Debug, Subcommand)]
enum AuditCommands {
    /// Measure volume stats and silent spans on a media file.
    Audio {
        media: PathBuf,
        #[arg(long, default_value_t = -40.0, allow_hyphen_values = true)]
        silence_db: f64,
        #[arg(long, default_value_t = 0.8)]
        min_silence: f64,
    },
    /// Analyze music energy curve, climax timestamp, beat/drop peaks, BPM, 20ms onsets, and beat grid.
    Beats {
        media: PathBuf,
        #[arg(long, default_value_t = 0.5)]
        window: f64,
        #[arg(long, default_value_t = 8)]
        top: usize,
        #[arg(long, default_value_t = 2.0)]
        min_spacing: f64,
    },
    /// Audit cut-boundary luminance jumps, pacing monotony, subtitle density, and optional rendered audio.
    Cut {
        project: PathBuf,
        #[arg(long)]
        video: Option<PathBuf>,
    },
    /// Run unified pre-delivery Quality Gate (validate + cut continuity + documentary audit) scored 0-100.
    Gate {
        project: PathBuf,
        #[arg(long)]
        video: Option<PathBuf>,
        #[arg(long, default_value_t = 0)]
        max_warnings: usize,
    },
    /// Self-heal Quality Gate warnings (normalize subtitles, clamp overshoots, static motion & optional auto-grade).
    Fix {
        project: PathBuf,
        #[arg(long, default_value_t = true, action = clap::ArgAction::Set)]
        apply_grade: bool,
    },
    /// Audit subtitle background luminance/glare contrast and 9:16 platform safe zones.
    Readability {
        project: PathBuf,
        #[arg(long, default_value_t = 8)]
        max_samples: usize,
    },
    /// Diagnose creator retention pacing: 3s hook readiness, ASL, cuts/min, static-hold drop-off risks & SFX/J/L ratios.
    Pacing {
        project: PathBuf,
        #[arg(long, default_value_t = 4.5)]
        max_hold: f64,
    },
    /// Audit speech/BGM/SFX gain staging, sidechain ducking, voice polish & optional EBU R128 LUFS/true peak.
    Mix {
        project: PathBuf,
        #[arg(long)]
        video: Option<PathBuf>,
        #[arg(long)]
        genre: Option<String>,
    },
    /// Run 4-pillar pre-publish readiness scorecard (Gate + Pacing + Mix + Readability -> S/A/B/C grade).
    PublishReady {
        project: PathBuf,
        #[arg(long)]
        video: Option<PathBuf>,
        #[arg(long)]
        genre: Option<String>,
    },
    /// Audit VO/subtitle-to-video semantic story coherence and unused candidate sources.
    Story {
        project: PathBuf,
        #[arg(long)]
        media: Vec<PathBuf>,
    },
    /// Audit visual overlay timing hygiene (cross-cut cards, ChapterBar cut drift, bounds, density).
    Overlays { project: PathBuf },
    /// Audit timeline audio transition continuity (gain jumps, BGM fades/cutoffs, VO overlaps, unmanaged ambience).
    AudioContinuity { project: PathBuf },
    /// Audit clip framing hygiene (passing-edge motion intrusions, weak closing shots, off-center 9:16 landscape crops).
    Framing { project: PathBuf },
    /// Audit transition harmony (color/luma crossfade clashes, long dissolves, crowded pairs, overuse).
    Transitions { project: PathBuf },
    /// Audit visual cut pacing (same-source jump cuts, sub-0.65s flash clips, abrupt VO-to-end cuts).
    VisualPacing { project: PathBuf },
    /// Audit clips for internal scene cuts straddled near clip heads or tails (flash heads/tails).
    ShotBoundaries {
        project: PathBuf,
        #[arg(long, default_value_t = 0.24)]
        threshold: f64,
    },
    /// Audit multi-camera exposure and saturation consistency (protecting low-key dark shots).
    Color { project: PathBuf },
    /// Audit video clips for burned-in subtitles or lower-third chyrons colliding with overlays.
    BakedText {
        project: PathBuf,
        #[arg(long, default_value_t = 3)]
        samples: usize,
    },
    /// Audit portrait 2-shot face clipping, opening foreground obstructions, and hard-cut eye-trace jumps.
    Eyetrace { project: PathBuf },
    /// Audit subtitles for Whisper bracket/CC noise, double-subtitle collisions, and un-scrimmed bright glare.
    SubtitleHygiene { project: PathBuf },
    /// Audit raw source frames across every clip for dead-black/dead-white clips, blank leaders, and blank tails.
    BlankFrames { project: PathBuf },
    /// Audit dialogue clip heads, tails, and abrupt outros for mid-word speech cuts.
    SpeechCuts { project: PathBuf },
    /// Audit wide horizontal landscape title/credit cards clipped by Cover crop on narrower canvases.
    TitleFraming { project: PathBuf },
    /// Audit J-cut / L-cut boundaries where both adjacent clips carry active dynamic speech simultaneously.
    DialogueOverlaps { project: PathBuf },
}

fn emit<T: serde::Serialize>(json_mode: bool, value: &T, human: &str) -> Result<()> {
    if json_mode {
        println!("{}", serde_json::to_string_pretty(value)?);
    } else {
        println!("{human}");
    }
    Ok(())
}

fn mutate_and_save<F, R>(path: &Path, f: F) -> Result<(R, TimelineProject)>
where
    F: FnOnce(&mut TimelineProject) -> Result<R>,
{
    let mut inner_res: Option<Result<(R, TimelineProject)>> = None;
    let state = with_project_lock(path, || {
        let step = (|| -> Result<(R, TimelineProject)> {
            let mut project = load_project(path)?;
            let before = project.clone();
            let out = f(&mut project)?;
            push_undo_snapshot(path, &before)?;
            save_project(path, &project)?;
            Ok((out, project))
        })();
        let ok = step.is_ok();
        inner_res = Some(step);
        if ok {
            let st = touch_preview_state(path, "cli")?;
            Ok(Some(st))
        } else {
            Ok(None)
        }
    })?;
    let (out, project) = inner_res.expect("with_project_lock must invoke closure")?;
    if let Some(st) = state
        && let Some(ref url) = st.ui_control_url
    {
        send_ui_notify(url);
    }
    Ok((out, project))
}

fn parse_sidechain_source(
    sidechain: Option<String>,
    sidechain_track_id: Option<String>,
) -> SidechainSource {
    if let Some(track_id) = sidechain_track_id.filter(|s| !s.trim().is_empty()) {
        return SidechainSource::TrackId { id: track_id };
    }
    match sidechain.as_deref().map(str::trim) {
        None
        | Some("")
        | Some("main")
        | Some("main_dialogue")
        | Some("main-dialogue")
        | Some("dialogue") => SidechainSource::MainDialogue,
        Some(raw) => {
            let id = raw
                .strip_prefix("track_id:")
                .or_else(|| raw.strip_prefix("track:"))
                .unwrap_or(raw)
                .to_string();
            SidechainSource::TrackId { id }
        }
    }
}

fn convert_audio_to_wav(input: &Path, out_wav: &Path) -> Result<()> {
    ensure_ffmpeg().map_err(|e| anyhow!("{e}"))?;
    let output = Command::new("ffmpeg")
        .args([
            "-y",
            "-i",
            &input.to_string_lossy(),
            "-c:a",
            "pcm_s16le",
            &out_wav.to_string_lossy(),
        ])
        .output()
        .context("failed to execute ffmpeg for audio conversion")?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(anyhow!(
            "ffmpeg conversion to WAV failed for {}: {}",
            input.display(),
            stderr.trim()
        ));
    }
    Ok(())
}

fn send_ui_notify(ui_control_url: &str) {
    let trimmed = ui_control_url.trim();
    if trimmed.is_empty() {
        return;
    }
    let without_scheme = trimmed
        .strip_prefix("http://")
        .or_else(|| trimmed.strip_prefix("https://"))
        .unwrap_or(trimmed);
    let (host_port, path_part) = match without_scheme.find('/') {
        Some(idx) => (&without_scheme[..idx], &without_scheme[idx..]),
        None => (without_scheme, ""),
    };
    if host_port.is_empty() {
        return;
    }
    let notify_path = if path_part.ends_with("/notify") {
        path_part.to_string()
    } else {
        let base = path_part.trim_end_matches('/');
        if base.is_empty() {
            "/notify".to_string()
        } else {
            format!("{base}/notify")
        }
    };

    let timeout = Duration::from_millis(150);
    let Ok(addrs) = host_port.to_socket_addrs() else {
        return;
    };
    for addr in addrs {
        if let Ok(mut stream) = TcpStream::connect_timeout(&addr, timeout) {
            let _ = stream.set_write_timeout(Some(timeout));
            let _ = stream.set_read_timeout(Some(timeout));
            let body = "{}";
            let req = format!(
                "POST {notify_path} HTTP/1.1\r\nHost: {host_port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            if stream.write_all(req.as_bytes()).is_ok() {
                let _ = stream.flush();
                let mut buf = [0_u8; 64];
                let _ = stream.read(&mut buf);
            }
            break;
        }
    }
}

fn main() -> Result<()> {
    // Windows debug binaries default to a 1 MB main-thread stack; clap's nested
    // command enum tree can exceed that during unoptimized `Cli::parse()`.
    let handle = std::thread::Builder::new()
        .name("kumocut-main".to_string())
        .stack_size(8 * 1024 * 1024)
        .spawn(real_main)
        .context("failed to spawn main CLI thread")?;
    match handle.join() {
        Ok(res) => res,
        Err(payload) => std::panic::resume_unwind(payload),
    }
}

fn real_main() -> Result<()> {
    let cli = Cli::parse();
    let json_mode = cli.json;

    match cli.command {
        Commands::Init {
            project,
            name,
            preset,
        } => handle_init(json_mode, project, name, preset),
        Commands::Inspect { project } => handle_inspect(json_mode, project),
        Commands::Probe { media } => handle_probe(json_mode, media),
        Commands::Analyze(args) => handle_analyze(json_mode, *args),
        Commands::Timeline { action } => handle_timeline(json_mode, *action),
        Commands::Asset { action } => handle_asset(json_mode, *action),
        Commands::Pack { action } => handle_pack(json_mode, *action),
        Commands::Asr { action } => handle_asr(json_mode, *action),
        Commands::AutoCut { action } => handle_auto_cut(json_mode, *action),
        Commands::Preview { action } => handle_preview(json_mode, *action),
        Commands::Audit { action } => handle_audit(json_mode, *action),
        Commands::Media { action } => handle_media(json_mode, *action),
        Commands::Voice { action } => handle_voice(json_mode, *action),
        Commands::Director { action } => handle_director(json_mode, *action),
        Commands::Transcript { action } => handle_transcript(json_mode, *action),
        Commands::Audio { action } => handle_audio(json_mode, *action),
        Commands::Docu { action } => handle_docu(json_mode, *action),
        Commands::Library { action } => handle_library(json_mode, *action),
        Commands::Provider { action } => handle_provider(json_mode, *action),
        Commands::Export { action } => handle_export(json_mode, *action),
        Commands::Render(args) => handle_render(json_mode, *args),
        Commands::RenderBatch(args) => handle_render_batch(json_mode, *args),
        Commands::Mcp => run_stdio_server(),
    }
}

#[inline(never)]
fn handle_init(json_mode: bool, project: PathBuf, name: String, preset: CliPreset) -> Result<()> {
    let p = TimelineProject::new_with_preset(name, preset.into());
    save_project(&project, &p)?;
    let insp = p.inspect();
    let msg = format!(
        "Initialized '{}' ({}x{} @ {}fps) at {}",
        insp.name,
        insp.width,
        insp.height,
        insp.fps,
        project.display()
    );
    emit(json_mode, &insp, &msg)
}

#[inline(never)]
fn handle_inspect(json_mode: bool, project: PathBuf) -> Result<()> {
    let p = load_project(&project)?;
    let insp = p.inspect();
    let msg = format!(
        "{} | {}x{} @ {}fps | {:.2}s | clips={} overlays={} transitions={} ducking={} vectors={} markers={} sfx={} bgm={} subs={} fx={} issues={}",
        insp.name,
        insp.width,
        insp.height,
        insp.fps,
        insp.total_duration_sec,
        insp.video_clip_count,
        insp.overlay_count,
        insp.transition_count,
        insp.ducking_count,
        insp.vector_overlay_count,
        insp.marker_count,
        insp.sfx_count,
        insp.bgm_count,
        insp.subtitle_count,
        insp.effect_count,
        insp.issues.len()
    );
    emit(json_mode, &insp, &msg)
}

#[inline(never)]
fn handle_probe(json_mode: bool, media: PathBuf) -> Result<()> {
    let info = probe_media(&media)?;
    let msg = format!(
        "{} | format={} | {:.2}s | {:?}x{:?} @ {:?}fps | audio={}",
        info.path,
        info.format_name,
        info.duration_sec,
        info.width,
        info.height,
        info.fps,
        info.has_audio
    );
    emit(json_mode, &info, &msg)
}

#[inline(never)]
fn handle_analyze(json_mode: bool, args: AnalyzeArgs) -> Result<()> {
    let AnalyzeArgs {
        media,
        out_dir,
        max_shots,
        scene_threshold,
        language,
        asr_model,
        no_asr,
        cpu_asr,
    } = args;
    let dossier = analyze_video(
        &media,
        &out_dir,
        &AnalyzeOptions {
            max_shots,
            scene_threshold,
            language: if language.trim().is_empty() {
                None
            } else {
                Some(language)
            },
            asr_model_name: asr_model,
            asr_model_path: None,
            run_asr: !no_asr,
            use_gpu_asr: !cpu_asr,
        },
    )?;
    let msg = format!(
        "Analyzed {} | shots={} | baked_subs={} ({:.0}%) | storyboard={} | dossier={}",
        dossier.media_path,
        dossier.shots.len(),
        dossier.likely_has_baked_subtitles,
        dossier.baked_subtitle_confidence * 100.0,
        dossier.storyboard_image,
        dossier.dossier_path
    );
    emit(json_mode, &dossier, &msg)
}

#[inline(never)]
fn handle_timeline(json_mode: bool, action: TimelineCommands) -> Result<()> {
    match action {
        TimelineCommands::AddClip(_)
        | TimelineCommands::SetClip(_)
        | TimelineCommands::SetAudioOverlap { .. }
        | TimelineCommands::Split { .. }
        | TimelineCommands::AddTransition { .. }
        | TimelineCommands::AddKeyframe(_)
        | TimelineCommands::Batch(_) => handle_timeline_clips(json_mode, action),
        TimelineCommands::AddSfx(_)
        | TimelineCommands::AddBgm(_)
        | TimelineCommands::SetBgm(_)
        | TimelineCommands::AddAudioBed(_)
        | TimelineCommands::AddDucking(_)
        | TimelineCommands::AddSubtitle(_)
        | TimelineCommands::SetSubtitle(_)
        | TimelineCommands::AddFx(_)
        | TimelineCommands::AddOverlay(_) => handle_timeline_tracks(json_mode, action),
        _ => handle_timeline_meta(json_mode, action),
    }
}

#[inline(never)]
fn handle_timeline_clips(json_mode: bool, action: TimelineCommands) -> Result<()> {
    match action {
        TimelineCommands::AddClip(args) => handle_tl_add_clip(json_mode, *args),
        TimelineCommands::SetClip(args) => handle_tl_set_clip(json_mode, *args),
        TimelineCommands::Batch(args) => handle_tl_batch(json_mode, *args),
        TimelineCommands::SetAudioOverlap {
            project,
            id,
            audio_lead,
            audio_lag,
        } => {
            let (_, p) = mutate_and_save(&project, |p| {
                p.set_clip_audio_overlap(&id, audio_lead, audio_lag)?;
                Ok(())
            })?;
            let payload = json!({
                "updated_id": id,
                "audio_lead_sec": audio_lead,
                "audio_lag_sec": audio_lag,
                "timeline": p.inspect()
            });
            emit(
                json_mode,
                &payload,
                &format!("Updated audio overlap for {id}"),
            )
        }
        TimelineCommands::Split {
            project,
            id,
            offset,
        } => {
            let ((left, right), p) =
                mutate_and_save(&project, |p| Ok(p.split_video_clip(&id, offset)?))?;
            let payload = json!({ "left_id": left, "right_id": right, "timeline": p.inspect() });
            emit(
                json_mode,
                &payload,
                &format!("Split into {left} and {right}"),
            )
        }
        TimelineCommands::AddTransition {
            project,
            after_index,
            kind,
            duration,
        } => {
            let (id, p) = mutate_and_save(&project, |p| {
                Ok(p.add_transition(after_index, kind.into(), duration)?)
            })?;
            let payload = json!({ "added_id": id, "timeline": p.inspect() });
            emit(
                json_mode,
                &payload,
                &format!("Added transition {id} after clip {after_index}"),
            )
        }
        TimelineCommands::AddKeyframe(args) => {
            let AddKeyframeArgs {
                project,
                id,
                time,
                property,
                value,
                easing,
            } = *args;
            let kf = Keyframe {
                time_sec: time,
                property: property.into(),
                value,
                easing: easing.into(),
            };
            let (_, p) = mutate_and_save(&project, |p| {
                p.add_keyframe(&id, kf)?;
                Ok(())
            })?;
            let payload = json!({ "id": id, "timeline": p.inspect() });
            emit(
                json_mode,
                &payload,
                &format!("Added keyframe to {id} at {time:.2}s"),
            )
        }
        _ => unreachable!(),
    }
}

#[inline(never)]
fn handle_tl_add_clip(json_mode: bool, args: AddClipArgs) -> Result<()> {
    let AddClipArgs {
        project,
        source,
        in_sec,
        out_sec,
        volume,
        mute,
        fit_mode,
        audio_lead,
        audio_lag,
        speed,
        speed_end,
        motion,
        brightness,
        contrast,
        saturation,
        crop_x,
        crop_y,
        snap_cuts,
        optical_flow,
        snap_threshold,
        snap_tolerance,
    } = args;
    let (eff_in, eff_out) = if snap_cuts {
        let report = detect_scene_cuts(Path::new(&source), snap_threshold)?;
        snap_range_to_cuts(in_sec, out_sec, &report.cuts_sec, snap_tolerance)
    } else {
        (in_sec, out_sec)
    };
    let m: ClipMotion = motion.into();
    let (id, p) = mutate_and_save(&project, |p| {
        let id = p.add_video_clip(source, eff_in, eff_out, volume, mute, fit_mode.into())?;
        if (speed - 1.0).abs() > 1e-6 || audio_lead > 0.0 || audio_lag > 0.0 {
            p.update_video_clip(
                &id,
                None,
                None,
                None,
                None,
                Some(speed),
                Some(audio_lead),
                Some(audio_lag),
            )?;
        }
        if speed_end.is_some() {
            p.set_clip_speed_end(&id, speed_end)?;
        }
        if m != ClipMotion::None
            || brightness.abs() > 1e-6
            || (contrast - 1.0).abs() > 1e-6
            || (saturation - 1.0).abs() > 1e-6
        {
            p.update_video_clip_style(
                &id,
                Some(m),
                Some(brightness),
                Some(contrast),
                Some(saturation),
            )?;
        }
        if crop_x.abs() > 1e-6 || crop_y.abs() > 1e-6 {
            p.set_clip_crop(&id, Some(crop_x), Some(crop_y))?;
        }
        if optical_flow && let Some(c) = p.video_track.iter_mut().find(|c| c.id == id) {
            c.optical_flow = true;
        }
        Ok(id)
    })?;
    let payload = json!({
        "added_id": id,
        "in_sec": eff_in,
        "out_sec": eff_out,
        "speed": speed,
        "snapped": snap_cuts,
        "audio_lead_sec": audio_lead,
        "audio_lag_sec": audio_lag,
        "timeline": p.inspect()
    });
    emit(json_mode, &payload, &format!("Added video clip {id}"))
}

#[inline(never)]
fn handle_tl_set_clip(json_mode: bool, args: SetClipArgs) -> Result<()> {
    let SetClipArgs {
        project,
        id,
        in_sec,
        out_sec,
        volume,
        mute,
        speed,
        speed_end,
        clear_speed_end,
        motion,
        brightness,
        contrast,
        saturation,
        crop_x,
        crop_y,
        audio_lead,
        audio_lag,
        optical_flow,
    } = args;
    let (_, p) = mutate_and_save(&project, |p| {
        p.update_video_clip(
            &id, in_sec, out_sec, volume, mute, speed, audio_lead, audio_lag,
        )?;
        if clear_speed_end {
            p.set_clip_speed_end(&id, None)?;
        } else if let Some(ve) = speed_end {
            p.set_clip_speed_end(&id, Some(ve))?;
        }
        if motion.is_some() || brightness.is_some() || contrast.is_some() || saturation.is_some() {
            p.update_video_clip_style(
                &id,
                motion.map(Into::into),
                brightness,
                contrast,
                saturation,
            )?;
        }
        if crop_x.is_some() || crop_y.is_some() {
            p.set_clip_crop(&id, crop_x, crop_y)?;
        }
        if let Some(of) = optical_flow
            && let Some(c) = p.video_track.iter_mut().find(|c| c.id == id)
        {
            c.optical_flow = of;
        }
        Ok(())
    })?;
    let payload = json!({ "updated_id": id, "timeline": p.inspect() });
    emit(json_mode, &payload, &format!("Updated video clip {id}"))
}

#[inline(never)]
fn handle_tl_batch(json_mode: bool, args: BatchArgs) -> Result<()> {
    let BatchArgs {
        project,
        ops,
        ops_file,
    } = args;
    let raw = match (ops, ops_file) {
        (Some(s), _) => s,
        (None, Some(path)) => fs::read_to_string(&path)
            .with_context(|| format!("failed to read ops file {}", path.display()))?,
        (None, None) => {
            return Err(anyhow!("provide either --ops <json> or --ops-file <path>"));
        }
    };
    let parsed: Vec<TimelineBatchOp> =
        serde_json::from_str(&raw).context("failed to parse TimelineBatchOp JSON")?;
    let (ids, p) = mutate_and_save(&project, |p| Ok(p.apply_batch(&parsed)?))?;
    let payload = json!({
        "applied_count": parsed.len(),
        "ids": ids,
        "timeline": p.inspect()
    });
    emit(
        json_mode,
        &payload,
        &format!("Applied {} batch operations atomically", parsed.len()),
    )
}

#[inline(never)]
fn handle_timeline_tracks(json_mode: bool, action: TimelineCommands) -> Result<()> {
    match action {
        TimelineCommands::AddSfx(args) => handle_tl_add_sfx(json_mode, *args),
        TimelineCommands::AddBgm(args) => handle_tl_add_bgm(json_mode, *args),
        TimelineCommands::SetBgm(args) => handle_tl_set_bgm(json_mode, *args),
        TimelineCommands::AddAudioBed(args) => handle_tl_add_audio_bed(json_mode, *args),
        TimelineCommands::AddDucking(args) => handle_tl_add_ducking(json_mode, *args),
        TimelineCommands::AddSubtitle(args) => handle_tl_add_subtitle(json_mode, *args),
        TimelineCommands::SetSubtitle(args) => handle_tl_set_subtitle(json_mode, *args),
        TimelineCommands::AddFx(args) => handle_tl_add_fx(json_mode, *args),
        TimelineCommands::AddOverlay(args) => handle_tl_add_overlay(json_mode, *args),
        _ => unreachable!(),
    }
}

#[inline(never)]
fn handle_tl_add_sfx(json_mode: bool, args: AddSfxArgs) -> Result<()> {
    let AddSfxArgs {
        project,
        source,
        at,
        hit_point,
        trim_start,
        duration,
        volume_db,
        asset_id,
    } = args;
    let (id, p) = mutate_and_save(&project, |p| {
        Ok(p.add_sfx(
            source, at, hit_point, trim_start, duration, volume_db, asset_id,
        )?)
    })?;
    let payload = json!({ "added_id": id, "timeline": p.inspect() });
    emit(json_mode, &payload, &format!("Added SFX {id} at {at:.2}s"))
}

#[inline(never)]
fn handle_tl_add_bgm(json_mode: bool, args: AddBgmArgs) -> Result<()> {
    let AddBgmArgs {
        project,
        source,
        source_in,
        start,
        end,
        volume_db,
        loop_audio,
        fade_in,
        fade_out,
        asset_id,
    } = args;
    let (id, p) = mutate_and_save(&project, |p| {
        let id = p.add_bgm(
            source, start, end, volume_db, loop_audio, fade_in, fade_out, asset_id,
        )?;
        if source_in > 0.0 {
            p.set_bgm_source_in(&id, source_in)?;
        }
        Ok(id)
    })?;
    let payload = json!({ "added_id": id, "timeline": p.inspect() });
    emit(json_mode, &payload, &format!("Added BGM {id}"))
}

#[inline(never)]
fn handle_tl_set_bgm(json_mode: bool, args: SetBgmArgs) -> Result<()> {
    let SetBgmArgs {
        project,
        id,
        source_in,
        start,
        end,
        clear_end,
        volume_db,
        fade_in,
        fade_out,
        loop_audio,
    } = args;
    let end_opt = if clear_end { Some(None) } else { end.map(Some) };
    let (_, p) = mutate_and_save(&project, |p| {
        p.update_bgm(
            &id, start, end_opt, volume_db, fade_in, fade_out, loop_audio,
        )?;
        if let Some(si) = source_in {
            p.set_bgm_source_in(&id, si)?;
        }
        Ok(())
    })?;
    let payload = json!({ "updated_id": id, "timeline": p.inspect() });
    emit(json_mode, &payload, &format!("Updated BGM {id}"))
}

#[inline(never)]
fn handle_tl_add_ducking(json_mode: bool, args: AddDuckingArgs) -> Result<()> {
    let AddDuckingArgs {
        project,
        target_bgm_id,
        sidechain,
        sidechain_track_id,
        threshold_db,
        ratio,
        attack_ms,
        release_ms,
        depth_db,
    } = args;
    let params = DuckingParams {
        target_bgm_id,
        sidechain_source: parse_sidechain_source(sidechain, sidechain_track_id),
        threshold_db,
        ratio,
        attack_ms,
        release_ms,
        duck_depth_db: depth_db,
    };
    let (id, p) = mutate_and_save(&project, |p| Ok(p.add_ducking(params)?))?;
    let payload = json!({ "added_id": id, "timeline": p.inspect() });
    emit(json_mode, &payload, &format!("Added ducking rule {id}"))
}

#[inline(never)]
fn handle_tl_add_subtitle(json_mode: bool, args: AddSubtitleArgs) -> Result<()> {
    let AddSubtitleArgs {
        project,
        start,
        end,
        text,
        style,
        position,
        animation,
        fade_in_ms,
        fade_out_ms,
        secondary_text,
    } = args;
    let (id, p) = mutate_and_save(&project, |p| {
        let id = p.add_subtitle(start, end, text, style.into(), position.into())?;
        let anim: SubtitleAnimation = animation.into();
        if anim != SubtitleAnimation::None {
            p.set_subtitle_animation(&id, anim)?;
        }
        if fade_in_ms.is_some() || fade_out_ms.is_some() {
            p.set_subtitle_fade(&id, fade_in_ms, fade_out_ms)?;
        }
        if let Some(sec) = secondary_text
            && let Some(sub) = p.subtitle_track.iter_mut().find(|s| s.id == id)
        {
            sub.secondary_text = if sec.trim().is_empty() {
                None
            } else {
                Some(sec)
            };
        }
        Ok(id)
    })?;
    let payload = json!({ "added_id": id, "timeline": p.inspect() });
    emit(json_mode, &payload, &format!("Added subtitle {id}"))
}

#[inline(never)]
fn handle_tl_set_subtitle(json_mode: bool, args: SetSubtitleArgs) -> Result<()> {
    let SetSubtitleArgs {
        project,
        id,
        text,
        start,
        end,
        style,
        position,
        animation,
        fade_in_ms,
        fade_out_ms,
        secondary_text,
    } = args;
    let (_, p) = mutate_and_save(&project, |p| {
        p.update_subtitle(
            &id,
            text,
            start,
            end,
            style.map(Into::into),
            position.map(Into::into),
        )?;
        if let Some(anim) = animation {
            p.set_subtitle_animation(&id, anim.into())?;
        }
        if fade_in_ms.is_some() || fade_out_ms.is_some() {
            p.set_subtitle_fade(&id, fade_in_ms, fade_out_ms)?;
        }
        if let Some(sec) = secondary_text
            && let Some(sub) = p.subtitle_track.iter_mut().find(|s| s.id == id)
        {
            sub.secondary_text = if sec.trim().is_empty() {
                None
            } else {
                Some(sec)
            };
        }
        Ok(())
    })?;
    let payload = json!({ "updated_id": id, "timeline": p.inspect() });
    emit(json_mode, &payload, &format!("Updated subtitle {id}"))
}

#[inline(never)]
fn handle_tl_add_fx(json_mode: bool, args: AddFxArgs) -> Result<()> {
    let AddFxArgs {
        project,
        kind,
        start,
        duration,
        opacity,
        intensity,
        scale,
        radius,
        angle_deg,
    } = args;
    let eff = match kind {
        CliEffectKind::FlashWhite => EffectKind::FlashWhite {
            duration_sec: duration,
            opacity,
        },
        CliEffectKind::FlashRed => EffectKind::FlashRed {
            duration_sec: duration,
            opacity,
        },
        CliEffectKind::Shake => EffectKind::Shake {
            duration_sec: duration,
            intensity: intensity.unwrap_or(12.0),
        },
        CliEffectKind::FadeIn => EffectKind::FadeIn {
            duration_sec: duration,
        },
        CliEffectKind::FadeOut => EffectKind::FadeOut {
            duration_sec: duration,
        },
        CliEffectKind::ZoomPunch => EffectKind::ZoomPunch {
            duration_sec: duration,
            scale,
        },
        CliEffectKind::Vignette => EffectKind::Vignette {
            duration_sec: duration,
            intensity: intensity.unwrap_or(0.5),
        },
        CliEffectKind::ChromaticAberration => EffectKind::ChromaticAberration {
            duration_sec: duration,
            intensity: intensity.unwrap_or(8.0),
        },
        CliEffectKind::Grayscale => EffectKind::Grayscale {
            duration_sec: duration,
        },
        CliEffectKind::Blur => EffectKind::Blur {
            duration_sec: duration,
            radius,
        },
        CliEffectKind::GlowBloom => EffectKind::GlowBloom {
            duration_sec: duration,
            intensity: intensity.unwrap_or(0.45),
        },
        CliEffectKind::WhipBlur => EffectKind::WhipBlur {
            duration_sec: duration,
            strength: intensity.unwrap_or(22.0),
        },
        CliEffectKind::FlashExposure => EffectKind::FlashExposure {
            duration_sec: duration,
            intensity: intensity.unwrap_or(0.75),
        },
        CliEffectKind::LightSweep => EffectKind::LightSweep {
            duration_sec: duration,
            intensity: intensity.unwrap_or(0.42),
            angle_deg,
        },
        CliEffectKind::FilmHalation => EffectKind::FilmHalation {
            duration_sec: duration,
            intensity: intensity.unwrap_or(0.38),
        },
        CliEffectKind::RgbGlitch => EffectKind::RgbGlitch {
            duration_sec: duration,
            intensity: intensity.unwrap_or(10.0),
        },
        CliEffectKind::CameraImpact => EffectKind::CameraImpact {
            duration_sec: duration,
            intensity: intensity.unwrap_or(0.10),
        },
        CliEffectKind::ColorPulse => EffectKind::ColorPulse {
            duration_sec: duration,
            intensity: intensity.unwrap_or(0.35),
        },
    };
    let (id, p) = mutate_and_save(&project, |p| Ok(p.add_effect(eff, start)?))?;
    let payload = json!({ "added_id": id, "timeline": p.inspect() });
    emit(json_mode, &payload, &format!("Added effect {id}"))
}

#[inline(never)]
fn handle_tl_add_overlay(json_mode: bool, args: AddOverlayArgs) -> Result<()> {
    let AddOverlayArgs {
        project,
        source,
        kind,
        layer,
        in_sec,
        out_sec,
        at,
        x,
        y,
        width,
        height,
        fit_mode,
        opacity,
        fade_in,
        fade_out,
        blend,
        chroma_color,
        chroma_similarity,
        chroma_blend,
        volume,
        mute,
        border_width,
        border_color,
    } = args;
    let ov_kind: OverlayKind = kind.into();
    let chroma_key = if let Some(color) = chroma_color {
        Some(ChromaKeyConfig {
            color,
            similarity: chroma_similarity,
            blend: chroma_blend,
        })
    } else if ov_kind == OverlayKind::ChromaKey {
        Some(ChromaKeyConfig {
            color: "#00FF00".to_string(),
            similarity: chroma_similarity,
            blend: chroma_blend,
        })
    } else {
        None
    };
    let params = OverlayParams {
        source,
        kind: ov_kind,
        layer: layer.into(),
        in_sec,
        out_sec,
        timeline_start_sec: at,
        x,
        y,
        width,
        height,
        fit_mode: fit_mode.map(Into::into),
        opacity,
        fade_in_sec: fade_in,
        fade_out_sec: fade_out,
        blend_mode: blend.into(),
        chroma_key,
        volume,
        mute,
        border_width,
        border_color,
    };
    let (id, p) = mutate_and_save(&project, |p| Ok(p.add_overlay(params)?))?;
    let payload = json!({ "added_id": id, "timeline": p.inspect() });
    emit(json_mode, &payload, &format!("Added overlay {id}"))
}

#[inline(never)]
fn handle_timeline_meta(json_mode: bool, action: TimelineCommands) -> Result<()> {
    match action {
        TimelineCommands::Macro(args) => handle_tl_macro(json_mode, *args),
        TimelineCommands::AddVector(args) => handle_tl_add_vector(json_mode, *args),
        TimelineCommands::SnapBeats {
            project,
            bgm,
            source_in,
            max_shift,
            prefer_bars,
        } => {
            let (report, _) = mutate_and_save(&project, |p| {
                Ok(snap_timeline_to_beats(
                    p,
                    &bgm,
                    source_in,
                    max_shift,
                    prefer_bars,
                )?)
            })?;
            let msg = format!(
                "Snapped {} cut(s) to {} (bpm={:?})",
                report.snapped_count, report.targets_used, report.bpm
            );
            emit(json_mode, &report, &msg)
        }
        TimelineCommands::AutoReframe {
            project,
            sample_fps,
            dynamic,
            mode,
        } => {
            let reframe_mode: ReframeMode = mode.parse().map_err(|e: String| anyhow!(e))?;
            let (report, _) = mutate_and_save(&project, |p| {
                if reframe_mode == ReframeMode::Auto {
                    Ok(auto_reframe_project(p, sample_fps, dynamic)?)
                } else {
                    Ok(auto_reframe_project_with_mode(
                        p,
                        sample_fps,
                        dynamic,
                        reframe_mode,
                    )?)
                }
            })?;
            let msg = format!(
                "Auto-reframed {} clip(s) (dynamic={dynamic}, mode={mode})",
                report.clips_processed
            );
            emit(json_mode, &report, &msg)
        }
        TimelineCommands::AutoPunchIn {
            project,
            scale,
            j_cut,
        } => {
            let (report, _) =
                mutate_and_save(&project, |p| Ok(auto_punch_in_project(p, scale, j_cut)))?;
            let msg = format!(
                "Auto-punch-in applied {} punch-in(s) and {} J-cut(s) across {} clip(s)",
                report.punch_ins_applied, report.j_cuts_applied, report.clips_scanned
            );
            emit(json_mode, &report, &msg)
        }
        TimelineCommands::ImportBilingual {
            project,
            srt,
            lines_file,
            lines,
            style,
            position,
        } => {
            if let Some(srt_path) = srt {
                let raw = fs::read_to_string(&srt_path)
                    .with_context(|| format!("failed to read SRT {}", srt_path.display()))?;
                let (ids, _) = mutate_and_save(&project, |p| {
                    Ok(import_bilingual_srt(
                        p,
                        &raw,
                        style.into(),
                        position.into(),
                    )?)
                })?;
                emit(
                    json_mode,
                    &json!({ "mode": "srt", "created_ids": ids, "count": ids.len() }),
                    &format!("Imported {} bilingual subtitle cue(s) from SRT", ids.len()),
                )
            } else {
                let mut collected = Vec::new();
                if let Some(lf) = lines_file {
                    let raw = fs::read_to_string(&lf)
                        .with_context(|| format!("failed to read lines file {}", lf.display()))?;
                    for line in raw.strip_prefix('\u{feff}').unwrap_or(&raw).lines() {
                        let t = line.trim();
                        if !t.is_empty() {
                            collected.push(t.to_string());
                        }
                    }
                }
                collected.extend(lines);
                let (updated, _) = mutate_and_save(&project, |p| {
                    Ok(apply_bilingual_translations(p, &collected))
                })?;
                emit(
                    json_mode,
                    &json!({ "mode": "batch_translations", "updated_count": updated }),
                    &format!("Applied {updated} bilingual secondary translation line(s)"),
                )
            }
        }
        TimelineCommands::AutoGrade {
            project,
            target_y,
            soften_seams,
        } => {
            let (report, _) = mutate_and_save(&project, |p| {
                Ok(auto_grade_project(p, target_y, soften_seams)?)
            })?;
            let msg = format!(
                "Auto-graded {} clip(s) toward Y={:.1} (seams_softened={})",
                report.clips_graded, report.target_y, report.seams_softened
            );
            emit(json_mode, &report, &msg)
        }
        TimelineCommands::ApplyLook {
            project,
            genre,
            lut_dir,
        } => {
            let parsed_genre: DirectorGenre = genre.parse().map_err(|e: String| anyhow!(e))?;
            let (report, _) = mutate_and_save(&project, |p| {
                Ok(apply_genre_cinema_look(p, parsed_genre, lut_dir.as_deref()))
            })?;
            emit(
                json_mode,
                &report,
                &format!(
                    "Applied {} look for genre={} (lut={:?})",
                    report.look, report.genre, report.lut_applied
                ),
            )
        }
        TimelineCommands::NormalizeSubtitles {
            project,
            min_gap_sec,
            max_duration_sec,
        } => {
            let (report, _) = mutate_and_save(&project, |p| {
                Ok(normalize_subtitles(p, min_gap_sec, max_duration_sec))
            })?;
            emit(
                json_mode,
                &report,
                &format!(
                    "Normalized {} subtitle(s): overlaps={} empty={} clamped={} holds={}",
                    report.subtitles_scanned,
                    report.overlaps_fixed,
                    report.empty_removed,
                    report.out_of_bounds_clamped,
                    report.long_holds_trimmed
                ),
            )
        }
        TimelineCommands::ApplyBrandKit {
            project,
            genre,
            brand_name,
            badge_corner,
            subtitle_style,
            subtitle_animation,
            lut_dir,
            room_tone,
        } => {
            let parsed_genre: DirectorGenre = genre.parse().map_err(|e: String| anyhow!(e))?;
            let parsed_style = subtitle_style.map(Into::into);
            let parsed_anim = subtitle_animation.map(Into::into);
            let opts = BrandKitOptions {
                genre: parsed_genre,
                brand_name,
                badge_corner,
                subtitle_style: parsed_style,
                subtitle_animation: parsed_anim,
                lut_dir,
                enable_room_tone: room_tone,
            };
            let (report, _) = mutate_and_save(&project, |p| Ok(apply_brand_kit(p, &opts)))?;
            emit(
                json_mode,
                &report,
                &format!(
                    "Applied Brand Kit genre={} look={} badge={} subtitles_styled={} overlaps_fixed={}",
                    report.genre,
                    report.look,
                    report.badge_added,
                    report.subtitles_styled,
                    report.overlaps_fixed
                ),
            )
        }
        TimelineCommands::EdgeSafeReframe { project, threshold } => {
            let (upgraded, _) =
                mutate_and_save(&project, |p| Ok(apply_edge_safe_blur_fill(p, threshold)))?;
            let val = json!({
                "project": project.to_string_lossy(),
                "threshold": threshold,
                "upgraded_clips": upgraded,
            });
            emit(
                json_mode,
                &val,
                &format!(
                    "Upgraded {upgraded} edge-clamped 9:16 clip(s) to BlurFill (threshold={threshold:.2})"
                ),
            )
        }
        TimelineCommands::AutoSfx {
            project,
            genre,
            sfx_dir,
            max_hits,
        } => {
            let parsed_genre: DirectorGenre = genre.parse().map_err(|e: String| anyhow!(e))?;
            let resolved_dir = sfx_dir.unwrap_or_else(|| {
                project
                    .parent()
                    .filter(|p| !p.as_os_str().is_empty())
                    .unwrap_or_else(|| Path::new("."))
                    .join("auto_sfx")
            });
            let (report, _) = mutate_and_save(&project, |p| {
                auto_sfx_project(p, &resolved_dir, parsed_genre, max_hits).map_err(Into::into)
            })?;
            emit(
                json_mode,
                &report,
                &format!(
                    "Auto-SFX placed {} hit(s) (skipped {}) from {}",
                    report.added_count, report.skipped_existing, report.sfx_dir
                ),
            )
        }
        TimelineCommands::SmartTransitions {
            project,
            genre,
            max_transitions,
            l_cuts,
            l_cut_sec,
        } => {
            let parsed_genre: DirectorGenre = genre.parse().map_err(|e: String| anyhow!(e))?;
            let (report, _) = mutate_and_save(&project, |p| {
                apply_smart_transitions_with_l_cut(
                    p,
                    parsed_genre,
                    max_transitions,
                    l_cuts,
                    l_cut_sec,
                )
                .map_err(Into::into)
            })?;
            emit(
                json_mode,
                &report,
                &format!(
                    "Smart transitions ({}): added={} l_cuts={} l_cut_sec={:.2}s handles={} delta={:+.2}s skipped={}",
                    report.genre,
                    report.transitions_added,
                    report.l_cuts_applied,
                    report.l_cut_sec,
                    report.handles_extended,
                    report.timeline_delta_sec,
                    report.skipped_existing
                ),
            )
        }
        TimelineCommands::Storyboard {
            project,
            out_dir,
            cols,
            tile_width,
        } => {
            let proj = load_project(&project)?;
            let dir = out_dir.unwrap_or_else(|| {
                project
                    .parent()
                    .filter(|p| !p.as_os_str().is_empty())
                    .unwrap_or_else(|| Path::new("."))
                    .join("storyboard")
            });
            let report = export_project_storyboard(&proj, &dir, cols, tile_width)?;
            emit(
                json_mode,
                &report,
                &format!(
                    "Exported storyboard ({} shots, {}x{}) -> {} & {}",
                    report.shot_count,
                    report.cols,
                    report.rows,
                    report.sheet_png_path,
                    report.markdown_path
                ),
            )
        }
        TimelineCommands::AutoChapters {
            project,
            chapter_bar,
            max_chapters,
        } => {
            let (report, _) = mutate_and_save(&project, |p| {
                auto_generate_chapters(p, chapter_bar, max_chapters).map_err(Into::into)
            })?;
            emit(
                json_mode,
                &report,
                &format!(
                    "Auto-chapters: {} chapters, {} markers, {} ChapterBars",
                    report.chapters_added, report.markers_added, report.chapter_bars_added
                ),
            )
        }
        TimelineCommands::ResolveOverlays { project } => {
            let (report, _) =
                mutate_and_save(&project, |p| Ok(resolve_vector_overlay_collisions(p)))?;
            emit(
                json_mode,
                &report,
                &format!(
                    "Resolve overlays: {} -> {} collisions ({} adjusted)",
                    report.collisions_before, report.collisions_after, report.adjusted_count
                ),
            )
        }
        TimelineCommands::DuckAmbience {
            project,
            duck_db,
            min_breath_sec,
        } => {
            let (report, _) = mutate_and_save(&project, |p| {
                Ok(duck_clip_ambience_for_voiceover(p, duck_db, min_breath_sec))
            })?;
            emit(
                json_mode,
                &report,
                &format!(
                    "Duck ambience: {} clip(s) updated, {} skipped, {} keyframes (duck={} dB)",
                    report.clips_updated,
                    report.skipped_existing,
                    report.keyframes_written,
                    report.speech_duck_db
                ),
            )
        }
        TimelineCommands::AlignCuts { project, max_shift } => {
            let (report, _) = mutate_and_save(&project, |p| {
                align_cuts_to_speech(p, max_shift).map_err(Into::into)
            })?;
            emit(
                json_mode,
                &report,
                &format!(
                    "Align cuts: {} adjusted, {} already aligned (pauses={})",
                    report.aligned_count, report.skipped_already_aligned, report.candidate_pauses
                ),
            )
        }
        TimelineCommands::FixSafeZones { project } => {
            let (report, _) = mutate_and_save(&project, |p| Ok(fix_vertical_safe_zones(p)))?;
            emit(
                json_mode,
                &report,
                &format!(
                    "Fix safe zones (vertical={}): checked={} moved={} collisions_resolved={}",
                    report.is_vertical,
                    report.checked_count,
                    report.safe_zone_moved,
                    report.collisions_resolved
                ),
            )
        }
        TimelineCommands::PatternInterrupts {
            project,
            genre,
            max_hold,
        } => {
            let parsed_genre: DirectorGenre = genre.parse().map_err(|e: String| anyhow!(e))?;
            let (report, _) = mutate_and_save(&project, |p| {
                Ok(inject_pattern_interrupts(p, parsed_genre, max_hold))
            })?;
            emit(
                json_mode,
                &report,
                &format!(
                    "Pattern interrupts ({}): scanned={} added={} skipped_dynamic={} max_hold={:.1}s",
                    report.genre,
                    report.clips_scanned,
                    report.interrupts_added,
                    report.skipped_already_dynamic,
                    report.max_hold_sec
                ),
            )
        }
        TimelineCommands::ColdOpenHook {
            project,
            hook_sec,
            sfx_dir,
            teaser_text,
        } => {
            let (report, _) = mutate_and_save(&project, |p| {
                Ok(build_cold_open_hook(
                    p,
                    hook_sec,
                    sfx_dir.as_deref(),
                    teaser_text.as_deref(),
                )?)
            })?;
            emit(
                json_mode,
                &report,
                &format!(
                    "Cold-open hook: applied={} already_has={} clip={:?} hook_dur={:.2}s shift={:.2}s transition={:?} sfx={:?}",
                    report.applied,
                    report.already_has_hook,
                    report.hook_clip_id,
                    report.hook_duration_sec,
                    report.timeline_shift_sec,
                    report.transition_id,
                    report.sfx_id
                ),
            )
        }
        TimelineCommands::AutoMix { project, genre } => {
            let parsed_genre: DirectorGenre = genre.parse().map_err(|e: String| anyhow!(e))?;
            let (report, _) =
                mutate_and_save(&project, |p| Ok(auto_balance_audio_mix(p, parsed_genre)?))?;
            emit(
                json_mode,
                &report,
                &format!(
                    "Auto-mix ({}): {} -> {}/100 vo_polish={} ducking={} bgm_adj={} sfx_tamed={} orig_duck={}",
                    report.genre,
                    report.before_score,
                    report.after_score,
                    report.vo_polished,
                    report.ducking_added,
                    report.bgm_adjusted,
                    report.sfx_tamed,
                    report.original_duck_set
                ),
            )
        }
        TimelineCommands::ApplyJCuts {
            project,
            lead_sec,
            genre,
        } => {
            let parsed_genre: DirectorGenre = genre.parse().map_err(|e: String| anyhow!(e))?;
            let (report, _) = mutate_and_save(&project, |p| {
                Ok(apply_dialogue_j_cuts(p, lead_sec, parsed_genre))
            })?;
            emit(
                json_mode,
                &report,
                &format!(
                    "Dialogue J-cuts ({}): applied={} target_lead={:.2}s skipped_muted={} skipped_no_headroom={} skipped_existing={}",
                    report.genre,
                    report.j_cuts_applied,
                    report.target_lead_sec,
                    report.skipped_muted,
                    report.skipped_no_headroom,
                    report.skipped_existing
                ),
            )
        }
        TimelineCommands::SnapDialogueCuts {
            project,
            noise_db,
            min_silence_sec,
            max_shift_sec,
        } => {
            let (report, _) = mutate_and_save(&project, |p| {
                Ok(snap_dialogue_cuts_to_silence(
                    p,
                    noise_db,
                    min_silence_sec,
                    max_shift_sec,
                )?)
            })?;
            emit(
                json_mode,
                &report,
                &format!(
                    "Dialogue silence snap: clips_snapped={}/{} boundaries={} max_shift={:.2}s skipped_muted={} skipped_no_silence={}",
                    report.clips_snapped,
                    report.clips_scanned,
                    report.boundaries_snapped,
                    report.max_shift_sec,
                    report.skipped_muted,
                    report.skipped_no_silence
                ),
            )
        }
        TimelineCommands::MusicBreath {
            project,
            breath_sec,
            drop_db,
            max_drops,
        } => {
            let (report, _) = mutate_and_save(&project, |p| {
                Ok(inject_music_breath_dropouts(
                    p, breath_sec, drop_db, max_drops,
                ))
            })?;
            emit(
                json_mode,
                &report,
                &format!(
                    "Music breath dropouts: added={} skipped_existing={} breath={:.2}s drop={:.1}dB",
                    report.dropouts_added,
                    report.skipped_existing,
                    report.breath_sec,
                    report.drop_db
                ),
            )
        }
        TimelineCommands::EmphasizeSubtitles {
            project,
            genre,
            keywords,
        } => {
            let parsed_genre: DirectorGenre = genre.parse().map_err(|e: String| anyhow!(e))?;
            let (report, _) = mutate_and_save(&project, |p| {
                Ok(emphasize_subtitle_keywords(p, parsed_genre, &keywords))
            })?;
            emit(
                json_mode,
                &report,
                &format!(
                    "Subtitle emphasis ({}): emphasized={}/{} skipped_existing={} skipped_no_match={}",
                    report.genre,
                    report.emphasized_count,
                    report.subtitles_scanned,
                    report.skipped_already_emphasized,
                    report.skipped_no_match
                ),
            )
        }
        TimelineCommands::RiserImpacts {
            project,
            sfx_dir,
            genre,
            max_combos,
        } => {
            let parsed_genre: DirectorGenre = genre.parse().map_err(|e: String| anyhow!(e))?;
            let (report, _) = mutate_and_save(&project, |p| {
                Ok(inject_riser_impact_combos(
                    p,
                    &sfx_dir,
                    parsed_genre,
                    max_combos,
                )?)
            })?;
            emit(
                json_mode,
                &report,
                &format!(
                    "Riser+SubDrop combos ({}): added={} skipped_existing={} sfx_dir={}",
                    report.genre, report.combos_added, report.skipped_existing, report.sfx_dir
                ),
            )
        }
        TimelineCommands::ClimaxStings {
            project,
            sfx_dir,
            genre,
            max_stings,
            no_visual_fx,
        } => {
            let parsed_genre: DirectorGenre = genre.parse().map_err(|e: String| anyhow!(e))?;
            let (report, _) = mutate_and_save(&project, |p| {
                Ok(inject_climax_stings(
                    p,
                    &sfx_dir,
                    parsed_genre,
                    max_stings,
                    !no_visual_fx,
                )?)
            })?;
            emit(
                json_mode,
                &report,
                &format!(
                    "Climax stings ({}): added={} skipped_existing={} breath={} sfx={} fx={}",
                    report.genre,
                    report.stings_added,
                    report.skipped_existing,
                    report.breath_dropouts_added,
                    report.sfx_combos_added,
                    report.visual_fx_added
                ),
            )
        }
        TimelineCommands::SpeedRamps {
            project,
            genre,
            max_ramps,
        } => {
            let parsed_genre: DirectorGenre = genre.parse().map_err(|e: String| anyhow!(e))?;
            let (report, _) = mutate_and_save(&project, |p| {
                Ok(apply_choreographed_speed_ramps(p, parsed_genre, max_ramps))
            })?;
            emit(
                json_mode,
                &report,
                &format!(
                    "Speed ramps ({}): applied={} skipped_dialogue={} skipped_existing={} skipped_short={} dur={:.2}s->{:.2}s",
                    report.genre,
                    report.ramps_applied,
                    report.skipped_dialogue,
                    report.skipped_existing,
                    report.skipped_too_short,
                    report.total_duration_before_sec,
                    report.total_duration_after_sec
                ),
            )
        }
        TimelineCommands::SpotVectorSfx {
            project,
            sfx_dir,
            volume_db,
            min_spacing,
        } => {
            let (report, _) = mutate_and_save(&project, |p| {
                Ok(spot_vector_sfx(p, &sfx_dir, volume_db, min_spacing)?)
            })?;
            emit(
                json_mode,
                &report,
                &format!(
                    "Vector SFX spotting: added={}/{} skipped_existing={} skipped_non_tactile={}",
                    report.sfx_added,
                    report.overlays_scanned,
                    report.skipped_existing,
                    report.skipped_non_tactile
                ),
            )
        }
        TimelineCommands::PacingCurve { project, curve } => {
            let (report, _) = mutate_and_save(&project, |p| Ok(shape_pacing_curve(p, &curve)?))?;
            emit(
                json_mode,
                &report,
                &format!(
                    "Pacing curve ({}): adjusted={}/{} skipped_dialogue={} already_applied={} dur={:.2}s->{:.2}s",
                    report.curve,
                    report.clips_adjusted,
                    report.clips_scanned,
                    report.skipped_dialogue,
                    report.already_applied,
                    report.total_duration_before_sec,
                    report.total_duration_after_sec
                ),
            )
        }
        TimelineCommands::SnapOverlays { project, max_snap } => {
            let (report, _) =
                mutate_and_save(&project, |p| Ok(snap_overlays_to_cuts(p, max_snap)))?;
            emit(
                json_mode,
                &report,
                &format!(
                    "Snap overlays to cuts: snapped={}/{} sfx_realigned={}",
                    report.overlays_snapped, report.overlays_scanned, report.sfx_realigned
                ),
            )
        }
        TimelineCommands::PolishSubtitles {
            project,
            replace,
            glossary_file,
            align_speech,
        } => {
            let mut glossary: Vec<(String, String)> = Vec::new();
            for pair in &replace {
                if let Some((from, to)) = pair.split_once('=') {
                    let f = from.trim();
                    if !f.is_empty() {
                        glossary.push((f.to_string(), to.trim().to_string()));
                    }
                }
            }
            if let Some(gf) = &glossary_file {
                let raw = fs::read_to_string(gf)
                    .with_context(|| format!("failed to read glossary {}", gf.display()))?;
                for line in raw.lines() {
                    let t = line.trim().trim_start_matches('\u{feff}');
                    if t.is_empty() || t.starts_with('#') {
                        continue;
                    }
                    if let Some((from, to)) = t.split_once('=') {
                        let f = from.trim();
                        if !f.is_empty() {
                            glossary.push((f.to_string(), to.trim().to_string()));
                        }
                    }
                }
            }
            let (report, _) = mutate_and_save(&project, |p| {
                Ok(polish_subtitles(p, &glossary, align_speech)?)
            })?;
            emit(
                json_mode,
                &report,
                &format!(
                    "Polish subtitles: scanned={} cleaned={} glossary={} nudged={} clamped={}",
                    report.subtitles_scanned,
                    report.text_cleaned,
                    report.glossary_replacements,
                    report.timing_nudged,
                    report.clamped_short_or_overlap
                ),
            )
        }
        TimelineCommands::SmoothSeams {
            project,
            genre,
            min_delta_y,
        } => {
            let parsed_genre = genre.parse::<DirectorGenre>().map_err(|e| anyhow!(e))?;
            let (report, _) = mutate_and_save(&project, |p| {
                Ok(smooth_cut_luminance_seams(p, parsed_genre, min_delta_y)?)
            })?;
            emit(
                json_mode,
                &report,
                &format!(
                    "Smooth cut seams: scanned={} harsh={} transitions={} brightness={} skipped={}",
                    report.cuts_scanned,
                    report.harsh_seams_found,
                    report.transitions_added,
                    report.brightness_nudged,
                    report.skipped_existing
                ),
            )
        }
        TimelineCommands::SyncBroll {
            project,
            media,
            media_desc,
        } => {
            let (report, _) =
                mutate_and_save(&project, |p| Ok(sync_broll_to_vo(p, &media, &media_desc)?))?;
            emit(
                json_mode,
                &report,
                &format!(
                    "Sync B-roll to VO: clauses={} realigned={} distinct_sources={}",
                    report.clauses_analyzed, report.clips_realigned, report.distinct_sources_used
                ),
            )
        }
        TimelineCommands::ChapterCards {
            project,
            chapters,
            progress_bar,
            accent,
        } => {
            let (report, _) = mutate_and_save(&project, |p| {
                Ok(build_chapter_cards(
                    p,
                    chapters.as_deref(),
                    progress_bar,
                    accent.as_deref(),
                )?)
            })?;
            emit(
                json_mode,
                &report,
                &format!(
                    "Chapter cards: chapters={} bars={} markers={} progress_bar={}",
                    report.chapters.len(),
                    report.chapter_bars_written,
                    report.markers_synced,
                    report.progress_bar_added
                ),
            )
        }
        TimelineCommands::EndCard {
            project,
            headline,
            subheadline,
            badge,
            duration,
            accent,
        } => {
            let (report, _) = mutate_and_save(&project, |p| {
                Ok(apply_breathing_end_card(
                    p,
                    &headline,
                    subheadline.as_deref(),
                    badge.as_deref(),
                    duration,
                    accent.as_deref(),
                )?)
            })?;
            emit(
                json_mode,
                &report,
                &format!(
                    "End card: '{}' [{:.2}..{:.2}] fade_out={} bgm_smoothed={} replaced={}",
                    report.headline,
                    report.start_sec,
                    report.end_sec,
                    report.fade_out_added,
                    report.bgm_fade_smoothed,
                    report.replaced_existing
                ),
            )
        }
        TimelineCommands::BalanceAmbience { project, target_db } => {
            let (report, _) =
                mutate_and_save(&project, |p| Ok(balance_live_ambience(p, target_db)?))?;
            emit(
                json_mode,
                &report,
                &format!(
                    "Live ambience balance: analyzed={} leveled={} loudest={:?} duck={:?}",
                    report.clips_analyzed,
                    report.clips_leveled,
                    report.loudest_source_mean_db,
                    report.recommended_original_duck_db
                ),
            )
        }
        TimelineCommands::DodgeSubjects { project } => {
            let (report, _) =
                mutate_and_save(&project, |p| Ok(reposition_overlays_for_subject(p)?))?;
            emit(
                json_mode,
                &report,
                &format!(
                    "Subject dodge: scanned={} moved={} frames={}",
                    report.overlays_scanned, report.overlays_moved, report.frames_analyzed
                ),
            )
        }
        TimelineCommands::FixPhrasing { project } => {
            let (report, _) = mutate_and_save(&project, |p| Ok(rebalance_subtitle_phrasing(p)))?;
            emit(
                json_mode,
                &report,
                &format!(
                    "Subtitle phrasing: scanned={} rebalanced={} dangling={} orphans={} score={}/100",
                    report.subtitles_scanned,
                    report.cues_rebalanced,
                    report.dangling_splits_fixed,
                    report.orphan_cues_merged,
                    report.phrasing_score_0_100
                ),
            )
        }
        TimelineCommands::FocalKenBurns { project, max_scale } => {
            let (report, _) =
                mutate_and_save(&project, |p| Ok(apply_focal_ken_burns(p, max_scale)?))?;
            emit(
                json_mode,
                &report,
                &format!(
                    "Focal Ken Burns: scanned={} animated={} skipped={}",
                    report.clips_scanned, report.clips_animated, report.skipped_existing_keyframes
                ),
            )
        }
        TimelineCommands::ClosingHero {
            project,
            min_hold_sec,
        } => {
            let (report, _) = mutate_and_save(&project, |p| {
                Ok(upgrade_closing_hero_shot(p, min_hold_sec)?)
            })?;
            emit(
                json_mode,
                &report,
                &format!(
                    "Closing hero: upgraded={} ({:.1} -> {:.1}) reason={}",
                    report.upgraded, report.old_score, report.new_score, report.reason
                ),
            )
        }
        TimelineCommands::RebalanceTransitions { project, genre } => {
            let parsed_genre: DirectorGenre = genre.parse().map_err(|e: String| anyhow!(e))?;
            let (report, _) = mutate_and_save(&project, |p| {
                Ok(rebalance_genre_transitions(p, parsed_genre)?)
            })?;
            emit(
                json_mode,
                &report,
                &format!(
                    "Rebalanced transitions: burn_black={} clamped={} removed={} ({} -> {})",
                    report.upgraded_to_burn_black,
                    report.durations_clamped,
                    report.removed_excess,
                    report.before_score_0_100,
                    report.after_score_0_100
                ),
            )
        }
        TimelineCommands::OutroHold {
            project,
            extra_hold_sec,
            fade_sec,
        } => {
            let (report, _) = mutate_and_save(&project, |p| {
                Ok(apply_outro_breathing_hold(p, extra_hold_sec, fade_sec)?)
            })?;
            emit(
                json_mode,
                &report,
                &format!(
                    "Outro breathing hold: applied={} +{:.2}s fade={:.2}s reason={}",
                    report.applied, report.hold_added_sec, report.fade_out_sec, report.reason
                ),
            )
        }
        TimelineCommands::CleanBoundaries { project, threshold } => {
            let (report, _) =
                mutate_and_save(&project, |p| Ok(clean_shot_boundaries(p, threshold)?))?;
            emit(
                json_mode,
                &report,
                &format!(
                    "Shot boundaries cleaned: {} -> {} | slipped={} portrait_recentered={}",
                    report.before_score_0_100,
                    report.after_score_0_100,
                    report.clips_slipped,
                    report.portrait_recentered
                ),
            )
        }
        TimelineCommands::MatchColor { project, strength } => {
            let (report, _) =
                mutate_and_save(&project, |p| Ok(match_shot_color_consistency(p, strength)?))?;
            emit(
                json_mode,
                &report,
                &format!(
                    "Color matched: {} -> {} | adjusted={} target_luma={:.1} target_sat={:.1}",
                    report.before_score_0_100,
                    report.after_score_0_100,
                    report.clips_adjusted,
                    report.target_luma,
                    report.target_saturation
                ),
            )
        }
        TimelineCommands::CleanBakedText { project, samples } => {
            let (report, _) =
                mutate_and_save(&project, |p| Ok(clean_baked_text_windows(p, samples)?))?;
            emit(
                json_mode,
                &report,
                &format!(
                    "Baked text cleaned: {} -> {} | cleaned={} portrait_recentered={}",
                    report.before_score_0_100,
                    report.after_score_0_100,
                    report.clips_cleaned,
                    report.portrait_recentered
                ),
            )
        }
        TimelineCommands::OptimizeEyetrace { project } => {
            let (report, _) = mutate_and_save(&project, |p| Ok(optimize_eyetrace_framing(p)?))?;
            emit(
                json_mode,
                &report,
                &format!(
                    "Eyetrace optimized: {} -> {} | optimized={} two_shots={} openings_cleared={}",
                    report.before_score_0_100,
                    report.after_score_0_100,
                    report.clips_optimized,
                    report.two_shots_reframed,
                    report.openings_cleared
                ),
            )
        }
        TimelineCommands::HealSubtitles { project } => {
            let (report, _) = mutate_and_save(&project, |p| Ok(heal_subtitle_hygiene(p)?))?;
            emit(
                json_mode,
                &report,
                &format!(
                    "Subtitles healed: {} -> {} | cleaned={} suppressed={} lifted={} scrim={}",
                    report.before_score_0_100,
                    report.after_score_0_100,
                    report.texts_cleaned,
                    report.duplicate_subs_suppressed,
                    report.narration_subs_lifted,
                    report.scrim_enabled
                ),
            )
        }
        TimelineCommands::CleanBlanks { project } => {
            let (report, _) = mutate_and_save(&project, |p| Ok(clean_blank_frames(p)?))?;
            emit(
                json_mode,
                &report,
                &format!(
                    "Blank frames cleaned: {} -> {} | trimmed={} relocated={} removed={}",
                    report.before_score_0_100,
                    report.after_score_0_100,
                    report.clips_trimmed,
                    report.clips_relocated,
                    report.clips_removed
                ),
            )
        }
        TimelineCommands::CleanSpeechCuts { project } => {
            let (report, _) = mutate_and_save(&project, |p| Ok(clean_speech_cuts(p)?))?;
            emit(
                json_mode,
                &report,
                &format!(
                    "Speech cuts cleaned: {} -> {} | heads={} tails={} outro={}",
                    report.before_score_0_100,
                    report.after_score_0_100,
                    report.heads_cleaned,
                    report.tails_cleaned,
                    report.outro_cleaned
                ),
            )
        }
        TimelineCommands::FixTitleFraming { project } => {
            let (report, _) = mutate_and_save(&project, |p| Ok(fix_title_framing(p)?))?;
            emit(
                json_mode,
                &report,
                &format!(
                    "Title framing fixed: {} -> {} | fixed={}",
                    report.before_score_0_100, report.after_score_0_100, report.clips_fixed
                ),
            )
        }
        TimelineCommands::CleanDialogueOverlaps { project } => {
            let (report, _) = mutate_and_save(&project, |p| Ok(clean_dialogue_overlaps(p)?))?;
            emit(
                json_mode,
                &report,
                &format!(
                    "Dialogue overlaps cleaned: {} -> {} | j={} l={}",
                    report.before_score_0_100,
                    report.after_score_0_100,
                    report.j_cuts_trimmed,
                    report.l_cuts_trimmed
                ),
            )
        }
        TimelineCommands::AddSplitScreen {
            project,
            left_source,
            right_source,
            left_in,
            right_in,
            at,
            duration,
            layout,
            border_width,
            border_color,
            left_label,
            right_label,
            accent_color,
        } => {
            let lay = match layout.to_ascii_lowercase().as_str() {
                "side-by-side" | "side_by_side" | "horizontal" => SplitScreenLayout::SideBySide,
                "top-bottom" | "top_bottom" | "vertical" => SplitScreenLayout::TopBottom,
                other => {
                    return Err(anyhow!(
                        "invalid split-screen layout '{other}' (expected side-by-side or top-bottom)"
                    ));
                }
            };
            let (ids, p) = mutate_and_save(&project, |p| {
                Ok(p.add_split_screen(
                    left_source,
                    right_source,
                    left_in,
                    right_in,
                    at,
                    duration,
                    lay,
                    border_width,
                    border_color,
                    left_label,
                    right_label,
                    accent_color,
                )?)
            })?;
            let payload = json!({ "added_ids": ids, "timeline": p.inspect() });
            emit(
                json_mode,
                &payload,
                &format!("Added split-screen ({} items)", ids.len()),
            )
        }
        TimelineCommands::AddBarChart {
            project,
            start,
            end,
            x,
            y,
            title,
            items,
            accent_color,
            theme,
        } => {
            let mut parsed = Vec::new();
            for chunk in items.split(';').map(str::trim).filter(|s| !s.is_empty()) {
                let parts: Vec<&str> = chunk.split(':').map(str::trim).collect();
                if parts.len() < 2 {
                    return Err(anyhow!(
                        "invalid bar chart item '{chunk}' (expected Label:Value[:ValueText[:#Hex]])"
                    ));
                }
                let val: f64 = parts[1]
                    .parse()
                    .with_context(|| format!("invalid bar chart value '{}'", parts[1]))?;
                let value_text = parts
                    .get(2)
                    .map(|s| s.to_string())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| format!("{val:.0}"));
                let color = parts
                    .get(3)
                    .map(|s| s.to_string())
                    .filter(|s| !s.is_empty());
                parsed.push(BarChartItem {
                    label: parts[0].to_string(),
                    value: val,
                    value_text,
                    color,
                });
            }
            let (id, p) = mutate_and_save(&project, |p| {
                Ok(p.add_vector_overlay(
                    start,
                    end,
                    x,
                    y,
                    VectorOverlayKind::BarChart {
                        title,
                        items: parsed,
                        accent_color,
                        theme: theme.into(),
                    },
                )?)
            })?;
            let payload = json!({ "added_id": id, "timeline": p.inspect() });
            emit(json_mode, &payload, &format!("Added bar chart {id}"))
        }
        TimelineCommands::AddCallout {
            project,
            start,
            end,
            x,
            y,
            target_x,
            target_y,
            label,
            sublabel,
            accent_color,
            theme,
        } => {
            let (id, p) = mutate_and_save(&project, |p| {
                Ok(p.add_vector_overlay(
                    start,
                    end,
                    x,
                    y,
                    VectorOverlayKind::CalloutPointer {
                        target_x,
                        target_y,
                        label,
                        sublabel,
                        accent_color,
                        theme: theme.into(),
                    },
                )?)
            })?;
            let payload = json!({ "added_id": id, "timeline": p.inspect() });
            emit(json_mode, &payload, &format!("Added callout pointer {id}"))
        }
        TimelineCommands::AddHighlightBox {
            project,
            start,
            end,
            box_x,
            box_y,
            box_w,
            box_h,
            label,
            accent_color,
        } => {
            let (id, p) = mutate_and_save(&project, |p| {
                Ok(p.add_vector_overlay(
                    start,
                    end,
                    box_x as f64,
                    box_y as f64,
                    VectorOverlayKind::HighlightBox {
                        box_x,
                        box_y,
                        box_w,
                        box_h,
                        label,
                        accent_color,
                    },
                )?)
            })?;
            let payload = json!({ "added_id": id, "timeline": p.inspect() });
            emit(json_mode, &payload, &format!("Added highlight box {id}"))
        }
        TimelineCommands::AddProgressTracker {
            project,
            start,
            end,
            total_duration,
            label,
            accent_color,
            top,
        } => {
            let (id, p) = mutate_and_save(&project, |p| {
                Ok(p.add_vector_overlay(
                    start,
                    end,
                    0.5,
                    if top { 0.02 } else { 0.98 },
                    VectorOverlayKind::ProgressTracker {
                        total_duration_sec: total_duration,
                        label,
                        accent_color,
                        position_top: top,
                    },
                )?)
            })?;
            let payload = json!({ "added_id": id, "timeline": p.inspect() });
            emit(json_mode, &payload, &format!("Added progress tracker {id}"))
        }
        TimelineCommands::AddHookCard {
            project,
            start,
            end,
            x,
            y,
            headline,
            subheadline,
            badge,
            accent_color,
        } => {
            let (id, p) = mutate_and_save(&project, |p| {
                Ok(p.add_vector_overlay(
                    start,
                    end,
                    x,
                    y,
                    VectorOverlayKind::HookTitleCard {
                        headline,
                        subheadline,
                        badge,
                        accent_color,
                    },
                )?)
            })?;
            let payload = json!({ "added_id": id, "timeline": p.inspect() });
            emit(json_mode, &payload, &format!("Added hook title card {id}"))
        }
        TimelineCommands::AddLocationStamp {
            project,
            start,
            end,
            x,
            y,
            location,
            detail,
            coords_or_time,
            accent_color,
        } => {
            let (id, p) = mutate_and_save(&project, |p| {
                Ok(p.add_vector_overlay(
                    start,
                    end,
                    x,
                    y,
                    VectorOverlayKind::LocationStamp {
                        location,
                        detail,
                        coords_or_time,
                        accent_color,
                    },
                )?)
            })?;
            let payload = json!({ "added_id": id, "timeline": p.inspect() });
            emit(json_mode, &payload, &format!("Added location stamp {id}"))
        }
        TimelineCommands::SetAudioVisualizer {
            project,
            style,
            x,
            y,
            width,
            height,
            color,
            opacity,
        } => {
            let cfg = match style.to_ascii_lowercase().as_str() {
                "none" | "off" | "clear" => None,
                "waveform" | "wave" => Some(AudioVisualizerConfig {
                    style: AudioVisualizerStyle::Waveform,
                    x_ratio: x,
                    y_ratio: y,
                    width_ratio: width,
                    height_ratio: height,
                    color,
                    opacity,
                }),
                "spectrum-bars" | "spectrum_bars" | "bars" | "spectrum" => {
                    Some(AudioVisualizerConfig {
                        style: AudioVisualizerStyle::SpectrumBars,
                        x_ratio: x,
                        y_ratio: y,
                        width_ratio: width,
                        height_ratio: height,
                        color,
                        opacity,
                    })
                }
                other => {
                    return Err(anyhow!(
                        "invalid audio visualizer style '{other}' (expected waveform, spectrum-bars, or none)"
                    ));
                }
            };
            let (_, p) = mutate_and_save(&project, |p| {
                p.audio_visualizer = cfg;
                Ok(())
            })?;
            let payload = json!({
                "audio_visualizer": p.audio_visualizer,
                "timeline": p.inspect()
            });
            emit(
                json_mode,
                &payload,
                &format!(
                    "Set audio visualizer ({})",
                    if p.audio_visualizer.is_some() {
                        "enabled"
                    } else {
                        "cleared"
                    }
                ),
            )
        }
        TimelineCommands::AddMarker(args) => {
            let AddMarkerArgs {
                project,
                at,
                label,
                author,
                color,
                note,
            } = *args;
            let (id, p) = mutate_and_save(&project, |p| {
                Ok(p.add_marker(at, label, color, author, note)?)
            })?;
            let payload = json!({ "added_id": id, "timeline": p.inspect() });
            emit(
                json_mode,
                &payload,
                &format!("Added marker {id} at {at:.2}s"),
            )
        }
        TimelineCommands::SetLut {
            project,
            path,
            intensity,
        } => {
            let cfg = path.map(|lut_path| LutConfig {
                path: lut_path,
                intensity,
            });
            let (_, p) = mutate_and_save(&project, |p| Ok(p.set_lut(cfg)?))?;
            let payload = json!({ "timeline": p.inspect() });
            emit(json_mode, &payload, "Updated LUT configuration")
        }
        TimelineCommands::SetCinema(args) => {
            let SetCinemaArgs {
                project,
                look,
                letterbox,
                vignette,
                grain,
                clear,
            } = *args;
            let cfg = if clear {
                None
            } else {
                Some(CinemaStyleConfig {
                    look: look.into(),
                    letterbox_ratio: letterbox,
                    vignette_strength: vignette,
                    film_grain: grain,
                })
            };
            let (_, p) = mutate_and_save(&project, |p| Ok(p.set_cinema(cfg)?))?;
            let payload = json!({ "timeline": p.inspect() });
            emit(json_mode, &payload, "Updated cinema style configuration")
        }
        TimelineCommands::Remove { project, id } => {
            let (removed, p) = mutate_and_save(&project, |p| Ok(p.remove_by_id(&id)?))?;
            let payload = json!({ "removed": removed, "timeline": p.inspect() });
            emit(
                json_mode,
                &payload,
                &if removed {
                    format!("Removed {id}")
                } else {
                    format!("Item {id} not found")
                },
            )
        }
        TimelineCommands::Undo { project } => {
            let (p, st) = with_project_lock(&project, || {
                let p = undo(&project)?;
                let st = touch_preview_state(&project, "cli")?;
                Ok((p, st))
            })?;
            if let Some(ref url) = st.ui_control_url {
                send_ui_notify(url);
            }
            let insp = p.inspect();
            emit(json_mode, &insp, "Undid last timeline mutation")
        }
        TimelineCommands::Redo { project } => {
            let (p, st) = with_project_lock(&project, || {
                let p = redo(&project)?;
                let st = touch_preview_state(&project, "cli")?;
                Ok((p, st))
            })?;
            if let Some(ref url) = st.ui_control_url {
                send_ui_notify(url);
            }
            let insp = p.inspect();
            emit(json_mode, &insp, "Redid timeline mutation")
        }
        TimelineCommands::Validate { project } => {
            let p = load_project(&project)?;
            let issues = validate_project(&p);
            let msg = if issues.is_empty() {
                "No issues found".to_string()
            } else {
                format!("Found {} issue(s)", issues.len())
            };
            emit(json_mode, &issues, &msg)
        }
        _ => unreachable!(),
    }
}

#[inline(never)]
fn handle_tl_macro(json_mode: bool, args: MacroArgs) -> Result<()> {
    let MacroArgs {
        project,
        name,
        at,
        start,
        end,
        duration,
        sfx,
        hit_point,
        text,
        sender,
        time_label,
        avatar_initials,
        unread,
        character,
        role,
        lut,
        theme,
        align,
        accent_color,
    } = args;
    let macro_name = name.as_str();
    let params = MacroParams {
        at_sec: at,
        start_sec: start,
        end_sec: end,
        duration_sec: duration,
        sfx_source: sfx,
        hit_point_sec: hit_point,
        text,
        sender,
        time_label,
        avatar_initials,
        unread_count: unread,
        theme: theme.map(Into::into),
        character_name: character,
        role_title: role,
        accent_color,
        align: align.map(Into::into),
        lut_path: lut,
    };
    let (res, p) = mutate_and_save(&project, |p| Ok(apply_macro(p, macro_name, &params)?))?;
    let payload = json!({
        "macro_name": res.macro_name,
        "created_ids": res.created_ids,
        "timeline": p.inspect()
    });
    emit(
        json_mode,
        &payload,
        &format!(
            "Applied macro {} (created {} item(s))",
            res.macro_name,
            res.created_ids.len()
        ),
    )
}

#[inline(never)]
fn handle_tl_add_audio_bed(json_mode: bool, args: AddAudioBedArgs) -> Result<()> {
    let AddAudioBedArgs {
        project,
        source,
        kind,
        source_in,
        start,
        end,
        volume_db,
        loop_audio,
        fade_in,
        fade_out,
        voice_polish,
    } = args;
    let params = AudioBedParams {
        source,
        kind: kind.into(),
        source_in_sec: source_in,
        start_sec: start,
        end_sec: end,
        volume_db,
        loop_audio,
        fade_in_sec: fade_in,
        fade_out_sec: fade_out,
        voice_polish,
        ..Default::default()
    };
    let (id, p) = mutate_and_save(&project, |p| Ok(p.add_audio_bed(params)?))?;
    let payload = json!({ "added_id": id, "timeline": p.inspect() });
    emit(json_mode, &payload, &format!("Added audio bed {id}"))
}

#[inline(never)]
fn handle_voice(json_mode: bool, action: VoiceCommands) -> Result<()> {
    match action {
        VoiceCommands::Synth(args) => {
            let VoiceSynthArgs {
                text,
                text_file,
                voice,
                rate,
                pitch,
                out_wav,
                out_vtt,
                no_fallback,
            } = *args;
            let body = match (text, text_file) {
                (Some(s), _) => s,
                (None, Some(path)) => fs::read_to_string(&path)
                    .with_context(|| format!("failed to read text file {}", path.display()))?,
                (None, None) => {
                    return Err(anyhow!("provide either --text <str> or --text-file <path>"));
                }
            };
            let res = synthesize_voiceover(&VoiceSynthOptions {
                text: body,
                voice,
                rate,
                pitch,
                out_wav,
                out_vtt,
                allow_offline_fallback: !no_fallback,
            })?;
            emit(
                json_mode,
                &res,
                &format!(
                    "Synthesized {:.2}s voiceover ({}) -> {}",
                    res.duration_sec, res.backend, res.wav_path
                ),
            )
        }
    }
}

#[inline(never)]
fn handle_tl_add_vector(json_mode: bool, args: AddVectorArgs) -> Result<()> {
    let AddVectorArgs {
        project,
        kind,
        start,
        end,
        x,
        y,
        sender,
        message,
        time_label,
        avatar_initials,
        unread,
        theme,
        character,
        role,
        accent_color,
        align,
        text,
        preset,
        font_size,
        position,
        title,
        subtitle,
        heading,
        body,
        badge,
        value,
        label,
        chapters,
        active_index,
        left_label,
        right_label,
        quote,
        author,
    } = args;
    let vec_kind = match kind {
        CliVectorKind::WechatPopup => {
            let sender = sender
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| anyhow!("--sender is required for wechat-popup"))?;
            let message = message
                .or(text)
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| anyhow!("--message (or --text) is required for wechat-popup"))?;
            VectorOverlayKind::WeChatPopup {
                sender,
                message,
                time_label,
                avatar_initials,
                theme: theme.into(),
                unread_count: unread,
            }
        }
        CliVectorKind::CharacterNameplate => {
            let character_name = character
                .or(text)
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| anyhow!("--character is required for character-nameplate"))?;
            VectorOverlayKind::CharacterNameplate {
                character_name,
                role_title: role.unwrap_or_default(),
                accent_color,
                align: align.into(),
            }
        }
        CliVectorKind::FancyCaption => {
            let text = text
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| anyhow!("--text is required for fancy-caption"))?;
            VectorOverlayKind::FancyCaption {
                text,
                preset: preset.into(),
                font_size,
                position: position.into(),
            }
        }
        CliVectorKind::LowerThird => {
            let title = title
                .or(character)
                .or(text)
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| anyhow!("--title is required for lower-third"))?;
            VectorOverlayKind::LowerThird {
                title,
                subtitle: subtitle.or(role).unwrap_or_default(),
                accent_color,
                align: align.into(),
            }
        }
        CliVectorKind::InfoCard => {
            let heading = heading
                .or(title)
                .or(text)
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| anyhow!("--heading is required for info-card"))?;
            VectorOverlayKind::InfoCard {
                heading,
                body: body.or(message).unwrap_or_default(),
                badge,
                accent_color,
            }
        }
        CliVectorKind::StatCallout => {
            let value = value
                .or(text)
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| anyhow!("--value is required for stat-callout"))?;
            VectorOverlayKind::StatCallout {
                value,
                label: label.or(subtitle).unwrap_or_default(),
                accent_color,
            }
        }
        CliVectorKind::ChapterBar => {
            let items = parse_chapter_list(&chapters.unwrap_or_default());
            if items.is_empty() {
                return Err(anyhow!("--chapters \"A,B,C\" is required for chapter-bar"));
            }
            VectorOverlayKind::ChapterBar {
                chapters: items,
                active_index,
                accent_color,
                theme: theme.into(),
            }
        }
        CliVectorKind::CompareLabel => VectorOverlayKind::CompareLabel {
            left_label: left_label.unwrap_or_else(|| "BEFORE".to_string()),
            right_label: right_label.unwrap_or_else(|| "AFTER".to_string()),
            accent_color,
            theme: theme.into(),
        },
        CliVectorKind::QuoteCard => {
            let q = quote
                .or(text)
                .or(message)
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| anyhow!("--quote is required for quote-card"))?;
            VectorOverlayKind::QuoteCard {
                quote: q,
                author: author.or(character).unwrap_or_default(),
                badge,
                accent_color,
                theme: theme.into(),
            }
        }
    };
    let (id, p) = mutate_and_save(&project, |p| {
        Ok(p.add_vector_overlay(start, end, x, y, vec_kind)?)
    })?;
    let payload = json!({ "added_id": id, "timeline": p.inspect() });
    emit(json_mode, &payload, &format!("Added vector overlay {id}"))
}

#[inline(never)]
fn handle_asset(json_mode: bool, action: AssetCommands) -> Result<()> {
    match action {
        AssetCommands::SynthStarter { dir } => {
            let files = synthesize_starter_sfx(&dir)?;
            let paths: Vec<String> = files
                .iter()
                .map(|p| p.to_string_lossy().to_string())
                .collect();
            let payload = json!({ "created": paths });
            emit(
                json_mode,
                &payload,
                &format!("Synthesized {} starter CC0 SFX files", paths.len()),
            )
        }
        AssetCommands::SynthCinema { dir } => {
            let files = synthesize_cinema_sfx(&dir)?;
            let paths: Vec<String> = files
                .iter()
                .map(|p| p.to_string_lossy().to_string())
                .collect();
            let payload = json!({ "created": paths });
            emit(
                json_mode,
                &payload,
                &format!("Synthesized {} cinema CC0 SFX files", paths.len()),
            )
        }
        AssetCommands::SynthLuts { dir } => {
            let files = synthesize_cinema_luts(&dir)?;
            let paths: Vec<String> = files
                .iter()
                .map(|p| p.to_string_lossy().to_string())
                .collect();
            let payload = json!({ "created": paths });
            emit(
                json_mode,
                &payload,
                &format!("Synthesized {} CC0 procedural 3D LUT files", paths.len()),
            )
        }
        AssetCommands::FetchCc0Starter { dir, catalog } => {
            let report = fetch_bigsoundbank_cc0_starter(&dir, catalog.as_deref())?;
            let msg = format!(
                "Fetched {} real BigSoundBank CC0 SFX into {} (errors={})",
                report.downloaded.len(),
                report.out_dir,
                report.errors.len()
            );
            emit(json_mode, &report, &msg)
        }
        AssetCommands::Analyze { wav } => {
            let a = analyze_wav(&wav)?;
            let msg = format!(
                "{} | dur={:.3}s peak={:.1}dBFS rms={:.1}dBFS trim=[{:.3},{:.3}] hit={:.3}s",
                wav.display(),
                a.duration_sec,
                a.peak_dbfs,
                a.rms_dbfs,
                a.trim_start_sec,
                a.trim_end_sec,
                a.hit_point_sec
            );
            emit(json_mode, &a, &msg)
        }
        AssetCommands::SplitVariations(args) => handle_asset_split(json_mode, *args),
        AssetCommands::Import {
            dir,
            catalog,
            pack_id,
            license,
            tier,
        } => {
            let mut cat = AssetCatalog::load(&catalog)?;
            let count = cat.import_directory(&dir, &pack_id, license.into(), tier.into())?;
            cat.save(&catalog)?;
            let payload = json!({
                "imported": count,
                "total_entries": cat.entries.len(),
                "catalog": catalog.to_string_lossy()
            });
            emit(
                json_mode,
                &payload,
                &format!("Imported {count} asset(s) into {}", catalog.display()),
            )
        }
        AssetCommands::Search(args) => {
            let AssetSearchArgs {
                catalog,
                query,
                asset_type,
                tier,
                redistribute_only,
                ai_train_only,
                max_duration,
                limit,
            } = *args;
            let cat = AssetCatalog::load(&catalog)?;
            let matches = cat.search(&AssetQuery {
                query,
                asset_type: asset_type.map(Into::into),
                tier: tier.map(Into::into),
                redistribute_only,
                ai_train_only,
                max_duration_sec: max_duration,
                limit,
            });
            emit(
                json_mode,
                &matches,
                &format!("Matched {} asset(s)", matches.len()),
            )
        }
    }
}

#[inline(never)]
fn handle_asset_split(json_mode: bool, args: SplitVariationsArgs) -> Result<()> {
    let SplitVariationsArgs {
        audio,
        out_dir,
        prefix,
        target_lufs,
        silence_db,
        min_silence,
        min_hit_dur,
    } = args;
    let resolved_prefix = prefix.unwrap_or_else(|| {
        audio
            .file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("variation")
            .to_string()
    });
    let out_dir_str = out_dir.display().to_string();
    let opts = SplitVariationsOptions {
        out_dir,
        prefix: resolved_prefix,
        target_lufs,
        silence_db,
        min_silence_sec: min_silence,
        min_hit_dur_sec: min_hit_dur,
        ..Default::default()
    };
    let is_wav = audio
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("wav"));

    let mut _temp_dir: Option<TempDir> = None;
    let wav_path = if is_wav {
        audio.clone()
    } else {
        let td = TempDir::new()?;
        let converted = td.path().join("converted_input.wav");
        convert_audio_to_wav(&audio, &converted)?;
        _temp_dir = Some(td);
        converted
    };

    let mut result = split_audio_variations(&wav_path, &opts)?;
    result.source_path = audio;
    let msg = format!(
        "Split {} variation(s) into {}",
        result.variations.len(),
        out_dir_str
    );
    emit(json_mode, &result, &msg)
}

#[inline(never)]
fn handle_pack(json_mode: bool, action: PackCommands) -> Result<()> {
    match action {
        PackCommands::Install {
            source,
            dest,
            catalog,
            tier,
        } => {
            let res = install_pack_from_source(&source, &dest, catalog.as_deref(), tier.into())?;
            let msg = format!(
                "Installed pack '{}' ({} v{}, license={:?}) with {} asset(s) to {}",
                res.pack_id,
                res.pack_name,
                res.version,
                res.license,
                res.imported_count,
                res.install_dir.display()
            );
            emit(json_mode, &res, &msg)
        }
    }
}

#[inline(never)]
fn handle_asr(json_mode: bool, action: AsrCommands) -> Result<()> {
    match action {
        AsrCommands::DownloadModel { model, dest_dir } => {
            let path = download_whisper_model(&model, dest_dir.as_deref())?;
            let payload = json!({
                "model": model,
                "path": path.to_string_lossy()
            });
            emit(
                json_mode,
                &payload,
                &format!("Whisper model ready at {}", path.display()),
            )
        }
        AsrCommands::Transcribe(args) => handle_asr_transcribe(json_mode, *args),
    }
}

#[inline(never)]
fn handle_asr_transcribe(json_mode: bool, args: AsrTranscribeArgs) -> Result<()> {
    let AsrTranscribeArgs {
        media,
        backend,
        endpoint,
        api_key,
        model,
        language,
        prompt,
        cli_bin,
        transcript,
        out,
        apply_to,
        style,
        position,
    } = args;
    let opts = AsrOptions {
        language,
        model,
        prompt,
        endpoint_url: endpoint,
        api_key,
        cli_bin,
        transcript_path: transcript,
        word_timestamps: true,
        max_len: None,
    };
    let asr_backend: Box<dyn AsrBackend> = match backend {
        CliAsrBackend::Mock => Box::new(MockAsrBackend::new()),
        CliAsrBackend::OpenaiHttp => Box::new(OpenAiWhisperHttpBackend::new()),
        CliAsrBackend::WhisperCli => Box::new(WhisperCliBackend::new()),
        CliAsrBackend::FfmpegWhisper => {
            let model_ref = opts.model.as_deref().unwrap_or("auto");
            let model_path = resolve_whisper_model_path(model_ref);
            Box::new(FfmpegWhisperBackend::new(model_path, true))
        }
        CliAsrBackend::Import => Box::new(TranscriptImportBackend::new()),
    };

    let result = transcribe_media(&media, asr_backend.as_ref(), &opts)?;
    if let Some(out_path) = &out {
        if let Some(parent) = out_path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }
        fs::write(out_path, serde_json::to_string_pretty(&result)?)?;
    }

    let mut payload = serde_json::to_value(&result)?;
    if let Some(project_path) = &apply_to {
        let (applied_ids, p) = mutate_and_save(project_path, |p| {
            Ok(apply_transcript_to_project(
                p,
                &result,
                style.into(),
                position.into(),
            )?)
        })?;
        if let Some(obj) = payload.as_object_mut() {
            obj.insert(
                "applied_subtitle_ids".to_string(),
                serde_json::to_value(applied_ids)?,
            );
            obj.insert("timeline".to_string(), serde_json::to_value(p.inspect())?);
        }
    }

    let msg = format!(
        "Transcribed {} segment(s) via '{}' ({:.2}s)",
        result.segments.len(),
        result.backend,
        result.duration_sec
    );
    emit(json_mode, &payload, &msg)
}

#[inline(never)]
fn handle_auto_cut(json_mode: bool, action: AutoCutCommands) -> Result<()> {
    match action {
        AutoCutCommands::Silence(args) => {
            let AutoCutSilenceArgs {
                media,
                noise_db,
                min_silence,
                padding,
                apply_to,
                volume,
                mute,
                fit_mode,
            } = *args;
            let report = detect_silence_gaps(&media, noise_db, min_silence, padding)?;
            let mut payload = serde_json::to_value(&report)?;
            if let Some(project_path) = &apply_to {
                let (added_ids, p) = mutate_and_save(project_path, |p| {
                    Ok(auto_cut_into_project(
                        p,
                        &media,
                        AutoCutMode::Silence,
                        noise_db,
                        min_silence,
                        padding,
                        0.30,
                        volume,
                        mute,
                        fit_mode.into(),
                    )?)
                })?;
                if let Some(obj) = payload.as_object_mut() {
                    obj.insert("added_ids".to_string(), serde_json::to_value(added_ids)?);
                    obj.insert("timeline".to_string(), serde_json::to_value(p.inspect())?);
                }
            }
            let msg = format!(
                "Detected {} silence span(s) -> {} speech segment(s)",
                report.silent_spans.len(),
                report.speech_segments.len()
            );
            emit(json_mode, &payload, &msg)
        }
        AutoCutCommands::Scenes(args) => {
            let AutoCutScenesArgs {
                media,
                threshold,
                apply_to,
                volume,
                mute,
                fit_mode,
            } = *args;
            let report = detect_scene_cuts(&media, threshold)?;
            let mut payload = serde_json::to_value(&report)?;
            if let Some(project_path) = &apply_to {
                let (added_ids, p) = mutate_and_save(project_path, |p| {
                    Ok(auto_cut_into_project(
                        p,
                        &media,
                        AutoCutMode::Scenes,
                        -35.0,
                        0.35,
                        0.08,
                        threshold,
                        volume,
                        mute,
                        fit_mode.into(),
                    )?)
                })?;
                if let Some(obj) = payload.as_object_mut() {
                    obj.insert("added_ids".to_string(), serde_json::to_value(added_ids)?);
                    obj.insert("timeline".to_string(), serde_json::to_value(p.inspect())?);
                }
            }
            let msg = format!(
                "Detected {} scene cut(s) -> {} segment(s)",
                report.cuts_sec.len(),
                report.segments.len()
            );
            emit(json_mode, &payload, &msg)
        }
    }
}

#[inline(never)]
fn handle_preview(json_mode: bool, action: PreviewCommands) -> Result<()> {
    match action {
        PreviewCommands::ContactSheet(args) => {
            let ContactSheetArgs {
                media,
                out,
                start,
                end,
                cols,
                rows,
                width,
                no_timestamps,
            } = *args;
            let res = generate_contact_sheet(
                &media,
                &out,
                &ContactSheetOptions {
                    start_sec: start,
                    end_sec: end,
                    cols,
                    rows,
                    tile_width: width,
                    show_timestamps: !no_timestamps,
                },
            )?;
            emit(
                json_mode,
                &res,
                &format!(
                    "Wrote {}x{} contact sheet to {}",
                    res.cols, res.rows, res.output_path
                ),
            )
        }
        PreviewCommands::State { project } => {
            let p = load_project(&project)?;
            let state = load_or_init_preview_state(&project, p.canvas.fps)?;
            let mut payload = serde_json::to_value(&state)?;
            if let Some(obj) = payload.as_object_mut() {
                obj.insert("markers".to_string(), serde_json::to_value(&p.markers)?);
                obj.insert(
                    "total_duration_sec".to_string(),
                    json!(p.total_duration_sec()),
                );
            }
            let msg = format!(
                "Preview rev={} frame={} ({:.3}s @ {}fps) updated_by={} markers={}",
                state.revision,
                state.playhead_frame,
                state.playhead_sec,
                state.fps,
                state.last_updated_by,
                p.markers.len()
            );
            emit(json_mode, &payload, &msg)
        }
        PreviewCommands::Seek {
            project,
            frame,
            time,
        } => {
            if frame.is_none() && time.is_none() {
                return Err(anyhow!("preview seek requires --frame or --time"));
            }
            if let Some(t) = time
                && (!t.is_finite() || t < 0.0)
            {
                return Err(anyhow!("--time must be finite and non-negative"));
            }
            let state = with_project_lock(&project, || {
                let p = load_project(&project)?;
                let proj_fps = if p.canvas.fps > 0.0 {
                    p.canvas.fps
                } else {
                    30.0
                };
                mutate_preview_state_locked(&project, "cli", |state| {
                    let fps = if state.fps > 0.0 { state.fps } else { proj_fps };
                    state.fps = fps;

                    if let Some(f) = frame {
                        state.playhead_frame = f;
                        state.playhead_sec = (f as f64) / fps;
                    } else if let Some(t) = time {
                        state.playhead_sec = t.max(0.0);
                        state.playhead_frame = (state.playhead_sec * fps).round().max(0.0) as u64;
                    }
                    Ok(())
                })
            })?;
            if let Some(ref url) = state.ui_control_url {
                send_ui_notify(url);
            }
            let msg = format!(
                "Seeked preview to frame {} ({:.3}s), rev={}",
                state.playhead_frame, state.playhead_sec, state.revision
            );
            emit(json_mode, &state, &msg)
        }
        PreviewCommands::Ui { project } => {
            kumocut_ui::launch_preview_window(&project)?;
            Ok(())
        }
    }
}

#[inline(never)]
fn handle_audit(json_mode: bool, action: AuditCommands) -> Result<()> {
    match action {
        AuditCommands::Audio {
            media,
            silence_db,
            min_silence,
        } => {
            let report = audit_audio(&media, silence_db, min_silence)?;
            let msg = format!(
                "{} | mean={:?}dB max={:?}dB clip={} quiet={} silences={}",
                report.path,
                report.mean_volume_db,
                report.max_volume_db,
                report.clipping_warning,
                report.too_quiet_warning,
                report.silent_spans.len()
            );
            emit(json_mode, &report, &msg)
        }
        AuditCommands::Beats {
            media,
            window,
            top,
            min_spacing,
        } => {
            let report = analyze_audio_energy_with_spacing(&media, window, top, min_spacing)?;
            let msg = format!(
                "{} | dur={:.2}s mean_rms={:.2}dB rec_gain={:+.2}dB climax={:.2}s bpm={:?} onsets={} grid={} peaks={:?}",
                report.path,
                report.duration_sec,
                report.mean_rms_db,
                report.recommended_bgm_gain_db,
                report.climax_sec,
                report.bpm,
                report.onsets_sec.len(),
                report.beat_grid_sec.len(),
                report.peaks_sec
            );
            emit(json_mode, &report, &msg)
        }
        AuditCommands::Cut { project, video } => {
            let proj = load_project(&project)?;
            let report = audit_cut_continuity(&proj, video.as_deref())?;
            let jump_warns = report.cut_jumps.iter().filter(|j| j.warning).count();
            let msg = format!(
                "{} | cuts={} jump_warnings={} pacing_warnings={} subtitle_warnings={} probe_warnings={} audio={:?}",
                project.display(),
                report.cut_jumps.len(),
                jump_warns,
                report.pacing_warnings.len(),
                report.subtitle_warnings.len(),
                report.probe_warnings.len(),
                report
                    .audio
                    .as_ref()
                    .map(|a| (a.clipping_warning, a.too_quiet_warning))
            );
            emit(json_mode, &report, &msg)
        }
        AuditCommands::Gate {
            project,
            video,
            max_warnings,
        } => {
            let proj = load_project(&project)?;
            let report = evaluate_quality_gate(&proj, video.as_deref(), max_warnings)?;
            let msg = format!(
                "{} | gate={} score={}/100 errors={} warnings={}/{}",
                project.display(),
                if report.passed { "PASS" } else { "FAIL" },
                report.score_0_100,
                report.error_count,
                report.warning_count,
                report.max_warnings
            );
            emit(json_mode, &report, &msg)
        }
        AuditCommands::Fix {
            project,
            apply_grade,
        } => {
            let (report, _) = mutate_and_save(&project, |p| {
                auto_fix_quality_gate(p, apply_grade).map_err(|e| anyhow!(e))
            })?;
            let msg = format!(
                "{} | gate fix {}->{} (warnings {}->{}) passed={} fixes={}",
                project.display(),
                report.before_score,
                report.after_score,
                report.before_warnings,
                report.after_warnings,
                report.passed_after,
                report.fixes_applied.len()
            );
            emit(json_mode, &report, &msg)
        }
        AuditCommands::Readability {
            project,
            max_samples,
        } => {
            let proj = load_project(&project)?;
            let report = audit_subtitle_readability(&proj, max_samples)?;
            let msg = format!(
                "{} | readability sampled={} bright={} high_glare={} max_luma={:.1} scrim={} safe_zone_warnings={}",
                project.display(),
                report.sampled_count,
                report.bright_count,
                report.high_glare_count,
                report.max_roi_luma,
                report.recommended_scrim,
                report.vertical_safe_zone_warnings.len()
            );
            emit(json_mode, &report, &msg)
        }
        AuditCommands::Pacing { project, max_hold } => {
            let proj = load_project(&project)?;
            let report = audit_retention_pacing(&proj, max_hold);
            let msg = format!(
                "{} | pacing score={}/100 hook={} asl={:.2}s cpm={:.1} risks={} dyn={:.0}% sfx={:.0}% jl={:.0}%",
                project.display(),
                report.retention_score_0_100,
                report.hook_ready,
                report.avg_shot_len_sec,
                report.cuts_per_min,
                report.drop_off_risks.len(),
                report.dynamic_clip_ratio * 100.0,
                report.sfx_coverage_ratio * 100.0,
                report.jl_cut_ratio * 100.0
            );
            emit(json_mode, &report, &msg)
        }
        AuditCommands::Mix {
            project,
            video,
            genre,
        } => {
            let proj = load_project(&project)?;
            let parsed_genre = match genre.as_deref() {
                Some(g) => Some(g.parse::<DirectorGenre>().map_err(|e| anyhow!(e))?),
                None => None,
            };
            let report = audit_audio_mix_balance(&proj, video.as_deref(), parsed_genre)?;
            let msg = format!(
                "{} | mix score={}/100 target={:.1}LUFS bgm_ducked={} orig_ducked={} lufs={:?} tp={:?} warnings={}",
                project.display(),
                report.mix_score_0_100,
                report.target_lufs,
                report.bgm_ducked,
                report.original_audio_ducked,
                report.integrated_lufs,
                report.true_peak_dbtp,
                report.warnings.len()
            );
            emit(json_mode, &report, &msg)
        }
        AuditCommands::PublishReady {
            project,
            video,
            genre,
        } => {
            let proj = load_project(&project)?;
            let parsed_genre = match genre.as_deref() {
                Some(g) => Some(g.parse::<DirectorGenre>().map_err(|e| anyhow!(e))?),
                None => None,
            };
            let report = audit_publish_readiness(&proj, video.as_deref(), parsed_genre)?;
            let msg = format!(
                "{} | GRADE {} ({}/100, publish_ready={}) | gate={} pacing={} mix={} read={} lufs={:?} tp={:?}",
                project.display(),
                report.grade,
                report.overall_score_0_100,
                report.publish_ready,
                report.gate_score_0_100,
                report.pacing_score_0_100,
                report.mix_score_0_100,
                report.readability_score_0_100,
                report.integrated_lufs,
                report.true_peak_dbtp
            );
            emit(json_mode, &report, &msg)
        }
        AuditCommands::Story { project, media } => {
            let proj = load_project(&project)?;
            let report = audit_story_coherence(&proj, &media);
            emit(
                json_mode,
                &report,
                &format!(
                    "Story coherence: score={}/100 matched={}/{} unused={} mismatches={}",
                    report.story_score_0_100,
                    report.matched_clauses,
                    report.clauses_with_visual_cue,
                    report.unused_candidate_sources.len(),
                    report.mismatches.len()
                ),
            )
        }
        AuditCommands::Overlays { project } => {
            let proj = load_project(&project)?;
            let report = audit_visual_overlays(&proj);
            emit(
                json_mode,
                &report,
                &format!(
                    "Visual overlays audit: score={}/100 total={} cross_cut={} chapter_drift={} oob={} max_simul={}",
                    report.overlay_score_0_100,
                    report.overlays_total,
                    report.cross_cut_cards,
                    report.chapter_cut_drifts,
                    report.out_of_bounds_count,
                    report.max_simultaneous_editorial_cards
                ),
            )
        }
        AuditCommands::AudioContinuity { project } => {
            let proj = load_project(&project)?;
            let report = audit_audio_continuity(&proj);
            emit(
                json_mode,
                &report,
                &format!(
                    "Audio continuity audit: score={}/100 gain_jumps={} bgm_fades={} vo_overlaps={}",
                    report.continuity_score_0_100,
                    report.clip_gain_jumps,
                    report.bgm_fade_issues,
                    report.vo_overlaps
                ),
            )
        }
        AuditCommands::Framing { project } => {
            let proj = load_project(&project)?;
            let report = audit_clip_framing(&proj)?;
            emit(
                json_mode,
                &report,
                &format!(
                    "Framing audit: score={}/100 edge_intrusions={} weak_closing={} off_center_9x16={}",
                    report.framing_score_0_100,
                    report.edge_intrusion_count,
                    report.weak_closing_shot,
                    report.off_center_portrait_count
                ),
            )
        }
        AuditCommands::Transitions { project } => {
            let proj = load_project(&project)?;
            let report = audit_transition_harmony(&proj)?;
            emit(
                json_mode,
                &report,
                &format!(
                    "Transition harmony audit: score={}/100 clashes={} duration_issues={} crowded={}",
                    report.harmony_score_0_100,
                    report.color_clash_count,
                    report.duration_issues,
                    report.crowded_pairs
                ),
            )
        }
        AuditCommands::VisualPacing { project } => {
            let proj = load_project(&project)?;
            let report = audit_visual_pacing(&proj)?;
            emit(
                json_mode,
                &report,
                &format!(
                    "Visual pacing audit: score={}/100 jump_cuts={} flash_clips={} abrupt_outro={}",
                    report.visual_pacing_score_0_100,
                    report.jump_cut_count,
                    report.flash_clip_count,
                    report.abrupt_outro
                ),
            )
        }
        AuditCommands::ShotBoundaries { project, threshold } => {
            let proj = load_project(&project)?;
            let report = audit_shot_boundaries(&proj, threshold)?;
            emit(
                json_mode,
                &report,
                &format!(
                    "Shot boundaries audit: score={}/100 flash_heads={} flash_tails={} internal_cuts={}",
                    report.boundary_score_0_100,
                    report.flash_head_count,
                    report.flash_tail_count,
                    report.internal_cuts_total
                ),
            )
        }
        AuditCommands::Color { project } => {
            let proj = load_project(&project)?;
            let report = audit_color_consistency(&proj)?;
            emit(
                json_mode,
                &report,
                &format!(
                    "Color consistency audit: score={}/100 exposure_outliers={} sat_clashes={} ungraded_mc={}",
                    report.color_score_0_100,
                    report.exposure_outliers,
                    report.saturation_clashes,
                    report.ungraded_multi_camera
                ),
            )
        }
        AuditCommands::BakedText { project, samples } => {
            let proj = load_project(&project)?;
            let report = audit_baked_text_collisions(&proj, samples)?;
            emit(
                json_mode,
                &report,
                &format!(
                    "Baked text audit: score={}/100 baked_clips={} overlay_collisions={} checked={}",
                    report.baked_text_score_0_100,
                    report.baked_text_clips,
                    report.overlay_collisions,
                    report.clips_checked
                ),
            )
        }
        AuditCommands::Eyetrace { project } => {
            let proj = load_project(&project)?;
            let report = audit_eyetrace_framing(&proj)?;
            emit(
                json_mode,
                &report,
                &format!(
                    "Eyetrace audit: score={}/100 face_edge={} opening_blocks={} whiplash={}",
                    report.eyetrace_score_0_100,
                    report.face_edge_clips,
                    report.opening_foreground_blocks,
                    report.eyetrace_jumps
                ),
            )
        }
        AuditCommands::SubtitleHygiene { project } => {
            let proj = load_project(&project)?;
            let report = audit_subtitle_hygiene(&proj)?;
            emit(
                json_mode,
                &report,
                &format!(
                    "Subtitle hygiene: score={}/100 asr_noise={} double_subs={} unscrimmed_glare={}",
                    report.hygiene_score_0_100,
                    report.asr_noise_count,
                    report.double_subtitle_count,
                    report.unscrimmed_glare_count
                ),
            )
        }
        AuditCommands::BlankFrames { project } => {
            let proj = load_project(&project)?;
            let report = audit_blank_frames(&proj)?;
            emit(
                json_mode,
                &report,
                &format!(
                    "Blank frames audit: score={}/100 dead_black={} leaders={} tails={}",
                    report.blank_frame_score_0_100,
                    report.dead_black_clips,
                    report.blank_leader_clips,
                    report.blank_tail_clips
                ),
            )
        }
        AuditCommands::SpeechCuts { project } => {
            let proj = load_project(&project)?;
            let report = audit_speech_cuts(&proj)?;
            emit(
                json_mode,
                &report,
                &format!(
                    "Speech cuts audit: score={}/100 heads={} tails={} abrupt_outro={}",
                    report.speech_cut_score_0_100,
                    report.truncated_heads,
                    report.truncated_tails,
                    report.abrupt_outro
                ),
            )
        }
        AuditCommands::TitleFraming { project } => {
            let proj = load_project(&project)?;
            let report = audit_title_framing(&proj)?;
            emit(
                json_mode,
                &report,
                &format!(
                    "Title framing audit: score={}/100 clipped={}",
                    report.title_framing_score_0_100, report.clipped_title_count
                ),
            )
        }
        AuditCommands::DialogueOverlaps { project } => {
            let proj = load_project(&project)?;
            let report = audit_dialogue_overlaps(&proj)?;
            emit(
                json_mode,
                &report,
                &format!(
                    "Dialogue overlaps audit: score={}/100 j={} l={}",
                    report.overlap_score_0_100, report.j_cut_clashes, report.l_cut_clashes
                ),
            )
        }
    }
}

#[inline(never)]
fn handle_media(json_mode: bool, action: MediaCommands) -> Result<()> {
    match action {
        MediaCommands::Ingest {
            input,
            out_dir,
            max_width,
            fps,
            crf,
            proxy_width,
            audio_mp3_preview,
        } => {
            let res = ingest_media(
                &input,
                &out_dir,
                &IngestOptions {
                    max_width,
                    fps: Some(fps),
                    crf,
                    proxy_width,
                    audio_mp3_preview,
                },
            )?;
            let msg = format!(
                "Ingested {} ({}) -> {} (proxy={:?})",
                res.input, res.kind, res.output, res.proxy_output
            );
            emit(json_mode, &res, &msg)
        }
        MediaCommands::ProbeColor {
            media,
            in_sec,
            out_sec,
        } => {
            let stats = probe_clip_color_stats(&media, in_sec, out_sec)?;
            let msg = format!(
                "{} [{:.2}..{:.2}] | Y={:.1} ({:.0}-{:.0}) U={:.1} V={:.1} sat={:.1} rec_brightness={:+.3} rec_contrast={:.2}",
                stats.path,
                stats.in_sec,
                stats.out_sec,
                stats.y_avg,
                stats.y_min,
                stats.y_max,
                stats.u_avg,
                stats.v_avg,
                stats.sat_avg,
                stats.recommended_brightness_offset,
                stats.recommended_contrast
            );
            emit(json_mode, &stats, &msg)
        }
        MediaCommands::TrackSubject {
            media,
            in_sec,
            out_sec,
            sample_fps,
        } => {
            let traj = probe_subject_trajectory(&media, in_sec, out_sec, sample_fps)?;
            let msg = format!(
                "{} [{:.2}..{:.2}] | samples={} kf_x={} kf_y={}",
                traj.path,
                traj.in_sec,
                traj.out_sec,
                traj.samples.len(),
                traj.keyframes_x.len(),
                traj.keyframes_y.len()
            );
            emit(json_mode, &traj, &msg)
        }
        MediaCommands::DownloadFaceModel { dest_dir } => {
            let p = download_face_model(dest_dir.as_deref())?;
            emit(
                json_mode,
                &json!({ "model_path": p.to_string_lossy() }),
                &format!("YuNet face model ready at {}", p.display()),
            )
        }
        MediaCommands::DetectFaces {
            media,
            in_sec,
            out_sec,
            sample_fps,
            model_path,
        } => {
            let frames =
                detect_faces_in_clip(&media, in_sec, out_sec, sample_fps, model_path.as_deref())?;
            let total_faces: usize = frames.iter().map(|f| f.faces.len()).sum();
            emit(
                json_mode,
                &frames,
                &format!(
                    "Detected {total_faces} face instance(s) across {} sampled frames",
                    frames.len()
                ),
            )
        }
        MediaCommands::Thumbnail {
            media,
            project,
            out,
            headline,
            subheadline,
            badge,
            accent,
            time,
            width,
            height,
            samples,
            layout,
        } => {
            let parsed_layout = ThumbnailLayout::from_str_opt(Some(&layout));
            let report = if let Some(proj_path) = project {
                let p = load_project(&proj_path)?;
                render_project_thumbnail_poster_with_layout(
                    &p,
                    &out,
                    &headline,
                    &subheadline,
                    &badge,
                    &accent,
                    width,
                    height,
                    samples.clamp(2, 6),
                    parsed_layout,
                )?
            } else {
                let media_path = media
                    .ok_or_else(|| anyhow!("provide either <MEDIA> or --project <TIMELINE>"))?;
                render_thumbnail_poster_with_layout(
                    &media_path,
                    &out,
                    &headline,
                    &subheadline,
                    &badge,
                    &accent,
                    time,
                    width,
                    height,
                    samples,
                    parsed_layout,
                )?
            };
            emit(
                json_mode,
                &report,
                &format!(
                    "Generated {}x{} thumbnail poster (t={:.2}s, score={:.3}) -> {}",
                    report.width,
                    report.height,
                    report.selected_time_sec,
                    report.best_candidate.total_score,
                    report.output_path
                ),
            )
        }
        MediaCommands::SelectHighlight {
            media,
            duration,
            windows,
            no_face_bonus,
        } => {
            let report = select_best_clip_segment(&media, duration, windows, !no_face_bonus)?;
            emit(
                json_mode,
                &report,
                &format!(
                    "Best window {:.2}s..{:.2}s (score={:.3}, motion={:.2})",
                    report.best.start_sec,
                    report.best.end_sec,
                    report.best.total_score,
                    report.best.motion
                ),
            )
        }
        MediaCommands::ProbeHw => {
            let encoders = detect_available_hw_encoders();
            let avail: Vec<&str> = encoders
                .iter()
                .filter(|e| e.available)
                .map(|e| e.codec_name.as_str())
                .collect();
            emit(
                json_mode,
                &json!({ "encoders": encoders }),
                &format!("Available H.264 encoders: {}", avail.join(", ")),
            )
        }
        MediaCommands::MakeProxies {
            project,
            out_dir,
            out_project,
            max_width,
        } => {
            let p = load_project(&project)?;
            let (proxy_proj, rep) = generate_project_proxies(&p, &out_dir, max_width)?;
            save_project(&out_project, &proxy_proj)?;
            emit(
                json_mode,
                &rep,
                &format!(
                    "Generated proxies for {} clip(s) (max_width={}) -> {}",
                    rep.clips_rewritten,
                    rep.max_width,
                    out_project.display()
                ),
            )
        }
        MediaCommands::ExportGif {
            media,
            out,
            start_sec,
            duration_sec,
            width,
            fps,
        } => {
            let opts = GifExportOptions {
                start_sec,
                duration_sec,
                width,
                fps,
            };
            let rep = export_animated_preview(&media, &out, &opts)?;
            emit(
                json_mode,
                &rep,
                &format!(
                    "Exported {} teaser ({}px, {}fps, {} bytes) -> {}",
                    rep.format, rep.width, rep.fps, rep.size_bytes, rep.output_path
                ),
            )
        }
        MediaCommands::DetectBars { media, sample_sec } => {
            let rep = detect_framing_bars(&media, sample_sec)?;
            emit(
                json_mode,
                &rep,
                &format!(
                    "Bars {}: {}x{} -> crop={}x{}+{}+{} pillarbox={} letterbox={} rec={}",
                    rep.path,
                    rep.width,
                    rep.height,
                    rep.crop_w,
                    rep.crop_h,
                    rep.crop_x,
                    rep.crop_y,
                    rep.has_pillarbox,
                    rep.has_letterbox,
                    rep.recommended_crop.as_deref().unwrap_or("none")
                ),
            )
        }
        MediaCommands::CompareShots {
            media_a,
            time_a,
            media_b,
            time_b,
        } => {
            let rep = compare_media_shots(&media_a, time_a, &media_b, time_b)?;
            emit(
                json_mode,
                &rep,
                &format!(
                    "Shot compare: diff={:.2} sim={:.3} near_dup={}",
                    rep.mean_rgb_diff, rep.similarity_0_1, rep.is_near_duplicate
                ),
            )
        }
        MediaCommands::VisualProfile { media } => {
            let rep = probe_media_visual_profile(&media)?;
            let baked_tag = if rep.has_baked_text {
                format!(
                    " baked_text={}",
                    rep.baked_text_zone.as_deref().unwrap_or("detected")
                )
            } else {
                String::new()
            };
            emit(
                json_mode,
                &rep,
                &format!(
                    "Visual profile {}: {} {} mood={} cam={} face={} fit={} look={}{baked_tag}",
                    rep.path,
                    rep.aspect_label,
                    if rep.has_pillarbox {
                        "pillarbox"
                    } else if rep.has_letterbox {
                        "letterbox"
                    } else {
                        "fullframe"
                    },
                    rep.lighting_mood,
                    rep.camera_style,
                    rep.face_detected,
                    rep.recommended_fit,
                    rep.recommended_look
                ),
            )
        }
        MediaCommands::DetectText { media, samples } => {
            let rep = detect_media_baked_text(&media, samples)?;
            emit(
                json_mode,
                &rep,
                &format!(
                    "Detect text {}: baked={} zone={} conf={:.2} hits={}/{}",
                    rep.path,
                    rep.likely_has_baked_text,
                    rep.dominant_zone.as_deref().unwrap_or("none"),
                    rep.confidence,
                    rep.hit_count,
                    rep.samples_checked
                ),
            )
        }
    }
}

#[derive(Debug, Args)]
struct DirectorAutoEditArgs {
    project: PathBuf,
    #[arg(long)]
    name: Option<String>,
    #[arg(long)]
    genre: String,
    #[arg(long, required = true)]
    media: Vec<PathBuf>,
    #[arg(long)]
    media_desc: Vec<String>,
    #[arg(long)]
    voice_text: Option<String>,
    #[arg(long)]
    voice_file: Option<PathBuf>,
    #[arg(long)]
    voice: Option<String>,
    #[arg(long)]
    rate: Option<String>,
    #[arg(long)]
    bgm: Option<PathBuf>,
    #[arg(long, default_value_t = 0.0)]
    bgm_source_in: f64,
    #[arg(long)]
    title: Option<String>,
    #[arg(long)]
    subtitle_author: Option<String>,
    /// Comma-separated chapter titles.
    #[arg(long)]
    chapters: Option<String>,
    #[arg(long)]
    quote_highlight: Option<String>,
    #[arg(long)]
    target_duration: Option<f64>,
    #[arg(long)]
    work_dir: Option<PathBuf>,
    #[arg(long)]
    no_offline_tts: bool,
}

#[derive(Debug, Subcommand)]
enum DirectorCommands {
    /// Analyze a list of media files (duration, dimensions, color band, suggested role).
    Analyze {
        #[arg(required = true)]
        media: Vec<PathBuf>,
    },
    /// Build a complete multi-track project for one of 10 genres in a single command.
    AutoEdit(Box<DirectorAutoEditArgs>),
    /// Polish an existing project (voice_polish, ducking, optional beat-snap/reframe/auto-grade + before/after audit).
    Polish {
        project: PathBuf,
        #[arg(long, default_value_t = true, action = clap::ArgAction::Set)]
        snap_beats: bool,
        #[arg(long, default_value_t = false, action = clap::ArgAction::Set)]
        auto_reframe: bool,
        #[arg(long, default_value_t = true, action = clap::ArgAction::Set)]
        auto_grade: bool,
    },
    /// 1-click idempotent full-pipeline Master Finish (keywords, safe zones, genre craft, audio balance & Gate self-heal).
    MasterFinish {
        project: PathBuf,
        #[arg(long)]
        sfx_dir: PathBuf,
        #[arg(long, default_value = "explainer")]
        genre: String,
    },
    /// Build local zero-network social delivery pack (Grade scorecard, SRT/VTT/chapters, poster PNG, bilingual titles & hashtags).
    DeliveryPack {
        project: PathBuf,
        #[arg(long)]
        out_dir: PathBuf,
        #[arg(long)]
        video: Option<PathBuf>,
        #[arg(long, default_value = "explainer")]
        genre: String,
    },
    /// Render a watch proxy, audit cuts & loudness, and emit review_pack.json.
    ReviewPack {
        project: PathBuf,
        #[arg(long)]
        out_dir: PathBuf,
    },
    /// Match bilingual script beats to B-roll candidates with diversity penalty.
    MatchBroll {
        #[arg(long)]
        beats_json: PathBuf,
        #[arg(long)]
        candidates_json: PathBuf,
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Auto-extract viral short-form clip candidates (and optional 9:16 timeline projects) from a long video.
    ExtractShorts {
        media: PathBuf,
        #[arg(long)]
        asr_json: Option<PathBuf>,
        #[arg(long)]
        auto_asr: bool,
        #[arg(long, default_value = "base")]
        asr_model: String,
        #[arg(long, default_value = "zh")]
        language: String,
        #[arg(long, default_value_t = 12.0)]
        min_dur: f64,
        #[arg(long, default_value_t = 35.0)]
        max_dur: f64,
        #[arg(long, default_value_t = 3)]
        max_clips: usize,
        #[arg(long)]
        build_project_dir: Option<PathBuf>,
    },
}

#[inline(never)]
fn handle_director(json_mode: bool, action: DirectorCommands) -> Result<()> {
    match action {
        DirectorCommands::Analyze { media } => {
            let report = analyze_media_library(&media)?;
            emit(
                json_mode,
                &report,
                &format!(
                    "Analyzed {} file(s), total {:.2}s",
                    report.count, report.total_duration_sec
                ),
            )
        }
        DirectorCommands::AutoEdit(args) => {
            let DirectorAutoEditArgs {
                project,
                name,
                genre,
                media,
                media_desc,
                voice_text,
                voice_file,
                voice,
                rate,
                bgm,
                bgm_source_in,
                title,
                subtitle_author,
                chapters,
                quote_highlight,
                target_duration,
                work_dir,
                no_offline_tts,
            } = *args;
            let parsed_genre: DirectorGenre = genre.parse().map_err(|e: String| anyhow!(e))?;
            let resolved_voice = match (voice_text, voice_file) {
                (Some(t), _) => Some(t),
                (None, Some(f)) => Some(fs::read_to_string(&f)?),
                (None, None) => None,
            };
            let proj_name = name.unwrap_or_else(|| {
                project
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("director-project")
                    .to_string()
            });
            let resolved_work_dir = work_dir.unwrap_or_else(|| {
                project
                    .parent()
                    .filter(|p| !p.as_os_str().is_empty())
                    .map(Path::to_path_buf)
                    .unwrap_or_else(|| PathBuf::from("."))
            });
            let parsed_chapters = chapters.map(|s| parse_chapter_list(&s)).unwrap_or_default();
            let opts = DirectorAutoEditOptions {
                project_name: proj_name,
                genre: parsed_genre,
                media_paths: media,
                media_descriptions: media_desc,
                voice_text: resolved_voice,
                voice_name: voice,
                voice_rate: rate,
                bgm_path: bgm,
                bgm_source_in_sec: bgm_source_in,
                title,
                subtitle_author,
                chapters: parsed_chapters,
                quote_highlight,
                target_duration_sec: target_duration,
                work_dir: resolved_work_dir,
                allow_offline_tts: !no_offline_tts,
            };
            let (proj, report) = director_auto_edit(&opts)?;
            save_project(&project, &proj)?;
            emit(
                json_mode,
                &report,
                &format!(
                    "Director auto-edit '{}' ({}): {:.2}s, {} clips, {} subs, {} warnings",
                    report.project_name,
                    report.genre,
                    report.total_duration_sec,
                    report.clip_count,
                    report.subtitle_count,
                    report.warnings_after_polish
                ),
            )
        }
        DirectorCommands::Polish {
            project,
            snap_beats,
            auto_reframe,
            auto_grade,
        } => {
            let (report, _) = mutate_and_save(&project, |p| {
                Ok(director_polish(p, snap_beats, auto_reframe, auto_grade)?)
            })?;
            emit(
                json_mode,
                &report,
                &format!(
                    "Director polish: warnings {} -> {} (beats={}, reframed={}, graded={}, seams={})",
                    report.before_warnings,
                    report.after_warnings,
                    report.snapped_beats,
                    report.reframed_clips,
                    report.graded_clips,
                    report.seams_softened
                ),
            )
        }
        DirectorCommands::MasterFinish {
            project,
            sfx_dir,
            genre,
        } => {
            let parsed_genre = genre.parse::<DirectorGenre>().map_err(|e| anyhow!(e))?;
            let (report, _) = mutate_and_save(&project, |p| {
                Ok(director_master_finish(p, parsed_genre, &sfx_dir)?)
            })?;
            emit(
                json_mode,
                &report,
                &format!(
                    "Master finish [{}]: gate {} -> {} | pacing={} mix={} | kw={} vsfx={} stings={} ramps={} curve={} jcuts={} hb={} safe={} target_lufs={:?}",
                    report.genre,
                    report.before_gate_score,
                    report.after_gate_score,
                    report.after_pacing_score,
                    report.after_mix_score,
                    report.subtitles_emphasized,
                    report.vector_sfx_added,
                    report.climax_stings_added,
                    report.speed_ramps_applied,
                    report.pacing_clips_adjusted,
                    report.j_cuts_applied,
                    report.cliffhanger_heartbeat_added,
                    report.safe_zones_adjusted,
                    report.target_lufs
                ),
            )
        }
        DirectorCommands::DeliveryPack {
            project,
            out_dir,
            video,
            genre,
        } => {
            let parsed_genre = genre.parse::<DirectorGenre>().map_err(|e| anyhow!(e))?;
            let proj = load_project(&project)?;
            let report =
                build_social_delivery_pack(&proj, &out_dir, video.as_deref(), parsed_genre)?;
            emit(
                json_mode,
                &report,
                &format!(
                    "Delivery pack [{}]: GRADE {} ({}/100, ready={}) | files={} -> {}",
                    report.genre,
                    report.publish_grade,
                    report.overall_score_0_100,
                    report.publish_ready,
                    report.files_written,
                    report.out_dir
                ),
            )
        }
        DirectorCommands::ReviewPack { project, out_dir } => {
            let p = load_project(&project)?;
            let report = director_review_pack(&p, &out_dir)?;
            emit(
                json_mode,
                &report,
                &format!(
                    "Review pack ready: {} ({:.2}s, {} warnings)",
                    report.proxy_path, report.total_duration_sec, report.warning_count
                ),
            )
        }
        DirectorCommands::MatchBroll {
            beats_json,
            candidates_json,
            out,
        } => {
            let beats: Vec<BrollBeatQuery> =
                serde_json::from_str(&fs::read_to_string(&beats_json)?)
                    .with_context(|| format!("failed to parse {}", beats_json.display()))?;
            let candidates: Vec<BrollCandidate> =
                serde_json::from_str(&fs::read_to_string(&candidates_json)?)
                    .with_context(|| format!("failed to parse {}", candidates_json.display()))?;
            let assignments = match_broll_to_script(&beats, &candidates);
            if let Some(out_path) = out {
                if let Some(parent) = out_path.parent()
                    && !parent.as_os_str().is_empty()
                {
                    fs::create_dir_all(parent)?;
                }
                fs::write(&out_path, serde_json::to_string_pretty(&assignments)?)?;
            }
            emit(
                json_mode,
                &assignments,
                &format!(
                    "Matched {} beat(s) across {} B-roll candidate(s)",
                    assignments.len(),
                    candidates.len()
                ),
            )
        }
        DirectorCommands::ExtractShorts {
            media,
            asr_json,
            auto_asr,
            asr_model,
            language,
            min_dur,
            max_dur,
            max_clips,
            build_project_dir,
        } => {
            let transcript: Option<AsrTranscript> = match asr_json {
                Some(p) => Some(
                    serde_json::from_str(&fs::read_to_string(&p)?)
                        .with_context(|| format!("failed to parse ASR JSON {}", p.display()))?,
                ),
                None if auto_asr => try_auto_transcribe_for_shorts(&media, &asr_model, &language),
                None => None,
            };
            let report =
                extract_viral_shorts(&media, transcript.as_ref(), min_dur, max_dur, max_clips)?;
            let mut built_projects = Vec::new();
            if let Some(dir) = build_project_dir {
                fs::create_dir_all(&dir)?;
                for cand in &report.candidates {
                    let pname = format!("short_{}", cand.rank);
                    let sp = build_short_project_from_candidate(
                        &pname,
                        &media,
                        cand,
                        transcript.as_ref(),
                    )?;
                    let out_json = dir.join(format!("{pname}.timeline.json"));
                    save_project(&out_json, &sp)?;
                    built_projects.push(out_json.to_string_lossy().to_string());
                }
            }
            let payload = json!({
                "report": report,
                "built_projects": built_projects
            });
            emit(
                json_mode,
                &payload,
                &format!(
                    "Extracted {} short candidate(s) from {}",
                    report.candidates.len(),
                    media.display()
                ),
            )
        }
    }
}

#[derive(Debug, Subcommand)]
enum TranscriptCommands {
    /// Inspect editable word & pause tokens mapped to video_track source timestamps.
    Inspect {
        project: PathBuf,
        #[arg(long)]
        asr_json: Option<PathBuf>,
        #[arg(long)]
        model: Option<String>,
        #[arg(long)]
        language: Option<String>,
        #[arg(long, default_value_t = 0.35)]
        min_pause: f64,
    },
    /// Remove Chinese/English filler words and compress long pauses to natural breath padding.
    TrimFillers {
        project: PathBuf,
        #[arg(long)]
        asr_json: Option<PathBuf>,
        #[arg(long)]
        model: Option<String>,
        #[arg(long)]
        language: Option<String>,
        #[arg(long, default_value_t = 0.35)]
        min_pause: f64,
        #[arg(long, default_value_t = 0.40)]
        max_pause: f64,
        #[arg(long, default_value_t = 0.14)]
        breath_pad: f64,
        #[arg(long)]
        keep_fillers: bool,
        #[arg(long)]
        extra_fillers: Option<String>,
    },
    /// Apply explicit delete/keep/reorder Paper Edit token IDs onto the timeline.
    Edit {
        project: PathBuf,
        #[arg(long)]
        asr_json: Option<PathBuf>,
        #[arg(long)]
        delete_ids: Option<String>,
        #[arg(long)]
        keep_ids: Option<String>,
        #[arg(long)]
        reorder_ids: Option<String>,
        #[arg(long)]
        max_pause: Option<f64>,
        #[arg(long, default_value_t = 0.14)]
        breath_pad: f64,
        #[arg(long)]
        remove_fillers: bool,
    },
}

fn load_or_build_transcript(
    project: &TimelineProject,
    asr_json: Option<&Path>,
    model: Option<&str>,
    language: Option<&str>,
    min_pause: f64,
) -> Result<kumocut_render::EditableTranscript> {
    if let Some(ap) = asr_json {
        let raw = fs::read_to_string(ap)?;
        let asr: kumocut_render::AsrTranscript =
            serde_json::from_str(raw.trim_start_matches('\u{feff}'))?;
        return Ok(build_editable_transcript(project, &asr, min_pause));
    }
    if (model.is_some() || project.subtitle_track.is_empty())
        && let Some(first) = project.video_track.first()
    {
        let model_ref = model.unwrap_or("auto");
        let mp = resolve_whisper_model_path(model_ref);
        if mp.exists() {
            let backend = FfmpegWhisperBackend::new(mp, true);
            let opts = AsrOptions {
                language: language.map(ToString::to_string),
                word_timestamps: true,
                ..Default::default()
            };
            if let Ok(asr) = transcribe_media(Path::new(&first.source), &backend, &opts) {
                return Ok(build_editable_transcript(project, &asr, min_pause));
            }
        }
    }
    Ok(build_editable_transcript_from_subtitles(project, min_pause))
}

fn parse_usize_csv(raw: Option<String>) -> Vec<usize> {
    raw.unwrap_or_default()
        .split(',')
        .filter_map(|s| s.trim().parse::<usize>().ok())
        .collect()
}

#[inline(never)]
fn handle_transcript(json_mode: bool, action: TranscriptCommands) -> Result<()> {
    match action {
        TranscriptCommands::Inspect {
            project,
            asr_json,
            model,
            language,
            min_pause,
        } => {
            let p = load_project(&project)?;
            let tx = load_or_build_transcript(
                &p,
                asr_json.as_deref(),
                model.as_deref(),
                language.as_deref(),
                min_pause,
            )?;
            emit(
                json_mode,
                &tx,
                &format!(
                    "Transcript: {} tokens (fillers={}, long_pauses={}, dur={:.2}s)",
                    tx.tokens.len(),
                    tx.filler_count,
                    tx.long_pause_count,
                    tx.total_duration_sec
                ),
            )
        }
        TranscriptCommands::TrimFillers {
            project,
            asr_json,
            model,
            language,
            min_pause,
            max_pause,
            breath_pad,
            keep_fillers,
            extra_fillers,
        } => {
            let extras: Vec<String> = extra_fillers
                .unwrap_or_default()
                .split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
            let opts = TextEditOptions {
                remove_fillers: !keep_fillers,
                max_pause_sec: Some(max_pause),
                breath_pad_sec: breath_pad,
                extra_fillers: extras,
                ..Default::default()
            };
            let (report, _) = mutate_and_save(&project, |p| {
                let tx = load_or_build_transcript(
                    p,
                    asr_json.as_deref(),
                    model.as_deref(),
                    language.as_deref(),
                    min_pause,
                )?;
                Ok(apply_text_edits(p, &tx, &opts)?)
            })?;
            emit(
                json_mode,
                &report,
                &format!(
                    "Trimmed {:.2}s -> {:.2}s (saved {:.2}s, fillers={}, pauses={}, clips={}, subs={})",
                    report.original_duration_sec,
                    report.edited_duration_sec,
                    report.saved_sec,
                    report.fillers_removed,
                    report.pauses_trimmed,
                    report.clips_created,
                    report.subtitles_rebuilt
                ),
            )
        }
        TranscriptCommands::Edit {
            project,
            asr_json,
            delete_ids,
            keep_ids,
            reorder_ids,
            max_pause,
            breath_pad,
            remove_fillers,
        } => {
            let opts = TextEditOptions {
                remove_fillers,
                max_pause_sec: max_pause,
                breath_pad_sec: breath_pad,
                delete_ids: parse_usize_csv(delete_ids),
                keep_ids: parse_usize_csv(keep_ids),
                reorder_ids: parse_usize_csv(reorder_ids),
                ..Default::default()
            };
            let (report, _) = mutate_and_save(&project, |p| {
                let tx = load_or_build_transcript(p, asr_json.as_deref(), None, None, 0.35)?;
                Ok(apply_text_edits(p, &tx, &opts)?)
            })?;
            emit(
                json_mode,
                &report,
                &format!(
                    "Text edit applied: {:.2}s -> {:.2}s (saved {:.2}s, clips={}, subs={})",
                    report.original_duration_sec,
                    report.edited_duration_sec,
                    report.saved_sec,
                    report.clips_created,
                    report.subtitles_rebuilt
                ),
            )
        }
    }
}

#[derive(Debug, Subcommand)]
enum AudioCommands {
    /// Smart bar-aligned BGM remix (shorten with authentic outro or extend with seamless loop).
    RemixBgm {
        bgm: PathBuf,
        #[arg(long)]
        target_duration: f64,
        #[arg(long)]
        out: PathBuf,
        #[arg(long)]
        apply_to: Option<PathBuf>,
        #[arg(long, default_value_t = -14.0, allow_hyphen_values = true)]
        volume_db: f32,
    },
    /// Apply broadcast vocal DSP polish (standard, podcast-studio, voice-isolation, broadcast-warm).
    EnhanceSpeech {
        input: PathBuf,
        #[arg(long)]
        out: PathBuf,
        #[arg(long, default_value = "broadcast-warm")]
        preset: String,
    },
}

#[inline(never)]
fn handle_audio(json_mode: bool, action: AudioCommands) -> Result<()> {
    match action {
        AudioCommands::RemixBgm {
            bgm,
            target_duration,
            out,
            apply_to,
            volume_db,
        } => {
            let report = remix_bgm_to_duration(&bgm, target_duration, &out)?;
            if let Some(proj_path) = apply_to {
                let (_, _) = mutate_and_save(&proj_path, |p| {
                    p.bgm_track.clear();
                    p.add_bgm(
                        &report.output_path,
                        0.0,
                        Some(report.output_duration_sec),
                        volume_db,
                        false,
                        0.8,
                        1.4,
                        None,
                    )?;
                    Ok(())
                })?;
            }
            emit(
                json_mode,
                &report,
                &format!(
                    "Remixed BGM ({}) {:.2}s -> {:.2}s (target {:.2}s) to {}",
                    report.method,
                    report.input_duration_sec,
                    report.output_duration_sec,
                    report.target_duration_sec,
                    report.output_path
                ),
            )
        }
        AudioCommands::EnhanceSpeech { input, out, preset } => {
            let vp: VoicePolishPreset = preset.parse().map_err(|e: String| anyhow!(e))?;
            let report = enhance_speech_file(&input, &out, vp)?;
            emit(
                json_mode,
                &report,
                &format!(
                    "Enhanced speech ({}) {:.2}s -> {}",
                    report.preset, report.duration_sec, report.output_path
                ),
            )
        }
    }
}

#[derive(Debug, Subcommand)]
enum DocuCommands {
    /// Identify safe narration windows respecting protected zones and >=28% breathing room.
    PlanGaps {
        project: PathBuf,
        #[arg(long, default_value_t = 1.5)]
        min_gap: f64,
        #[arg(long, default_value_t = 0.25)]
        speech_pad: f64,
        #[arg(long, default_value_t = 0.28)]
        reserve_ambient_ratio: f64,
    },
    /// Add a tracked narration segment with optional evidence note and fact-check status.
    AddNarration {
        project: PathBuf,
        #[arg(long)]
        start: f64,
        #[arg(long)]
        end: f64,
        #[arg(long)]
        text: String,
        #[arg(long)]
        voice: Option<String>,
        #[arg(long, allow_hyphen_values = true)]
        rate: Option<String>,
        #[arg(long)]
        evidence_note: Option<String>,
        #[arg(long)]
        fact_checked: bool,
    },
    /// Hash-cached synthesis of a single narration segment (skips unchanged text/voice/rate).
    SynthSegment {
        project: PathBuf,
        #[arg(long)]
        seg_id: String,
        #[arg(long)]
        cache_dir: PathBuf,
        #[arg(long)]
        no_fallback: bool,
    },
    /// Lock or unlock a narration segment against accidental text/timing edits.
    Lock {
        project: PathBuf,
        #[arg(long)]
        seg_id: String,
        #[arg(long)]
        unlock: bool,
    },
    /// Audit protected-zone collisions, audio overflow, breathing-room density & unverified facts.
    Audit { project: PathBuf },
    /// Export full DocuStudio delivery bundle (MP4, dual/combined SRT, script.txt, narration_stem.wav).
    ExportBundle {
        project: PathBuf,
        #[arg(long)]
        out_dir: PathBuf,
        #[arg(long, default_value_t = 20)]
        crf: u8,
        #[arg(long, default_value = "veryfast")]
        preset: String,
        #[arg(long, allow_hyphen_values = true)]
        target_lufs: Option<f64>,
    },
}

#[inline(never)]
fn handle_docu(json_mode: bool, action: DocuCommands) -> Result<()> {
    match action {
        DocuCommands::PlanGaps {
            project,
            min_gap,
            speech_pad,
            reserve_ambient_ratio,
        } => {
            let (report, _) = mutate_and_save(&project, |p| {
                Ok(plan_documentary_gaps(
                    p,
                    min_gap,
                    speech_pad,
                    reserve_ambient_ratio,
                ))
            })?;
            emit(
                json_mode,
                &report,
                &format!(
                    "Planned {} narration gap(s) (budget={:.2}s, seeded={})",
                    report.gaps.len(),
                    report.max_narration_budget_sec,
                    report.seeded_zones_added
                ),
            )
        }
        DocuCommands::AddNarration {
            project,
            start,
            end,
            text,
            voice,
            rate,
            evidence_note,
            fact_checked,
        } => {
            let (id, p) = mutate_and_save(&project, |p| {
                Ok(p.add_narration_segment(
                    start,
                    end,
                    text,
                    voice,
                    rate,
                    evidence_note,
                    fact_checked,
                )?)
            })?;
            let payload = json!({ "added_id": id, "narration_count": p.narration_segments.len() });
            emit(
                json_mode,
                &payload,
                &format!("Added narration segment {id}"),
            )
        }
        DocuCommands::SynthSegment {
            project,
            seg_id,
            cache_dir,
            no_fallback,
        } => {
            let (report, _) = mutate_and_save(&project, |p| {
                Ok(synth_narration_segment(
                    p,
                    &seg_id,
                    &cache_dir,
                    !no_fallback,
                )?)
            })?;
            emit(
                json_mode,
                &report,
                &format!(
                    "Synthesized {} (cache_hit={}, dur={:.2}s, overflow={:.2}s)",
                    report.seg_id, report.cache_hit, report.audio_duration_sec, report.overflow_sec
                ),
            )
        }
        DocuCommands::Lock {
            project,
            seg_id,
            unlock,
        } => {
            let locked = !unlock;
            mutate_and_save(&project, |p| Ok(p.set_narration_locked(&seg_id, locked)?))?;
            let payload = json!({ "seg_id": seg_id, "locked": locked });
            emit(
                json_mode,
                &payload,
                &format!("Set narration {seg_id} locked={locked}"),
            )
        }
        DocuCommands::Audit { project } => {
            let p = load_project(&project)?;
            let report = audit_documentary(&p);
            emit(
                json_mode,
                &report,
                &format!(
                    "Docu audit: errors={} warnings={} coverage={:.1}% breathing={:.1}%",
                    report.error_count,
                    report.warning_count,
                    report.narration_coverage_ratio * 100.0,
                    report.breathing_room_ratio * 100.0
                ),
            )
        }
        DocuCommands::ExportBundle {
            project,
            out_dir,
            crf,
            preset,
            target_lufs,
        } => {
            let p = load_project(&project)?;
            let report = export_documentary_bundle(
                &p,
                &out_dir,
                RenderOptions {
                    output_path: out_dir.join("final.mp4"),
                    crf,
                    preset,
                    font_name: None,
                    backend: RenderBackend::Auto,
                    target_lufs,
                    hw_accel: false,
                },
            )?;
            emit(
                json_mode,
                &report,
                &format!("Exported documentary bundle to {}", report.out_dir),
            )
        }
    }
}

#[derive(Debug, Subcommand)]
enum LibraryCommands {
    /// Register a source URL or local path with canonical Work ID + SHA-256 deduplication.
    Register {
        library: PathBuf,
        #[arg(long)]
        url: String,
        #[arg(long)]
        title: Option<String>,
        #[arg(long)]
        local_path: Option<PathBuf>,
        #[arg(long)]
        tags: Option<String>,
        #[arg(long)]
        notes: Option<String>,
    },
    /// List library entries filtered by platform, lifecycle state, or search query.
    List {
        library: PathBuf,
        #[arg(long)]
        platform: Option<String>,
        #[arg(long)]
        state: Option<String>,
        #[arg(long)]
        query: Option<String>,
    },
    /// Update an entry's 9-state lifecycle stage.
    SetState {
        library: PathBuf,
        #[arg(long)]
        id: String,
        #[arg(long)]
        state: String,
    },
    /// Export the library as CSV or JSON (zero secrets).
    Export {
        library: PathBuf,
        #[arg(long, default_value = "json")]
        format: String,
        #[arg(long)]
        out: PathBuf,
    },
}

#[derive(Debug, Subcommand)]
enum ProviderCommands {
    /// List configured providers, accounts, models, and workflow presets.
    List {
        #[arg(long)]
        registry: Option<PathBuf>,
    },
    /// Add or update an account profile (CODEX_HOME, serial official session, or env var reference).
    AddAccount {
        #[arg(long)]
        registry: PathBuf,
        #[arg(long)]
        id: String,
        #[arg(long)]
        provider_id: String,
        #[arg(long)]
        label: String,
        #[arg(long)]
        mode: String,
        #[arg(long)]
        value: Option<String>,
    },
    /// Probe binary availability and credential reference readiness (never reads secrets).
    Probe {
        provider_id: String,
        #[arg(long)]
        account_id: Option<String>,
        #[arg(long)]
        registry: Option<PathBuf>,
    },
}

#[inline(never)]
fn handle_library(json_mode: bool, action: LibraryCommands) -> Result<()> {
    match action {
        LibraryCommands::Register {
            library,
            url,
            title,
            local_path,
            tags,
            notes,
        } => {
            let mut lib = AssetLibrary::load(&library)?;
            let parsed_tags: Vec<String> = tags
                .unwrap_or_default()
                .split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
            let rep = lib.register_link(&url, title, local_path.as_deref(), parsed_tags, notes)?;
            lib.save(&library)?;
            emit(
                json_mode,
                &rep,
                &format!(
                    "{} {} ({})",
                    if rep.deduped { "Deduped" } else { "Registered" },
                    rep.entry_id,
                    rep.canonical_work_id
                ),
            )
        }
        LibraryCommands::List {
            library,
            platform,
            state,
            query,
        } => {
            let lib = AssetLibrary::load(&library)?;
            let p_filter =
                platform
                    .as_deref()
                    .and_then(|s| match s.to_ascii_lowercase().as_str() {
                        "douyin" => Some(PlatformKind::Douyin),
                        "bilibili" => Some(PlatformKind::Bilibili),
                        "youtube" => Some(PlatformKind::YouTube),
                        "local" => Some(PlatformKind::Local),
                        "other" => Some(PlatformKind::Other),
                        _ => None,
                    });
            let s_filter = match state.as_deref() {
                Some(s) => Some(s.parse::<AssetLifecycleState>().map_err(|e| anyhow!(e))?),
                None => None,
            };
            let hits = lib.list_filtered(p_filter, s_filter, query.as_deref());
            emit(
                json_mode,
                &hits,
                &format!("{} library entry(ies)", hits.len()),
            )
        }
        LibraryCommands::SetState { library, id, state } => {
            let mut lib = AssetLibrary::load(&library)?;
            let st: AssetLifecycleState = state.parse().map_err(|e: String| anyhow!(e))?;
            lib.set_state(&id, st)?;
            lib.save(&library)?;
            let payload = json!({ "id": id, "state": st.as_str() });
            emit(json_mode, &payload, &format!("Set {id} -> {}", st.as_str()))
        }
        LibraryCommands::Export {
            library,
            format,
            out,
        } => {
            let lib = AssetLibrary::load(&library)?;
            let body = match format.to_ascii_lowercase().as_str() {
                "csv" => lib.export_csv(),
                _ => lib.export_json()?,
            };
            if let Some(parent) = out.parent()
                && !parent.as_os_str().is_empty()
            {
                fs::create_dir_all(parent)?;
            }
            fs::write(&out, body)?;
            let payload = json!({ "exported": out.to_string_lossy(), "count": lib.entries.len(), "format": format });
            emit(
                json_mode,
                &payload,
                &format!(
                    "Exported {} entry(ies) to {}",
                    lib.entries.len(),
                    out.display()
                ),
            )
        }
    }
}

#[inline(never)]
fn handle_provider(json_mode: bool, action: ProviderCommands) -> Result<()> {
    match action {
        ProviderCommands::List { registry } => {
            let reg = match registry {
                Some(p) => ProviderRegistry::load_or_init(&p)?,
                None => ProviderRegistry::default_builtin(),
            };
            emit(
                json_mode,
                &reg,
                &format!(
                    "{} providers, {} accounts, {} models, {} workflows",
                    reg.providers.len(),
                    reg.accounts.len(),
                    reg.models.len(),
                    reg.workflows.len()
                ),
            )
        }
        ProviderCommands::AddAccount {
            registry,
            id,
            provider_id,
            label,
            mode,
            value,
        } => {
            let mut reg = ProviderRegistry::load_or_init(&registry)?;
            let auth_mode = match mode.to_ascii_lowercase().replace('-', "_").as_str() {
                "codex_home" => AccountAuthMode::CodexHome {
                    dir: value.ok_or_else(|| anyhow!("--value <dir> required for codex_home"))?,
                },
                "serial_official_session" | "serial" => AccountAuthMode::SerialOfficialSession,
                "api_key_env" | "env" => AccountAuthMode::ApiKeyEnv {
                    env_var: value
                        .ok_or_else(|| anyhow!("--value <ENV_VAR> required for api_key_env"))?,
                },
                "local_no_auth" | "local" => AccountAuthMode::LocalNoAuth,
                other => return Err(anyhow!("unsupported auth mode '{other}'")),
            };
            reg.upsert_account(AccountProfile {
                id: id.clone(),
                provider_id: provider_id.clone(),
                label,
                auth_mode,
                enabled: true,
            })?;
            reg.save(&registry)?;
            let payload = json!({ "account_id": id, "provider_id": provider_id });
            emit(json_mode, &payload, &format!("Saved account {id}"))
        }
        ProviderCommands::Probe {
            provider_id,
            account_id,
            registry,
        } => {
            let reg = match registry {
                Some(p) => ProviderRegistry::load_or_init(&p)?,
                None => ProviderRegistry::default_builtin(),
            };
            let rep = probe_provider_account(&reg, &provider_id, account_id.as_deref());
            emit(
                json_mode,
                &rep,
                &format!("{} -> {} ({})", rep.provider_id, rep.status, rep.detail),
            )
        }
    }
}

#[derive(Debug, Subcommand)]
enum ExportCommands {
    /// Export a timeline as Final Cut Pro / DaVinci Resolve FCPXML 1.10.
    Fcpxml {
        project: PathBuf,
        #[arg(long, short = 'o')]
        out: PathBuf,
    },
    /// Export a timeline as CMX 3600 EDL with SMPTE timecodes, dissolves, and `* LOC:` markers.
    Edl {
        project: PathBuf,
        #[arg(long, short = 'o')]
        out: PathBuf,
    },
    /// Export timeline subtitles as SubRip (`.srt`) with optional bilingual `secondary_text`.
    Srt {
        project: PathBuf,
        #[arg(long, short = 'o')]
        out: PathBuf,
    },
    /// Export timeline subtitles as WebVTT (`.vtt`) with optional bilingual `secondary_text`.
    Vtt {
        project: PathBuf,
        #[arg(long, short = 'o')]
        out: PathBuf,
    },
    /// Export YouTube/Bilibili description chapters (`MM:SS Title`).
    Chapters {
        project: PathBuf,
        #[arg(long, short = 'o')]
        out: PathBuf,
    },
}

#[inline(never)]
fn handle_export(json_mode: bool, action: ExportCommands) -> Result<()> {
    match action {
        ExportCommands::Fcpxml { project, out } => {
            let p = load_project(&project)?;
            let xml = export_fcpxml(&p);
            if let Some(parent) = out.parent()
                && !parent.as_os_str().is_empty()
            {
                fs::create_dir_all(parent)?;
            }
            fs::write(&out, &xml)?;
            let payload = json!({
                "format": "fcpxml_1_10",
                "output_path": out.to_string_lossy(),
                "bytes": xml.len(),
                "clips": p.video_track.len(),
                "transitions": p.transitions.len(),
                "markers": p.markers.len() + p.protected_zones.len(),
            });
            emit(
                json_mode,
                &payload,
                &format!(
                    "Exported FCPXML 1.10 ({} bytes) to {}",
                    xml.len(),
                    out.display()
                ),
            )
        }
        ExportCommands::Edl { project, out } => {
            let p = load_project(&project)?;
            let edl = export_edl(&p);
            if let Some(parent) = out.parent()
                && !parent.as_os_str().is_empty()
            {
                fs::create_dir_all(parent)?;
            }
            fs::write(&out, &edl)?;
            let payload = json!({
                "format": "cmx_3600_edl",
                "output_path": out.to_string_lossy(),
                "bytes": edl.len(),
                "clips": p.video_track.len(),
                "transitions": p.transitions.len(),
                "markers": p.markers.len() + p.protected_zones.len(),
            });
            emit(
                json_mode,
                &payload,
                &format!(
                    "Exported CMX 3600 EDL ({} bytes) to {}",
                    edl.len(),
                    out.display()
                ),
            )
        }
        ExportCommands::Srt { project, out } => {
            let p = load_project(&project)?;
            let body = export_srt(&p);
            if let Some(parent) = out.parent()
                && !parent.as_os_str().is_empty()
            {
                fs::create_dir_all(parent)?;
            }
            fs::write(&out, &body)?;
            let payload = json!({
                "format": "srt",
                "output_path": out.to_string_lossy(),
                "bytes": body.len(),
                "subtitle_count": p.subtitle_track.len(),
            });
            emit(
                json_mode,
                &payload,
                &format!("Exported SRT ({} bytes) to {}", body.len(), out.display()),
            )
        }
        ExportCommands::Vtt { project, out } => {
            let p = load_project(&project)?;
            let body = export_vtt(&p);
            if let Some(parent) = out.parent()
                && !parent.as_os_str().is_empty()
            {
                fs::create_dir_all(parent)?;
            }
            fs::write(&out, &body)?;
            let payload = json!({
                "format": "vtt",
                "output_path": out.to_string_lossy(),
                "bytes": body.len(),
                "subtitle_count": p.subtitle_track.len(),
            });
            emit(
                json_mode,
                &payload,
                &format!("Exported VTT ({} bytes) to {}", body.len(), out.display()),
            )
        }
        ExportCommands::Chapters { project, out } => {
            let p = load_project(&project)?;
            let body = export_chapters_text(&p);
            if let Some(parent) = out.parent()
                && !parent.as_os_str().is_empty()
            {
                fs::create_dir_all(parent)?;
            }
            fs::write(&out, &body)?;
            let payload = json!({
                "format": "chapters_txt",
                "output_path": out.to_string_lossy(),
                "bytes": body.len(),
                "chapters_text": body,
            });
            emit(
                json_mode,
                &payload,
                &format!(
                    "Exported chapters ({} bytes) to {}",
                    body.len(),
                    out.display()
                ),
            )
        }
    }
}

#[inline(never)]
fn handle_render_batch(json_mode: bool, args: RenderBatchArgs) -> Result<()> {
    let RenderBatchArgs {
        project,
        out_dir,
        presets,
        crf,
        preset,
        font_name,
        backend,
        target_lufs,
        no_lufs,
        hw_accel,
    } = args;
    let p = load_project(&project)?;
    let parsed_presets = parse_aspect_presets(&presets)?;
    let base_opts = RenderOptions {
        output_path: out_dir.join("placeholder.mp4"),
        crf,
        preset,
        font_name,
        backend: backend.into(),
        target_lufs: if no_lufs {
            None
        } else {
            Some(target_lufs.unwrap_or(-16.0))
        },
        hw_accel,
    };
    let report = export_multi_aspect(&p, &out_dir, &parsed_presets, &base_opts)?;
    emit(
        json_mode,
        &report,
        &format!(
            "Batch exported {} aspect ratio(s) to {}",
            report.exports.len(),
            out_dir.display()
        ),
    )
}

fn parse_aspect_presets(raw: &str) -> Result<Vec<ProjectPreset>> {
    let mut out = Vec::new();
    for tok in raw.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        let p = match tok.to_ascii_lowercase().replace([':', '-'], "x").as_str() {
            "16x9" | "landscape" | "landscape_16x9" => ProjectPreset::Landscape16x9,
            "9x16" | "vertical" | "short_drama_9x16" => ProjectPreset::ShortDrama9x16,
            "1x1" | "square" | "square_1x1" => ProjectPreset::Square1x1,
            other => {
                return Err(anyhow!(
                    "unknown aspect preset '{other}' (expected 16x9, 9x16, or 1x1)"
                ));
            }
        };
        if !out.contains(&p) {
            out.push(p);
        }
    }
    if out.is_empty() {
        return Err(anyhow!("at least one aspect preset is required"));
    }
    Ok(out)
}

#[inline(never)]
fn handle_render(json_mode: bool, args: RenderArgs) -> Result<()> {
    let RenderArgs {
        project,
        out,
        crf,
        preset,
        font_name,
        backend,
        target_lufs,
        hw_accel,
    } = args;
    let p = load_project(&project)?;
    let res = render_project(
        &p,
        &RenderOptions {
            output_path: out,
            crf,
            preset,
            font_name,
            backend: backend.into(),
            target_lufs,
            hw_accel,
        },
    )?;
    emit(
        json_mode,
        &res,
        &format!(
            "Rendered {:.2}s video ({}) to {}",
            res.duration_sec, res.backend_used, res.output_path
        ),
    )
}
