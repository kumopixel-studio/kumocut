use serde::{Deserialize, Serialize};

use crate::model::{
    EffectKind, LutConfig, NameplateAlign, SubtitlePosition, SubtitleStyle, TimelineProject,
    VectorOverlayKind, WeChatTheme,
};
use crate::ops::TimelineError;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct MacroParams {
    #[serde(default)]
    pub at_sec: Option<f64>,
    #[serde(default)]
    pub start_sec: Option<f64>,
    #[serde(default)]
    pub end_sec: Option<f64>,
    #[serde(default)]
    pub duration_sec: Option<f64>,
    #[serde(default)]
    pub sfx_source: Option<String>,
    #[serde(default)]
    pub hit_point_sec: Option<f64>,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub sender: Option<String>,
    #[serde(default)]
    pub time_label: Option<String>,
    #[serde(default)]
    pub avatar_initials: Option<String>,
    #[serde(default)]
    pub unread_count: Option<u32>,
    #[serde(default)]
    pub theme: Option<WeChatTheme>,
    #[serde(default)]
    pub character_name: Option<String>,
    #[serde(default)]
    pub role_title: Option<String>,
    #[serde(default)]
    pub accent_color: Option<String>,
    #[serde(default)]
    pub align: Option<NameplateAlign>,
    #[serde(default)]
    pub lut_path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MacroResult {
    pub macro_name: String,
    pub created_ids: Vec<String>,
}

fn resolve_window(
    params: &MacroParams,
    default_duration_sec: f64,
) -> Result<(f64, f64), TimelineError> {
    let start_sec = params.start_sec.or(params.at_sec).unwrap_or(0.0);
    let end_sec = params
        .end_sec
        .unwrap_or_else(|| start_sec + params.duration_sec.unwrap_or(default_duration_sec));
    if start_sec < 0.0 || end_sec <= start_sec {
        return Err(TimelineError::InvalidTimeRange { start_sec, end_sec });
    }
    Ok((start_sec, end_sec))
}

pub fn apply_macro(
    project: &mut TimelineProject,
    macro_name: &str,
    params: &MacroParams,
) -> Result<MacroResult, TimelineError> {
    let mut created_ids = Vec::new();

    match macro_name {
        "drama.slap_combo" => {
            let at_sec = params.at_sec.or(params.start_sec).unwrap_or(0.0);
            if at_sec < 0.0 {
                return Err(TimelineError::InvalidParam(
                    "at_sec must be non-negative".to_string(),
                ));
            }
            let hit_point = params.hit_point_sec.unwrap_or(0.0);
            if hit_point < 0.0 {
                return Err(TimelineError::InvalidParam(
                    "hit_point_sec must be non-negative".to_string(),
                ));
            }
            if let Some(dur) = params.duration_sec
                && dur <= 0.0
            {
                return Err(TimelineError::InvalidParam(
                    "duration_sec must be positive".to_string(),
                ));
            }

            created_ids.push(project.add_effect(
                EffectKind::FlashWhite {
                    duration_sec: 0.14,
                    opacity: 0.90,
                },
                at_sec,
            )?);
            created_ids.push(project.add_effect(
                EffectKind::Shake {
                    duration_sec: 0.28,
                    intensity: 16.0,
                },
                at_sec,
            )?);
            created_ids.push(project.add_effect(
                EffectKind::ZoomPunch {
                    duration_sec: 0.24,
                    scale: 1.16,
                },
                at_sec,
            )?);
            if let Some(sfx) = &params.sfx_source {
                created_ids.push(project.add_sfx(
                    sfx.clone(),
                    at_sec,
                    hit_point,
                    0.0,
                    None,
                    -3.0,
                    None,
                )?);
            }
            if let Some(text) = &params.text
                && !text.trim().is_empty()
            {
                let sub_dur = params.duration_sec.unwrap_or(1.2);
                created_ids.push(project.add_subtitle(
                    at_sec,
                    at_sec + sub_dur,
                    text.clone(),
                    SubtitleStyle::Punch,
                    SubtitlePosition::Center,
                )?);
            }
        }
        "drama.flashback" => {
            let (start_sec, end_sec) = resolve_window(params, 3.0)?;
            let span = end_sec - start_sec;
            let hit_point = params.hit_point_sec.unwrap_or(0.0);
            if hit_point < 0.0 {
                return Err(TimelineError::InvalidParam(
                    "hit_point_sec must be non-negative".to_string(),
                ));
            }

            if let Some(lut_path) = &params.lut_path {
                project.set_lut(Some(LutConfig {
                    path: lut_path.clone(),
                    intensity: 1.0,
                }))?;
            } else {
                created_ids.push(
                    project.add_effect(EffectKind::Grayscale { duration_sec: span }, start_sec)?,
                );
            }

            created_ids.push(project.add_effect(
                EffectKind::FlashWhite {
                    duration_sec: 0.20_f64.min(span),
                    opacity: 0.85,
                },
                start_sec,
            )?);
            created_ids.push(project.add_effect(
                EffectKind::Vignette {
                    duration_sec: span,
                    intensity: 0.55,
                },
                start_sec,
            )?);
            if let Some(sfx) = &params.sfx_source {
                created_ids.push(project.add_sfx(
                    sfx.clone(),
                    start_sec,
                    hit_point,
                    0.0,
                    None,
                    -6.0,
                    None,
                )?);
            }
        }
        "drama.cliffhanger_freeze" => {
            let at_sec = params.at_sec.or(params.start_sec).unwrap_or(0.0);
            let duration_sec = params.duration_sec.unwrap_or(1.5);
            if at_sec < 0.0 {
                return Err(TimelineError::InvalidParam(
                    "at_sec must be non-negative".to_string(),
                ));
            }
            if duration_sec <= 0.0 {
                return Err(TimelineError::InvalidParam(
                    "duration_sec must be positive".to_string(),
                ));
            }
            let hit_point = params.hit_point_sec.unwrap_or(0.0);
            if hit_point < 0.0 {
                return Err(TimelineError::InvalidParam(
                    "hit_point_sec must be non-negative".to_string(),
                ));
            }

            created_ids.push(project.add_effect(
                EffectKind::Vignette {
                    duration_sec,
                    intensity: 0.70,
                },
                at_sec,
            )?);
            created_ids.push(project.add_effect(EffectKind::FadeOut { duration_sec }, at_sec)?);
            if let Some(sfx) = &params.sfx_source {
                created_ids.push(project.add_sfx(
                    sfx.clone(),
                    at_sec,
                    hit_point,
                    0.0,
                    None,
                    -4.0,
                    None,
                )?);
            }
        }
        "drama.wechat_reveal" => {
            let (start_sec, end_sec) = resolve_window(params, 2.5)?;
            let sender = params
                .sender
                .clone()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| "Unknown".to_string());
            let message = params
                .text
                .clone()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| "...".to_string());
            let hit_point = params.hit_point_sec.unwrap_or(0.0);
            if hit_point < 0.0 {
                return Err(TimelineError::InvalidParam(
                    "hit_point_sec must be non-negative".to_string(),
                ));
            }

            created_ids.push(project.add_vector_overlay(
                start_sec,
                end_sec,
                0.5,
                0.25,
                VectorOverlayKind::WeChatPopup {
                    sender,
                    message,
                    time_label: params.time_label.clone(),
                    avatar_initials: params.avatar_initials.clone(),
                    theme: params.theme.unwrap_or_default(),
                    unread_count: params.unread_count,
                },
            )?);
            if let Some(sfx) = &params.sfx_source {
                created_ids.push(project.add_sfx(
                    sfx.clone(),
                    start_sec,
                    hit_point,
                    0.0,
                    None,
                    -6.0,
                    None,
                )?);
            }
        }
        "drama.character_intro" => {
            let (start_sec, end_sec) = resolve_window(params, 2.5)?;
            let character_name = params
                .character_name
                .clone()
                .or_else(|| params.text.clone())
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| "Character".to_string());
            let role_title = params.role_title.clone().unwrap_or_default();
            let accent_color = params
                .accent_color
                .clone()
                .unwrap_or_else(|| "#F59E0B".to_string());
            let align = params.align.unwrap_or_default();
            let x = match align {
                NameplateAlign::Left => 0.08,
                NameplateAlign::Right => 0.92,
            };
            let hit_point = params.hit_point_sec.unwrap_or(0.0);
            if hit_point < 0.0 {
                return Err(TimelineError::InvalidParam(
                    "hit_point_sec must be non-negative".to_string(),
                ));
            }

            created_ids.push(project.add_vector_overlay(
                start_sec,
                end_sec,
                x,
                0.72,
                VectorOverlayKind::CharacterNameplate {
                    character_name,
                    role_title,
                    accent_color,
                    align,
                },
            )?);
            if let Some(sfx) = &params.sfx_source {
                created_ids.push(project.add_sfx(
                    sfx.clone(),
                    start_sec,
                    hit_point,
                    0.0,
                    None,
                    -6.0,
                    None,
                )?);
            }
        }
        other => {
            return Err(TimelineError::InvalidParam(format!(
                "unknown macro: {other}"
            )));
        }
    }

    Ok(MacroResult {
        macro_name: macro_name.to_string(),
        created_ids,
    })
}
