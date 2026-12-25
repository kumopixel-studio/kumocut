use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::ffmpeg::{
    RenderError, ensure_ffmpeg, escape_ffmpeg_filter_path, find_default_font, run_command,
};
use crate::probe::probe_media;

#[derive(Debug, Clone)]
pub struct ContactSheetOptions {
    pub start_sec: f64,
    pub end_sec: Option<f64>,
    pub cols: u32,
    pub rows: u32,
    pub tile_width: u32,
    pub show_timestamps: bool,
}

impl Default for ContactSheetOptions {
    fn default() -> Self {
        Self {
            start_sec: 0.0,
            end_sec: None,
            cols: 4,
            rows: 3,
            tile_width: 320,
            show_timestamps: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ContactSheetResult {
    pub output_path: String,
    pub cols: u32,
    pub rows: u32,
    pub frame_count: u32,
    pub frame_timestamps_sec: Vec<f64>,
}

pub fn generate_contact_sheet(
    video_path: &Path,
    output_path: &Path,
    opts: &ContactSheetOptions,
) -> Result<ContactSheetResult, RenderError> {
    ensure_ffmpeg()?;
    let info = probe_media(video_path)?;
    let cols = opts.cols.max(1);
    let rows = opts.rows.max(1);
    let tile_width = opts.tile_width.max(64);
    let frame_count = cols * rows;

    let total_dur = info.duration_sec.max(0.05);
    let start_sec = opts.start_sec.clamp(0.0, (total_dur - 0.05).max(0.0));
    let end_sec = opts
        .end_sec
        .unwrap_or(total_dur)
        .clamp(start_sec + 0.05, total_dur);
    let span = (end_sec - start_sec).max(0.05);

    let sample_fps = frame_count as f64 / span;
    let step = span / frame_count as f64;
    let frame_timestamps_sec: Vec<f64> = (0..frame_count)
        .map(|i| ((start_sec + (i as f64 + 0.5) * step).min(end_sec) * 100.0).round() / 100.0)
        .collect();

    if let Some(parent) = output_path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }

    let mut vf_parts = vec![
        format!("fps={sample_fps:.6}"),
        format!("scale={tile_width}:-2"),
    ];

    if opts.show_timestamps
        && let Some(font) = find_default_font()
    {
        let escaped_font = escape_ffmpeg_filter_path(&font);
        vf_parts.push(format!(
            "drawtext=fontfile='{escaped_font}':text='%{{pts\\:hms}}':x=8:y=8:fontsize=18:fontcolor=white:box=1:boxcolor=black@0.65:boxborderw=4"
        ));
    }
    vf_parts.push(format!("tile={cols}x{rows}"));
    let vf = vf_parts.join(",");

    let args = vec![
        "-ss".to_string(),
        format!("{start_sec:.3}"),
        "-t".to_string(),
        format!("{span:.3}"),
        "-i".to_string(),
        video_path.to_string_lossy().to_string(),
        "-vf".to_string(),
        vf,
        "-frames:v".to_string(),
        "1".to_string(),
        "-q:v".to_string(),
        "3".to_string(),
        "-y".to_string(),
        output_path.to_string_lossy().to_string(),
    ];
    run_command("ffmpeg", &args)?;

    Ok(ContactSheetResult {
        output_path: output_path.to_string_lossy().to_string(),
        cols,
        rows,
        frame_count,
        frame_timestamps_sec,
    })
}
