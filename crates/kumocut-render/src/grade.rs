use std::path::Path;

use serde::{Deserialize, Serialize};

use kumocut_timeline::{TimelineProject, TransitionKind};

use crate::audit::probe_clip_color_stats;
use crate::ffmpeg::RenderError;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AutoGradeClipResult {
    pub clip_id: String,
    pub raw_y: f64,
    pub target_y: f64,
    pub brightness: f32,
    pub contrast: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AutoGradeReport {
    pub target_y: f64,
    pub clips_graded: usize,
    pub seams_softened: usize,
    pub clips: Vec<AutoGradeClipResult>,
}

/// Balances exposure and contrast across every clip using FFmpeg `signalstats` medians.
/// Optionally inserts smooth `0.45s` `Crossfade` transitions on unavoidable dark↔bright seams (`ΔY > 42`).
pub fn auto_grade_project(
    project: &mut TimelineProject,
    target_y_override: Option<f64>,
    soften_seams: bool,
) -> Result<AutoGradeReport, RenderError> {
    if project.video_track.is_empty() {
        return Ok(AutoGradeReport {
            target_y: target_y_override.unwrap_or(110.0),
            clips_graded: 0,
            seams_softened: 0,
            clips: Vec::new(),
        });
    }

    let mut raw_stats = Vec::with_capacity(project.video_track.len());
    for clip in &project.video_track {
        match probe_clip_color_stats(Path::new(&clip.source), clip.in_sec, clip.out_sec) {
            Ok(s) => raw_stats.push(Some(s)),
            Err(_) => raw_stats.push(None),
        }
    }

    let target_y = if let Some(t) = target_y_override {
        t.clamp(55.0, 165.0)
    } else {
        let mut ys: Vec<f64> = raw_stats
            .iter()
            .filter_map(|o| o.as_ref().map(|s| s.y_avg))
            .filter(|&y| y >= 35.0)
            .collect();
        if ys.is_empty() {
            108.0
        } else {
            ys.sort_by(|a, b| a.total_cmp(b));
            // Respect intentionally low-key/night footage (e.g. suspense drama Y~48-65)
            // instead of washing out shadows up to Y=92.
            ys[ys.len() / 2].clamp(48.0, 125.0)
        }
    };

    let mut results = Vec::new();
    let mut graded_ys = Vec::with_capacity(project.video_track.len());
    for (clip, stats_opt) in project.video_track.iter_mut().zip(raw_stats.iter()) {
        if let Some(st) = stats_opt {
            let b = (((target_y - st.y_avg) / 255.0) * 0.72).clamp(-0.18, 0.18) as f32;
            let b_rounded = (b * 1000.0).round() / 1000.0;
            let range = (st.y_max - st.y_min).max(1.0);
            let c = if range < 150.0 {
                (165.0 / range).clamp(0.95, 1.18) as f32
            } else {
                1.05
            };
            let c_rounded = (c * 100.0).round() / 100.0;
            clip.brightness = b_rounded;
            clip.contrast = c_rounded;
            let est_y = (st.y_avg + b_rounded as f64 * 255.0).clamp(0.0, 255.0);
            graded_ys.push(est_y);
            results.push(AutoGradeClipResult {
                clip_id: clip.id.clone(),
                raw_y: (st.y_avg * 100.0).round() / 100.0,
                target_y: (target_y * 100.0).round() / 100.0,
                brightness: b_rounded,
                contrast: c_rounded,
            });
        } else {
            graded_ys.push(target_y);
        }
    }

    let mut seams_softened = 0_usize;
    if soften_seams {
        for i in 0..project.video_track.len().saturating_sub(1) {
            let dy = (graded_ys[i + 1] - graded_ys[i]).abs();
            let already = project.transitions.iter().any(|t| t.after_clip_index == i);
            let min_dur = project.video_track[i]
                .duration_sec()
                .min(project.video_track[i + 1].duration_sec());
            if dy > 42.0
                && !already
                && min_dur >= 1.2
                && project
                    .add_transition(i, TransitionKind::Crossfade, 0.45)
                    .is_ok()
            {
                seams_softened += 1;
            }
        }
    }

    Ok(AutoGradeReport {
        target_y: (target_y * 100.0).round() / 100.0,
        clips_graded: results.len(),
        seams_softened,
        clips: results,
    })
}
