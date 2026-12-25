use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::model::TimelineProject;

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
        if !Path::new(&clip.source).exists() {
            issues.push(ValidationIssue {
                severity: IssueSeverity::Warning,
                item_id: Some(clip.id.clone()),
                message: format!("video source file not found on disk: {}", clip.source),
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
    for pair in subs.windows(2) {
        if pair[0].end_sec > pair[1].start_sec + 1e-3 {
            issues.push(ValidationIssue {
                severity: IssueSeverity::Warning,
                item_id: Some(pair[1].id.clone()),
                message: format!(
                    "subtitle overlaps with '{}' ({:.2}s > {:.2}s)",
                    pair[0].id, pair[0].end_sec, pair[1].start_sec
                ),
            });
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

    issues
}
