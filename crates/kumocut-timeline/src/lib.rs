pub mod history;
pub mod interop;
pub mod macros;
pub mod model;
pub mod ops;
pub mod preview_state;
pub mod subtitle_ass;
pub mod validate;

pub use history::{HistoryStore, history_path, push_undo_snapshot, redo, undo};
pub use interop::{
    SubtitleNormalizeReport, apply_bilingual_translations, export_chapters_text, export_edl,
    export_fcpxml, export_srt, export_vtt, import_bilingual_srt, normalize_subtitles,
};
pub use macros::{MacroParams, MacroResult, apply_macro};
pub use model::{
    AudioBedClip, AudioBedKind, AudioVisualizerConfig, AudioVisualizerStyle, BarChartItem, BgmClip,
    BlendMode, CanvasConfig, ChromaKeyConfig, CinemaLook, CinemaStyleConfig, ClipMotion,
    DocuEditMode, DocuNarrativeStyle, DuckingRule, EasingKind, EffectKind, FancyCaptionPreset,
    FitMode, Keyframe, KeyframeProperty, LutConfig, NameplateAlign, NarrationSegment, OverlayClip,
    OverlayKind, OverlayLayer, ProjectPreset, ProtectedZone, ProtectedZoneKind, SfxClip,
    SidechainSource, SplitScreenLayout, SubtitleAnimation, SubtitleItem, SubtitlePosition,
    SubtitleSource, SubtitleStyle, TIMELINE_SCHEMA_VERSION, TimedWord, TimelineMarker,
    TimelineProject, TimelineTransition, TransitionKind, VectorOverlayItem, VectorOverlayKind,
    VideoClip, VideoEffect, VoicePolishPreset, WeChatTheme, effective_transition_overlap_sec,
    evaluate_keyframes,
};
pub use ops::{
    AudioBedParams, ClipSpan, DuckingParams, OverlayParams, SfxPlacement, TimelineBatchOp,
    TimelineError, TimelineInspection, load_project, save_project,
};
pub use preview_state::{
    PreviewState, load_or_init_preview_state, load_preview_state, mutate_preview_state_locked,
    preview_state_path, project_lock_path, save_preview_state, touch_preview_state,
    update_project_locked, with_project_lock,
};
pub use subtitle_ass::generate_ass;
pub use validate::{IssueSeverity, ValidationIssue, validate_project};
