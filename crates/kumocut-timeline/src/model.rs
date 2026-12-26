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
    BlurFill,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyframeProperty {
    X,
    Y,
    Scale,
    Opacity,
    RotationDeg,
    VolumeDb,
    CropX,
    CropY,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum EasingKind {
    #[default]
    Linear,
    EaseIn,
    EaseOut,
    EaseInOut,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Keyframe {
    pub time_sec: f64,
    pub property: KeyframeProperty,
    pub value: f64,
    #[serde(default)]
    pub easing: EasingKind,
}

/// Evaluates keyframes for `prop` at clip-local timestamp `local_t_sec`.
///
/// Keyframes are sorted by `time_sec`, clamped outside `[min_t, max_t]`, and
/// interpolated using the destination keyframe's `easing` curve.
pub fn evaluate_keyframes(
    keyframes: &[Keyframe],
    prop: KeyframeProperty,
    local_t_sec: f64,
    default_val: f64,
) -> f64 {
    let mut matching: Vec<&Keyframe> = keyframes.iter().filter(|k| k.property == prop).collect();
    if matching.is_empty() {
        return default_val;
    }
    matching.sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));

    if local_t_sec <= matching[0].time_sec {
        return matching[0].value;
    }
    let last = matching[matching.len() - 1];
    if local_t_sec >= last.time_sec {
        return last.value;
    }

    for pair in matching.windows(2) {
        let a = pair[0];
        let b = pair[1];
        if local_t_sec >= a.time_sec && local_t_sec <= b.time_sec {
            let span = b.time_sec - a.time_sec;
            if span <= 1e-9 {
                return b.value;
            }
            let t = ((local_t_sec - a.time_sec) / span).clamp(0.0, 1.0);
            let eased = match b.easing {
                EasingKind::Linear => t,
                EasingKind::EaseIn => t * t * t,
                EasingKind::EaseOut => 1.0 - (1.0 - t).powi(3),
                EasingKind::EaseInOut => t * t * (3.0 - 2.0 * t),
            };
            return a.value + (b.value - a.value) * eased;
        }
    }

    last.value
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ClipMotion {
    #[default]
    None,
    SlowZoomIn,
    SlowZoomOut,
    PanLeft,
    PanRight,
    Handheld,
    ZoomPunchIn,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum CinemaLook {
    #[default]
    None,
    CinematicWarm,
    TealOrange,
    Filmic,
    Nostalgic,
    CoolNight,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CinemaStyleConfig {
    #[serde(default)]
    pub look: CinemaLook,
    /// Optional aspect ratio matte (e.g. `2.35` for Cinemascope bars on 16:9).
    #[serde(default)]
    pub letterbox_ratio: Option<f64>,
    /// Optical corner darkening (`0.0..=1.0`).
    #[serde(default)]
    pub vignette_strength: f32,
    /// Subtle film grain intensity (`0.0..=1.0`).
    #[serde(default)]
    pub film_grain: f32,
}

impl Default for CinemaStyleConfig {
    fn default() -> Self {
        Self {
            look: CinemaLook::None,
            letterbox_ratio: None,
            vignette_strength: 0.0,
            film_grain: 0.0,
        }
    }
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
    /// Playback speed multiplier (`0.25..=4.0`, default `1.0`).
    #[serde(default = "default_clip_speed")]
    pub speed: f64,
    /// Preserve natural vocal pitch when playing at constant speed != 1.0 (uses `rubberband`).
    #[serde(default = "default_true")]
    pub preserve_pitch: bool,
    /// Enable motion-compensated optical-flow frame interpolation (`minterpolate`) on slow-mo clips (`speed < 0.85`).
    #[serde(default)]
    pub optical_flow: bool,
    /// Optional ending playback speed for exponential speed ramping (`0.25..=4.0`).
    #[serde(default)]
    pub speed_end: Option<f64>,
    /// Subtle Ken Burns camera motion for calm shots.
    #[serde(default)]
    pub motion: ClipMotion,
    /// Per-clip brightness offset (`-0.5..=0.5`, default `0.0`).
    #[serde(default)]
    pub brightness: f32,
    /// Per-clip contrast multiplier (`0.5..=2.0`, default `1.0`).
    #[serde(default = "default_one_f32")]
    pub contrast: f32,
    /// Per-clip saturation multiplier (`0.0..=2.0`, default `1.0`).
    #[serde(default = "default_one_f32")]
    pub saturation: f32,
    /// Horizontal focal-point crop center for Cover reframing (`-1.0` left .. `0.0` center .. `1.0` right).
    #[serde(default)]
    pub crop_x: f32,
    /// Vertical focal-point crop center for Cover reframing (`-1.0` top .. `0.0` center .. `1.0` bottom).
    #[serde(default)]
    pub crop_y: f32,
    /// J-Cut: start this clip's audio before its visual cut (in seconds, >= 0).
    #[serde(default)]
    pub audio_lead_sec: f64,
    /// L-Cut: extend this clip's audio past its visual cut (in seconds, >= 0).
    #[serde(default)]
    pub audio_lag_sec: f64,
    #[serde(default)]
    pub keyframes: Vec<Keyframe>,
}

fn default_video_volume() -> f32 {
    1.0
}

fn default_clip_speed() -> f64 {
    1.0
}

impl VideoClip {
    pub fn effective_speed(&self) -> f64 {
        if self.speed.is_finite() && self.speed > 0.0 {
            self.speed.clamp(0.25, 4.0)
        } else {
            1.0
        }
    }

    pub fn effective_speed_end(&self) -> f64 {
        match self.speed_end {
            Some(ve) if ve.is_finite() && ve > 0.0 => ve.clamp(0.25, 4.0),
            _ => self.effective_speed(),
        }
    }

    pub fn has_speed_ramp(&self) -> bool {
        (self.effective_speed_end() - self.effective_speed()).abs() > 1e-4
    }

    /// Output duration in seconds, using the closed-form integral for exponential
    /// speed ramping `v(s) = v0 * (ve/v0)^(s/ds)`.
    pub fn duration_sec(&self) -> f64 {
        let ds = (self.out_sec - self.in_sec).max(0.0);
        let v0 = self.effective_speed();
        let ve = self.effective_speed_end();
        if (ve - v0).abs() > 1e-4 {
            ds * ((1.0 / v0) - (1.0 / ve)) / (ve / v0).ln()
        } else {
            ds / v0
        }
    }

    /// Maps an output timeline offset `t` within this clip to `(source_offset_sec, inst_speed)`.
    pub fn map_output_offset_to_source(&self, t_sec: f64) -> (f64, f64) {
        let ds = (self.out_sec - self.in_sec).max(0.0);
        let v0 = self.effective_speed();
        let ve = self.effective_speed_end();
        if (ve - v0).abs() <= 1e-4 || ds <= 1e-9 {
            return ((t_sec * v0).clamp(0.0, ds), v0);
        }
        let r = ve / v0;
        let ln_r = r.ln();
        let inner = (1.0 - t_sec * v0 * ln_r / ds).max(1e-9);
        let s = (-ds * inner.ln() / ln_r).clamp(0.0, ds);
        let v_inst = v0 * r.powf(s / ds);
        (s, v_inst)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum OverlayKind {
    #[default]
    Pip,
    LightLeak,
    FilmScratch,
    ChromaKey,
    VideoOverlay,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum BlendMode {
    #[default]
    Normal,
    Screen,
    Add,
    Multiply,
    Overlay,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChromaKeyConfig {
    pub color: String,
    #[serde(default = "default_ck_similarity")]
    pub similarity: f32,
    #[serde(default = "default_ck_blend")]
    pub blend: f32,
}

fn default_ck_similarity() -> f32 {
    0.25
}

fn default_ck_blend() -> f32 {
    0.10
}

fn default_one_f64() -> f64 {
    1.0
}

fn default_one_f32() -> f32 {
    1.0
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum OverlayLayer {
    #[default]
    UnderCinema,
    OverCinema,
    OverSubtitles,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OverlayClip {
    pub id: String,
    pub source: String,
    #[serde(default)]
    pub kind: OverlayKind,
    #[serde(default)]
    pub layer: OverlayLayer,
    #[serde(default)]
    pub in_sec: f64,
    pub out_sec: f64,
    #[serde(default)]
    pub timeline_start_sec: f64,
    #[serde(default)]
    pub x: f64,
    #[serde(default)]
    pub y: f64,
    #[serde(default = "default_one_f64")]
    pub width: f64,
    #[serde(default = "default_one_f64")]
    pub height: f64,
    #[serde(default)]
    pub fit_mode: Option<FitMode>,
    #[serde(default = "default_one_f32")]
    pub opacity: f32,
    #[serde(default)]
    pub fade_in_sec: f64,
    #[serde(default)]
    pub fade_out_sec: f64,
    #[serde(default)]
    pub blend_mode: BlendMode,
    #[serde(default)]
    pub chroma_key: Option<ChromaKeyConfig>,
    #[serde(default = "default_one_f32")]
    pub volume: f32,
    #[serde(default = "default_true")]
    pub mute: bool,
    #[serde(default)]
    pub border_width: u32,
    #[serde(default)]
    pub border_color: Option<String>,
    #[serde(default)]
    pub keyframes: Vec<Keyframe>,
}

impl OverlayClip {
    pub fn duration_sec(&self) -> f64 {
        (self.out_sec - self.in_sec).max(0.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransitionKind {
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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TimelineTransition {
    pub id: String,
    pub after_clip_index: usize,
    pub kind: TransitionKind,
    pub duration_sec: f64,
}

/// Computes the clamped effective overlap duration between two adjacent clips.
///
/// Both `TimelineProject::total_duration_sec()`, `TimelineProject::inspect()`,
/// and downstream renderers use this exact formula so audio/SFX/subtitle
/// timestamps stay sample-accurate.
pub fn effective_transition_overlap_sec(left_dur: f64, right_dur: f64, duration_sec: f64) -> f64 {
    if duration_sec <= 0.0 || left_dur <= 0.0 || right_dur <= 0.0 {
        return 0.0;
    }
    duration_sec
        .min(left_dur * 0.45)
        .min(right_dur * 0.45)
        .max(0.0)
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AudioBedKind {
    #[default]
    Voiceover,
    Ambience,
    MusicStem,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum VoicePolishPreset {
    #[default]
    Standard,
    PodcastStudio,
    VoiceIsolation,
    BroadcastWarm,
}

impl std::str::FromStr for VoicePolishPreset {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().replace('-', "_").as_str() {
            "standard" | "default" => Ok(Self::Standard),
            "podcast_studio" | "podcast" => Ok(Self::PodcastStudio),
            "voice_isolation" | "isolation" | "isolate" => Ok(Self::VoiceIsolation),
            "broadcast_warm" | "broadcast" | "warm" => Ok(Self::BroadcastWarm),
            other => Err(format!(
                "unknown voice preset '{other}' (expected standard, podcast_studio, voice_isolation, or broadcast_warm)"
            )),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AudioBedClip {
    pub id: String,
    pub source: String,
    #[serde(default)]
    pub kind: AudioBedKind,
    #[serde(default)]
    pub source_in_sec: f64,
    #[serde(default)]
    pub start_sec: f64,
    #[serde(default)]
    pub end_sec: Option<f64>,
    #[serde(default = "default_audio_bed_volume_db")]
    pub volume_db: f32,
    #[serde(default)]
    pub loop_audio: bool,
    #[serde(default)]
    pub fade_in_sec: f64,
    #[serde(default)]
    pub fade_out_sec: f64,
    #[serde(default)]
    pub voice_polish: bool,
    #[serde(default)]
    pub voice_preset: VoicePolishPreset,
    #[serde(default)]
    pub keyframes: Vec<Keyframe>,
}

fn default_audio_bed_volume_db() -> f32 {
    0.0
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BgmClip {
    pub id: String,
    pub source: String,
    /// Source file trim offset in seconds (lets multi-cue edits jump straight to a chorus or bridge).
    #[serde(default)]
    pub source_in_sec: f64,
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
    #[serde(default)]
    pub keyframes: Vec<Keyframe>,
}

fn default_bgm_volume_db() -> f32 {
    -18.0
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SidechainSource {
    #[default]
    MainDialogue,
    TrackId {
        id: String,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DuckingRule {
    pub id: String,
    #[serde(default)]
    pub target_bgm_id: Option<String>,
    #[serde(default)]
    pub sidechain_source: SidechainSource,
    #[serde(default = "default_duck_threshold_db")]
    pub threshold_db: f32,
    #[serde(default = "default_duck_ratio")]
    pub ratio: f32,
    #[serde(default = "default_duck_attack_ms")]
    pub attack_ms: f64,
    #[serde(default = "default_duck_release_ms")]
    pub release_ms: f64,
    #[serde(default = "default_duck_depth_db")]
    pub duck_depth_db: f32,
}

fn default_duck_threshold_db() -> f32 {
    -28.0
}

fn default_duck_ratio() -> f32 {
    6.0
}

fn default_duck_attack_ms() -> f64 {
    20.0
}

fn default_duck_release_ms() -> f64 {
    250.0
}

fn default_duck_depth_db() -> f32 {
    -12.0
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SubtitleStyle {
    #[default]
    Default,
    Punch,
    TitleCard,
    Cinema,
    Quote,
    CornerMeta,
    ChapterTitle,
    KineticBig,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SubtitleAnimation {
    #[default]
    None,
    CinemaTracking,
    GlowReveal,
    SlideUp,
    KineticPop,
    Typewriter,
    KaraokePop,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SubtitlePosition {
    #[default]
    Bottom,
    Center,
    Top,
    BottomLeft,
    BottomRight,
    TopLeft,
    TopRight,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TimedWord {
    pub text: String,
    pub start_sec: f64,
    pub end_sec: f64,
    #[serde(default)]
    pub confidence: Option<f32>,
    #[serde(default)]
    pub is_filler: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SubtitleSource {
    #[default]
    Standard,
    LiveDialogue,
    AiNarration,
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
    #[serde(default)]
    pub animation: SubtitleAnimation,
    #[serde(default)]
    pub fade_in_ms: Option<u32>,
    #[serde(default)]
    pub fade_out_ms: Option<u32>,
    #[serde(default)]
    pub words: Vec<TimedWord>,
    #[serde(default)]
    pub source: SubtitleSource,
    /// Optional secondary line for bilingual dual-language subtitles (e.g. English translation under Chinese).
    #[serde(default)]
    pub secondary_text: Option<String>,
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
    ZoomPunch {
        duration_sec: f64,
        #[serde(default = "default_zoom_scale")]
        scale: f32,
    },
    Vignette {
        duration_sec: f64,
        #[serde(default = "default_vignette")]
        intensity: f32,
    },
    ChromaticAberration {
        duration_sec: f64,
        #[serde(default = "default_ca")]
        intensity: f32,
    },
    Grayscale {
        duration_sec: f64,
    },
    Blur {
        duration_sec: f64,
        #[serde(default = "default_blur_radius")]
        radius: f32,
    },
    FlashRed {
        duration_sec: f64,
        #[serde(default = "default_flash_opacity")]
        opacity: f32,
    },
    GlowBloom {
        duration_sec: f64,
        #[serde(default = "default_glow_intensity")]
        intensity: f32,
    },
    WhipBlur {
        duration_sec: f64,
        #[serde(default = "default_whip_strength")]
        strength: f32,
    },
    FlashExposure {
        duration_sec: f64,
        #[serde(default = "default_exposure_intensity")]
        intensity: f32,
    },
    LightSweep {
        duration_sec: f64,
        #[serde(default = "default_sweep_intensity")]
        intensity: f32,
        #[serde(default = "default_sweep_angle")]
        angle_deg: f32,
    },
    FilmHalation {
        duration_sec: f64,
        #[serde(default = "default_halation_intensity")]
        intensity: f32,
    },
    RgbGlitch {
        duration_sec: f64,
        #[serde(default = "default_glitch_intensity")]
        intensity: f32,
    },
    CameraImpact {
        duration_sec: f64,
        #[serde(default = "default_impact_intensity")]
        intensity: f32,
    },
    ColorPulse {
        duration_sec: f64,
        #[serde(default = "default_pulse_intensity")]
        intensity: f32,
    },
}

fn default_flash_opacity() -> f32 {
    0.85
}

fn default_shake_intensity() -> f32 {
    12.0
}

fn default_zoom_scale() -> f32 {
    1.18
}

fn default_vignette() -> f32 {
    0.5
}

fn default_ca() -> f32 {
    8.0
}

fn default_blur_radius() -> f32 {
    6.0
}

fn default_glow_intensity() -> f32 {
    0.45
}

fn default_whip_strength() -> f32 {
    22.0
}

fn default_exposure_intensity() -> f32 {
    0.75
}

fn default_sweep_intensity() -> f32 {
    0.42
}

fn default_sweep_angle() -> f32 {
    25.0
}

fn default_halation_intensity() -> f32 {
    0.38
}

fn default_glitch_intensity() -> f32 {
    10.0
}

fn default_impact_intensity() -> f32 {
    0.10
}

fn default_pulse_intensity() -> f32 {
    0.35
}

impl EffectKind {
    pub fn duration_sec(&self) -> f64 {
        match *self {
            Self::FlashWhite { duration_sec, .. }
            | Self::Shake { duration_sec, .. }
            | Self::FadeIn { duration_sec }
            | Self::FadeOut { duration_sec }
            | Self::ZoomPunch { duration_sec, .. }
            | Self::Vignette { duration_sec, .. }
            | Self::ChromaticAberration { duration_sec, .. }
            | Self::Grayscale { duration_sec }
            | Self::Blur { duration_sec, .. }
            | Self::FlashRed { duration_sec, .. }
            | Self::GlowBloom { duration_sec, .. }
            | Self::WhipBlur { duration_sec, .. }
            | Self::FlashExposure { duration_sec, .. }
            | Self::LightSweep { duration_sec, .. }
            | Self::FilmHalation { duration_sec, .. }
            | Self::RgbGlitch { duration_sec, .. }
            | Self::CameraImpact { duration_sec, .. }
            | Self::ColorPulse { duration_sec, .. } => duration_sec,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VideoEffect {
    pub id: String,
    pub kind: EffectKind,
    pub start_sec: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum WeChatTheme {
    #[default]
    Light,
    Dark,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum NameplateAlign {
    #[default]
    Left,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum FancyCaptionPreset {
    #[default]
    GoldImpact,
    NeonShock,
    SweetPink,
    DangerRed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SplitScreenLayout {
    #[default]
    SideBySide,
    TopBottom,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BarChartItem {
    pub label: String,
    pub value: f64,
    #[serde(default)]
    pub value_text: String,
    #[serde(default)]
    pub color: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AudioVisualizerStyle {
    #[default]
    Waveform,
    SpectrumBars,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AudioVisualizerConfig {
    #[serde(default)]
    pub style: AudioVisualizerStyle,
    #[serde(default = "default_viz_x")]
    pub x_ratio: f32,
    #[serde(default = "default_viz_y")]
    pub y_ratio: f32,
    #[serde(default = "default_viz_w")]
    pub width_ratio: f32,
    #[serde(default = "default_viz_h")]
    pub height_ratio: f32,
    #[serde(default = "default_accent_color")]
    pub color: String,
    #[serde(default = "default_viz_opacity")]
    pub opacity: f32,
}

fn default_viz_x() -> f32 {
    0.10
}
fn default_viz_y() -> f32 {
    0.72
}
fn default_viz_w() -> f32 {
    0.80
}
fn default_viz_h() -> f32 {
    0.10
}
fn default_viz_opacity() -> f32 {
    0.85
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum VectorOverlayKind {
    WeChatPopup {
        sender: String,
        message: String,
        #[serde(default)]
        time_label: Option<String>,
        #[serde(default)]
        avatar_initials: Option<String>,
        #[serde(default)]
        theme: WeChatTheme,
        #[serde(default)]
        unread_count: Option<u32>,
    },
    CharacterNameplate {
        character_name: String,
        role_title: String,
        #[serde(default = "default_accent_color")]
        accent_color: String,
        #[serde(default)]
        align: NameplateAlign,
    },
    FancyCaption {
        text: String,
        #[serde(default)]
        preset: FancyCaptionPreset,
        #[serde(default = "default_fancy_size")]
        font_size: f32,
        #[serde(default)]
        position: SubtitlePosition,
    },
    LowerThird {
        title: String,
        subtitle: String,
        #[serde(default = "default_accent_color")]
        accent_color: String,
        #[serde(default)]
        align: NameplateAlign,
    },
    InfoCard {
        heading: String,
        body: String,
        #[serde(default)]
        badge: Option<String>,
        #[serde(default = "default_accent_color")]
        accent_color: String,
    },
    StatCallout {
        value: String,
        label: String,
        #[serde(default = "default_accent_color")]
        accent_color: String,
    },
    ChapterBar {
        chapters: Vec<String>,
        #[serde(default)]
        active_index: usize,
        #[serde(default = "default_accent_color")]
        accent_color: String,
        #[serde(default)]
        theme: WeChatTheme,
    },
    CompareLabel {
        left_label: String,
        right_label: String,
        #[serde(default = "default_accent_color")]
        accent_color: String,
        #[serde(default)]
        theme: WeChatTheme,
    },
    QuoteCard {
        quote: String,
        #[serde(default)]
        author: String,
        #[serde(default)]
        badge: Option<String>,
        #[serde(default = "default_accent_color")]
        accent_color: String,
        #[serde(default)]
        theme: WeChatTheme,
    },
    BarChart {
        title: String,
        items: Vec<BarChartItem>,
        #[serde(default = "default_accent_color")]
        accent_color: String,
        #[serde(default)]
        theme: WeChatTheme,
    },
    CalloutPointer {
        target_x: f32,
        target_y: f32,
        label: String,
        #[serde(default)]
        sublabel: String,
        #[serde(default = "default_accent_color")]
        accent_color: String,
        #[serde(default)]
        theme: WeChatTheme,
    },
    HighlightBox {
        box_x: f32,
        box_y: f32,
        box_w: f32,
        box_h: f32,
        #[serde(default)]
        label: Option<String>,
        #[serde(default = "default_accent_color")]
        accent_color: String,
    },
    ProgressTracker {
        total_duration_sec: f64,
        #[serde(default)]
        label: Option<String>,
        #[serde(default = "default_accent_color")]
        accent_color: String,
        #[serde(default = "default_true")]
        position_top: bool,
    },
    HookTitleCard {
        headline: String,
        #[serde(default)]
        subheadline: String,
        #[serde(default)]
        badge: String,
        #[serde(default = "default_accent_color")]
        accent_color: String,
    },
    LocationStamp {
        location: String,
        #[serde(default)]
        detail: String,
        #[serde(default)]
        coords_or_time: Option<String>,
        #[serde(default = "default_accent_color")]
        accent_color: String,
    },
}

fn default_accent_color() -> String {
    "#F59E0B".to_string()
}

fn default_fancy_size() -> f32 {
    64.0
}

fn default_vec_x() -> f64 {
    0.5
}

fn default_vec_y() -> f64 {
    0.5
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VectorOverlayItem {
    pub id: String,
    pub start_sec: f64,
    pub end_sec: f64,
    #[serde(default = "default_vec_x")]
    pub x: f64,
    #[serde(default = "default_vec_y")]
    pub y: f64,
    pub kind: VectorOverlayKind,
    #[serde(default)]
    pub keyframes: Vec<Keyframe>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TimelineMarker {
    pub id: String,
    pub time_sec: f64,
    pub label: String,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default = "default_author_ai")]
    pub author: String,
    #[serde(default)]
    pub note: Option<String>,
}

fn default_author_ai() -> String {
    "ai".to_string()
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum DocuEditMode {
    #[default]
    Standard,
    PreserveOriginal,
    HighlightRecut,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum DocuNarrativeStyle {
    #[default]
    WarmObservational,
    Investigative,
    ExploreQuest,
    Minimalist,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ProtectedZoneKind {
    #[default]
    LiveDialogue,
    AmbientSilence,
    NaturalSound,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProtectedZone {
    pub id: String,
    pub start_sec: f64,
    pub end_sec: f64,
    #[serde(default)]
    pub kind: ProtectedZoneKind,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub locked: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NarrationSegment {
    pub id: String,
    pub start_sec: f64,
    pub end_sec: f64,
    pub text: String,
    #[serde(default = "default_narration_voice")]
    pub voice_name: String,
    #[serde(default = "default_narration_rate")]
    pub voice_rate: String,
    #[serde(default)]
    pub evidence_note: Option<String>,
    #[serde(default)]
    pub fact_checked: bool,
    #[serde(default)]
    pub text_hash: Option<String>,
    #[serde(default)]
    pub audio_path: Option<String>,
    #[serde(default)]
    pub audio_duration_sec: Option<f64>,
    #[serde(default)]
    pub locked: bool,
    #[serde(default = "default_version_one")]
    pub version: u32,
}

fn default_narration_voice() -> String {
    "zh-CN-YunjianNeural".to_string()
}

fn default_narration_rate() -> String {
    "+0%".to_string()
}

fn default_version_one() -> u32 {
    1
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
    pub audio_beds: Vec<AudioBedClip>,
    #[serde(default)]
    pub subtitle_track: Vec<SubtitleItem>,
    #[serde(default)]
    pub effects: Vec<VideoEffect>,
    #[serde(default)]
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
    pub audio_visualizer: Option<AudioVisualizerConfig>,
    /// Optional subtle pink-filtered room tone floor in dB (e.g. `-48.0`) to eliminate dead silence.
    #[serde(default)]
    pub room_tone_db: Option<f32>,
    #[serde(default)]
    pub markers: Vec<TimelineMarker>,
    #[serde(default)]
    pub docu_mode: DocuEditMode,
    #[serde(default)]
    pub docu_style: DocuNarrativeStyle,
    #[serde(default)]
    pub protected_zones: Vec<ProtectedZone>,
    #[serde(default)]
    pub narration_segments: Vec<NarrationSegment>,
    /// Reverse-ducking attenuation in dB applied to original camera audio when AI narration speaks (e.g. `-11.0`).
    #[serde(default)]
    pub original_duck_db: Option<f32>,
    /// Optional default EBU R128 integrated loudness target in LUFS (e.g. `-14.0` hype, `-16.0` explainer/drama).
    #[serde(default)]
    pub target_lufs: Option<f64>,
    /// Optional explicit lower-third readability scrim behind bottom subtitles (independent of `cinema`).
    #[serde(default)]
    pub subtitle_scrim: bool,
}
