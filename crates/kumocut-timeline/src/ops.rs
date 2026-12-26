use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::model::{
    AudioBedClip, AudioBedKind, BgmClip, BlendMode, ChromaKeyConfig, CinemaStyleConfig, ClipMotion,
    DuckingRule, EffectKind, FitMode, Keyframe, KeyframeProperty, LutConfig, OverlayClip,
    OverlayKind, OverlayLayer, ProjectPreset, SfxClip, SidechainSource, SplitScreenLayout,
    SubtitleAnimation, SubtitleItem, SubtitlePosition, SubtitleStyle, TIMELINE_SCHEMA_VERSION,
    TimedWord, TimelineMarker, TimelineProject, TimelineTransition, TransitionKind,
    VectorOverlayItem, VectorOverlayKind, VideoClip, VideoEffect, WeChatTheme,
    effective_transition_overlap_sec,
};
use crate::preview_state::{acquire_project_lock, atomic_write_file};
use crate::validate::{ValidationIssue, validate_project};

#[derive(Debug, Error)]
pub enum TimelineError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("JSON serialization error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("invalid clip range: in_sec ({in_sec}) must be < out_sec ({out_sec})")]
    InvalidClipRange { in_sec: f64, out_sec: f64 },
    #[error("invalid time range: start_sec ({start_sec}) must be < end_sec ({end_sec})")]
    InvalidTimeRange { start_sec: f64, end_sec: f64 },
    #[error("invalid offset {offset_sec} for clip '{id}' (duration {duration_sec})")]
    InvalidSplitOffset {
        id: String,
        offset_sec: f64,
        duration_sec: f64,
    },
    #[error("clip or item '{0}' not found")]
    ItemNotFound(String),
    #[error("invalid parameter: {0}")]
    InvalidParam(String),
    #[error("no undo history available")]
    NothingToUndo,
    #[error("no redo history available")]
    NothingToRedo,
}

fn default_clip_speed_val() -> f64 {
    1.0
}

fn default_batch_volume() -> f32 {
    1.0
}

fn default_batch_one_f32() -> f32 {
    1.0
}

fn default_batch_one_f64() -> f64 {
    1.0
}

fn default_batch_half() -> f64 {
    0.5
}

fn default_batch_sfx_db() -> f32 {
    -6.0
}

fn default_batch_bgm_db() -> f32 {
    -18.0
}

fn default_batch_true() -> bool {
    true
}

fn default_batch_fade_in() -> f64 {
    0.3
}

fn default_batch_fade_out() -> f64 {
    0.5
}

fn default_batch_threshold_db() -> f32 {
    -28.0
}

fn default_batch_ratio() -> f32 {
    6.0
}

fn default_batch_attack_ms() -> f64 {
    20.0
}

fn default_batch_release_ms() -> f64 {
    250.0
}

fn default_batch_duck_db() -> f32 {
    -12.0
}

fn default_batch_author() -> String {
    "ai".to_string()
}

