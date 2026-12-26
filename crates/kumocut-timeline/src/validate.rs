use std::collections::HashSet;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::model::{Keyframe, KeyframeProperty, SidechainSource, TimelineProject};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IssueSeverity {
    Error,
    Warning,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ValidationIssue {
    pub severity: IssueSeverity,
    pub item_id: Option<String>,
    pub message: String,
}

fn validate_keyframes(item_id: &str, keyframes: &[Keyframe], issues: &mut Vec<ValidationIssue>) {
    for kf in keyframes {
        if kf.time_sec < 0.0 || !kf.time_sec.is_finite() {
            issues.push(ValidationIssue {
                severity: IssueSeverity::Error,
                item_id: Some(item_id.to_string()),
                message: format!("invalid keyframe time_sec ({})", kf.time_sec),
            });
        }
        if !kf.value.is_finite() {
            issues.push(ValidationIssue {
                severity: IssueSeverity::Error,
                item_id: Some(item_id.to_string()),
                message: format!("non-finite keyframe value ({})", kf.value),
            });
        } else if kf.property == KeyframeProperty::Scale && kf.value <= 0.0 {
            issues.push(ValidationIssue {
                severity: IssueSeverity::Error,
                item_id: Some(item_id.to_string()),
                message: format!("scale keyframe value must be positive (got {})", kf.value),
            });
        } else if matches!(
            kf.property,
            KeyframeProperty::CropX | KeyframeProperty::CropY
        ) && !(-1.0..=1.0).contains(&kf.value)
        {
            issues.push(ValidationIssue {
                severity: IssueSeverity::Error,
                item_id: Some(item_id.to_string()),
                message: format!(
                    "crop keyframe value must be within -1.0..=1.0 (got {})",
                    kf.value
                ),
            });
        }
    }
}

pub fn validate_project(project: &TimelineProject) -> Vec<ValidationIssue> {
    let mut issues = Vec::new();

    if project.video_track.is_empty() {
        issues.push(ValidationIssue {
            severity: IssueSeverity::Error,
            item_id: None,
            message: "video_track is empty; add at least one clip before rendering".to_string(),
        });
    }

    let total_duration = project.total_duration_sec();

    for clip in &project.video_track {
        if clip.in_sec < 0.0 || clip.out_sec <= clip.in_sec {
            issues.push(ValidationIssue {
                severity: IssueSeverity::Error,
                item_id: Some(clip.id.clone()),
                message: format!(
                    "invalid clip range: in_sec={} out_sec={}",
                    clip.in_sec, clip.out_sec
                ),
            });
        }
        if !clip.speed.is_finite() || !(0.25..=4.0).contains(&clip.speed) {
            issues.push(ValidationIssue {
                severity: IssueSeverity::Error,
                item_id: Some(clip.id.clone()),
                message: format!(
                    "invalid clip speed ({}); must be finite and within 0.25..=4.0",
                    clip.speed
                ),
            });
        }
        if let Some(ve) = clip.speed_end
            && (!ve.is_finite() || !(0.25..=4.0).contains(&ve))
        {
            issues.push(ValidationIssue {
                severity: IssueSeverity::Error,
                item_id: Some(clip.id.clone()),
                message: format!(
                    "invalid clip speed_end ({ve}); must be finite and within 0.25..=4.0"
                ),
            });
        }
        if !clip.crop_x.is_finite()
            || !(-1.0..=1.0).contains(&clip.crop_x)
            || !clip.crop_y.is_finite()
            || !(-1.0..=1.0).contains(&clip.crop_y)
        {
            issues.push(ValidationIssue {
                severity: IssueSeverity::Error,
                item_id: Some(clip.id.clone()),
                message: format!(
                    "invalid crop center ({}, {}); must be within -1.0..=1.0",
                    clip.crop_x, clip.crop_y
                ),
            });
        }
        if !clip.audio_lead_sec.is_finite()
            || clip.audio_lead_sec < 0.0
            || !clip.audio_lag_sec.is_finite()
            || clip.audio_lag_sec < 0.0
        {
            issues.push(ValidationIssue {
                severity: IssueSeverity::Error,
                item_id: Some(clip.id.clone()),
                message: format!(
                    "invalid audio overlap: audio_lead_sec={} audio_lag_sec={} (must be finite and >= 0)",
                    clip.audio_lead_sec, clip.audio_lag_sec
                ),
            });
        } else if clip.audio_lead_sec > clip.in_sec / clip.effective_speed() + 1e-6 {
            issues.push(ValidationIssue {
                severity: IssueSeverity::Warning,
                item_id: Some(clip.id.clone()),
                message: format!(
                    "audio_lead_sec ({:.3}s) exceeds speed-adjusted clip in_sec ({:.3}s); will clamp during render",
                    clip.audio_lead_sec,
                    clip.in_sec / clip.effective_speed()
                ),
            });
        }
        if !clip.brightness.is_finite() || !(-0.5..=0.5).contains(&clip.brightness) {
            issues.push(ValidationIssue {
                severity: IssueSeverity::Error,
                item_id: Some(clip.id.clone()),
                message: format!(
                    "invalid clip brightness ({}); must be within -0.5..=0.5",
                    clip.brightness
                ),
            });
        }
        if !clip.contrast.is_finite() || !(0.5..=2.0).contains(&clip.contrast) {
            issues.push(ValidationIssue {
                severity: IssueSeverity::Error,
                item_id: Some(clip.id.clone()),
                message: format!(
                    "invalid clip contrast ({}); must be within 0.5..=2.0",
                    clip.contrast
                ),
            });
        }
        if !clip.saturation.is_finite() || !(0.0..=2.0).contains(&clip.saturation) {
            issues.push(ValidationIssue {
                severity: IssueSeverity::Error,
                item_id: Some(clip.id.clone()),
                message: format!(
                    "invalid clip saturation ({}); must be within 0.0..=2.0",
                    clip.saturation
                ),
            });
        }
        if !Path::new(&clip.source).exists() {
            issues.push(ValidationIssue {
                severity: IssueSeverity::Warning,
                item_id: Some(clip.id.clone()),
                message: format!("video source file not found on disk: {}", clip.source),
            });
        }
        validate_keyframes(&clip.id, &clip.keyframes, &mut issues);
    }

    for ov in &project.overlay_track {
        if ov.in_sec < 0.0 || ov.out_sec <= ov.in_sec || ov.timeline_start_sec < 0.0 {
            issues.push(ValidationIssue {
                severity: IssueSeverity::Error,
                item_id: Some(ov.id.clone()),
                message: format!(
                    "invalid overlay timing: in_sec={} out_sec={} timeline_start_sec={}",
                    ov.in_sec, ov.out_sec, ov.timeline_start_sec
                ),
            });
        }
        if ov.width <= 0.0 || ov.height <= 0.0 {
            issues.push(ValidationIssue {
                severity: IssueSeverity::Error,
                item_id: Some(ov.id.clone()),
                message: format!(
                    "overlay dimensions must be positive: width={} height={}",
                    ov.width, ov.height
                ),
            });
        }
        if !(0.0..=1.0).contains(&ov.opacity) {
            issues.push(ValidationIssue {
                severity: IssueSeverity::Warning,
                item_id: Some(ov.id.clone()),
                message: format!("overlay opacity ({:.2}) outside [0.0, 1.0]", ov.opacity),
            });
        }
        if !ov.fade_in_sec.is_finite()
            || ov.fade_in_sec < 0.0
            || !ov.fade_out_sec.is_finite()
            || ov.fade_out_sec < 0.0
        {
            issues.push(ValidationIssue {
                severity: IssueSeverity::Error,
                item_id: Some(ov.id.clone()),
                message: format!(
                    "invalid overlay fade durations: fade_in_sec={} fade_out_sec={} (must be finite and >= 0)",
                    ov.fade_in_sec, ov.fade_out_sec
                ),
            });
        }
        if !Path::new(&ov.source).exists() {
            issues.push(ValidationIssue {
                severity: IssueSeverity::Warning,
                item_id: Some(ov.id.clone()),
                message: format!("overlay source file not found on disk: {}", ov.source),
            });
        }
        validate_keyframes(&ov.id, &ov.keyframes, &mut issues);
    }

    let mut seen_transition_indices = HashSet::new();
    for tr in &project.transitions {
        if tr.duration_sec <= 0.0 || !tr.duration_sec.is_finite() {
            issues.push(ValidationIssue {
                severity: IssueSeverity::Error,
                item_id: Some(tr.id.clone()),
                message: format!(
                    "transition duration must be positive (got {})",
                    tr.duration_sec
                ),
            });
        }
        if tr.after_clip_index + 1 >= project.video_track.len() {
            issues.push(ValidationIssue {
                severity: IssueSeverity::Error,
                item_id: Some(tr.id.clone()),
                message: format!(
                    "transition after_clip_index ({}) is out of bounds for {} video clips",
                    tr.after_clip_index,
                    project.video_track.len()
                ),
            });
        }
        if !seen_transition_indices.insert(tr.after_clip_index) {
            issues.push(ValidationIssue {
                severity: IssueSeverity::Warning,
                item_id: Some(tr.id.clone()),
                message: format!(
                    "duplicate transition at after_clip_index {}",
                    tr.after_clip_index
                ),
            });
        }
    }

    for sfx in &project.sfx_track {
        if !Path::new(&sfx.source).exists() {
            issues.push(ValidationIssue {
                severity: IssueSeverity::Warning,
                item_id: Some(sfx.id.clone()),
                message: format!("SFX source file not found on disk: {}", sfx.source),
            });
        }
        if total_duration > 0.0 && sfx.at_sec > total_duration {
            issues.push(ValidationIssue {
                severity: IssueSeverity::Warning,
                item_id: Some(sfx.id.clone()),
                message: format!(
                    "SFX at_sec ({:.2}s) exceeds total timeline duration ({:.2}s)",
                    sfx.at_sec, total_duration
                ),
            });
        }
    }

    for bgm in &project.bgm_track {
        if !bgm.source_in_sec.is_finite() || bgm.source_in_sec < 0.0 {
            issues.push(ValidationIssue {
                severity: IssueSeverity::Error,
                item_id: Some(bgm.id.clone()),
                message: format!(
                    "invalid BGM source_in_sec ({}); must be finite and >= 0",
                    bgm.source_in_sec
                ),
            });
        }
        if !Path::new(&bgm.source).exists() {
            issues.push(ValidationIssue {
                severity: IssueSeverity::Warning,
                item_id: Some(bgm.id.clone()),
                message: format!("BGM source file not found on disk: {}", bgm.source),
            });
        }
        if let Some(end) = bgm.end_sec
            && end <= bgm.start_sec
        {
            issues.push(ValidationIssue {
                severity: IssueSeverity::Error,
                item_id: Some(bgm.id.clone()),
                message: format!(
                    "BGM end_sec ({end}) must be greater than start_sec ({})",
                    bgm.start_sec
                ),
            });
        }
        validate_keyframes(&bgm.id, &bgm.keyframes, &mut issues);
    }

    for bed in &project.audio_beds {
        if !bed.source_in_sec.is_finite() || bed.source_in_sec < 0.0 {
            issues.push(ValidationIssue {
                severity: IssueSeverity::Error,
                item_id: Some(bed.id.clone()),
                message: format!(
                    "invalid audio bed source_in_sec ({}); must be finite and >= 0",
                    bed.source_in_sec
                ),
            });
        }
        if !Path::new(&bed.source).exists() {
            issues.push(ValidationIssue {
                severity: IssueSeverity::Warning,
                item_id: Some(bed.id.clone()),
                message: format!("audio bed source file not found on disk: {}", bed.source),
            });
        }
        if let Some(end) = bed.end_sec
            && end <= bed.start_sec
        {
            issues.push(ValidationIssue {
                severity: IssueSeverity::Error,
                item_id: Some(bed.id.clone()),
                message: format!(
                    "audio bed end_sec ({end}) must be greater than start_sec ({})",
                    bed.start_sec
                ),
            });
        }
        validate_keyframes(&bed.id, &bed.keyframes, &mut issues);
    }

    for rule in &project.ducking {
        if rule.ratio < 1.0
            || rule.attack_ms <= 0.0
            || rule.release_ms <= 0.0
            || rule.duck_depth_db > 0.0
        {
            issues.push(ValidationIssue {
                severity: IssueSeverity::Error,
                item_id: Some(rule.id.clone()),
                message: format!(
                    "invalid ducking rule: ratio={} attack_ms={} release_ms={} duck_depth_db={}",
                    rule.ratio, rule.attack_ms, rule.release_ms, rule.duck_depth_db
                ),
            });
        }
        if let Some(target_id) = &rule.target_bgm_id
            && !project.bgm_track.iter().any(|b| &b.id == target_id)
        {
            issues.push(ValidationIssue {
                severity: IssueSeverity::Warning,
                item_id: Some(rule.id.clone()),
                message: format!(
                    "ducking target_bgm_id '{}' does not match any BGM clip",
                    target_id
                ),
            });
        }
        if let SidechainSource::TrackId { id } = &rule.sidechain_source {
            let exists = project.video_track.iter().any(|v| &v.id == id)
                || project.sfx_track.iter().any(|s| &s.id == id)
                || project.overlay_track.iter().any(|o| &o.id == id)
                || project.audio_beds.iter().any(|b| &b.id == id);
            if !exists {
                issues.push(ValidationIssue {
                    severity: IssueSeverity::Warning,
                    item_id: Some(rule.id.clone()),
                    message: format!(
                        "ducking sidechain_source TrackId '{}' does not match any clip",
                        id
                    ),
                });
            }
        }
    }

    let mut subs: Vec<_> = project.subtitle_track.iter().collect();
    subs.sort_by(|a, b| a.start_sec.total_cmp(&b.start_sec));
    for sub in &subs {
        if sub.start_sec < 0.0 || sub.end_sec <= sub.start_sec {
            issues.push(ValidationIssue {
                severity: IssueSeverity::Error,
                item_id: Some(sub.id.clone()),
                message: format!(
                    "invalid subtitle range: start_sec={} end_sec={}",
                    sub.start_sec, sub.end_sec
                ),
            });
        }
        if total_duration > 0.0 && sub.end_sec > total_duration + 0.05 {
            issues.push(ValidationIssue {
                severity: IssueSeverity::Warning,
                item_id: Some(sub.id.clone()),
                message: format!(
                    "subtitle end_sec ({:.2}s) exceeds total timeline duration ({:.2}s)",
                    sub.end_sec, total_duration
                ),
            });
        }
    }
    for i in 0..subs.len() {
        for j in (i + 1)..subs.len() {
            if subs[j].start_sec >= subs[i].end_sec - 1e-3 {
                break;
            }
            if subs[i].position == subs[j].position {
                issues.push(ValidationIssue {
                    severity: IssueSeverity::Warning,
                    item_id: Some(subs[j].id.clone()),
                    message: format!(
                        "subtitle overlaps with '{}' at {:?} ({:.2}s > {:.2}s)",
                        subs[i].id, subs[i].position, subs[i].end_sec, subs[j].start_sec
                    ),
                });
            }
        }
    }

    for vec_ov in &project.vector_overlays {
        if vec_ov.start_sec < 0.0 || vec_ov.end_sec <= vec_ov.start_sec {
            issues.push(ValidationIssue {
                severity: IssueSeverity::Error,
                item_id: Some(vec_ov.id.clone()),
                message: format!(
                    "invalid vector overlay range: start_sec={} end_sec={}",
                    vec_ov.start_sec, vec_ov.end_sec
                ),
            });
        }
        if total_duration > 0.0 && vec_ov.end_sec > total_duration + 0.05 {
            issues.push(ValidationIssue {
                severity: IssueSeverity::Warning,
                item_id: Some(vec_ov.id.clone()),
                message: format!(
                    "vector overlay end_sec ({:.2}s) exceeds total timeline duration ({:.2}s)",
                    vec_ov.end_sec, total_duration
                ),
            });
        }
        validate_keyframes(&vec_ov.id, &vec_ov.keyframes, &mut issues);
    }

    for marker in &project.markers {
        if marker.time_sec < 0.0 || !marker.time_sec.is_finite() {
            issues.push(ValidationIssue {
                severity: IssueSeverity::Error,
                item_id: Some(marker.id.clone()),
                message: format!("invalid marker time_sec ({})", marker.time_sec),
            });
        }
        if marker.label.trim().is_empty() {
            issues.push(ValidationIssue {
                severity: IssueSeverity::Error,
                item_id: Some(marker.id.clone()),
                message: "marker label cannot be empty".to_string(),
            });
        }
        if total_duration > 0.0 && marker.time_sec > total_duration + 0.05 {
            issues.push(ValidationIssue {
                severity: IssueSeverity::Warning,
                item_id: Some(marker.id.clone()),
                message: format!(
                    "marker time_sec ({:.2}s) exceeds total timeline duration ({:.2}s)",
                    marker.time_sec, total_duration
                ),
            });
        }
    }

    for vec_ov in &project.vector_overlays {
        match &vec_ov.kind {
            crate::model::VectorOverlayKind::BarChart { items, .. } => {
                if items.is_empty() {
                    issues.push(ValidationIssue {
                        severity: IssueSeverity::Error,
                        item_id: Some(vec_ov.id.clone()),
                        message: "bar_chart overlay requires at least one item".to_string(),
                    });
                }
                for bi in items {
                    if !bi.value.is_finite() || bi.value < 0.0 {
                        issues.push(ValidationIssue {
                            severity: IssueSeverity::Error,
                            item_id: Some(vec_ov.id.clone()),
                            message: format!(
                                "bar_chart item '{}' value must be finite and >= 0 (got {})",
                                bi.label, bi.value
                            ),
                        });
                    }
                }
            }
            crate::model::VectorOverlayKind::HighlightBox { box_w, box_h, .. }
                if !box_w.is_finite() || !box_h.is_finite() || *box_w <= 0.0 || *box_h <= 0.0 =>
            {
                issues.push(ValidationIssue {
                    severity: IssueSeverity::Error,
                    item_id: Some(vec_ov.id.clone()),
                    message: "highlight_box box_w and box_h must be > 0".to_string(),
                });
            }
            crate::model::VectorOverlayKind::ProgressTracker {
                total_duration_sec, ..
            } if !total_duration_sec.is_finite() || *total_duration_sec <= 0.0 => {
                issues.push(ValidationIssue {
                    severity: IssueSeverity::Error,
                    item_id: Some(vec_ov.id.clone()),
                    message: "progress_tracker total_duration_sec must be > 0".to_string(),
                });
            }
            _ => {}
        }
    }

    for fx in &project.effects {
        let dur = fx.kind.duration_sec();
        if dur <= 0.0 {
            issues.push(ValidationIssue {
                severity: IssueSeverity::Error,
                item_id: Some(fx.id.clone()),
                message: format!("effect duration must be positive (got {dur})"),
            });
        }
        if total_duration > 0.0 && fx.start_sec >= total_duration {
            issues.push(ValidationIssue {
                severity: IssueSeverity::Warning,
                item_id: Some(fx.id.clone()),
                message: format!(
                    "effect start_sec ({:.2}s) is at or past timeline end ({:.2}s)",
                    fx.start_sec, total_duration
                ),
            });
        }
    }

    if let Some(lut) = &project.lut
        && !Path::new(&lut.path).exists()
    {
        issues.push(ValidationIssue {
            severity: IssueSeverity::Warning,
            item_id: None,
            message: format!("LUT file not found on disk: {}", lut.path),
        });
    }

    if let Some(cinema) = &project.cinema {
        if let Some(ratio) = cinema.letterbox_ratio
            && (!ratio.is_finite() || !(1.0..=4.0).contains(&ratio))
        {
            issues.push(ValidationIssue {
                severity: IssueSeverity::Error,
                item_id: None,
                message: format!(
                    "invalid cinema letterbox_ratio ({ratio}); must be within 1.0..=4.0"
                ),
            });
        }
        if !cinema.vignette_strength.is_finite() || !(0.0..=1.0).contains(&cinema.vignette_strength)
        {
            issues.push(ValidationIssue {
                severity: IssueSeverity::Error,
                item_id: None,
                message: format!(
                    "invalid cinema vignette_strength ({}); must be within 0.0..=1.0",
                    cinema.vignette_strength
                ),
            });
        }
        if !cinema.film_grain.is_finite() || !(0.0..=1.0).contains(&cinema.film_grain) {
            issues.push(ValidationIssue {
                severity: IssueSeverity::Error,
                item_id: None,
                message: format!(
                    "invalid cinema film_grain ({}); must be within 0.0..=1.0",
                    cinema.film_grain
                ),
            });
        }
    }

    if let Some(duck_db) = project.original_duck_db
        && (!duck_db.is_finite() || duck_db > 0.0)
    {
        issues.push(ValidationIssue {
            severity: IssueSeverity::Error,
            item_id: None,
            message: format!("invalid original_duck_db ({duck_db}); must be finite and <= 0.0"),
        });
    }

    for pz in &project.protected_zones {
        if !pz.start_sec.is_finite() || !pz.end_sec.is_finite() || pz.end_sec <= pz.start_sec {
            issues.push(ValidationIssue {
                severity: IssueSeverity::Error,
                item_id: Some(pz.id.clone()),
                message: format!(
                    "protected_zone invalid range [{:.2}, {:.2}]",
                    pz.start_sec, pz.end_sec
                ),
            });
        }
    }

    for ns in &project.narration_segments {
        if !ns.start_sec.is_finite() || !ns.end_sec.is_finite() || ns.end_sec <= ns.start_sec {
            issues.push(ValidationIssue {
                severity: IssueSeverity::Error,
                item_id: Some(ns.id.clone()),
                message: format!(
                    "narration_segment invalid range [{:.2}, {:.2}]",
                    ns.start_sec, ns.end_sec
                ),
            });
        }
    }

    issues
}
