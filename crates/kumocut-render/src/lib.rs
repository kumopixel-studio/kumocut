pub mod asr;
pub mod audit;
pub mod autocut;
pub mod ffmpeg;
pub mod preview;
pub mod probe;
pub mod render;

pub use asr::{
    AsrBackend, AsrOptions, AsrSegment, AsrTranscript, AsrWord, MockAsrBackend,
    OpenAiWhisperHttpBackend, TranscriptImportBackend, WhisperCliBackend,
    apply_transcript_to_project, transcribe_media,
};
pub use audit::{AudioAuditReport, SilentSpan, audit_audio};
pub use autocut::{
    AutoCutMode, SceneCutReport, SilenceCutReport, TimeRange, auto_cut_into_project,
    detect_scene_cuts, detect_silence_gaps,
};
pub use ffmpeg::{
    RenderError, ensure_ffmpeg, ensure_ffprobe, escape_ffmpeg_filter_path, find_default_font,
};
pub use preview::{ContactSheetOptions, ContactSheetResult, generate_contact_sheet};
pub use probe::{MediaProbeInfo, probe_media};
pub use render::{RenderBackend, RenderOptions, RenderResult, render_frame_rgba, render_project};
