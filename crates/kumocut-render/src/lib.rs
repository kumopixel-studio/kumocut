pub mod asr;
pub mod audit;
pub mod autocut;
pub mod broll;
pub mod director;
pub mod docu;
pub mod face;
pub mod ffmpeg;
pub mod grade;
pub mod highlight;
pub mod hw;
pub mod ingest;
pub mod music_remix;
pub mod preview;
pub mod probe;
pub mod providers;
pub mod reframe;
pub mod render;
pub mod shorts;
pub mod social;
pub mod storyboard;
pub mod text_edit;
pub mod thumbnail;
pub mod voice;

pub use asr::{
    AsrBackend, AsrOptions, AsrSegment, AsrTranscript, AsrWord, FfmpegWhisperBackend,
    MockAsrBackend, OpenAiWhisperHttpBackend, TranscriptImportBackend, WhisperCliBackend,
    apply_transcript_to_project, build_ffmpeg_whisper_filter,
    build_ffmpeg_whisper_filter_with_opts, clean_chinese_asr_text, default_whisper_model_dir,
    download_whisper_model, download_whisper_model_from_url, escape_whisper_filter_path,
    parse_ffmpeg_whisper_jsonl_str, resolve_whisper_model_path, transcribe_media,
    whisper_model_path,
};
pub use audit::{
    AudioAuditReport, AudioContinuityIssue, AudioContinuityReport, AudioEnergyReport,
    AudioMixBalanceReport, AudioSection, BakedTextAuditIssue, BakedTextAuditReport,
    BeatSnapAdjustment, BeatSnapReport, BlankFrameAuditReport, BlankFrameIssue, ClipColorStats,
    ClipFramingAuditReport, ClipFramingIssue, ColorConsistencyIssue, ColorConsistencyReport,
    CutContinuityReport, CutJumpInfo, DialogueOverlapAuditReport, DialogueOverlapIssue,
    EnergyPoint, EyeTraceAuditReport, EyeTraceIssue, PacingRiskZone, RetentionPacingReport,
    ShotBoundaryAuditReport, ShotBoundaryIssue, SilentSpan, SpeechCutAuditReport, SpeechCutIssue,
    StoryCoherenceMismatch, StoryCoherenceReport, SubtitleContrastSample, SubtitleHygieneIssue,
    SubtitleHygieneReport, SubtitleReadabilityReport, TitleFramingAuditReport, TitleFramingIssue,
    TransitionHarmonyIssue, TransitionHarmonyReport, VisualOverlayAuditReport, VisualOverlayIssue,
    VisualPacingAuditReport, VisualPacingIssue, analyze_audio_energy,
    analyze_audio_energy_with_spacing, audit_audio, audit_audio_continuity,
    audit_audio_mix_balance, audit_baked_text_collisions, audit_blank_frames, audit_clip_framing,
    audit_color_consistency, audit_cut_continuity, audit_dialogue_overlaps, audit_eyetrace_framing,
    audit_retention_pacing, audit_shot_boundaries, audit_speech_cuts, audit_story_coherence,
    audit_subtitle_hygiene, audit_subtitle_readability, audit_title_framing,
    audit_transition_harmony, audit_visual_overlays, audit_visual_pacing,
    estimate_vector_overlay_bbox, probe_clip_color_stats, snap_timeline_to_beats,
    vector_overlays_collide,
};
pub use autocut::{
    AutoCutMode, SceneCutReport, SilenceCutReport, TimeRange, auto_cut_into_project,
    detect_scene_cuts, detect_scene_cuts_in_range, detect_scene_cuts_in_range_with_margin,
    detect_silence_gaps, snap_range_to_cuts, snap_time_to_cuts,
};
pub use broll::{
    AspectExportItem, BrollBeatQuery, BrollCandidate, BrollMatchAssignment,
    MultiAspectExportReport, SyncBrollToVoReport, export_multi_aspect, extract_bilingual_terms,
    match_broll_to_script, split_text_into_semantic_clauses, sync_broll_to_vo,
};
pub use director::{
    DirectorAutoEditOptions, DirectorAutoEditReport, DirectorGenre, DirectorMasterFinishReport,
    DirectorPolishReport, DirectorReviewPackReport, MediaLibraryEntry, MediaLibraryReport,
    SocialDeliveryPackReport, analyze_media_library, build_social_delivery_pack,
    director_auto_edit, director_master_finish, director_polish, director_review_pack,
    parse_chapter_list,
};
pub use docu::{
    DocuAuditIssue, DocuAuditReport, DocuBundleReport, GapPlanReport, NarrationGap,
    NarrationSynthReport, audit_documentary, export_documentary_bundle, narration_cache_key,
    plan_documentary_gaps, synth_narration_segment,
};
pub use face::{
    DetectedFace, FaceLandmarks, FrameFaces, YUNET_MODEL_FILENAME, YUNET_MODEL_URL, YuNetDetector,
    default_face_model_path, detect_faces_in_clip, download_face_model,
    download_face_model_from_url,
};
pub use ffmpeg::{
    RenderError, ensure_ffmpeg, ensure_ffprobe, escape_ffmpeg_filter_path, find_default_font,
};
pub use grade::{
    AutoFixReport, AutoGradeClipResult, AutoGradeReport, AutoMixBalanceReport, BrandKitOptions,
    BrandKitReport, CinemaLookReport, OverlayAdjustment, OverlayCollisionReport,
    PublishReadinessReport, QualityGateReport, SafeZoneAdjustment, SafeZoneFixReport,
    apply_brand_kit, apply_genre_cinema_look, audit_publish_readiness, auto_balance_audio_mix,
    auto_fix_quality_gate, auto_grade_project, clamp_tracks_to_timeline_duration,
    evaluate_quality_gate, fix_vertical_safe_zones, resolve_vector_overlay_collisions,
};
pub use highlight::{
    HighlightSelectionReport, HighlightWindow, ShotSimilarityReport, compare_media_shots,
    detect_active_non_blank_span, select_best_clip_segment,
    select_best_clip_segment_with_face_weight, shot_signature_distance,
};
pub use hw::{
    HwEncoderInfo, HwEncoderKind, ProxyClipItem, ProxyGenerationReport,
    detect_available_hw_encoders, generate_project_proxies, preferred_hw_h264_codec,
};
pub use ingest::{IngestOptions, IngestResult, ingest_media};
pub use music_remix::{
    BgmRemixReport, EnhanceSpeechReport, enhance_speech_file, remix_bgm_to_duration,
    voice_preset_filter,
};
pub use preview::{ContactSheetOptions, ContactSheetResult, generate_contact_sheet};
pub use probe::{MediaProbeInfo, probe_media};
pub use providers::{
    AccountAuthMode, AccountProfile, ModelProfile, ProviderConfig, ProviderKind,
    ProviderProbeReport, ProviderRegistry, WorkflowPreset, probe_provider_account,
};
pub use reframe::{
    AutoPunchInReport, AutoReframeClipReport, AutoReframeReport, ReframeMode, SubjectSample,
    SubjectTrajectory, apply_edge_safe_blur_fill, auto_punch_in_project, auto_reframe_project,
    auto_reframe_project_with_mode, exact_portrait_crop_x, find_face_subtitle_overlaps,
    portrait_visible_x_range, probe_subject_trajectory, probe_subject_trajectory_with_mode,
};
pub use render::{RenderBackend, RenderOptions, RenderResult, render_frame_rgba, render_project};
pub use shorts::{
    ShortCandidate, ShortsExtractReport, build_short_project_from_candidate, extract_viral_shorts,
    try_auto_transcribe_for_shorts,
};
pub use social::{
    AmbienceDuckClipItem, AmbienceDuckReport, AutoChapterItem, AutoChaptersReport,
    AutoSfxPlacement, AutoSfxReport, BakedTextCleanItem, BakedTextCleanReport, BakedTextReport,
    BlankFrameCleanItem, BlankFrameCleanReport, ChapterCardsReport, ClimaxStingItem,
    ClimaxStingReport, ClosingHeroShotReport, ColdOpenHookReport, CutSeamSmoothItem,
    CutSeamSmoothReport, DialogueCutSnapItem, DialogueCutSnapReport, DialogueJCutItem,
    DialogueJCutReport, DialogueOverlapCleanItem, DialogueOverlapCleanReport, EndCardReport,
    EyeTraceOptItem, EyeTraceOptReport, FocalKenBurnsItem, FocalKenBurnsReport, FramingBarsReport,
    GifExportOptions, GifExportReport, LiveAmbienceBalanceReport, LiveAmbienceClipItem,
    MusicBreathDropItem, MusicBreathReport, OutroBreathingHoldReport, OverlayCutSnapItem,
    OverlayCutSnapReport, OverlaySubjectMoveItem, PacingCurveClipItem, PacingCurveReport,
    PatternInterruptItem, PatternInterruptReport, RiserImpactComboItem, RiserImpactReport,
    ShotBoundaryCleanItem, ShotBoundaryCleanReport, ShotColorMatchItem, ShotColorMatchReport,
    SmartTransitionPlacement, SmartTransitionReport, SpeechCutAdjustment, SpeechCutAlignReport,
    SpeechCutCleanItem, SpeechCutCleanReport, SpeedRampItem, SpeedRampReport,
    StoryboardSheetReport, StoryboardShot, SubjectOverlayDodgeReport, SubtitleEmphasisItem,
    SubtitleEmphasisReport, SubtitleHygieneHealReport, SubtitlePhrasingItem,
    SubtitlePhrasingReport, SubtitlePolishItem, SubtitlePolishReport, TitleFramingFixItem,
    TitleFramingFixReport, TransitionRebalanceReport, VectorSfxItem, VectorSfxReport,
    VisualProfileReport, align_cuts_to_speech, apply_breathing_end_card,
    apply_choreographed_speed_ramps, apply_dialogue_j_cuts, apply_focal_ken_burns,
    apply_outro_breathing_hold, apply_smart_transitions, apply_smart_transitions_with_l_cut,
    auto_generate_chapters, auto_sfx_project, balance_live_ambience, build_chapter_cards,
    build_cold_open_hook, clean_baked_text_windows, clean_blank_frames, clean_dialogue_overlaps,
    clean_shot_boundaries, clean_speech_cuts, detect_framing_bars, detect_media_baked_text,
    duck_clip_ambience_for_voiceover, emphasize_subtitle_keywords, export_animated_preview,
    export_project_storyboard, export_project_storyboard_with_cover, fix_title_framing,
    heal_subtitle_hygiene, inject_climax_stings, inject_music_breath_dropouts,
    inject_pattern_interrupts, inject_riser_impact_combos, match_shot_color_consistency,
    optimize_eyetrace_framing, polish_subtitles, probe_media_visual_profile,
    rebalance_genre_transitions, rebalance_subtitle_phrasing, reposition_overlays_for_subject,
    shape_pacing_curve, smooth_cut_luminance_seams, snap_dialogue_cuts_to_silence,
    snap_overlays_to_cuts, spot_vector_sfx, upgrade_closing_hero_shot,
};
pub use storyboard::{AnalyzeOptions, ShotInfo, VideoAnalysisDossier, analyze_video};
pub use text_edit::{
    EditableTranscript, TextEditOptions, TextEditReport, TokenKind, TranscriptToken,
    apply_text_edits, build_editable_transcript, build_editable_transcript_from_subtitles,
    is_filler_word,
};
pub use thumbnail::{
    ThumbnailCandidate, ThumbnailLayout, ThumbnailPosterReport, apply_bottom_gradient_scrim,
    extract_best_thumbnail_candidates, render_project_thumbnail_poster,
    render_project_thumbnail_poster_with_layout, render_thumbnail_poster,
    render_thumbnail_poster_with_layout,
};
pub use voice::{
    VoiceSegment, VoiceSynthOptions, VoiceSynthResult, group_words_into_segments,
    parse_vtt_segments, synthesize_voiceover,
};
