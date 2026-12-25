use std::fs;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use tempfile::TempDir;

use kumocut_timeline::{EffectKind, FitMode, TimelineProject, generate_ass};

use crate::ffmpeg::{RenderError, ensure_ffmpeg, escape_ffmpeg_filter_path, run_command};
use crate::probe::probe_media;

#[derive(Debug, Clone)]
pub struct RenderOptions {
    pub output_path: PathBuf,
    pub crf: u8,
    pub preset: String,
    pub font_name: Option<String>,
}

impl RenderOptions {
    pub fn new(output_path: impl Into<PathBuf>) -> Self {
        Self {
            output_path: output_path.into(),
            crf: 20,
            preset: "veryfast".to_string(),
            font_name: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RenderResult {
    pub output_path: String,
    pub duration_sec: f64,
    pub video_clips_rendered: usize,
    pub sfx_clips_rendered: usize,
    pub bgm_clips_rendered: usize,
    pub subtitles_rendered: usize,
    pub ffmpeg_args: Vec<String>,
}

pub fn render_project(
    project: &TimelineProject,
    opts: &RenderOptions,
) -> Result<RenderResult, RenderError> {
    ensure_ffmpeg()?;
    if project.video_track.is_empty() {
        return Err(RenderError::Timeline(
            "cannot render project with an empty video_track".to_string(),
        ));
    }

    let total_dur = project.total_duration_sec();
    if total_dur <= 0.0 {
        return Err(RenderError::Timeline(
            "project total duration must be positive".to_string(),
        ));
    }

    let w = project.canvas.width;
    let h = project.canvas.height;
    let fps = project.canvas.fps;

    let mut args: Vec<String> = Vec::new();
    let mut filter_parts: Vec<String> = Vec::new();
    let mut next_input_idx = 0_usize;

    // 1. Add video clip inputs & probe audio presence
    let mut clip_has_audio = Vec::with_capacity(project.video_track.len());
    let mut clip_input_indices = Vec::with_capacity(project.video_track.len());
    for clip in &project.video_track {
        let info = probe_media(std::path::Path::new(&clip.source))?;
        clip_has_audio.push(info.has_audio);
        clip_input_indices.push(next_input_idx);
        args.push("-i".to_string());
        args.push(clip.source.clone());
        next_input_idx += 1;
    }

    // 2. Add SFX inputs
    let mut sfx_input_indices = Vec::with_capacity(project.sfx_track.len());
    for sfx in &project.sfx_track {
        if !std::path::Path::new(&sfx.source).exists() {
            return Err(RenderError::Probe(format!(
                "SFX file does not exist: {}",
                sfx.source
            )));
        }
        sfx_input_indices.push(next_input_idx);
        args.push("-i".to_string());
        args.push(sfx.source.clone());
        next_input_idx += 1;
    }

    // 3. Add BGM inputs
    let mut bgm_input_indices = Vec::with_capacity(project.bgm_track.len());
    for bgm in &project.bgm_track {
        if !std::path::Path::new(&bgm.source).exists() {
            return Err(RenderError::Probe(format!(
                "BGM file does not exist: {}",
                bgm.source
            )));
        }
        bgm_input_indices.push(next_input_idx);
        if bgm.loop_audio {
            args.push("-stream_loop".to_string());
            args.push("-1".to_string());
        }
        args.push("-i".to_string());
        args.push(bgm.source.clone());
        next_input_idx += 1;
    }

    // 4. Video clip trim + scale + concat
    let mut v_labels = Vec::with_capacity(project.video_track.len());
    let mut a_labels = Vec::with_capacity(project.video_track.len());
    for (i, clip) in project.video_track.iter().enumerate() {
        let idx = clip_input_indices[i];
        let v_lbl = format!("v{i}");
        let scale_chain = match clip.fit_mode {
            FitMode::Cover => {
                format!("scale={w}:{h}:force_original_aspect_ratio=increase,crop={w}:{h}")
            }
            FitMode::Contain => format!(
                "scale={w}:{h}:force_original_aspect_ratio=decrease,pad={w}:{h}:(ow-iw)/2:(oh-ih)/2:color=black"
            ),
        };
        filter_parts.push(format!(
            "[{idx}:v]trim=start={:.4}:end={:.4},setpts=PTS-STARTPTS,{scale_chain},setsar=1,fps={fps:.4},format=yuv420p[{v_lbl}]",
            clip.in_sec, clip.out_sec
        ));
        v_labels.push(format!("[{v_lbl}]"));

        let a_lbl = format!("a{i}");
        if clip_has_audio[i] && !clip.mute {
            filter_parts.push(format!(
                "[{idx}:a]atrim=start={:.4}:end={:.4},asetpts=PTS-STARTPTS,volume={:.4},aformat=sample_rates=48000:channel_layouts=stereo[{a_lbl}]",
                clip.in_sec, clip.out_sec, clip.volume
            ));
        } else {
            filter_parts.push(format!(
                "anullsrc=r=48000:cl=stereo,atrim=duration={:.4},asetpts=PTS-STARTPTS[{a_lbl}]",
                clip.duration_sec()
            ));
        }
        a_labels.push(format!("[{a_lbl}]"));
    }

    let n = project.video_track.len();
    filter_parts.push(format!("{}concat=n={n}:v=1:a=0[vbase]", v_labels.join("")));
    filter_parts.push(format!("{}concat=n={n}:v=0:a=1[amain]", a_labels.join("")));

    // 5. Video effects chain
    let mut v_cur = "vbase".to_string();
    for (i, fx) in project.effects.iter().enumerate() {
        let next_lbl = format!("vfx{i}");
        match fx.kind {
            EffectKind::Shake {
                duration_sec,
                intensity,
            } => {
                let start = fx.start_sec;
                let end = fx.start_sec + duration_sec;
                let amp = intensity.max(1.0);
                filter_parts.push(format!(
                    "[{v_cur}]crop=w=iw*0.94:h=ih*0.94:x='(iw-ow)/2+if(between(t\\,{start:.4}\\,{end:.4})\\,sin(t*90)*{amp:.2}\\,0)':y='(ih-oh)/2+if(between(t\\,{start:.4}\\,{end:.4})\\,cos(t*110)*{amp:.2}\\,0)',scale={w}:{h}[{next_lbl}]"
                ));
            }
            EffectKind::FlashWhite {
                duration_sec,
                opacity,
            } => {
                let start = fx.start_sec;
                let end = fx.start_sec + duration_sec;
                let aa = opacity.clamp(0.05, 1.0);
                let flash_lbl = format!("flash{i}");
                filter_parts.push(format!(
                    "color=c=white:s={w}x{h}:r={fps:.4}:d={duration_sec:.4},format=rgba,fade=t=out:st=0:d={duration_sec:.4}:alpha=1,colorchannelmixer=aa={aa:.3},setpts=PTS+{start:.4}/TB[{flash_lbl}]"
                ));
                filter_parts.push(format!(
                    "[{v_cur}][{flash_lbl}]overlay=eof_action=pass:shortest=0:enable='between(t\\,{start:.4}\\,{end:.4})'[{next_lbl}]"
                ));
            }
            EffectKind::FadeIn { duration_sec } => {
                filter_parts.push(format!(
                    "[{v_cur}]fade=t=in:st={:.4}:d={duration_sec:.4}[{next_lbl}]",
                    fx.start_sec
                ));
            }
            EffectKind::FadeOut { duration_sec } => {
                filter_parts.push(format!(
                    "[{v_cur}]fade=t=out:st={:.4}:d={duration_sec:.4}[{next_lbl}]",
                    fx.start_sec
                ));
            }
        }
        v_cur = next_lbl;
    }

    // 6. Optional 3D LUT
    if let Some(lut) = &project.lut {
        let lut_path = std::path::Path::new(&lut.path);
        if !lut_path.exists() {
            return Err(RenderError::Probe(format!(
                "LUT file does not exist: {}",
                lut.path
            )));
        }
        let escaped_lut = escape_ffmpeg_filter_path(lut_path);
        let next_lbl = "vlut".to_string();
        filter_parts.push(format!("[{v_cur}]lut3d=file='{escaped_lut}'[{next_lbl}]"));
        v_cur = next_lbl;
    }

    // 7. Optional ASS subtitles (tempdir lives until FFmpeg finishes)
    let _temp_dir: Option<TempDir>;
    if !project.subtitle_track.is_empty() {
        let td = TempDir::new()?;
        let ass_path = td.path().join("subtitles.ass");
        let ass_text = generate_ass(project, opts.font_name.as_deref());
        fs::write(&ass_path, ass_text)?;
        let escaped_ass = escape_ffmpeg_filter_path(&ass_path);
        let next_lbl = "vsub".to_string();
        filter_parts.push(format!("[{v_cur}]ass='{escaped_ass}'[{next_lbl}]"));
        v_cur = next_lbl;
        _temp_dir = Some(td);
    } else {
        _temp_dir = None;
    }

    // 8. SFX tracks with hit_point_sec alignment
    let mut mix_inputs = vec!["[amain]".to_string()];
    for (i, sfx) in project.sfx_track.iter().enumerate() {
        let idx = sfx_input_indices[i];
        let (eff_start_sec, eff_trim_start_sec) = sfx.effective_placement();
        let delay_ms = (eff_start_sec * 1000.0).round() as u64;
        let lbl = format!("sfx{i}");

        let trim_expr = match sfx.duration_sec {
            Some(dur) => format!("atrim=start={eff_trim_start_sec:.4}:duration={dur:.4}"),
            None => format!("atrim=start={eff_trim_start_sec:.4}"),
        };
        filter_parts.push(format!(
            "[{idx}:a]{trim_expr},asetpts=PTS-STARTPTS,volume={:.2}dB,aformat=sample_rates=48000:channel_layouts=stereo,adelay={delay_ms}:all=1[{lbl}]",
            sfx.volume_db
        ));
        mix_inputs.push(format!("[{lbl}]"));
    }

    // 9. BGM tracks
    for (i, bgm) in project.bgm_track.iter().enumerate() {
        let idx = bgm_input_indices[i];
        let start = bgm.start_sec.clamp(0.0, total_dur);
        let end = bgm
            .end_sec
            .unwrap_or(total_dur)
            .clamp(start + 0.01, total_dur);
        let span = (end - start).max(0.05);
        let delay_ms = (start * 1000.0).round() as u64;
        let lbl = format!("bgm{i}");

        let mut chain = vec![
            format!("atrim=start=0:duration={span:.4}"),
            "asetpts=PTS-STARTPTS".to_string(),
        ];
        if bgm.fade_in_sec > 0.0 {
            chain.push(format!(
                "afade=t=in:st=0:d={:.4}",
                bgm.fade_in_sec.min(span)
            ));
        }
        if bgm.fade_out_sec > 0.0 {
            let fade_d = bgm.fade_out_sec.min(span);
            let fade_st = (span - fade_d).max(0.0);
            chain.push(format!("afade=t=out:st={fade_st:.4}:d={fade_d:.4}"));
        }
        chain.push(format!("volume={:.2}dB", bgm.volume_db));
        chain.push("aformat=sample_rates=48000:channel_layouts=stereo".to_string());
        chain.push(format!("adelay={delay_ms}:all=1"));

        filter_parts.push(format!("[{idx}:a]{}[{lbl}]", chain.join(",")));
        mix_inputs.push(format!("[{lbl}]"));
    }

    // 10. Final audio mix + limiter
    if mix_inputs.len() == 1 {
        filter_parts.push(format!(
            "[amain]atrim=0:{total_dur:.4},alimiter=limit=0.95[aout]"
        ));
    } else {
        filter_parts.push(format!(
            "{}amix=inputs={}:duration=first:dropout_transition=0:normalize=0,atrim=0:{total_dur:.4},alimiter=limit=0.95[aout]",
            mix_inputs.join(""),
            mix_inputs.len()
        ));
    }

    let filter_complex = filter_parts.join(";");
    if let Some(parent) = opts.output_path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }

    args.extend([
        "-filter_complex".to_string(),
        filter_complex,
        "-map".to_string(),
        format!("[{v_cur}]"),
        "-map".to_string(),
        "[aout]".to_string(),
        "-c:v".to_string(),
        "libx264".to_string(),
        "-preset".to_string(),
        opts.preset.clone(),
        "-crf".to_string(),
        opts.crf.to_string(),
        "-pix_fmt".to_string(),
        "yuv420p".to_string(),
        "-c:a".to_string(),
        "aac".to_string(),
        "-b:a".to_string(),
        "192k".to_string(),
        "-movflags".to_string(),
        "+faststart".to_string(),
        "-y".to_string(),
        opts.output_path.to_string_lossy().to_string(),
    ]);

    run_command("ffmpeg", &args)?;

    Ok(RenderResult {
        output_path: opts.output_path.to_string_lossy().to_string(),
        duration_sec: total_dur,
        video_clips_rendered: project.video_track.len(),
        sfx_clips_rendered: project.sfx_track.len(),
        bgm_clips_rendered: project.bgm_track.len(),
        subtitles_rendered: project.subtitle_track.len(),
        ffmpeg_args: args,
    })
}
