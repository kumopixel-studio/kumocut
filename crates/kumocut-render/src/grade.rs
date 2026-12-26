use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use kumocut_timeline::{
    AudioBedKind, CinemaLook, CinemaStyleConfig, ClipMotion, DocuEditMode, DuckingParams,
    EffectKind, IssueSeverity, LutConfig, SidechainSource, SubtitleAnimation, SubtitleStyle,
    TimelineProject, TransitionKind, VectorOverlayItem, VectorOverlayKind, VoicePolishPreset,
    normalize_subtitles, validate_project,
};

use crate::audit::{
    audit_cut_continuity, estimate_vector_overlay_bbox, probe_clip_color_stats,
    vector_overlays_collide,
};
use crate::director::DirectorGenre;
use crate::docu::audit_documentary;
use crate::ffmpeg::RenderError;
use crate::probe::probe_media;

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
            let max_lift = if st.y_avg < 45.0 && st.y_max >= 180.0 {
                // High-contrast night scenes (fireworks, solar eclipse, stars, candles):
                // prevent lifting true black skies into milky charcoal gray.
                0.02
            } else if st.y_avg < 55.0 && st.y_min < 25.0 {
                // Intentional low-key / noir / moody suspense footage: preserve deep shadows.
                0.035
            } else {
                0.18
            };
            let b = (((target_y - st.y_avg) / 255.0) * 0.72).clamp(-0.18, max_lift) as f32;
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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CinemaLookReport {
    pub genre: String,
    pub look: String,
    pub lut_applied: Option<String>,
    pub vignette_strength: f32,
    pub film_grain: f32,
}

