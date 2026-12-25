use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

pub const TIMELINE_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ProjectPreset {
    #[default]
    #[serde(rename = "short-drama-9x16")]
    ShortDrama9x16,
    #[serde(rename = "landscape-16x9")]
    Landscape16x9,
    #[serde(rename = "square-1x1")]
    Square1x1,
}

impl ProjectPreset {
    pub fn canvas_config(self) -> CanvasConfig {
        match self {
            Self::ShortDrama9x16 => CanvasConfig {
                width: 1080,
                height: 1920,
                fps: 30.0,
                background_color: "#000000".to_string(),
            },
            Self::Landscape16x9 => CanvasConfig {
                width: 1920,
                height: 1080,
                fps: 30.0,
                background_color: "#000000".to_string(),
            },
            Self::Square1x1 => CanvasConfig {
                width: 1080,
                height: 1080,
                fps: 30.0,
                background_color: "#000000".to_string(),
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CanvasConfig {
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    #[serde(default = "default_bg_color")]
    pub background_color: String,
}

fn default_bg_color() -> String {
    "#000000".to_string()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum FitMode {
    #[default]
    Cover,
    Contain,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VideoClip {
    pub id: String,
    pub source: String,
    pub in_sec: f64,
    pub out_sec: f64,
    #[serde(default = "default_video_volume")]
    pub volume: f32,
    #[serde(default)]
    pub mute: bool,
    #[serde(default)]
    pub fit_mode: FitMode,
}

fn default_video_volume() -> f32 {
    1.0
}

impl VideoClip {
    pub fn duration_sec(&self) -> f64 {
        (self.out_sec - self.in_sec).max(0.0)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SfxClip {
    pub id: String,
    pub source: String,
    /// Target timeline timestamp aligned with `hit_point_sec`.
    pub at_sec: f64,
    /// Offset within the SFX file that represents the peak/impact hit point.
    #[serde(default)]
    pub hit_point_sec: f64,
    #[serde(default)]
    pub trim_start_sec: f64,
    #[serde(default)]
    pub duration_sec: Option<f64>,
    #[serde(default = "default_sfx_volume_db")]
    pub volume_db: f32,
    #[serde(default)]
    pub asset_id: Option<String>,
}

fn default_sfx_volume_db() -> f32 {
    -6.0
}

impl SfxClip {
    /// Computes effective timeline start timestamp and source trim start offset
    /// so `hit_point_sec` aligns cleanly with `at_sec`.
    pub fn effective_placement(&self) -> (f64, f64) {
        let raw_start = self.at_sec - self.hit_point_sec;
        if raw_start < 0.0 {
            (0.0, self.trim_start_sec + (-raw_start))
        } else {
            (raw_start, self.trim_start_sec)
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BgmClip {
    pub id: String,
    pub source: String,
    #[serde(default)]
    pub start_sec: f64,
    #[serde(default)]
    pub end_sec: Option<f64>,
    #[serde(default = "default_bgm_volume_db")]
    pub volume_db: f32,
    #[serde(default = "default_true")]
    pub loop_audio: bool,
    #[serde(default)]
    pub fade_in_sec: f64,
    #[serde(default)]
    pub fade_out_sec: f64,
    #[serde(default)]
    pub asset_id: Option<String>,
}

fn default_bgm_volume_db() -> f32 {
    -18.0
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SubtitleStyle {
    #[default]
    Default,
    Punch,
    TitleCard,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SubtitlePosition {
    #[default]
    Bottom,
    Center,
    Top,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SubtitleItem {
    pub id: String,
    pub start_sec: f64,
    pub end_sec: f64,
    pub text: String,
    #[serde(default)]
    pub style: SubtitleStyle,
    #[serde(default)]
    pub position: SubtitlePosition,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum EffectKind {
    FlashWhite {
        duration_sec: f64,
        #[serde(default = "default_flash_opacity")]
        opacity: f32,
    },
    Shake {
        duration_sec: f64,
        #[serde(default = "default_shake_intensity")]
        intensity: f32,
    },
    FadeIn {
        duration_sec: f64,
    },
    FadeOut {
        duration_sec: f64,
    },
}

fn default_flash_opacity() -> f32 {
    0.85
}

fn default_shake_intensity() -> f32 {
    12.0
}

impl EffectKind {
    pub fn duration_sec(&self) -> f64 {
        match *self {
            Self::FlashWhite { duration_sec, .. }
            | Self::Shake { duration_sec, .. }
            | Self::FadeIn { duration_sec }
            | Self::FadeOut { duration_sec } => duration_sec,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VideoEffect {
    pub id: String,
    pub kind: EffectKind,
    pub start_sec: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LutConfig {
    pub path: String,
    #[serde(default = "default_lut_intensity")]
    pub intensity: f32,
}

fn default_lut_intensity() -> f32 {
    1.0
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TimelineProject {
    pub schema_version: u32,
    pub name: String,
    pub canvas: CanvasConfig,
    #[serde(default)]
    pub next_id_counters: BTreeMap<String, u32>,
    #[serde(default)]
    pub video_track: Vec<VideoClip>,
    #[serde(default)]
    pub sfx_track: Vec<SfxClip>,
    #[serde(default)]
    pub bgm_track: Vec<BgmClip>,
    #[serde(default)]
    pub subtitle_track: Vec<SubtitleItem>,
    #[serde(default)]
    pub effects: Vec<VideoEffect>,
    #[serde(default)]
    pub lut: Option<LutConfig>,
}
