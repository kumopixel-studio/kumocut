pub mod history;
pub mod model;
pub mod ops;
pub mod subtitle_ass;
pub mod validate;

pub use history::{HistoryStore, history_path, push_undo_snapshot, redo, undo};
pub use model::{
    BgmClip, CanvasConfig, EffectKind, FitMode, LutConfig, ProjectPreset, SfxClip, SubtitleItem,
    SubtitlePosition, SubtitleStyle, TimelineProject, VideoClip, VideoEffect,
};
pub use ops::{
    ClipSpan, SfxPlacement, TimelineError, TimelineInspection, load_project, save_project,
};
pub use subtitle_ass::generate_ass;
pub use validate::{IssueSeverity, ValidationIssue, validate_project};