/// Applies a restrained genre-tuned `CinemaStyleConfig` (and optional matching CC0 `.cube` LUT
/// if `lut_dir` contains the genre's LUT file).
pub fn apply_genre_cinema_look(
    project: &mut TimelineProject,
    genre: DirectorGenre,
    lut_dir: Option<&Path>,
) -> CinemaLookReport {
    let (look, look_name, vignette_strength, film_grain, lut_filename) = match genre {
        DirectorGenre::ExploreVlog | DirectorGenre::Documentary => (
            CinemaLook::Filmic,
            "filmic",
            0.22,
            0.08,
            "fuji_eterna_soft.cube",
        ),
        DirectorGenre::Tvc | DirectorGenre::HypeMontage => (
            CinemaLook::TealOrange,
            "teal_orange",
            0.20,
            0.06,
            "teal_orange_blockbuster.cube",
        ),
        DirectorGenre::Vlog => (
            CinemaLook::CinematicWarm,
            "cinematic_warm",
            0.16,
            0.08,
            "kodak_2383_warm.cube",
        ),
        DirectorGenre::ShortDrama => (
            CinemaLook::CoolNight,
            "cool_night",
            0.26,
            0.12,
            "tokyo_cyber_night.cube",
        ),
        DirectorGenre::Explainer
        | DirectorGenre::Compare
        | DirectorGenre::KnowledgeTalk
        | DirectorGenre::PodcastClip => (
            CinemaLook::CinematicWarm,
            "cinematic_warm",
            0.14,
            0.06,
            "apple_clean_tech.cube",
        ),
    };

    project.cinema = Some(CinemaStyleConfig {
        look,
        letterbox_ratio: None,
        vignette_strength,
        film_grain,
    });

    let mut lut_applied = None;
    if let Some(dir) = lut_dir {
        let candidate = dir.join(lut_filename);
        if candidate.is_file() {
            let p_str = candidate.to_string_lossy().to_string();
            project.lut = Some(LutConfig {
                path: p_str.clone(),
                intensity: 0.72,
            });
            lut_applied = Some(p_str);
        }
    }

    CinemaLookReport {
        genre: genre.as_str().to_string(),
        look: look_name.to_string(),
        lut_applied,
        vignette_strength,
        film_grain,
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QualityGateReport {
    pub passed: bool,
    pub score_0_100: u32,
    pub error_count: usize,
    pub warning_count: usize,
    pub max_warnings: usize,
    pub blocking_errors: Vec<String>,
    pub warnings: Vec<String>,
    pub suggestions: Vec<String>,
}

/// Unified pre-delivery quality gate combining structural validation, `audit_cut_continuity`,
/// and (when documentary fields are active) `audit_documentary` into a 0–100 score.
pub fn evaluate_quality_gate(
    project: &TimelineProject,
    rendered_video: Option<&Path>,
    max_warnings: usize,
) -> Result<QualityGateReport, RenderError> {
    let mut blocking_errors = Vec::new();
    let mut warnings = Vec::new();
    let mut suggestions = Vec::new();

    for issue in validate_project(project) {
        match issue.severity {
            IssueSeverity::Error => blocking_errors.push(issue.message),
            IssueSeverity::Warning => warnings.push(issue.message),
        }
    }
    let has_validate_sub_overlap = warnings.iter().any(|w| w.contains("subtitle overlaps"));

    let cut_rep = audit_cut_continuity(project, rendered_video)?;
    for j in &cut_rep.cut_jumps {
        if j.warning {
            warnings.push(format!(
                "cut jump {}->{} at {:.2}s (ΔY={:.1})",
                j.left_clip_id, j.right_clip_id, j.cut_time_sec, j.delta_y
            ));
        }
    }
    for w in &cut_rep.pacing_warnings {
        warnings.push(format!("pacing: {w}"));
    }
    for w in &cut_rep.subtitle_warnings {
        if has_validate_sub_overlap && w.contains("overlap") {
            continue;
        }
        warnings.push(format!("subtitle: {w}"));
    }
    for w in &cut_rep.overlay_warnings {
        warnings.push(format!("overlay: {w}"));
    }
    if !cut_rep.overlay_warnings.is_empty() {
        suggestions.push(
            "Run `timeline resolve-overlays` or `audit fix` to separate overlapping vector graphics."
                .to_string(),
        );
    }
    for w in &cut_rep.probe_warnings {
        warnings.push(format!("probe: {w}"));
    }
    if let Some(ref aud) = cut_rep.audio {
        if aud.clipping_warning {
            let peak_desc = aud
                .max_volume_db
                .map(|v| format!("{v:.1} dB"))
                .unwrap_or_else(|| "unknown".to_string());
            warnings.push(format!("audio clipping detected (max={peak_desc})"));
            suggestions.push(
                "Render with --target-lufs -16.0 (or -14.5) to apply safe true-peak limiting."
                    .to_string(),
            );
        }
        if aud.too_quiet_warning {
            let mean_desc = aud
                .mean_volume_db
                .map(|v| format!("{v:.1} dB"))
                .unwrap_or_else(|| "unknown".to_string());
            warnings.push(format!("audio too quiet (mean={mean_desc})"));
            suggestions
                .push("Enable --target-lufs -16.0 or raise voiceover/clip volume.".to_string());
        }
    }

    if project.docu_mode != DocuEditMode::Standard || !project.narration_segments.is_empty() {
        let docu = audit_documentary(project);
        for issue in docu.issues {
            match issue.severity.as_str() {
                "error" => blocking_errors.push(format!("docu: {}", issue.message)),
                _ => warnings.push(format!("docu: {}", issue.message)),
            }
        }
    }

    if cut_rep.cut_jumps.iter().any(|j| j.warning) {
        suggestions.push(
            "Run `timeline auto-grade --soften-seams true` to smooth harsh ΔY cuts.".to_string(),
        );
    }
    if cut_rep.pacing_warnings.iter().any(|w| w.contains("static")) {
        suggestions.push(
            "Add subtle SlowZoomIn motion or split multi-shot clips into shorter cuts.".to_string(),
        );
    }

    let error_count = blocking_errors.len();
    let warning_count = warnings.len();
    let penalty = (error_count as u32)
        .saturating_mul(25)
        .saturating_add((warning_count as u32).saturating_mul(7));
    let score_0_100 = 100_u32.saturating_sub(penalty);
    let passed = error_count == 0 && warning_count <= max_warnings;

    Ok(QualityGateReport {
        passed,
        score_0_100,
        error_count,
        warning_count,
        max_warnings,
        blocking_errors,
        warnings,
        suggestions,
    })
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AutoFixReport {
    pub before_score: u32,
    pub after_score: u32,
    pub before_warnings: usize,
    pub after_warnings: usize,
    pub passed_after: bool,
    pub fixes_applied: Vec<String>,
}

/// Self-healing quality gate pass: normalizes subtitles, clamps source-duration overshoots,
/// adds subtle motion to static long clips (`>8.5s`), and optionally softens harsh luminance cuts.
/// Clamps trailing `vector_overlays`, `sfx_track`, `markers`, `bgm_track`, and out-of-bounds
/// subtitles so nothing overshoots `project.total_duration_sec()` after transitions shorten the cut.
pub fn clamp_tracks_to_timeline_duration(project: &mut TimelineProject) -> usize {
    let total_dur = project.total_duration_sec();
    if total_dur <= 0.1 {
        return 0;
    }
    let max_t = ((total_dur - 0.05).max(0.05) * 100.0).round() / 100.0;
    let total_r = (total_dur * 100.0).round() / 100.0;
    let mut fixed = 0_usize;

    for v in &mut project.vector_overlays {
        if v.end_sec > total_dur + 0.01 {
            v.end_sec = max_t;
            if v.start_sec >= v.end_sec - 0.1 {
                v.start_sec = (v.end_sec - 0.5).max(0.0);
            }
            fixed += 1;
        }
    }
    for s in &mut project.sfx_track {
        if s.at_sec > total_dur {
            s.at_sec = max_t;
            fixed += 1;
        }
    }
    for m in &mut project.markers {
        if m.time_sec > total_dur + 0.01 {
            m.time_sec = max_t;
            fixed += 1;
        }
    }
    for b in &mut project.bgm_track {
        if let Some(end) = b.end_sec
            && end > total_dur + 0.05
        {
            b.end_sec = Some(total_r);
            fixed += 1;
        }
    }
    for fx in &mut project.effects {
        match &mut fx.kind {
            EffectKind::FadeOut { duration_sec } => {
                let eff_dur = (*duration_sec).min(total_dur * 0.4);
                let target_start = ((total_dur - eff_dur).max(0.0) * 100.0).round() / 100.0;
                if fx.start_sec > target_start + 0.05 || fx.start_sec >= total_dur - 0.05 {
                    fx.start_sec = target_start;
                    fixed += 1;
                }
            }
            _ => {
                if fx.start_sec >= total_dur - 0.05 {
                    fx.start_sec = ((total_dur - 0.25).max(0.0) * 100.0).round() / 100.0;
                    fixed += 1;
                }
            }
        }
    }
    let norm = normalize_subtitles(project, 0.02, 0.0);
    fixed += norm.out_of_bounds_clamped;
    fixed
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OverlayAdjustment {
    pub overlay_id: String,
    pub old_x: f64,
    pub old_y: f64,
    pub new_x: f64,
    pub new_y: f64,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OverlayCollisionReport {
    pub checked_count: usize,
    pub collisions_before: usize,
    pub collisions_after: usize,
    pub adjusted_count: usize,
    pub adjustments: Vec<OverlayAdjustment>,
}

fn is_overlay_anchor(item: &VectorOverlayItem) -> bool {
    matches!(
        item.kind,
        VectorOverlayKind::ChapterBar { .. } | VectorOverlayKind::ProgressTracker { .. }
    )
}

fn count_overlay_collisions(overlays: &[VectorOverlayItem]) -> usize {
    let mut count = 0_usize;
    for i in 0..overlays.len() {
        for j in (i + 1)..overlays.len() {
            if vector_overlays_collide(&overlays[i], &overlays[j]) {
                count += 1;
            }
        }
    }
    count
}

/// Automatically repositions colliding movable vector overlays (e.g. corner Brand Kit badges
/// sitting underneath a full-width top `ChapterBar`) into clear safe-zone slots.
pub fn resolve_vector_overlay_collisions(project: &mut TimelineProject) -> OverlayCollisionReport {
    let checked_count = project.vector_overlays.len();
    let collisions_before = count_overlay_collisions(&project.vector_overlays);
    let mut adjustments = Vec::new();

    if collisions_before > 0 {
        for _pass in 0..2 {
            let mut moved_any = false;
            let n = project.vector_overlays.len();
            for i in 0..n {
                for j in (i + 1)..n {
                    if !vector_overlays_collide(
                        &project.vector_overlays[i],
                        &project.vector_overlays[j],
                    ) {
                        continue;
                    }
                    let i_anchor = is_overlay_anchor(&project.vector_overlays[i]);
                    let j_anchor = is_overlay_anchor(&project.vector_overlays[j]);
                    if i_anchor && j_anchor {
                        continue;
                    }
                    let (move_idx, other_idx) = if i_anchor {
                        (j, i)
                    } else if j_anchor {
                        (i, j)
                    } else {
                        let i_badge = matches!(
                            &project.vector_overlays[i].kind,
                            VectorOverlayKind::LocationStamp { detail, .. } if detail.trim().is_empty()
                        );
                        let j_badge = matches!(
                            &project.vector_overlays[j].kind,
                            VectorOverlayKind::LocationStamp { detail, .. } if detail.trim().is_empty()
                        );
                        if i_badge && !j_badge { (i, j) } else { (j, i) }
                    };

                    let is_vertical = project.canvas.height > project.canvas.width;
                    let orig_x = project.vector_overlays[move_idx].x;
                    let orig_y = project.vector_overlays[move_idx].y;
                    let other_is_top_bar = matches!(
                        project.vector_overlays[other_idx].kind,
                        VectorOverlayKind::ChapterBar { .. }
                    ) && project.vector_overlays[other_idx].y < 0.25;
                    let other_y = project.vector_overlays[other_idx].y;
                    let candidates: Vec<(f64, f64)> = if is_vertical {
                        let mut v = Vec::new();
                        if other_is_top_bar {
                            v.push((orig_x.clamp(0.18, 0.82), (other_y + 0.08).clamp(0.14, 0.22)));
                        }
                        v.extend([
                            (0.80, 0.14),
                            (0.20, 0.14),
                            (0.50, 0.14),
                            (0.80, 0.42),
                            (0.24, 0.38),
                            (0.76, 0.38),
                            (0.24, 0.48),
                        ]);
                        v
                    } else if other_is_top_bar {
                        vec![
                            (orig_x, (other_y + 0.10).clamp(0.16, 0.24)),
                            (0.84, 0.16),
                            (0.18, 0.16),
                            (0.84, 0.26),
                            (0.18, 0.26),
                            (0.84, 0.76),
                        ]
                    } else {
                        vec![
                            ((1.0 - orig_x).clamp(0.16, 0.84), orig_y),
                            (orig_x, (orig_y + 0.12).min(0.78)),
                            ((1.0 - orig_x).clamp(0.16, 0.84), (orig_y + 0.12).min(0.78)),
                            (0.84, 0.16),
                            (0.18, 0.26),
                        ]
                    };

                    let found = candidates.into_iter().find(|&(cx, cy)| {
                        let nx = (cx * 1000.0).round() / 1000.0;
                        let ny = (cy * 1000.0).round() / 1000.0;
                        let mut probe = project.vector_overlays[move_idx].clone();
                        probe.x = nx;
                        probe.y = ny;
                        !project
                            .vector_overlays
                            .iter()
                            .enumerate()
                            .any(|(k, ov)| k != move_idx && vector_overlays_collide(&probe, ov))
                    });
                    if let Some((cx, cy)) = found {
                        let nx = (cx * 1000.0).round() / 1000.0;
                        let ny = (cy * 1000.0).round() / 1000.0;
                        let move_id = project.vector_overlays[move_idx].id.clone();
                        let other_id = project.vector_overlays[other_idx].id.clone();
                        project.vector_overlays[move_idx].x = nx;
                        project.vector_overlays[move_idx].y = ny;
                        adjustments.push(OverlayAdjustment {
                            overlay_id: move_id.clone(),
                            old_x: orig_x,
                            old_y: orig_y,
                            new_x: nx,
                            new_y: ny,
                            reason: format!("separated {move_id} from {other_id}"),
                        });
                        moved_any = true;
                    }
                }
            }
            if !moved_any {
                break;
            }
        }
    }

    let collisions_after = count_overlay_collisions(&project.vector_overlays);
    OverlayCollisionReport {
        checked_count,
        collisions_before,
        collisions_after,
        adjusted_count: adjustments.len(),
        adjustments,
    }
}

pub fn auto_fix_quality_gate(
    project: &mut TimelineProject,
    apply_grade: bool,
) -> Result<AutoFixReport, RenderError> {
    let before = evaluate_quality_gate(project, None, 0)?;
    let mut fixes_applied = Vec::new();

    let norm = normalize_subtitles(project, 0.02, 0.0);
    if norm.overlaps_fixed > 0 || norm.empty_removed > 0 || norm.out_of_bounds_clamped > 0 {
        fixes_applied.push(format!(
            "normalized subtitles (overlaps={}, empty={}, clamped={})",
            norm.overlaps_fixed, norm.empty_removed, norm.out_of_bounds_clamped
        ));
    }

    let mut overshoot_fixed = 0_usize;
    for clip in &mut project.video_track {
        if let Ok(info) = probe_media(Path::new(&clip.source))
            && info.duration_sec > 0.1
            && clip.out_sec > info.duration_sec + 0.01
        {
            clip.out_sec =
                ((info.duration_sec - 0.02).max(clip.in_sec + 0.10) * 100.0).round() / 100.0;
            overshoot_fixed += 1;
        }
    }
    if overshoot_fixed > 0 {
        fixes_applied.push(format!(
            "clamped {overshoot_fixed} source-duration overshoot clip(s)"
        ));
    }

    let mut static_fixed = 0_usize;
    for clip in &mut project.video_track {
        if clip.motion == ClipMotion::None && clip.duration_sec() > 8.5 {
            clip.motion = ClipMotion::SlowZoomIn;
            static_fixed += 1;
        }
    }
    if static_fixed > 0 {
        fixes_applied.push(format!(
            "added SlowZoomIn to {static_fixed} static long clip(s)"
        ));
    }

    let tail_clamped = clamp_tracks_to_timeline_duration(project);
    if tail_clamped > 0 {
        fixes_applied.push(format!(
            "clamped {tail_clamped} trailing track item(s) to timeline duration"
        ));
    }

    let ov_rep = resolve_vector_overlay_collisions(project);
    if ov_rep.adjusted_count > 0 {
        fixes_applied.push(format!(
            "resolved {} vector overlay collision(s)",
            ov_rep.adjusted_count
        ));
    }

    if apply_grade {
        let cut_check = audit_cut_continuity(project, None)?;
        if cut_check.cut_jumps.iter().any(|j| j.warning) {
            let g_rep = auto_grade_project(project, None, true)?;
            fixes_applied.push(format!(
                "auto-graded {} clip(s) (seams_softened={})",
                g_rep.clips_graded, g_rep.seams_softened
            ));
        }
    }

    let after = evaluate_quality_gate(project, None, 0)?;
    Ok(AutoFixReport {
        before_score: before.score_0_100,
        after_score: after.score_0_100,
        before_warnings: before.warning_count,
        after_warnings: after.warning_count,
        passed_after: after.passed,
        fixes_applied,
    })
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BrandKitOptions {
    pub genre: DirectorGenre,
    pub brand_name: Option<String>,
    pub badge_corner: String,
    pub subtitle_style: Option<SubtitleStyle>,
    pub subtitle_animation: Option<SubtitleAnimation>,
    pub lut_dir: Option<PathBuf>,
    pub enable_room_tone: bool,
}

impl Default for BrandKitOptions {
    fn default() -> Self {
        Self {
            genre: DirectorGenre::ExploreVlog,
            brand_name: None,
            badge_corner: "top-right".to_string(),
            subtitle_style: None,
            subtitle_animation: None,
            lut_dir: None,
            enable_room_tone: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BrandKitReport {
    pub genre: String,
    pub look: String,
    pub lut_applied: Option<String>,
    pub subtitles_styled: usize,
    pub badge_added: bool,
    pub room_tone_db: Option<f32>,
    pub overlaps_fixed: usize,
}

/// Applies a cohesive 1-click creator Brand Kit (genre cinema look + optional CC0 LUT,
/// unified subtitle style/animation, idempotent corner brand badge, room tone & subtitle normalization).
pub fn apply_brand_kit(project: &mut TimelineProject, opts: &BrandKitOptions) -> BrandKitReport {
    let look_rep = apply_genre_cinema_look(project, opts.genre, opts.lut_dir.as_deref());

    let mut subtitles_styled = 0_usize;
    if opts.subtitle_style.is_some() || opts.subtitle_animation.is_some() {
        for sub in &mut project.subtitle_track {
            if let Some(st) = opts.subtitle_style {
                sub.style = st;
            }
            if let Some(an) = opts.subtitle_animation {
                sub.animation = an;
            }
            subtitles_styled += 1;
        }
    }

    let mut badge_added = false;
    let total_dur = project.total_duration_sec();
    if let Some(name) = opts
        .brand_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        && total_dur >= 1.2
    {
        project.vector_overlays.retain(|v| match &v.kind {
            VectorOverlayKind::LocationStamp { location, .. } => location != name,
            _ => true,
        });
        let is_vertical = project.canvas.height > project.canvas.width;
        let x = if is_vertical {
            if opts.badge_corner.eq_ignore_ascii_case("top-left") {
                0.20
            } else {
                0.80
            }
        } else if opts.badge_corner.eq_ignore_ascii_case("top-left") {
            0.16
        } else {
            0.84
        };
        let y = if is_vertical { 0.14 } else { 0.08 };
        let end_t = (total_dur - 0.5).max(1.0);
        if project
            .add_vector_overlay(
                0.5,
                end_t,
                x,
                y,
                VectorOverlayKind::LocationStamp {
                    location: name.to_string(),
                    detail: String::new(),
                    coords_or_time: None,
                    accent_color: "#F59E0B".to_string(),
                },
            )
            .is_ok()
        {
            badge_added = true;
        }
    }

    if opts.enable_room_tone && project.room_tone_db.is_none() {
        project.room_tone_db = Some(-46.0);
    }

    resolve_vector_overlay_collisions(project);

    let norm = normalize_subtitles(project, 0.02, 0.0);
    BrandKitReport {
        genre: look_rep.genre,
        look: look_rep.look,
        lut_applied: look_rep.lut_applied,
        subtitles_styled,
        badge_added,
        room_tone_db: project.room_tone_db,
        overlaps_fixed: norm.overlaps_fixed,
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SafeZoneAdjustment {
    pub overlay_id: String,
    pub old_x: f64,
    pub old_y: f64,
    pub new_x: f64,
    pub new_y: f64,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SafeZoneFixReport {
    pub is_vertical: bool,
    pub checked_count: usize,
    pub safe_zone_moved: usize,
    pub collisions_resolved: usize,
    pub adjustments: Vec<SafeZoneAdjustment>,
}

/// Nudges vector overlays into platform safe zones (`9:16` clears top status bar, bottom
/// caption chrome, and right action rail; `16:9` clamps extreme edge bleeds) and resolves
/// any resulting spatial collisions.
pub fn fix_vertical_safe_zones(project: &mut TimelineProject) -> SafeZoneFixReport {
    let is_vertical = project.canvas.height > project.canvas.width;
    let checked_count = project.vector_overlays.len();
    let mut adjustments = Vec::new();

    for item in &mut project.vector_overlays {
        if matches!(item.kind, VectorOverlayKind::ProgressTracker { .. }) {
            continue;
        }
        let Some((x0, y0, x1, y1)) = estimate_vector_overlay_bbox(item) else {
            continue;
        };
        let hw = ((x1 - x0) * 0.5).max(0.01);
        let hh = ((y1 - y0) * 0.5).max(0.01);
        let old_x = item.x;
        let old_y = item.y;
        let mut nx = old_x;
        let mut ny = old_y;
        let mut reasons: Vec<&str> = Vec::new();

        if is_vertical {
            if matches!(item.kind, VectorOverlayKind::ChapterBar { .. }) {
                let clamped = ny.clamp(0.06, 0.11);
                if (clamped - ny).abs() > 0.002 {
                    ny = clamped;
                    reasons.push("clamped ChapterBar to top safe band");
                }
            } else {
                if y0 < 0.05 {
                    ny = (0.06 + hh).max(ny);
                    reasons.push("cleared top status bar");
                }
                if y1 > 0.80 {
                    ny = (0.78 - hh).min(ny);
                    reasons.push("cleared bottom chrome");
                }
                let ny0 = ny - hh;
                let ny1 = ny + hh;
                if x1 > 0.86 && ny1 > 0.46 && ny0 < 0.84 {
                    nx = (0.84 - hw).min(nx);
                    reasons.push("cleared right action rail");
                }
                if nx - hw < 0.05 {
                    nx = 0.05 + hw;
                    reasons.push("clamped left margin");
                }
                if nx + hw > 0.95 {
                    nx = 0.95 - hw;
                    reasons.push("clamped right margin");
                }
            }
        } else {
            if x0 < 0.02 {
                nx = 0.03 + hw;
                reasons.push("clamped left edge bleed");
            }
            if x1 > 0.98 {
                nx = 0.97 - hw;
                reasons.push("clamped right edge bleed");
            }
            if y0 < 0.02 {
                ny = 0.03 + hh;
                reasons.push("clamped top edge bleed");
            }
            if y1 > 0.98 {
                ny = 0.97 - hh;
                reasons.push("clamped bottom edge bleed");
            }
        }

        nx = (nx.clamp(0.02, 0.98) * 1000.0).round() / 1000.0;
        ny = (ny.clamp(0.02, 0.98) * 1000.0).round() / 1000.0;
        if (nx - old_x).abs() > 0.002 || (ny - old_y).abs() > 0.002 {
            item.x = nx;
            item.y = ny;
            adjustments.push(SafeZoneAdjustment {
                overlay_id: item.id.clone(),
                old_x,
                old_y,
                new_x: nx,
                new_y: ny,
                reason: reasons.join("; "),
            });
        }
    }

    let safe_zone_moved = adjustments.len();
    let col_rep = resolve_vector_overlay_collisions(project);
    for adj in col_rep.adjustments {
        adjustments.push(SafeZoneAdjustment {
            overlay_id: adj.overlay_id,
            old_x: adj.old_x,
            old_y: adj.old_y,
            new_x: adj.new_x,
            new_y: adj.new_y,
            reason: adj.reason,
        });
    }

    SafeZoneFixReport {
        is_vertical,
        checked_count,
        safe_zone_moved,
        collisions_resolved: col_rep.adjusted_count,
        adjustments,
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AutoMixBalanceReport {
    pub genre: String,
    pub before_score: u32,
    pub after_score: u32,
    pub vo_polished: usize,
    pub ducking_added: usize,
    pub bgm_adjusted: usize,
    pub sfx_tamed: usize,
    pub original_duck_set: bool,
    pub room_tone_set: bool,
    pub fixes_applied: Vec<String>,
}

/// Idempotently balances speech/BGM/SFX gain staging, voice polish, sidechain ducking,
/// native ambience attenuation under VO, and room tone so `audit_audio_mix_balance` reaches 100.
pub fn auto_balance_audio_mix(
    project: &mut TimelineProject,
    genre: DirectorGenre,
) -> Result<AutoMixBalanceReport, RenderError> {
    let before = crate::audit::audit_audio_mix_balance(project, None, Some(genre))?;
    let mut vo_polished = 0_usize;
    let mut ducking_added = 0_usize;
    let mut bgm_adjusted = 0_usize;
    let mut sfx_tamed = 0_usize;
    let mut original_duck_set = false;
    let mut room_tone_set = false;
    let mut fixes_applied = Vec::new();

    let voice_preset = match genre {
        DirectorGenre::PodcastClip => VoicePolishPreset::PodcastStudio,
        DirectorGenre::Documentary | DirectorGenre::ExploreVlog | DirectorGenre::Vlog => {
            VoicePolishPreset::BroadcastWarm
        }
        _ => VoicePolishPreset::BroadcastWarm,
    };
    for bed in &mut project.audio_beds {
        if bed.kind == AudioBedKind::Voiceover && !bed.voice_polish {
            bed.voice_polish = true;
            bed.voice_preset = voice_preset;
            vo_polished += 1;
        }
    }
    if vo_polished > 0 {
        fixes_applied.push(format!("enabled voice_polish on {vo_polished} VO bed(s)"));
    }

    if !project.bgm_track.is_empty() && (before.has_voiceover || before.has_unmuted_camera_audio) {
        let bgm_ids: Vec<String> = project.bgm_track.iter().map(|b| b.id.clone()).collect();
        for bgm_id in bgm_ids {
            let covered = project.ducking.iter().any(|d| {
                d.target_bgm_id.is_none() || d.target_bgm_id.as_deref() == Some(bgm_id.as_str())
            });
            if !covered
                && project
                    .add_ducking(DuckingParams {
                        target_bgm_id: Some(bgm_id.clone()),
                        sidechain_source: SidechainSource::MainDialogue,
                        threshold_db: -28.0,
                        ratio: 4.5,
                        attack_ms: 14.0,
                        release_ms: 260.0,
                        duck_depth_db: -11.0,
                    })
                    .is_ok()
            {
                ducking_added += 1;
            }
        }
        if ducking_added > 0 {
            fixes_applied.push(format!(
                "added sidechain ducking for {ducking_added} BGM track(s)"
            ));
        }

        let max_bgm_db = if before.has_voiceover {
            -16.5_f32
        } else {
            -15.0_f32
        };
        for bgm in &mut project.bgm_track {
            if bgm.volume_db > max_bgm_db {
                bgm.volume_db = max_bgm_db;
                bgm_adjusted += 1;
            }
        }
        if bgm_adjusted > 0 {
            fixes_applied.push(format!(
                "lowered {bgm_adjusted} hot BGM track(s) to <= {max_bgm_db:.1} dB"
            ));
        }
    }

    if before.has_voiceover && before.has_unmuted_camera_audio && !before.original_audio_ducked {
        project.original_duck_db = Some(-10.5);
        original_duck_set = true;
        fixes_applied.push("set original_duck_db=-10.5 dB under voiceover".to_string());
        if !project.subtitle_track.is_empty() {
            let _ = crate::social::duck_clip_ambience_for_voiceover(project, -10.0, 0.75);
        }
    }

    if before.has_voiceover && before.has_unmuted_camera_audio {
        let prev_duck = project.original_duck_db;
        if let Ok(amb) = crate::social::balance_live_ambience(project, -24.0)
            && (amb.clips_leveled > 0 || project.original_duck_db != prev_duck)
        {
            if project.original_duck_db != prev_duck {
                original_duck_set = true;
            }
            fixes_applied.push(format!(
                "balanced {} live ambience clip(s) (original_duck_db={:?})",
                amb.clips_leveled, amb.recommended_original_duck_db
            ));
        }
    }

    for sfx in &mut project.sfx_track {
        if sfx.volume_db > -6.0 {
            sfx.volume_db = -8.0;
            sfx_tamed += 1;
        }
    }
    if sfx_tamed > 0 {
        fixes_applied.push(format!("attenuated {sfx_tamed} hot SFX clip(s) to -8.0 dB"));
    }

    if project.room_tone_db.is_none()
        && (before.has_voiceover || before.has_unmuted_camera_audio)
        && !before.has_bgm
    {
        project.room_tone_db = Some(-46.0);
        room_tone_set = true;
        fixes_applied.push("added subtle room_tone_db=-46.0 dB".to_string());
    }

    if project.target_lufs.is_none() {
        let lufs = genre.default_target_lufs();
        project.target_lufs = Some(lufs);
        fixes_applied.push(format!("persisted genre target_lufs={lufs:.1} LUFS"));
    }

    let after = crate::audit::audit_audio_mix_balance(project, None, Some(genre))?;
    Ok(AutoMixBalanceReport {
        genre: genre.as_str().to_string(),
        before_score: before.mix_score_0_100,
        after_score: after.mix_score_0_100,
        vo_polished,
        ducking_added,
        bgm_adjusted,
        sfx_tamed,
        original_duck_set,
        room_tone_set,
        fixes_applied,
    })
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PublishReadinessReport {
    pub genre: Option<String>,
    pub grade: String,
    pub publish_ready: bool,
    pub overall_score_0_100: u32,
    pub gate_score_0_100: u32,
    pub pacing_score_0_100: u32,
    pub mix_score_0_100: u32,
    pub readability_score_0_100: u32,
    pub integrated_lufs: Option<f64>,
    pub true_peak_dbtp: Option<f64>,
    pub target_lufs: f64,
    pub blocking_issues: Vec<String>,
    pub recommendations: Vec<String>,
}

/// 4-pillar pre-publish readiness scorecard combining Quality Gate, Retention Pacing,
/// Audio Mix Balance (EBU R128), and Subtitle Readability/Safe-Zones into a single S/A/B/C grade.
pub fn audit_publish_readiness(
    project: &TimelineProject,
    rendered_video: Option<&Path>,
    genre: Option<DirectorGenre>,
) -> Result<PublishReadinessReport, RenderError> {
    let gate = evaluate_quality_gate(project, rendered_video, 0)?;
    let pacing = crate::audit::audit_retention_pacing(project, 4.5);
    let mix = crate::audit::audit_audio_mix_balance(project, rendered_video, genre)?;
    let rd_opt = if !project.subtitle_track.is_empty() {
        crate::audit::audit_subtitle_readability(project, 2).ok()
    } else {
        None
    };

    let readability_score = rd_opt
        .as_ref()
        .map(|rd| {
            let pen = rd.bright_count * 15
                + rd.high_glare_count * 10
                + rd.vertical_safe_zone_warnings.len() * 10;
            100_u32.saturating_sub(pen as u32)
        })
        .unwrap_or(100);

    let raw = (gate.score_0_100 * 35
        + pacing.retention_score_0_100 * 20
        + mix.mix_score_0_100 * 30
        + readability_score * 15)
        / 100;
    let min_pillar = gate
        .score_0_100
        .min(pacing.retention_score_0_100)
        .min(mix.mix_score_0_100)
        .min(readability_score);
    let overall_score_0_100 = raw.min(min_pillar.saturating_add(10));

    let grade = if overall_score_0_100 == 100 && min_pillar == 100 {
        "S"
    } else if overall_score_0_100 >= 90 {
        "A"
    } else if overall_score_0_100 >= 75 {
        "B"
    } else {
        "C"
    }
    .to_string();

    let publish_ready = gate.error_count == 0
        && gate.score_0_100 >= 95
        && pacing.retention_score_0_100 >= 90
        && mix.mix_score_0_100 >= 90
        && readability_score >= 90;

    let mut blocking_issues = Vec::new();
    let push_dedup = |dst: &mut Vec<String>, s: String| {
        if !s.is_empty() && !dst.contains(&s) {
            dst.push(s);
        }
    };
    for s in gate.blocking_errors {
        push_dedup(&mut blocking_issues, s);
    }
    for s in gate.warnings {
        push_dedup(&mut blocking_issues, s);
    }
    for s in mix.warnings {
        push_dedup(&mut blocking_issues, s);
    }
    if let Some(ref rd) = rd_opt {
        for s in &rd.vertical_safe_zone_warnings {
            push_dedup(&mut blocking_issues, s.clone());
        }
    }

    let mut recommendations = Vec::new();
    for s in gate.suggestions {
        push_dedup(&mut recommendations, s);
    }
    for s in mix.suggestions {
        push_dedup(&mut recommendations, s);
    }
    for s in pacing.hook_notes {
        if !pacing.hook_ready {
            push_dedup(&mut recommendations, s);
        }
    }

    Ok(PublishReadinessReport {
        genre: genre.map(|g| g.as_str().to_string()),
        grade,
        publish_ready,
        overall_score_0_100,
        gate_score_0_100: gate.score_0_100,
        pacing_score_0_100: pacing.retention_score_0_100,
        mix_score_0_100: mix.mix_score_0_100,
        readability_score_0_100: readability_score,
        integrated_lufs: mix.integrated_lufs,
        true_peak_dbtp: mix.true_peak_dbtp,
        target_lufs: mix.target_lufs,
        blocking_issues,
        recommendations,
    })
}
