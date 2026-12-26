use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use kumocut_timeline::{
    CinemaLook, CinemaStyleConfig, ClipMotion, DocuEditMode, IssueSeverity, LutConfig,
    SubtitleAnimation, SubtitleStyle, TimelineProject, TransitionKind, VectorOverlayKind,
    normalize_subtitles, validate_project,
};

use crate::audit::{audit_cut_continuity, probe_clip_color_stats};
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
    let norm = normalize_subtitles(project, 0.02, 0.0);
    fixed += norm.out_of_bounds_clamped;
    fixed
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
        let x = if opts.badge_corner.eq_ignore_ascii_case("top-left") {
            0.16
        } else {
            0.84
        };
        let end_t = (total_dur - 0.5).max(1.0);
        if project
            .add_vector_overlay(
                0.5,
                end_t,
                x,
                0.08,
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
