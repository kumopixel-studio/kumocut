use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::model::{
    BgmClip, EffectKind, FitMode, LutConfig, ProjectPreset, SfxClip, SubtitleItem,
    SubtitlePosition, SubtitleStyle, TIMELINE_SCHEMA_VERSION, TimelineProject, VideoClip,
    VideoEffect,
};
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
    pub subtitle_count: usize,
    pub effect_count: usize,
    pub video_clips: Vec<ClipSpan>,
    pub sfx_placements: Vec<SfxPlacement>,
    pub bgm_track: Vec<BgmClip>,
    pub subtitle_track: Vec<SubtitleItem>,
    pub effects: Vec<VideoEffect>,
    pub lut: Option<LutConfig>,
    pub issues: Vec<ValidationIssue>,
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
            subtitle_track: Vec::new(),
            effects: Vec::new(),
            lut: None,
        }
    }

    pub fn alloc_id(&mut self, prefix: &str) -> String {
        let counter = self.next_id_counters.entry(prefix.to_string()).or_insert(0);
        *counter += 1;
        format!("{prefix}{}", *counter)
    }

    pub fn total_duration_sec(&self) -> f64 {
        self.video_track.iter().map(VideoClip::duration_sec).sum()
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

        let split_at = self.video_track[idx].in_sec + offset_in_clip_sec;
        let original = self.video_track[idx].clone();
        let right_id = self.alloc_id("v");

        let left = VideoClip {
            out_sec: split_at,
            ..original.clone()
        };
        let right = VideoClip {
            id: right_id.clone(),
            in_sec: split_at,
            ..original
        };

        self.video_track[idx] = left;
        self.video_track.insert(idx + 1, right);
        Ok((clip_id.to_string(), right_id))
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
            start_sec,
            end_sec,
            volume_db,
            loop_audio,
            fade_in_sec,
            fade_out_sec,
            asset_id,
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
        });
        Ok(id)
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

    pub fn remove_by_id(&mut self, id: &str) -> Result<bool, TimelineError> {
        let mut removed = false;
        let before = self.video_track.len();
        self.video_track.retain(|c| c.id != id);
        removed |= self.video_track.len() != before;

        let before = self.sfx_track.len();
        self.sfx_track.retain(|c| c.id != id);
        removed |= self.sfx_track.len() != before;

        let before = self.bgm_track.len();
        self.bgm_track.retain(|c| c.id != id);
        removed |= self.bgm_track.len() != before;

        let before = self.subtitle_track.len();
        self.subtitle_track.retain(|c| c.id != id);
        removed |= self.subtitle_track.len() != before;

        let before = self.effects.len();
        self.effects.retain(|c| c.id != id);
        removed |= self.effects.len() != before;

        Ok(removed)
    }

    pub fn inspect(&self) -> TimelineInspection {
        let mut cursor = 0.0;
        let video_clips = self
            .video_track
            .iter()
            .map(|c| {
                let dur = c.duration_sec();
                let span = ClipSpan {
                    id: c.id.clone(),
                    source: c.source.clone(),
                    in_sec: c.in_sec,
                    out_sec: c.out_sec,
                    timeline_start_sec: cursor,
                    timeline_end_sec: cursor + dur,
                    duration_sec: dur,
                    volume: c.volume,
                    mute: c.mute,
                    fit_mode: c.fit_mode,
                };
                cursor += dur;
                span
            })
            .collect();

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
            total_duration_sec: cursor,
            video_clip_count: self.video_track.len(),
            sfx_count: self.sfx_track.len(),
            bgm_count: self.bgm_track.len(),
            subtitle_count: self.subtitle_track.len(),
            effect_count: self.effects.len(),
            video_clips,
            sfx_placements,
            bgm_track: self.bgm_track.clone(),
            subtitle_track: self.subtitle_track.clone(),
            effects: self.effects.clone(),
            lut: self.lut.clone(),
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
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }
    let json = serde_json::to_string_pretty(project)?;
    fs::write(path, json)?;
    Ok(())
}