/// Declarative timeline mutation operation applied atomically via `TimelineProject::apply_batch`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum TimelineBatchOp {
    AddClip {
        source: String,
        in_sec: f64,
        out_sec: f64,
        #[serde(default = "default_batch_volume")]
        volume: f32,
        #[serde(default)]
        mute: bool,
        #[serde(default)]
        fit_mode: FitMode,
        #[serde(default = "default_clip_speed_val")]
        speed: f64,
        #[serde(default)]
        speed_end: Option<f64>,
        #[serde(default)]
        motion: ClipMotion,
        #[serde(default)]
        brightness: f32,
        #[serde(default = "default_batch_one_f32")]
        contrast: f32,
        #[serde(default = "default_batch_one_f32")]
        saturation: f32,
        #[serde(default)]
        audio_lead_sec: f64,
        #[serde(default)]
        audio_lag_sec: f64,
    },
    UpdateClip {
        id: String,
        #[serde(default)]
        in_sec: Option<f64>,
        #[serde(default)]
        out_sec: Option<f64>,
        #[serde(default)]
        volume: Option<f32>,
        #[serde(default)]
        mute: Option<bool>,
        #[serde(default)]
        speed: Option<f64>,
        #[serde(default)]
        speed_end: Option<f64>,
        #[serde(default)]
        clear_speed_end: bool,
        #[serde(default)]
        motion: Option<ClipMotion>,
        #[serde(default)]
        brightness: Option<f32>,
        #[serde(default)]
        contrast: Option<f32>,
        #[serde(default)]
        saturation: Option<f32>,
        #[serde(default)]
        audio_lead_sec: Option<f64>,
        #[serde(default)]
        audio_lag_sec: Option<f64>,
    },
    SplitClip {
        id: String,
        offset_sec: f64,
    },
    AddTransition {
        after_clip_index: usize,
        kind: TransitionKind,
        duration_sec: f64,
    },
    AddSfx {
        source: String,
        at_sec: f64,
        #[serde(default)]
        hit_point_sec: f64,
        #[serde(default)]
        trim_start_sec: f64,
        #[serde(default)]
        duration_sec: Option<f64>,
        #[serde(default = "default_batch_sfx_db")]
        volume_db: f32,
        #[serde(default)]
        asset_id: Option<String>,
    },
    AddBgm {
        source: String,
        #[serde(default)]
        source_in_sec: f64,
        #[serde(default)]
        start_sec: f64,
        #[serde(default)]
        end_sec: Option<f64>,
        #[serde(default = "default_batch_bgm_db")]
        volume_db: f32,
        #[serde(default = "default_batch_true")]
        loop_audio: bool,
        #[serde(default = "default_batch_fade_in")]
        fade_in_sec: f64,
        #[serde(default = "default_batch_fade_out")]
        fade_out_sec: f64,
        #[serde(default)]
        asset_id: Option<String>,
    },
    UpdateBgm {
        id: String,
        #[serde(default)]
        source_in_sec: Option<f64>,
        #[serde(default)]
        start_sec: Option<f64>,
        #[serde(default)]
        end_sec: Option<f64>,
        #[serde(default)]
        clear_end: bool,
        #[serde(default)]
        volume_db: Option<f32>,
        #[serde(default)]
        fade_in_sec: Option<f64>,
        #[serde(default)]
        fade_out_sec: Option<f64>,
        #[serde(default)]
        loop_audio: Option<bool>,
    },
    AddDucking {
        #[serde(default)]
        target_bgm_id: Option<String>,
        #[serde(default)]
        sidechain_source: SidechainSource,
        #[serde(default = "default_batch_threshold_db")]
        threshold_db: f32,
        #[serde(default = "default_batch_ratio")]
        ratio: f32,
        #[serde(default = "default_batch_attack_ms")]
        attack_ms: f64,
        #[serde(default = "default_batch_release_ms")]
        release_ms: f64,
        #[serde(default = "default_batch_duck_db")]
        duck_depth_db: f32,
    },
    AddSubtitle {
        start_sec: f64,
        end_sec: f64,
        text: String,
        #[serde(default)]
        style: SubtitleStyle,
        #[serde(default)]
        position: SubtitlePosition,
        #[serde(default)]
        animation: SubtitleAnimation,
        #[serde(default)]
        fade_in_ms: Option<u32>,
        #[serde(default)]
        fade_out_ms: Option<u32>,
    },
    UpdateSubtitle {
        id: String,
        #[serde(default)]
        text: Option<String>,
        #[serde(default)]
        start_sec: Option<f64>,
        #[serde(default)]
        end_sec: Option<f64>,
        #[serde(default)]
        style: Option<SubtitleStyle>,
        #[serde(default)]
        position: Option<SubtitlePosition>,
        #[serde(default)]
        animation: Option<SubtitleAnimation>,
        #[serde(default)]
        fade_in_ms: Option<u32>,
        #[serde(default)]
        fade_out_ms: Option<u32>,
    },
    AddOverlay {
        source: String,
        #[serde(default)]
        kind: OverlayKind,
        #[serde(default)]
        layer: OverlayLayer,
        #[serde(default)]
        in_sec: f64,
        out_sec: f64,
        #[serde(default)]
        timeline_start_sec: f64,
        #[serde(default)]
        x: f64,
        #[serde(default)]
        y: f64,
        #[serde(default = "default_batch_one_f64")]
        width: f64,
        #[serde(default = "default_batch_one_f64")]
        height: f64,
        #[serde(default = "default_batch_one_f32")]
        opacity: f32,
        #[serde(default)]
        fade_in_sec: f64,
        #[serde(default)]
        fade_out_sec: f64,
        #[serde(default)]
        blend_mode: BlendMode,
        #[serde(default)]
        chroma_key: Option<ChromaKeyConfig>,
        #[serde(default = "default_batch_volume")]
        volume: f32,
        #[serde(default = "default_batch_true")]
        mute: bool,
        #[serde(default)]
        border_width: u32,
        #[serde(default)]
        border_color: Option<String>,
        #[serde(default)]
        keyframes: Vec<Keyframe>,
    },
    AddAudioBed {
        source: String,
        #[serde(default)]
        kind: AudioBedKind,
        #[serde(default)]
        source_in_sec: f64,
        #[serde(default)]
        start_sec: f64,
        #[serde(default)]
        end_sec: Option<f64>,
        #[serde(default)]
        volume_db: f32,
        #[serde(default)]
        loop_audio: bool,
        #[serde(default = "default_batch_fade_in")]
        fade_in_sec: f64,
        #[serde(default = "default_batch_fade_out")]
        fade_out_sec: f64,
        #[serde(default)]
        voice_polish: bool,
        #[serde(default)]
        keyframes: Vec<Keyframe>,
    },
    AddVectorOverlay {
        start_sec: f64,
        end_sec: f64,
        #[serde(default = "default_batch_half")]
        x: f64,
        #[serde(default = "default_batch_half")]
        y: f64,
        kind: VectorOverlayKind,
        #[serde(default)]
        keyframes: Vec<Keyframe>,
    },
    AddKeyframe {
        id: String,
        keyframe: Keyframe,
    },
    SetCinema {
        #[serde(default)]
        cinema: Option<CinemaStyleConfig>,
    },
    AddEffect {
        start_sec: f64,
        kind: EffectKind,
    },
    AddMarker {
        time_sec: f64,
        label: String,
        #[serde(default = "default_batch_author")]
        author: String,
        #[serde(default)]
        color: Option<String>,
        #[serde(default)]
        note: Option<String>,
    },
    Remove {
        id: String,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClipSpan {
    pub id: String,
    pub source: String,
    pub in_sec: f64,
    pub out_sec: f64,
    pub timeline_start_sec: f64,
    pub timeline_end_sec: f64,
    pub duration_sec: f64,
    pub volume: f32,
    pub mute: bool,
    pub fit_mode: FitMode,
    #[serde(default = "default_clip_speed_val")]
    pub speed: f64,
    #[serde(default)]
    pub speed_end: Option<f64>,
    #[serde(default)]
    pub motion: ClipMotion,
    #[serde(default)]
    pub brightness: f32,
    #[serde(default = "default_batch_one_f32")]
    pub contrast: f32,
    #[serde(default = "default_batch_one_f32")]
    pub saturation: f32,
    #[serde(default)]
    pub audio_lead_sec: f64,
    #[serde(default)]
    pub audio_lag_sec: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SfxPlacement {
    pub id: String,
    pub source: String,
    pub at_sec: f64,
    pub hit_point_sec: f64,
    pub effective_start_sec: f64,
    pub effective_trim_start_sec: f64,
    pub volume_db: f32,
    pub asset_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TimelineInspection {
    pub schema_version: u32,
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub total_duration_sec: f64,
    pub video_clip_count: usize,
    pub sfx_count: usize,
    pub bgm_count: usize,
    #[serde(default)]
    pub audio_bed_count: usize,
    pub subtitle_count: usize,
    pub effect_count: usize,
    #[serde(default)]
    pub overlay_count: usize,
    #[serde(default)]
    pub transition_count: usize,
    #[serde(default)]
    pub ducking_count: usize,
    #[serde(default)]
    pub vector_overlay_count: usize,
    #[serde(default)]
    pub marker_count: usize,
    pub video_clips: Vec<ClipSpan>,
    pub sfx_placements: Vec<SfxPlacement>,
    pub bgm_track: Vec<BgmClip>,
    #[serde(default)]
    pub audio_beds: Vec<AudioBedClip>,
    pub subtitle_track: Vec<SubtitleItem>,
    pub effects: Vec<VideoEffect>,
    pub lut: Option<LutConfig>,
    #[serde(default)]
    pub cinema: Option<CinemaStyleConfig>,
    #[serde(default)]
    pub overlay_track: Vec<OverlayClip>,
    #[serde(default)]
    pub transitions: Vec<TimelineTransition>,
    #[serde(default)]
    pub ducking: Vec<DuckingRule>,
    #[serde(default)]
    pub vector_overlays: Vec<VectorOverlayItem>,
    #[serde(default)]
    pub markers: Vec<TimelineMarker>,
    pub issues: Vec<ValidationIssue>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OverlayParams {
    pub source: String,
    pub kind: OverlayKind,
    pub layer: OverlayLayer,
    pub in_sec: f64,
    pub out_sec: f64,
    pub timeline_start_sec: f64,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub fit_mode: Option<FitMode>,
    pub opacity: f32,
    pub fade_in_sec: f64,
    pub fade_out_sec: f64,
    pub blend_mode: BlendMode,
    pub chroma_key: Option<ChromaKeyConfig>,
    pub volume: f32,
    pub mute: bool,
    pub border_width: u32,
    pub border_color: Option<String>,
}

impl Default for OverlayParams {
    fn default() -> Self {
        Self {
            source: String::new(),
            kind: OverlayKind::Pip,
            layer: OverlayLayer::UnderCinema,
            in_sec: 0.0,
            out_sec: 0.0,
            timeline_start_sec: 0.0,
            x: 0.0,
            y: 0.0,
            width: 1.0,
            height: 1.0,
            fit_mode: None,
            opacity: 1.0,
            fade_in_sec: 0.0,
            fade_out_sec: 0.0,
            blend_mode: BlendMode::Normal,
            chroma_key: None,
            volume: 1.0,
            mute: true,
            border_width: 0,
            border_color: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct AudioBedParams {
    pub source: String,
    pub kind: AudioBedKind,
    pub source_in_sec: f64,
    pub start_sec: f64,
    pub end_sec: Option<f64>,
    pub volume_db: f32,
    pub loop_audio: bool,
    pub fade_in_sec: f64,
    pub fade_out_sec: f64,
    pub voice_polish: bool,
    pub voice_preset: crate::model::VoicePolishPreset,
}

impl Default for AudioBedParams {
    fn default() -> Self {
        Self {
            source: String::new(),
            kind: AudioBedKind::Voiceover,
            source_in_sec: 0.0,
            start_sec: 0.0,
            end_sec: None,
            volume_db: 0.0,
            loop_audio: false,
            fade_in_sec: 0.05,
            fade_out_sec: 0.12,
            voice_polish: true,
            voice_preset: crate::model::VoicePolishPreset::Standard,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct DuckingParams {
    pub target_bgm_id: Option<String>,
    pub sidechain_source: SidechainSource,
    pub threshold_db: f32,
    pub ratio: f32,
    pub attack_ms: f64,
    pub release_ms: f64,
    pub duck_depth_db: f32,
}

impl Default for DuckingParams {
    fn default() -> Self {
        Self {
            target_bgm_id: None,
            sidechain_source: SidechainSource::MainDialogue,
            threshold_db: -28.0,
            ratio: 6.0,
            attack_ms: 20.0,
            release_ms: 250.0,
            duck_depth_db: -12.0,
        }
    }
}

impl TimelineProject {
    pub fn new_with_preset(name: impl Into<String>, preset: ProjectPreset) -> Self {
        Self {
            schema_version: TIMELINE_SCHEMA_VERSION,
            name: name.into(),
            canvas: preset.canvas_config(),
            next_id_counters: BTreeMap::new(),
            video_track: Vec::new(),
            sfx_track: Vec::new(),
            bgm_track: Vec::new(),
            audio_beds: Vec::new(),
            subtitle_track: Vec::new(),
            effects: Vec::new(),
            lut: None,
            cinema: None,
            overlay_track: Vec::new(),
            transitions: Vec::new(),
            ducking: Vec::new(),
            vector_overlays: Vec::new(),
            audio_visualizer: None,
            room_tone_db: None,
            markers: Vec::new(),
            docu_mode: crate::model::DocuEditMode::default(),
            docu_style: crate::model::DocuNarrativeStyle::default(),
            protected_zones: Vec::new(),
            narration_segments: Vec::new(),
            original_duck_db: None,
            target_lufs: None,
            subtitle_scrim: false,
        }
    }

    pub fn alloc_id(&mut self, prefix: &str) -> String {
        let counter = self.next_id_counters.entry(prefix.to_string()).or_insert(0);
        *counter += 1;
        format!("{prefix}{}", *counter)
    }

    fn compute_video_spans(&self) -> (Vec<ClipSpan>, f64) {
        let mut cursor = 0.0;
        let mut spans = Vec::with_capacity(self.video_track.len());
        let n = self.video_track.len();

        for (i, clip) in self.video_track.iter().enumerate() {
            if i > 0
                && let Some(tr) = self
                    .transitions
                    .iter()
                    .find(|t| t.after_clip_index == i - 1)
            {
                let left_dur = self.video_track[i - 1].duration_sec();
                let right_dur = clip.duration_sec();
                let overlap =
                    effective_transition_overlap_sec(left_dur, right_dur, tr.duration_sec);
                cursor = (cursor - overlap).max(0.0);
            }

            let dur = clip.duration_sec();
            let span = ClipSpan {
                id: clip.id.clone(),
                source: clip.source.clone(),
                in_sec: clip.in_sec,
                out_sec: clip.out_sec,
                timeline_start_sec: cursor,
                timeline_end_sec: cursor + dur,
                duration_sec: dur,
                volume: clip.volume,
                mute: clip.mute,
                fit_mode: clip.fit_mode,
                speed: clip.effective_speed(),
                speed_end: clip.speed_end,
                motion: clip.motion,
                brightness: clip.brightness,
                contrast: clip.contrast,
                saturation: clip.saturation,
                audio_lead_sec: clip.audio_lead_sec,
                audio_lag_sec: clip.audio_lag_sec,
            };
            cursor += dur;
            spans.push(span);
        }

        if n == 0 {
            return (spans, 0.0);
        }
        (spans, cursor)
    }

    pub fn total_duration_sec(&self) -> f64 {
        self.compute_video_spans().1
    }

    pub fn add_video_clip(
        &mut self,
        source: impl Into<String>,
        in_sec: f64,
        out_sec: f64,
        volume: f32,
        mute: bool,
        fit_mode: FitMode,
    ) -> Result<String, TimelineError> {
        if in_sec < 0.0 || out_sec <= in_sec {
            return Err(TimelineError::InvalidClipRange { in_sec, out_sec });
        }
        if volume < 0.0 {
            return Err(TimelineError::InvalidParam(
                "volume must be non-negative".to_string(),
            ));
        }
        let id = self.alloc_id("v");
        self.video_track.push(VideoClip {
            id: id.clone(),
            source: source.into(),
            in_sec,
            out_sec,
            volume,
            mute,
            fit_mode,
            speed: 1.0,
            preserve_pitch: true,
            optical_flow: false,
            speed_end: None,
            motion: ClipMotion::None,
            brightness: 0.0,
            contrast: 1.0,
            saturation: 1.0,
            crop_x: 0.0,
            crop_y: 0.0,
            audio_lead_sec: 0.0,
            audio_lag_sec: 0.0,
            keyframes: Vec::new(),
        });
        Ok(id)
    }

    pub fn split_video_clip(
        &mut self,
        clip_id: &str,
        offset_in_clip_sec: f64,
    ) -> Result<(String, String), TimelineError> {
        let idx = self
            .video_track
            .iter()
            .position(|c| c.id == clip_id)
            .ok_or_else(|| TimelineError::ItemNotFound(clip_id.to_string()))?;

        let duration_sec = self.video_track[idx].duration_sec();
        if offset_in_clip_sec <= 0.0 || offset_in_clip_sec >= duration_sec {
            return Err(TimelineError::InvalidSplitOffset {
                id: clip_id.to_string(),
                offset_sec: offset_in_clip_sec,
                duration_sec,
            });
        }

        let (src_offset, v_mid) =
            self.video_track[idx].map_output_offset_to_source(offset_in_clip_sec);
        let split_at = self.video_track[idx].in_sec + src_offset;
        let original = self.video_track[idx].clone();
        let has_ramp = original.has_speed_ramp();
        let right_id = self.alloc_id("v");

        let mut left_keyframes = Vec::new();
        let mut right_keyframes = Vec::new();
        for kf in &original.keyframes {
            if kf.time_sec <= offset_in_clip_sec {
                left_keyframes.push(kf.clone());
            } else {
                let mut rkf = kf.clone();
                rkf.time_sec -= offset_in_clip_sec;
                right_keyframes.push(rkf);
            }
        }

        let left = VideoClip {
            out_sec: split_at,
            speed_end: if has_ramp { Some(v_mid) } else { None },
            audio_lag_sec: 0.0,
            keyframes: left_keyframes,
            ..original.clone()
        };
        let right = VideoClip {
            id: right_id.clone(),
            in_sec: split_at,
            speed: if has_ramp { v_mid } else { original.speed },
            audio_lead_sec: 0.0,
            keyframes: right_keyframes,
            ..original
        };

        self.video_track[idx] = left;
        self.video_track.insert(idx + 1, right);

        for tr in &mut self.transitions {
            if tr.after_clip_index >= idx {
                tr.after_clip_index += 1;
            }
        }

        Ok((clip_id.to_string(), right_id))
    }

    pub fn add_overlay(&mut self, params: OverlayParams) -> Result<String, TimelineError> {
        if params.source.trim().is_empty() {
            return Err(TimelineError::InvalidParam(
                "overlay source cannot be empty".to_string(),
            ));
        }
        if params.in_sec < 0.0 || params.out_sec <= params.in_sec {
            return Err(TimelineError::InvalidClipRange {
                in_sec: params.in_sec,
                out_sec: params.out_sec,
            });
        }
        if params.timeline_start_sec < 0.0 {
            return Err(TimelineError::InvalidParam(
                "timeline_start_sec must be non-negative".to_string(),
            ));
        }
        if params.width <= 0.0 || params.height <= 0.0 {
            return Err(TimelineError::InvalidParam(
                "overlay width and height must be positive".to_string(),
            ));
        }
        if params.volume < 0.0 {
            return Err(TimelineError::InvalidParam(
                "volume must be non-negative".to_string(),
            ));
        }
        if !params.fade_in_sec.is_finite()
            || params.fade_in_sec < 0.0
            || !params.fade_out_sec.is_finite()
            || params.fade_out_sec < 0.0
        {
            return Err(TimelineError::InvalidParam(
                "overlay fade durations must be finite and non-negative".to_string(),
            ));
        }

        let id = self.alloc_id("ov");
        self.overlay_track.push(OverlayClip {
            id: id.clone(),
            source: params.source,
            kind: params.kind,
            layer: params.layer,
            in_sec: params.in_sec,
            out_sec: params.out_sec,
            timeline_start_sec: params.timeline_start_sec,
            x: params.x,
            y: params.y,
            width: params.width,
            height: params.height,
            fit_mode: params.fit_mode,
            opacity: params.opacity,
            fade_in_sec: params.fade_in_sec,
            fade_out_sec: params.fade_out_sec,
            blend_mode: params.blend_mode,
            chroma_key: params.chroma_key,
            volume: params.volume,
            mute: params.mute,
            border_width: params.border_width,
            border_color: params.border_color,
            keyframes: Vec::new(),
        });
        Ok(id)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn add_split_screen(
        &mut self,
        left_source: impl Into<String>,
        right_source: impl Into<String>,
        left_in_sec: f64,
        right_in_sec: f64,
        timeline_start_sec: f64,
        duration_sec: f64,
        layout: SplitScreenLayout,
        border_width: u32,
        border_color: Option<String>,
        left_label: Option<String>,
        right_label: Option<String>,
        accent_color: Option<String>,
    ) -> Result<Vec<String>, TimelineError> {
        if duration_sec <= 0.0 || !duration_sec.is_finite() {
            return Err(TimelineError::InvalidParam(
                "split-screen duration_sec must be finite and > 0".to_string(),
            ));
        }
        let bw = border_width.min(24);
        let bcol = border_color.or_else(|| Some("#FFFFFF".to_string()));
        let (x1, y1, w1, h1, x2, y2, w2, h2) = match layout {
            SplitScreenLayout::SideBySide => (0.0, 0.0, 0.495, 1.0, 0.505, 0.0, 0.495, 1.0),
            SplitScreenLayout::TopBottom => (0.0, 0.0, 1.0, 0.495, 0.0, 0.505, 1.0, 0.495),
        };
        let mut ids = Vec::new();
        ids.push(self.add_overlay(OverlayParams {
            source: left_source.into(),
            kind: OverlayKind::Pip,
            layer: OverlayLayer::UnderCinema,
            in_sec: left_in_sec.max(0.0),
            out_sec: left_in_sec.max(0.0) + duration_sec,
            timeline_start_sec: timeline_start_sec.max(0.0),
            x: x1,
            y: y1,
            width: w1,
            height: h1,
            fit_mode: Some(FitMode::Cover),
            border_width: bw,
            border_color: bcol.clone(),
            mute: true,
            ..Default::default()
        })?);
        ids.push(self.add_overlay(OverlayParams {
            source: right_source.into(),
            kind: OverlayKind::Pip,
            layer: OverlayLayer::UnderCinema,
            in_sec: right_in_sec.max(0.0),
            out_sec: right_in_sec.max(0.0) + duration_sec,
            timeline_start_sec: timeline_start_sec.max(0.0),
            x: x2,
            y: y2,
            width: w2,
            height: h2,
            fit_mode: Some(FitMode::Cover),
            border_width: bw,
            border_color: bcol,
            mute: true,
            ..Default::default()
        })?);

        if let (Some(ll), Some(rl)) = (left_label, right_label)
            && !ll.trim().is_empty()
            && !rl.trim().is_empty()
        {
            let lbl_y = match layout {
                SplitScreenLayout::SideBySide => 0.14,
                SplitScreenLayout::TopBottom => 0.50,
            };
            ids.push(self.add_vector_overlay(
                timeline_start_sec.max(0.0),
                timeline_start_sec.max(0.0) + duration_sec,
                0.5,
                lbl_y,
                VectorOverlayKind::CompareLabel {
                    left_label: ll,
                    right_label: rl,
                    accent_color: accent_color.unwrap_or_else(|| "#38BDF8".to_string()),
                    theme: WeChatTheme::Dark,
                },
            )?);
        }

        Ok(ids)
    }

    pub fn add_keyframe(
        &mut self,
        target_id: &str,
        keyframe: Keyframe,
    ) -> Result<(), TimelineError> {
        if keyframe.time_sec < 0.0 || !keyframe.time_sec.is_finite() {
            return Err(TimelineError::InvalidParam(
                "keyframe time_sec must be finite and non-negative".to_string(),
            ));
        }
        if !keyframe.value.is_finite() {
            return Err(TimelineError::InvalidParam(
                "keyframe value must be finite".to_string(),
            ));
        }
        if keyframe.property == KeyframeProperty::Scale && keyframe.value <= 0.0 {
            return Err(TimelineError::InvalidParam(
                "scale keyframe value must be positive".to_string(),
            ));
        }

        if let Some(clip) = self.video_track.iter_mut().find(|c| c.id == target_id) {
            clip.keyframes.push(keyframe);
            clip.keyframes
                .sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
            return Ok(());
        }
        if let Some(ov) = self.overlay_track.iter_mut().find(|c| c.id == target_id) {
            ov.keyframes.push(keyframe);
            ov.keyframes
                .sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
            return Ok(());
        }
        if let Some(vec_ov) = self.vector_overlays.iter_mut().find(|c| c.id == target_id) {
            vec_ov.keyframes.push(keyframe);
            vec_ov
                .keyframes
                .sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
            return Ok(());
        }
        if let Some(bgm) = self.bgm_track.iter_mut().find(|c| c.id == target_id) {
            bgm.keyframes.push(keyframe);
            bgm.keyframes
                .sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
            return Ok(());
        }
        if let Some(bed) = self.audio_beds.iter_mut().find(|c| c.id == target_id) {
            bed.keyframes.push(keyframe);
            bed.keyframes
                .sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
            return Ok(());
        }

        Err(TimelineError::ItemNotFound(target_id.to_string()))
    }

    pub fn add_transition(
        &mut self,
        after_clip_index: usize,
        kind: TransitionKind,
        duration_sec: f64,
    ) -> Result<String, TimelineError> {
        if duration_sec <= 0.0 || !duration_sec.is_finite() {
            return Err(TimelineError::InvalidParam(
                "transition duration_sec must be positive".to_string(),
            ));
        }
        if after_clip_index + 1 >= self.video_track.len() {
            return Err(TimelineError::InvalidParam(format!(
                "after_clip_index ({after_clip_index}) requires at least {} video clips",
                after_clip_index + 2
            )));
        }
        if self
            .transitions
            .iter()
            .any(|t| t.after_clip_index == after_clip_index)
        {
            return Err(TimelineError::InvalidParam(format!(
                "a transition already exists at after_clip_index {after_clip_index}"
            )));
        }
        let id = self.alloc_id("tr");
        self.transitions.push(TimelineTransition {
            id: id.clone(),
            after_clip_index,
            kind,
            duration_sec,
        });
        Ok(id)
    }

    pub fn add_ducking(&mut self, params: DuckingParams) -> Result<String, TimelineError> {
        if params.ratio < 1.0 {
            return Err(TimelineError::InvalidParam(
                "ducking ratio must be >= 1.0".to_string(),
            ));
        }
        if params.attack_ms <= 0.0 || params.release_ms <= 0.0 {
            return Err(TimelineError::InvalidParam(
                "ducking attack_ms and release_ms must be positive".to_string(),
            ));
        }
        if params.duck_depth_db > 0.0 {
            return Err(TimelineError::InvalidParam(
                "duck_depth_db must be <= 0.0".to_string(),
            ));
        }
        let id = self.alloc_id("duck");
        self.ducking.push(DuckingRule {
            id: id.clone(),
            target_bgm_id: params.target_bgm_id,
            sidechain_source: params.sidechain_source,
            threshold_db: params.threshold_db,
            ratio: params.ratio,
            attack_ms: params.attack_ms,
            release_ms: params.release_ms,
            duck_depth_db: params.duck_depth_db,
        });
        Ok(id)
    }

    pub fn add_vector_overlay(
        &mut self,
        start_sec: f64,
        end_sec: f64,
        x: f64,
        y: f64,
        kind: VectorOverlayKind,
    ) -> Result<String, TimelineError> {
        if start_sec < 0.0 || end_sec <= start_sec {
            return Err(TimelineError::InvalidTimeRange { start_sec, end_sec });
        }
        match &kind {
            VectorOverlayKind::WeChatPopup {
                sender, message, ..
            } => {
                if sender.trim().is_empty() || message.trim().is_empty() {
                    return Err(TimelineError::InvalidParam(
                        "wechat popup sender and message cannot be empty".to_string(),
                    ));
                }
            }
            VectorOverlayKind::CharacterNameplate { character_name, .. } => {
                if character_name.trim().is_empty() {
                    return Err(TimelineError::InvalidParam(
                        "character_name cannot be empty".to_string(),
                    ));
                }
            }
            VectorOverlayKind::FancyCaption {
                text, font_size, ..
            } => {
                if text.trim().is_empty() {
                    return Err(TimelineError::InvalidParam(
                        "fancy caption text cannot be empty".to_string(),
                    ));
                }
                if *font_size <= 0.0 {
                    return Err(TimelineError::InvalidParam(
                        "fancy caption font_size must be positive".to_string(),
                    ));
                }
            }
            VectorOverlayKind::LowerThird { title, .. } => {
                if title.trim().is_empty() {
                    return Err(TimelineError::InvalidParam(
                        "lower_third title cannot be empty".to_string(),
                    ));
                }
            }
            VectorOverlayKind::InfoCard { heading, .. } => {
                if heading.trim().is_empty() {
                    return Err(TimelineError::InvalidParam(
                        "info_card heading cannot be empty".to_string(),
                    ));
                }
            }
            VectorOverlayKind::StatCallout { value, .. } => {
                if value.trim().is_empty() {
                    return Err(TimelineError::InvalidParam(
                        "stat_callout value cannot be empty".to_string(),
                    ));
                }
            }
            VectorOverlayKind::ChapterBar { chapters, .. } => {
                if chapters.is_empty() {
                    return Err(TimelineError::InvalidParam(
                        "chapter_bar requires at least one chapter".to_string(),
                    ));
                }
            }
            VectorOverlayKind::CompareLabel {
                left_label,
                right_label,
                ..
            } => {
                if left_label.trim().is_empty() && right_label.trim().is_empty() {
                    return Err(TimelineError::InvalidParam(
                        "compare_label requires at least one label".to_string(),
                    ));
                }
            }
            VectorOverlayKind::QuoteCard { quote, .. } => {
                if quote.trim().is_empty() {
                    return Err(TimelineError::InvalidParam(
                        "quote_card quote cannot be empty".to_string(),
                    ));
                }
            }
            VectorOverlayKind::BarChart { items, .. } => {
                if items.is_empty() {
                    return Err(TimelineError::InvalidParam(
                        "bar_chart requires at least one item".to_string(),
                    ));
                }
                for bi in items {
                    if !bi.value.is_finite() || bi.value < 0.0 {
                        return Err(TimelineError::InvalidParam(format!(
                            "bar_chart item '{}' value must be finite and >= 0",
                            bi.label
                        )));
                    }
                }
            }
            VectorOverlayKind::CalloutPointer { label, .. } => {
                if label.trim().is_empty() {
                    return Err(TimelineError::InvalidParam(
                        "callout_pointer label cannot be empty".to_string(),
                    ));
                }
            }
            VectorOverlayKind::HighlightBox { box_w, box_h, .. } => {
                if *box_w <= 0.0 || *box_h <= 0.0 {
                    return Err(TimelineError::InvalidParam(
                        "highlight_box width and height must be positive".to_string(),
                    ));
                }
            }
            VectorOverlayKind::ProgressTracker {
                total_duration_sec, ..
            } => {
                if !total_duration_sec.is_finite() || *total_duration_sec <= 0.0 {
                    return Err(TimelineError::InvalidParam(
                        "progress_tracker total_duration_sec must be positive".to_string(),
                    ));
                }
            }
            VectorOverlayKind::HookTitleCard { headline, .. } => {
                if headline.trim().is_empty() {
                    return Err(TimelineError::InvalidParam(
                        "hook_title_card headline cannot be empty".to_string(),
                    ));
                }
            }
            VectorOverlayKind::LocationStamp { location, .. } => {
                if location.trim().is_empty() {
                    return Err(TimelineError::InvalidParam(
                        "location_stamp location cannot be empty".to_string(),
                    ));
                }
            }
        }

        let id = self.alloc_id("vec");
        self.vector_overlays.push(VectorOverlayItem {
            id: id.clone(),
            start_sec,
            end_sec,
            x,
            y,
            kind,
            keyframes: Vec::new(),
        });
        Ok(id)
    }

    pub fn add_marker(
        &mut self,
        time_sec: f64,
        label: impl Into<String>,
        color: Option<String>,
        author: impl Into<String>,
        note: Option<String>,
    ) -> Result<String, TimelineError> {
        if time_sec < 0.0 || !time_sec.is_finite() {
            return Err(TimelineError::InvalidParam(
                "marker time_sec must be finite and non-negative".to_string(),
            ));
        }
        let label = label.into();
        if label.trim().is_empty() {
            return Err(TimelineError::InvalidParam(
                "marker label cannot be empty".to_string(),
            ));
        }
        let author_raw = author.into();
        let author = if author_raw.trim().is_empty() {
            "ai".to_string()
        } else {
            author_raw
        };
        let id = self.alloc_id("m");
        self.markers.push(TimelineMarker {
            id: id.clone(),
            time_sec,
            label,
            color,
            author,
            note,
        });
        Ok(id)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn add_sfx(
        &mut self,
        source: impl Into<String>,
        at_sec: f64,
        hit_point_sec: f64,
        trim_start_sec: f64,
        duration_sec: Option<f64>,
        volume_db: f32,
        asset_id: Option<String>,
    ) -> Result<String, TimelineError> {
        if at_sec < 0.0 {
            return Err(TimelineError::InvalidParam(
                "at_sec must be non-negative".to_string(),
            ));
        }
        if hit_point_sec < 0.0 {
            return Err(TimelineError::InvalidParam(
                "hit_point_sec must be non-negative".to_string(),
            ));
        }
        if trim_start_sec < 0.0 {
            return Err(TimelineError::InvalidParam(
                "trim_start_sec must be non-negative".to_string(),
            ));
        }
        if let Some(d) = duration_sec
            && d <= 0.0
        {
            return Err(TimelineError::InvalidParam(
                "duration_sec must be positive".to_string(),
            ));
        }
        let id = self.alloc_id("sfx");
        self.sfx_track.push(SfxClip {
            id: id.clone(),
            source: source.into(),
            at_sec,
            hit_point_sec,
            trim_start_sec,
            duration_sec,
            volume_db,
            asset_id,
        });
        Ok(id)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn add_bgm(
        &mut self,
        source: impl Into<String>,
        start_sec: f64,
        end_sec: Option<f64>,
        volume_db: f32,
        loop_audio: bool,
        fade_in_sec: f64,
        fade_out_sec: f64,
        asset_id: Option<String>,
    ) -> Result<String, TimelineError> {
        if start_sec < 0.0 {
            return Err(TimelineError::InvalidParam(
                "start_sec must be non-negative".to_string(),
            ));
        }
        if let Some(end) = end_sec
            && end <= start_sec
        {
            return Err(TimelineError::InvalidTimeRange {
                start_sec,
                end_sec: end,
            });
        }
        if fade_in_sec < 0.0 || fade_out_sec < 0.0 {
            return Err(TimelineError::InvalidParam(
                "fade durations must be non-negative".to_string(),
            ));
        }
        let id = self.alloc_id("bgm");
        self.bgm_track.push(BgmClip {
            id: id.clone(),
            source: source.into(),
            source_in_sec: 0.0,
            start_sec,
            end_sec,
            volume_db,
            loop_audio,
            fade_in_sec,
            fade_out_sec,
            asset_id,
            keyframes: Vec::new(),
        });
        Ok(id)
    }

    pub fn add_audio_bed(&mut self, params: AudioBedParams) -> Result<String, TimelineError> {
        if params.source.trim().is_empty() {
            return Err(TimelineError::InvalidParam(
                "audio bed source cannot be empty".to_string(),
            ));
        }
        if !params.source_in_sec.is_finite() || params.source_in_sec < 0.0 {
            return Err(TimelineError::InvalidParam(
                "audio bed source_in_sec must be finite and non-negative".to_string(),
            ));
        }
        if !params.start_sec.is_finite() || params.start_sec < 0.0 {
            return Err(TimelineError::InvalidParam(
                "audio bed start_sec must be finite and non-negative".to_string(),
            ));
        }
        if let Some(end) = params.end_sec
            && (!end.is_finite() || end <= params.start_sec)
        {
            return Err(TimelineError::InvalidTimeRange {
                start_sec: params.start_sec,
                end_sec: end,
            });
        }
        if !params.fade_in_sec.is_finite()
            || params.fade_in_sec < 0.0
            || !params.fade_out_sec.is_finite()
            || params.fade_out_sec < 0.0
        {
            return Err(TimelineError::InvalidParam(
                "audio bed fade durations must be finite and non-negative".to_string(),
            ));
        }
        let id = self.alloc_id("bed");
        self.audio_beds.push(AudioBedClip {
            id: id.clone(),
            source: params.source,
            kind: params.kind,
            source_in_sec: params.source_in_sec,
            start_sec: params.start_sec,
            end_sec: params.end_sec,
            volume_db: params.volume_db,
            loop_audio: params.loop_audio,
            fade_in_sec: params.fade_in_sec,
            fade_out_sec: params.fade_out_sec,
            voice_polish: params.voice_polish,
            voice_preset: params.voice_preset,
            keyframes: Vec::new(),
        });
        Ok(id)
    }

    pub fn add_subtitle(
        &mut self,
        start_sec: f64,
        end_sec: f64,
        text: impl Into<String>,
        style: SubtitleStyle,
        position: SubtitlePosition,
    ) -> Result<String, TimelineError> {
        if start_sec < 0.0 || end_sec <= start_sec {
            return Err(TimelineError::InvalidTimeRange { start_sec, end_sec });
        }
        let text = text.into();
        if text.trim().is_empty() {
            return Err(TimelineError::InvalidParam(
                "subtitle text cannot be empty".to_string(),
            ));
        }
        let id = self.alloc_id("sub");
        self.subtitle_track.push(SubtitleItem {
            id: id.clone(),
            start_sec,
            end_sec,
            text,
            style,
            position,
            animation: SubtitleAnimation::None,
            fade_in_ms: None,
            fade_out_ms: None,
            words: Vec::new(),
            source: crate::model::SubtitleSource::Standard,
            secondary_text: None,
        });
        Ok(id)
    }

    pub fn add_subtitle_with_source(
        &mut self,
        start_sec: f64,
        end_sec: f64,
        text: impl Into<String>,
        style: SubtitleStyle,
        position: SubtitlePosition,
        source: crate::model::SubtitleSource,
    ) -> Result<String, TimelineError> {
        let id = self.add_subtitle(start_sec, end_sec, text, style, position)?;
        if let Some(item) = self.subtitle_track.iter_mut().find(|s| s.id == id) {
            item.source = source;
        }
        Ok(id)
    }

    pub fn add_protected_zone(
        &mut self,
        start_sec: f64,
        end_sec: f64,
        kind: crate::model::ProtectedZoneKind,
        label: Option<String>,
        locked: bool,
    ) -> Result<String, TimelineError> {
        if start_sec < 0.0 || end_sec <= start_sec {
            return Err(TimelineError::InvalidTimeRange { start_sec, end_sec });
        }
        let id = self.alloc_id("pz");
        self.protected_zones.push(crate::model::ProtectedZone {
            id: id.clone(),
            start_sec,
            end_sec,
            kind,
            label,
            locked,
        });
        self.protected_zones
            .sort_by(|a, b| a.start_sec.total_cmp(&b.start_sec));
        Ok(id)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn add_narration_segment(
        &mut self,
        start_sec: f64,
        end_sec: f64,
        text: impl Into<String>,
        voice_name: Option<String>,
        voice_rate: Option<String>,
        evidence_note: Option<String>,
        fact_checked: bool,
    ) -> Result<String, TimelineError> {
        if start_sec < 0.0 || end_sec <= start_sec {
            return Err(TimelineError::InvalidTimeRange { start_sec, end_sec });
        }
        let text = text.into();
        if text.trim().is_empty() {
            return Err(TimelineError::InvalidParam(
                "narration text cannot be empty".to_string(),
            ));
        }
        let id = self.alloc_id("ns");
        self.narration_segments
            .push(crate::model::NarrationSegment {
                id: id.clone(),
                start_sec,
                end_sec,
                text,
                voice_name: voice_name.unwrap_or_else(|| "zh-CN-YunjianNeural".to_string()),
                voice_rate: voice_rate.unwrap_or_else(|| "+0%".to_string()),
                evidence_note,
                fact_checked,
                text_hash: None,
                audio_path: None,
                audio_duration_sec: None,
                locked: false,
                version: 1,
            });
        self.narration_segments
            .sort_by(|a, b| a.start_sec.total_cmp(&b.start_sec));
        Ok(id)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn update_narration_segment(
        &mut self,
        id: &str,
        start_sec: Option<f64>,
        end_sec: Option<f64>,
        text: Option<String>,
        voice_name: Option<String>,
        voice_rate: Option<String>,
        evidence_note: Option<String>,
        fact_checked: Option<bool>,
    ) -> Result<(), TimelineError> {
        let Some(seg) = self.narration_segments.iter_mut().find(|s| s.id == id) else {
            return Err(TimelineError::ItemNotFound(id.to_string()));
        };
        let mut content_or_timing_changed = false;
        let new_start = start_sec.unwrap_or(seg.start_sec);
        let new_end = end_sec.unwrap_or(seg.end_sec);
        if new_start < 0.0 || new_end <= new_start {
            return Err(TimelineError::InvalidTimeRange {
                start_sec: new_start,
                end_sec: new_end,
            });
        }
        if start_sec.is_some_and(|v| (v - seg.start_sec).abs() > 1e-6)
            || end_sec.is_some_and(|v| (v - seg.end_sec).abs() > 1e-6)
        {
            content_or_timing_changed = true;
        }
        if let Some(ref t) = text {
            if t.trim().is_empty() {
                return Err(TimelineError::InvalidParam(
                    "narration text cannot be empty".to_string(),
                ));
            }
            if t != &seg.text {
                content_or_timing_changed = true;
            }
        }
        if seg.locked && content_or_timing_changed {
            return Err(TimelineError::InvalidParam(format!(
                "narration segment '{id}' is locked; unlock before editing text or timing"
            )));
        }
        if let Some(t) = text
            && t != seg.text
        {
            seg.text = t;
            seg.text_hash = None;
        }
        if let Some(vn) = voice_name
            && vn != seg.voice_name
        {
            if seg.locked {
                return Err(TimelineError::InvalidParam(format!(
                    "narration segment '{id}' is locked; unlock before changing voice"
                )));
            }
            seg.voice_name = vn;
            seg.text_hash = None;
        }
        if let Some(vr) = voice_rate
            && vr != seg.voice_rate
        {
            if seg.locked {
                return Err(TimelineError::InvalidParam(format!(
                    "narration segment '{id}' is locked; unlock before changing rate"
                )));
            }
            seg.voice_rate = vr;
            seg.text_hash = None;
        }
        seg.start_sec = new_start;
        seg.end_sec = new_end;
        if let Some(note) = evidence_note {
            seg.evidence_note = if note.trim().is_empty() {
                None
            } else {
                Some(note)
            };
        }
        if let Some(fc) = fact_checked {
            seg.fact_checked = fc;
        }
        if content_or_timing_changed {
            seg.version = seg.version.saturating_add(1);
        }
        self.narration_segments
            .sort_by(|a, b| a.start_sec.total_cmp(&b.start_sec));
        Ok(())
    }

    pub fn set_narration_locked(&mut self, id: &str, locked: bool) -> Result<(), TimelineError> {
        let Some(seg) = self.narration_segments.iter_mut().find(|s| s.id == id) else {
            return Err(TimelineError::ItemNotFound(id.to_string()));
        };
        seg.locked = locked;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn add_subtitle_with_words(
        &mut self,
        start_sec: f64,
        end_sec: f64,
        text: impl Into<String>,
        style: SubtitleStyle,
        position: SubtitlePosition,
        animation: SubtitleAnimation,
        words: Vec<TimedWord>,
    ) -> Result<String, TimelineError> {
        let id = self.add_subtitle(start_sec, end_sec, text, style, position)?;
        if let Some(item) = self.subtitle_track.iter_mut().find(|s| s.id == id) {
            item.animation = animation;
            item.words = words;
        }
        Ok(id)
    }

    pub fn set_subtitle_words(
        &mut self,
        id: &str,
        words: Vec<TimedWord>,
    ) -> Result<(), TimelineError> {
        let Some(item) = self.subtitle_track.iter_mut().find(|s| s.id == id) else {
            return Err(TimelineError::ItemNotFound(id.to_string()));
        };
        item.words = words;
        Ok(())
    }

    pub fn add_effect(
        &mut self,
        kind: EffectKind,
        start_sec: f64,
    ) -> Result<String, TimelineError> {
        if start_sec < 0.0 {
            return Err(TimelineError::InvalidParam(
                "start_sec must be non-negative".to_string(),
            ));
        }
        if kind.duration_sec() <= 0.0 {
            return Err(TimelineError::InvalidParam(
                "effect duration_sec must be positive".to_string(),
            ));
        }
        let id = self.alloc_id("fx");
        self.effects.push(VideoEffect {
            id: id.clone(),
            kind,
            start_sec,
        });
        Ok(id)
    }

    pub fn set_lut(&mut self, lut: Option<LutConfig>) -> Result<(), TimelineError> {
        if let Some(cfg) = &lut {
            if cfg.path.trim().is_empty() {
                return Err(TimelineError::InvalidParam(
                    "LUT path cannot be empty".to_string(),
                ));
            }
            if !(0.0..=1.0).contains(&cfg.intensity) {
                return Err(TimelineError::InvalidParam(
                    "LUT intensity must be within 0.0..=1.0".to_string(),
                ));
            }
        }
        self.lut = lut;
        Ok(())
    }

    pub fn set_cinema(&mut self, cinema: Option<CinemaStyleConfig>) -> Result<(), TimelineError> {
        if let Some(cfg) = &cinema {
            if let Some(ratio) = cfg.letterbox_ratio
                && (!ratio.is_finite() || !(1.0..=4.0).contains(&ratio))
            {
                return Err(TimelineError::InvalidParam(
                    "letterbox_ratio must be within 1.0..=4.0".to_string(),
                ));
            }
            if !cfg.vignette_strength.is_finite() || !(0.0..=1.0).contains(&cfg.vignette_strength) {
                return Err(TimelineError::InvalidParam(
                    "vignette_strength must be within 0.0..=1.0".to_string(),
                ));
            }
            if !cfg.film_grain.is_finite() || !(0.0..=1.0).contains(&cfg.film_grain) {
                return Err(TimelineError::InvalidParam(
                    "film_grain must be within 0.0..=1.0".to_string(),
                ));
            }
        }
        self.cinema = cinema;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn update_video_clip_style(
        &mut self,
        clip_id: &str,
        motion: Option<ClipMotion>,
        brightness: Option<f32>,
        contrast: Option<f32>,
        saturation: Option<f32>,
    ) -> Result<(), TimelineError> {
        let clip = self
            .video_track
            .iter_mut()
            .find(|c| c.id == clip_id)
            .ok_or_else(|| TimelineError::ItemNotFound(clip_id.to_string()))?;
        if let Some(m) = motion {
            clip.motion = m;
        }
        if let Some(b) = brightness {
            if !b.is_finite() || !(-0.5..=0.5).contains(&b) {
                return Err(TimelineError::InvalidParam(
                    "brightness must be within -0.5..=0.5".to_string(),
                ));
            }
            clip.brightness = b;
        }
        if let Some(c) = contrast {
            if !c.is_finite() || !(0.5..=2.0).contains(&c) {
                return Err(TimelineError::InvalidParam(
                    "contrast must be within 0.5..=2.0".to_string(),
                ));
            }
            clip.contrast = c;
        }
        if let Some(s) = saturation {
            if !s.is_finite() || !(0.0..=2.0).contains(&s) {
                return Err(TimelineError::InvalidParam(
                    "saturation must be within 0.0..=2.0".to_string(),
                ));
            }
            clip.saturation = s;
        }
        Ok(())
    }

    pub fn set_clip_crop(
        &mut self,
        clip_id: &str,
        crop_x: Option<f32>,
        crop_y: Option<f32>,
    ) -> Result<(), TimelineError> {
        let clip = self
            .video_track
            .iter_mut()
            .find(|c| c.id == clip_id)
            .ok_or_else(|| TimelineError::ItemNotFound(clip_id.to_string()))?;
        if let Some(cx) = crop_x {
            if !cx.is_finite() || !(-1.0..=1.0).contains(&cx) {
                return Err(TimelineError::InvalidParam(
                    "crop_x must be within -1.0..=1.0".to_string(),
                ));
            }
            clip.crop_x = cx;
        }
        if let Some(cy) = crop_y {
            if !cy.is_finite() || !(-1.0..=1.0).contains(&cy) {
                return Err(TimelineError::InvalidParam(
                    "crop_y must be within -1.0..=1.0".to_string(),
                ));
            }
            clip.crop_y = cy;
        }
        Ok(())
    }

    pub fn set_bgm_source_in(
        &mut self,
        bgm_id: &str,
        source_in_sec: f64,
    ) -> Result<(), TimelineError> {
        if !source_in_sec.is_finite() || source_in_sec < 0.0 {
            return Err(TimelineError::InvalidParam(
                "source_in_sec must be finite and non-negative".to_string(),
            ));
        }
        let bgm = self
            .bgm_track
            .iter_mut()
            .find(|b| b.id == bgm_id)
            .ok_or_else(|| TimelineError::ItemNotFound(bgm_id.to_string()))?;
        bgm.source_in_sec = source_in_sec;
        Ok(())
    }

    pub fn set_subtitle_fade(
        &mut self,
        sub_id: &str,
        fade_in_ms: Option<u32>,
        fade_out_ms: Option<u32>,
    ) -> Result<(), TimelineError> {
        let sub = self
            .subtitle_track
            .iter_mut()
            .find(|s| s.id == sub_id)
            .ok_or_else(|| TimelineError::ItemNotFound(sub_id.to_string()))?;
        if let Some(fi) = fade_in_ms {
            sub.fade_in_ms = Some(fi);
        }
        if let Some(fo) = fade_out_ms {
            sub.fade_out_ms = Some(fo);
        }
        Ok(())
    }

    pub fn set_subtitle_animation(
        &mut self,
        sub_id: &str,
        animation: SubtitleAnimation,
    ) -> Result<(), TimelineError> {
        let sub = self
            .subtitle_track
            .iter_mut()
            .find(|s| s.id == sub_id)
            .ok_or_else(|| TimelineError::ItemNotFound(sub_id.to_string()))?;
        sub.animation = animation;
        Ok(())
    }

    pub fn set_clip_speed_end(
        &mut self,
        clip_id: &str,
        speed_end: Option<f64>,
    ) -> Result<(), TimelineError> {
        if let Some(ve) = speed_end
            && (!ve.is_finite() || !(0.25..=4.0).contains(&ve))
        {
            return Err(TimelineError::InvalidParam(
                "speed_end must be finite and within 0.25..=4.0".to_string(),
            ));
        }
        let clip = self
            .video_track
            .iter_mut()
            .find(|c| c.id == clip_id)
            .ok_or_else(|| TimelineError::ItemNotFound(clip_id.to_string()))?;
        clip.speed_end = speed_end;
        Ok(())
    }

    /// Updates a video clip's source `in_sec` and `out_sec` trim boundaries.
    pub fn trim_video_clip(
        &mut self,
        id: &str,
        new_in_sec: f64,
        new_out_sec: f64,
    ) -> Result<(), TimelineError> {
        if !new_in_sec.is_finite()
            || !new_out_sec.is_finite()
            || new_in_sec < 0.0
            || new_out_sec <= new_in_sec + 0.04
        {
            return Err(TimelineError::InvalidClipRange {
                in_sec: new_in_sec,
                out_sec: new_out_sec,
            });
        }
        let clip = self
            .video_track
            .iter_mut()
            .find(|c| c.id == id)
            .ok_or_else(|| TimelineError::ItemNotFound(id.to_string()))?;
        clip.in_sec = new_in_sec;
        clip.out_sec = new_out_sec;
        Ok(())
    }

    /// Updates a video clip's volume and mute state.
    pub fn update_video_clip_audio(
        &mut self,
        id: &str,
        volume: f32,
        mute: bool,
    ) -> Result<(), TimelineError> {
        if !volume.is_finite() || volume < 0.0 {
            return Err(TimelineError::InvalidParam(
                "volume must be non-negative".to_string(),
            ));
        }
        let clip = self
            .video_track
            .iter_mut()
            .find(|c| c.id == id)
            .ok_or_else(|| TimelineError::ItemNotFound(id.to_string()))?;
        clip.volume = volume;
        clip.mute = mute;
        Ok(())
    }

    /// Configures J-Cut (`audio_lead_sec`) and L-Cut (`audio_lag_sec`) audio overlaps
    /// for a video clip. Both values must be finite and non-negative.
    pub fn set_clip_audio_overlap(
        &mut self,
        clip_id: &str,
        audio_lead_sec: f64,
        audio_lag_sec: f64,
    ) -> Result<(), TimelineError> {
        if !audio_lead_sec.is_finite() || audio_lead_sec < 0.0 {
            return Err(TimelineError::InvalidParam(
                "audio_lead_sec must be a finite non-negative number".to_string(),
            ));
        }
        if !audio_lag_sec.is_finite() || audio_lag_sec < 0.0 {
            return Err(TimelineError::InvalidParam(
                "audio_lag_sec must be a finite non-negative number".to_string(),
            ));
        }
        let clip = self
            .video_track
            .iter_mut()
            .find(|c| c.id == clip_id)
            .ok_or_else(|| TimelineError::ItemNotFound(clip_id.to_string()))?;
        clip.audio_lead_sec = audio_lead_sec;
        clip.audio_lag_sec = audio_lag_sec;
        Ok(())
    }

    /// Partially updates a video clip in place (trim bounds, audio gain/mute, speed, J/L-Cut).
    #[allow(clippy::too_many_arguments)]
    pub fn update_video_clip(
        &mut self,
        clip_id: &str,
        in_sec: Option<f64>,
        out_sec: Option<f64>,
        volume: Option<f32>,
        mute: Option<bool>,
        speed: Option<f64>,
        audio_lead_sec: Option<f64>,
        audio_lag_sec: Option<f64>,
    ) -> Result<(), TimelineError> {
        let clip = self
            .video_track
            .iter_mut()
            .find(|c| c.id == clip_id)
            .ok_or_else(|| TimelineError::ItemNotFound(clip_id.to_string()))?;
        let new_in = in_sec.unwrap_or(clip.in_sec);
        let new_out = out_sec.unwrap_or(clip.out_sec);
        if !new_in.is_finite() || !new_out.is_finite() || new_in < 0.0 || new_out <= new_in {
            return Err(TimelineError::InvalidClipRange {
                in_sec: new_in,
                out_sec: new_out,
            });
        }
        if let Some(v) = volume {
            if !v.is_finite() || v < 0.0 {
                return Err(TimelineError::InvalidParam(
                    "volume must be finite and non-negative".to_string(),
                ));
            }
            clip.volume = v;
        }
        if let Some(m) = mute {
            clip.mute = m;
        }
        if let Some(s) = speed {
            if !s.is_finite() || !(0.25..=4.0).contains(&s) {
                return Err(TimelineError::InvalidParam(
                    "speed must be within 0.25..=4.0".to_string(),
                ));
            }
            clip.speed = s;
        }
        if let Some(lead) = audio_lead_sec {
            if !lead.is_finite() || lead < 0.0 {
                return Err(TimelineError::InvalidParam(
                    "audio_lead_sec must be finite and non-negative".to_string(),
                ));
            }
            clip.audio_lead_sec = lead;
        }
        if let Some(lag) = audio_lag_sec {
            if !lag.is_finite() || lag < 0.0 {
                return Err(TimelineError::InvalidParam(
                    "audio_lag_sec must be finite and non-negative".to_string(),
                ));
            }
            clip.audio_lag_sec = lag;
        }
        clip.in_sec = new_in;
        clip.out_sec = new_out;
        Ok(())
    }

    /// Partially updates a BGM clip in place.
    #[allow(clippy::too_many_arguments)]
    pub fn update_bgm(
        &mut self,
        bgm_id: &str,
        start_sec: Option<f64>,
        end_sec: Option<Option<f64>>,
        volume_db: Option<f32>,
        fade_in_sec: Option<f64>,
        fade_out_sec: Option<f64>,
        loop_audio: Option<bool>,
    ) -> Result<(), TimelineError> {
        let bgm = self
            .bgm_track
            .iter_mut()
            .find(|b| b.id == bgm_id)
            .ok_or_else(|| TimelineError::ItemNotFound(bgm_id.to_string()))?;
        let new_start = start_sec.unwrap_or(bgm.start_sec);
        if !new_start.is_finite() || new_start < 0.0 {
            return Err(TimelineError::InvalidParam(
                "start_sec must be finite and non-negative".to_string(),
            ));
        }
        let new_end = match end_sec {
            Some(v) => v,
            None => bgm.end_sec,
        };
        if let Some(e) = new_end
            && (!e.is_finite() || e <= new_start)
        {
            return Err(TimelineError::InvalidTimeRange {
                start_sec: new_start,
                end_sec: e,
            });
        }
        if let Some(v) = volume_db {
            if !v.is_finite() {
                return Err(TimelineError::InvalidParam(
                    "volume_db must be finite".to_string(),
                ));
            }
            bgm.volume_db = v;
        }
        if let Some(fi) = fade_in_sec {
            if !fi.is_finite() || fi < 0.0 {
                return Err(TimelineError::InvalidParam(
                    "fade_in_sec must be finite and non-negative".to_string(),
                ));
            }
            bgm.fade_in_sec = fi;
        }
        if let Some(fo) = fade_out_sec {
            if !fo.is_finite() || fo < 0.0 {
                return Err(TimelineError::InvalidParam(
                    "fade_out_sec must be finite and non-negative".to_string(),
                ));
            }
            bgm.fade_out_sec = fo;
        }
        if let Some(l) = loop_audio {
            bgm.loop_audio = l;
        }
        bgm.start_sec = new_start;
        bgm.end_sec = new_end;
        Ok(())
    }

    /// Applies a list of declarative mutations sequentially in memory so callers
    /// can perform whole-edit assembly in one atomic save and one undo snapshot.
    pub fn apply_batch(&mut self, ops: &[TimelineBatchOp]) -> Result<Vec<String>, TimelineError> {
        let mut ids = Vec::with_capacity(ops.len());
        for op in ops {
            match op {
                TimelineBatchOp::AddClip {
                    source,
                    in_sec,
                    out_sec,
                    volume,
                    mute,
                    fit_mode,
                    speed,
                    speed_end,
                    motion,
                    brightness,
                    contrast,
                    saturation,
                    audio_lead_sec,
                    audio_lag_sec,
                } => {
                    let id = self.add_video_clip(
                        source.clone(),
                        *in_sec,
                        *out_sec,
                        *volume,
                        *mute,
                        *fit_mode,
                    )?;
                    if (*speed - 1.0).abs() > 1e-6 || *audio_lead_sec > 0.0 || *audio_lag_sec > 0.0
                    {
                        self.update_video_clip(
                            &id,
                            None,
                            None,
                            None,
                            None,
                            Some(*speed),
                            Some(*audio_lead_sec),
                            Some(*audio_lag_sec),
                        )?;
                    }
                    if speed_end.is_some() {
                        self.set_clip_speed_end(&id, *speed_end)?;
                    }
                    if *motion != ClipMotion::None
                        || brightness.abs() > 1e-6
                        || (*contrast - 1.0).abs() > 1e-6
                        || (*saturation - 1.0).abs() > 1e-6
                    {
                        self.update_video_clip_style(
                            &id,
                            Some(*motion),
                            Some(*brightness),
                            Some(*contrast),
                            Some(*saturation),
                        )?;
                    }
                    ids.push(id);
                }
                TimelineBatchOp::UpdateClip {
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
                    audio_lead_sec,
                    audio_lag_sec,
                } => {
                    self.update_video_clip(
                        id,
                        *in_sec,
                        *out_sec,
                        *volume,
                        *mute,
                        *speed,
                        *audio_lead_sec,
                        *audio_lag_sec,
                    )?;
                    if *clear_speed_end {
                        self.set_clip_speed_end(id, None)?;
                    } else if let Some(ve) = speed_end {
                        self.set_clip_speed_end(id, Some(*ve))?;
                    }
                    if motion.is_some()
                        || brightness.is_some()
                        || contrast.is_some()
                        || saturation.is_some()
                    {
                        self.update_video_clip_style(
                            id,
                            *motion,
                            *brightness,
                            *contrast,
                            *saturation,
                        )?;
                    }
                    ids.push(id.clone());
                }
                TimelineBatchOp::SplitClip { id, offset_sec } => {
                    let (left, right) = self.split_video_clip(id, *offset_sec)?;
                    ids.push(left);
                    ids.push(right);
                }
                TimelineBatchOp::AddTransition {
                    after_clip_index,
                    kind,
                    duration_sec,
                } => {
                    ids.push(self.add_transition(*after_clip_index, *kind, *duration_sec)?);
                }
                TimelineBatchOp::AddSfx {
                    source,
                    at_sec,
                    hit_point_sec,
                    trim_start_sec,
                    duration_sec,
                    volume_db,
                    asset_id,
                } => {
                    ids.push(self.add_sfx(
                        source.clone(),
                        *at_sec,
                        *hit_point_sec,
                        *trim_start_sec,
                        *duration_sec,
                        *volume_db,
                        asset_id.clone(),
                    )?);
                }
                TimelineBatchOp::AddBgm {
                    source,
                    source_in_sec,
                    start_sec,
                    end_sec,
                    volume_db,
                    loop_audio,
                    fade_in_sec,
                    fade_out_sec,
                    asset_id,
                } => {
                    let id = self.add_bgm(
                        source.clone(),
                        *start_sec,
                        *end_sec,
                        *volume_db,
                        *loop_audio,
                        *fade_in_sec,
                        *fade_out_sec,
                        asset_id.clone(),
                    )?;
                    if *source_in_sec > 0.0 {
                        self.set_bgm_source_in(&id, *source_in_sec)?;
                    }
                    ids.push(id);
                }
                TimelineBatchOp::UpdateBgm {
                    id,
                    source_in_sec,
                    start_sec,
                    end_sec,
                    clear_end,
                    volume_db,
                    fade_in_sec,
                    fade_out_sec,
                    loop_audio,
                } => {
                    let end_opt = if *clear_end {
                        Some(None)
                    } else {
                        end_sec.map(Some)
                    };
                    self.update_bgm(
                        id,
                        *start_sec,
                        end_opt,
                        *volume_db,
                        *fade_in_sec,
                        *fade_out_sec,
                        *loop_audio,
                    )?;
                    if let Some(si) = source_in_sec {
                        self.set_bgm_source_in(id, *si)?;
                    }
                    ids.push(id.clone());
                }
                TimelineBatchOp::AddDucking {
                    target_bgm_id,
                    sidechain_source,
                    threshold_db,
                    ratio,
                    attack_ms,
                    release_ms,
                    duck_depth_db,
                } => {
                    ids.push(self.add_ducking(DuckingParams {
                        target_bgm_id: target_bgm_id.clone(),
                        sidechain_source: sidechain_source.clone(),
                        threshold_db: *threshold_db,
                        ratio: *ratio,
                        attack_ms: *attack_ms,
                        release_ms: *release_ms,
                        duck_depth_db: *duck_depth_db,
                    })?);
                }
                TimelineBatchOp::AddSubtitle {
                    start_sec,
                    end_sec,
                    text,
                    style,
                    position,
                    animation,
                    fade_in_ms,
                    fade_out_ms,
                } => {
                    let id =
                        self.add_subtitle(*start_sec, *end_sec, text.clone(), *style, *position)?;
                    if *animation != SubtitleAnimation::None {
                        self.set_subtitle_animation(&id, *animation)?;
                    }
                    if fade_in_ms.is_some() || fade_out_ms.is_some() {
                        self.set_subtitle_fade(&id, *fade_in_ms, *fade_out_ms)?;
                    }
                    ids.push(id);
                }
                TimelineBatchOp::UpdateSubtitle {
                    id,
                    text,
                    start_sec,
                    end_sec,
                    style,
                    position,
                    animation,
                    fade_in_ms,
                    fade_out_ms,
                } => {
                    self.update_subtitle(
                        id,
                        text.clone(),
                        *start_sec,
                        *end_sec,
                        *style,
                        *position,
                    )?;
                    if let Some(anim) = animation {
                        self.set_subtitle_animation(id, *anim)?;
                    }
                    if fade_in_ms.is_some() || fade_out_ms.is_some() {
                        self.set_subtitle_fade(id, *fade_in_ms, *fade_out_ms)?;
                    }
                    ids.push(id.clone());
                }
                TimelineBatchOp::AddOverlay {
                    source,
                    kind,
                    layer,
                    in_sec,
                    out_sec,
                    timeline_start_sec,
                    x,
                    y,
                    width,
                    height,
                    opacity,
                    fade_in_sec,
                    fade_out_sec,
                    blend_mode,
                    chroma_key,
                    volume,
                    mute,
                    border_width,
                    border_color,
                    keyframes,
                } => {
                    let id = self.add_overlay(OverlayParams {
                        source: source.clone(),
                        kind: *kind,
                        layer: *layer,
                        in_sec: *in_sec,
                        out_sec: *out_sec,
                        timeline_start_sec: *timeline_start_sec,
                        x: *x,
                        y: *y,
                        width: *width,
                        height: *height,
                        fit_mode: None,
                        opacity: *opacity,
                        fade_in_sec: *fade_in_sec,
                        fade_out_sec: *fade_out_sec,
                        blend_mode: *blend_mode,
                        chroma_key: chroma_key.clone(),
                        volume: *volume,
                        mute: *mute,
                        border_width: *border_width,
                        border_color: border_color.clone(),
                    })?;
                    for kf in keyframes {
                        self.add_keyframe(&id, kf.clone())?;
                    }
                    ids.push(id);
                }
                TimelineBatchOp::AddAudioBed {
                    source,
                    kind,
                    source_in_sec,
                    start_sec,
                    end_sec,
                    volume_db,
                    loop_audio,
                    fade_in_sec,
                    fade_out_sec,
                    voice_polish,
                    keyframes,
                } => {
                    let id = self.add_audio_bed(AudioBedParams {
                        source: source.clone(),
                        kind: *kind,
                        source_in_sec: *source_in_sec,
                        start_sec: *start_sec,
                        end_sec: *end_sec,
                        volume_db: *volume_db,
                        loop_audio: *loop_audio,
                        fade_in_sec: *fade_in_sec,
                        fade_out_sec: *fade_out_sec,
                        voice_polish: *voice_polish,
                        ..Default::default()
                    })?;
                    for kf in keyframes {
                        self.add_keyframe(&id, kf.clone())?;
                    }
                    ids.push(id);
                }
                TimelineBatchOp::AddVectorOverlay {
                    start_sec,
                    end_sec,
                    x,
                    y,
                    kind,
                    keyframes,
                } => {
                    let id = self.add_vector_overlay(*start_sec, *end_sec, *x, *y, kind.clone())?;
                    for kf in keyframes {
                        self.add_keyframe(&id, kf.clone())?;
                    }
                    ids.push(id);
                }
                TimelineBatchOp::AddKeyframe { id, keyframe } => {
                    self.add_keyframe(id, keyframe.clone())?;
                    ids.push(id.clone());
                }
                TimelineBatchOp::SetCinema { cinema } => {
                    self.set_cinema(cinema.clone())?;
                    ids.push("cinema".to_string());
                }
                TimelineBatchOp::AddEffect { start_sec, kind } => {
                    ids.push(self.add_effect(kind.clone(), *start_sec)?);
                }
                TimelineBatchOp::AddMarker {
                    time_sec,
                    label,
                    author,
                    color,
                    note,
                } => {
                    ids.push(self.add_marker(
                        *time_sec,
                        label.clone(),
                        color.clone(),
                        author.clone(),
                        note.clone(),
                    )?);
                }
                TimelineBatchOp::Remove { id } => {
                    let _ = self.remove_by_id(id)?;
                    ids.push(id.clone());
                }
            }
        }
        Ok(ids)
    }

    /// Moves a timed item (SFX, BGM, overlay, subtitle, vector overlay, effect, or marker)
    /// to `new_time_sec` while preserving its duration.
    pub fn move_item_time(&mut self, id: &str, new_time_sec: f64) -> Result<bool, TimelineError> {
        if !new_time_sec.is_finite() || new_time_sec < 0.0 {
            return Err(TimelineError::InvalidParam(
                "new_time_sec must be a non-negative finite number".to_string(),
            ));
        }
        let t = new_time_sec.max(0.0);

        if let Some(s) = self.sfx_track.iter_mut().find(|x| x.id == id) {
            s.at_sec = t;
            return Ok(true);
        }
        if let Some(b) = self.bgm_track.iter_mut().find(|x| x.id == id) {
            if let Some(end) = b.end_sec {
                let dur = (end - b.start_sec).max(0.05);
                b.start_sec = t;
                b.end_sec = Some(t + dur);
            } else {
                b.start_sec = t;
            }
            return Ok(true);
        }
        if let Some(b) = self.audio_beds.iter_mut().find(|x| x.id == id) {
            if let Some(end) = b.end_sec {
                let dur = (end - b.start_sec).max(0.05);
                b.start_sec = t;
                b.end_sec = Some(t + dur);
            } else {
                b.start_sec = t;
            }
            return Ok(true);
        }
        if let Some(o) = self.overlay_track.iter_mut().find(|x| x.id == id) {
            o.timeline_start_sec = t;
            return Ok(true);
        }
        if let Some(sub) = self.subtitle_track.iter_mut().find(|x| x.id == id) {
            let dur = (sub.end_sec - sub.start_sec).max(0.05);
            sub.start_sec = t;
            sub.end_sec = t + dur;
            return Ok(true);
        }
        if let Some(vec_ov) = self.vector_overlays.iter_mut().find(|x| x.id == id) {
            let dur = (vec_ov.end_sec - vec_ov.start_sec).max(0.05);
            vec_ov.start_sec = t;
            vec_ov.end_sec = t + dur;
            return Ok(true);
        }
        if let Some(fx) = self.effects.iter_mut().find(|x| x.id == id) {
            fx.start_sec = t;
            return Ok(true);
        }
        if let Some(m) = self.markers.iter_mut().find(|x| x.id == id) {
            m.time_sec = t;
            return Ok(true);
        }
        Ok(false)
    }

    /// Updates properties of an existing subtitle item by ID.
    pub fn update_subtitle(
        &mut self,
        id: &str,
        text: Option<String>,
        start_sec: Option<f64>,
        end_sec: Option<f64>,
        style: Option<SubtitleStyle>,
        position: Option<SubtitlePosition>,
    ) -> Result<(), TimelineError> {
        let sub = self
            .subtitle_track
            .iter_mut()
            .find(|x| x.id == id)
            .ok_or_else(|| TimelineError::ItemNotFound(id.to_string()))?;
        let new_start = start_sec.unwrap_or(sub.start_sec);
        let new_end = end_sec.unwrap_or(sub.end_sec);
        if new_start < 0.0 || new_end <= new_start {
            return Err(TimelineError::InvalidTimeRange {
                start_sec: new_start,
                end_sec: new_end,
            });
        }
        if let Some(txt) = text {
            if txt.trim().is_empty() {
                return Err(TimelineError::InvalidParam(
                    "subtitle text cannot be empty".to_string(),
                ));
            }
            sub.text = txt;
        }
        sub.start_sec = new_start;
        sub.end_sec = new_end;
        if let Some(st) = style {
            sub.style = st;
        }
        if let Some(pos) = position {
            sub.position = pos;
        }
        Ok(())
    }

    pub fn remove_by_id(&mut self, id: &str) -> Result<bool, TimelineError> {
        let mut removed = false;

        while let Some(idx) = self.video_track.iter().position(|c| c.id == id) {
            let old_len = self.video_track.len();
            self.video_track.remove(idx);
            removed = true;

            self.transitions.retain(|tr| {
                if tr.after_clip_index == idx {
                    return false;
                }
                if idx > 0 && idx == old_len - 1 && tr.after_clip_index == idx - 1 {
                    return false;
                }
                true
            });
            for tr in &mut self.transitions {
                if tr.after_clip_index > idx {
                    tr.after_clip_index -= 1;
                }
            }
            let new_len = self.video_track.len();
            self.transitions
                .retain(|tr| tr.after_clip_index + 1 < new_len);
        }

        let before = self.sfx_track.len();
        self.sfx_track.retain(|c| c.id != id);
        removed |= self.sfx_track.len() != before;

        let before = self.bgm_track.len();
        self.bgm_track.retain(|c| c.id != id);
        removed |= self.bgm_track.len() != before;

        let before = self.audio_beds.len();
        self.audio_beds.retain(|c| c.id != id);
        removed |= self.audio_beds.len() != before;

        let before = self.subtitle_track.len();
        self.subtitle_track.retain(|c| c.id != id);
        removed |= self.subtitle_track.len() != before;

        let before = self.effects.len();
        self.effects.retain(|c| c.id != id);
        removed |= self.effects.len() != before;

        let before = self.overlay_track.len();
        self.overlay_track.retain(|c| c.id != id);
        removed |= self.overlay_track.len() != before;

        let before = self.transitions.len();
        self.transitions.retain(|c| c.id != id);
        removed |= self.transitions.len() != before;

        let before = self.ducking.len();
        self.ducking.retain(|c| c.id != id);
        removed |= self.ducking.len() != before;

        let before = self.vector_overlays.len();
        self.vector_overlays.retain(|c| c.id != id);
        removed |= self.vector_overlays.len() != before;

        let before = self.markers.len();
        self.markers.retain(|c| c.id != id);
        removed |= self.markers.len() != before;

        let before = self.protected_zones.len();
        self.protected_zones.retain(|c| c.id != id);
        removed |= self.protected_zones.len() != before;

        let before = self.narration_segments.len();
        self.narration_segments.retain(|c| c.id != id);
        removed |= self.narration_segments.len() != before;

        Ok(removed)
    }

    pub fn inspect(&self) -> TimelineInspection {
        let (video_clips, total_duration_sec) = self.compute_video_spans();

        let sfx_placements = self
            .sfx_track
            .iter()
            .map(|s| {
                let (eff_start, eff_trim) = s.effective_placement();
                SfxPlacement {
                    id: s.id.clone(),
                    source: s.source.clone(),
                    at_sec: s.at_sec,
                    hit_point_sec: s.hit_point_sec,
                    effective_start_sec: eff_start,
                    effective_trim_start_sec: eff_trim,
                    volume_db: s.volume_db,
                    asset_id: s.asset_id.clone(),
                }
            })
            .collect();

        let issues = validate_project(self);

        TimelineInspection {
            schema_version: self.schema_version,
            name: self.name.clone(),
            width: self.canvas.width,
            height: self.canvas.height,
            fps: self.canvas.fps,
            total_duration_sec,
            video_clip_count: self.video_track.len(),
            sfx_count: self.sfx_track.len(),
            bgm_count: self.bgm_track.len(),
            audio_bed_count: self.audio_beds.len(),
            subtitle_count: self.subtitle_track.len(),
            effect_count: self.effects.len(),
            overlay_count: self.overlay_track.len(),
            transition_count: self.transitions.len(),
            ducking_count: self.ducking.len(),
            vector_overlay_count: self.vector_overlays.len(),
            marker_count: self.markers.len(),
            video_clips,
            sfx_placements,
            bgm_track: self.bgm_track.clone(),
            audio_beds: self.audio_beds.clone(),
            subtitle_track: self.subtitle_track.clone(),
            effects: self.effects.clone(),
            lut: self.lut.clone(),
            cinema: self.cinema.clone(),
            overlay_track: self.overlay_track.clone(),
            transitions: self.transitions.clone(),
            ducking: self.ducking.clone(),
            vector_overlays: self.vector_overlays.clone(),
            markers: self.markers.clone(),
            issues,
        }
    }
}

pub fn load_project(path: &Path) -> Result<TimelineProject, TimelineError> {
    let raw = fs::read_to_string(path)?;
    let project = serde_json::from_str(&raw)?;
    Ok(project)
}

pub fn save_project(path: &Path, project: &TimelineProject) -> Result<(), TimelineError> {
    let _guard = acquire_project_lock(path)?;
    let json = serde_json::to_string_pretty(project)?;
    atomic_write_file(path, json.as_bytes())
}
