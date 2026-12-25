use std::path::{Path, PathBuf};

use anyhow::Result;
use clap::{Parser, Subcommand, ValueEnum};
use serde_json::json;

use kumocut_assets::{
    AssetCatalog, AssetQuery, AssetTier, AssetType, LicenseKind, analyze_wav,
    synthesize_starter_sfx,
};
use kumocut_mcp::run_stdio_server;
use kumocut_render::{
    ContactSheetOptions, RenderOptions, audit_audio, generate_contact_sheet, probe_media,
    render_project,
};
use kumocut_timeline::{
    EffectKind, FitMode, LutConfig, ProjectPreset, SubtitlePosition, SubtitleStyle,
    TimelineProject, load_project, push_undo_snapshot, redo, save_project, undo, validate_project,
};

#[derive(Debug, Parser)]
#[command(
    name = "kumocut",
    version,
    about = "AI-Native video editor written in Rust — CLI, MCP, declarative timeline, and CC0 asset hub."
)]
struct Cli {
    /// Emit structured JSON output for AI agents and scripts.
    #[arg(long, global = true)]
    json: bool,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum CliPreset {
    #[value(name = "short-drama-9x16")]
    ShortDrama9x16,
    #[value(name = "landscape-16x9")]
    Landscape16x9,
    #[value(name = "square-1x1")]
    Square1x1,
}

impl From<CliPreset> for ProjectPreset {
    fn from(v: CliPreset) -> Self {
        match v {
            CliPreset::ShortDrama9x16 => Self::ShortDrama9x16,
            CliPreset::Landscape16x9 => Self::Landscape16x9,
            CliPreset::Square1x1 => Self::Square1x1,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum CliFitMode {
    Cover,
    Contain,
}

impl From<CliFitMode> for FitMode {
    fn from(v: CliFitMode) -> Self {
        match v {
            CliFitMode::Cover => Self::Cover,
            CliFitMode::Contain => Self::Contain,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum CliSubtitleStyle {
    Default,
    Punch,
    TitleCard,
}

impl From<CliSubtitleStyle> for SubtitleStyle {
    fn from(v: CliSubtitleStyle) -> Self {
        match v {
            CliSubtitleStyle::Default => Self::Default,
            CliSubtitleStyle::Punch => Self::Punch,
            CliSubtitleStyle::TitleCard => Self::TitleCard,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum CliSubtitlePosition {
    Bottom,
    Center,
    Top,
}

impl From<CliSubtitlePosition> for SubtitlePosition {
    fn from(v: CliSubtitlePosition) -> Self {
        match v {
            CliSubtitlePosition::Bottom => Self::Bottom,
            CliSubtitlePosition::Center => Self::Center,
            CliSubtitlePosition::Top => Self::Top,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum CliEffectKind {
    FlashWhite,
    Shake,
    FadeIn,
    FadeOut,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum CliLicense {
    Cc0,
    Mit,
    Apache2,
    Ofl,
    ProprietaryRf,
    ProprietaryNoAiTrain,
    Unknown,
}

impl From<CliLicense> for LicenseKind {
    fn from(v: CliLicense) -> Self {
        match v {
            CliLicense::Cc0 => Self::Cc0,
            CliLicense::Mit => Self::Mit,
            CliLicense::Apache2 => Self::Apache2,
            CliLicense::Ofl => Self::Ofl,
            CliLicense::ProprietaryRf => Self::ProprietaryRf,
            CliLicense::ProprietaryNoAiTrain => Self::ProprietaryNoAiTrain,
            CliLicense::Unknown => Self::Unknown,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum CliTier {
    Core,
    Archive,
}

impl From<CliTier> for AssetTier {
    fn from(v: CliTier) -> Self {
        match v {
            CliTier::Core => Self::Core,
            CliTier::Archive => Self::Archive,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum CliAssetType {
    Sfx,
    Bgm,
    Lut,
    Overlay,
    Font,
    Other,
}

impl From<CliAssetType> for AssetType {
    fn from(v: CliAssetType) -> Self {
        match v {
            CliAssetType::Sfx => Self::Sfx,
            CliAssetType::Bgm => Self::Bgm,
            CliAssetType::Lut => Self::Lut,
            CliAssetType::Overlay => Self::Overlay,
            CliAssetType::Font => Self::Font,
            CliAssetType::Other => Self::Other,
        }
    }
}

#[derive(Debug, Subcommand)]
enum Commands {
    /// Initialize a new declarative timeline project JSON file.
    Init {
        project: PathBuf,
        #[arg(long, default_value = "untitled")]
        name: String,
        #[arg(long, value_enum, default_value_t = CliPreset::ShortDrama9x16)]
        preset: CliPreset,
    },
    /// Inspect a timeline project and show validation diagnostics.
    Inspect { project: PathBuf },
    /// Probe media file properties via ffprobe.
    Probe { media: PathBuf },
    /// Timeline editing operations.
    Timeline {
        #[command(subcommand)]
        action: TimelineCommands,
    },
    /// License-aware asset analysis, starter DSP synthesis, and catalog search.
    Asset {
        #[command(subcommand)]
        action: AssetCommands,
    },
    /// Preview utilities for low-token AI visual verification.
    Preview {
        #[command(subcommand)]
        action: PreviewCommands,
    },
    /// Audio quality & silence diagnostics.
    Audit {
        #[command(subcommand)]
        action: AuditCommands,
    },
    /// Render a timeline project into an MP4 video via FFmpeg.
    Render {
        project: PathBuf,
        #[arg(long)]
        out: PathBuf,
        #[arg(long, default_value_t = 20)]
        crf: u8,
        #[arg(long, default_value = "veryfast")]
        preset: String,
        #[arg(long)]
        font_name: Option<String>,
    },
    /// Start the MCP JSON-RPC 2.0 server over stdio.
    Mcp,
}

#[derive(Debug, Subcommand)]
enum TimelineCommands {
    AddClip {
        project: PathBuf,
        #[arg(long)]
        source: String,
        #[arg(long = "in")]
        in_sec: f64,
        #[arg(long = "out")]
        out_sec: f64,
        #[arg(long, default_value_t = 1.0)]
        volume: f32,
        #[arg(long)]
        mute: bool,
        #[arg(long, value_enum, default_value_t = CliFitMode::Cover)]
        fit_mode: CliFitMode,
    },
    Split {
        project: PathBuf,
        #[arg(long)]
        id: String,
        #[arg(long)]
        offset: f64,
    },
    AddSfx {
        project: PathBuf,
        #[arg(long)]
        source: String,
        #[arg(long)]
        at: f64,
        #[arg(long, default_value_t = 0.0)]
        hit_point: f64,
        #[arg(long, default_value_t = 0.0)]
        trim_start: f64,
        #[arg(long)]
        duration: Option<f64>,
        #[arg(long, default_value_t = -6.0)]
        volume_db: f32,
        #[arg(long)]
        asset_id: Option<String>,
    },
    AddBgm {
        project: PathBuf,
        #[arg(long)]
        source: String,
        #[arg(long, default_value_t = 0.0)]
        start: f64,
        #[arg(long)]
        end: Option<f64>,
        #[arg(long, default_value_t = -18.0)]
        volume_db: f32,
        #[arg(long, default_value_t = true)]
        loop_audio: bool,
        #[arg(long, default_value_t = 0.3)]
        fade_in: f64,
        #[arg(long, default_value_t = 0.5)]
        fade_out: f64,
        #[arg(long)]
        asset_id: Option<String>,
    },
    AddSubtitle {
        project: PathBuf,
        #[arg(long)]
        start: f64,
        #[arg(long)]
        end: f64,
        #[arg(long)]
        text: String,
        #[arg(long, value_enum, default_value_t = CliSubtitleStyle::Default)]
        style: CliSubtitleStyle,
        #[arg(long, value_enum, default_value_t = CliSubtitlePosition::Bottom)]
        position: CliSubtitlePosition,
    },
    AddFx {
        project: PathBuf,
        #[arg(long, value_enum)]
        kind: CliEffectKind,
        #[arg(long)]
        start: f64,
        #[arg(long)]
        duration: f64,
        #[arg(long, default_value_t = 0.85)]
        opacity: f32,
        #[arg(long, default_value_t = 12.0)]
        intensity: f32,
    },
    SetLut {
        project: PathBuf,
        #[arg(long)]
        path: Option<String>,
        #[arg(long, default_value_t = 1.0)]
        intensity: f32,
    },
    Remove {
        project: PathBuf,
        #[arg(long)]
        id: String,
    },
    Undo {
        project: PathBuf,
    },
    Redo {
        project: PathBuf,
    },
    Validate {
        project: PathBuf,
    },
}

#[derive(Debug, Subcommand)]
enum AssetCommands {
    /// Synthesize 4 original CC0 starter SFX WAV files (whoosh, slap, sub boom, ui ping).
    SynthStarter { dir: PathBuf },
    /// Analyze a WAV file (peak/RMS dBFS, silence trim bounds, hit_point_sec).
    Analyze { wav: PathBuf },
    /// Import a local directory into a JSON asset catalog (supports pack.toml manifests).
    Import {
        dir: PathBuf,
        #[arg(long)]
        catalog: PathBuf,
        #[arg(long)]
        pack_id: String,
        #[arg(long, value_enum)]
        license: CliLicense,
        #[arg(long, value_enum, default_value_t = CliTier::Archive)]
        tier: CliTier,
    },
    /// Search an asset catalog with optional license compliance filters.
    Search {
        #[arg(long)]
        catalog: PathBuf,
        #[arg(long)]
        query: Option<String>,
        #[arg(long, value_enum)]
        asset_type: Option<CliAssetType>,
        #[arg(long, value_enum)]
        tier: Option<CliTier>,
        #[arg(long)]
        redistribute_only: bool,
        #[arg(long)]
        ai_train_only: bool,
        #[arg(long)]
        max_duration: Option<f64>,
        #[arg(long, default_value_t = 25)]
        limit: usize,
    },
}

#[derive(Debug, Subcommand)]
enum PreviewCommands {
    /// Generate a timestamped frame grid image for low-token visual review.
    ContactSheet {
        media: PathBuf,
        #[arg(long)]
        out: PathBuf,
        #[arg(long, default_value_t = 0.0)]
        start: f64,
        #[arg(long)]
        end: Option<f64>,
        #[arg(long, default_value_t = 4)]
        cols: u32,
        #[arg(long, default_value_t = 3)]
        rows: u32,
        #[arg(long, default_value_t = 320)]
        width: u32,
        #[arg(long)]
        no_timestamps: bool,
    },
}

#[derive(Debug, Subcommand)]
enum AuditCommands {
    /// Measure volume stats and silent spans on a media file.
    Audio {
        media: PathBuf,
        #[arg(long, default_value_t = -40.0)]
        silence_db: f64,
        #[arg(long, default_value_t = 0.8)]
        min_silence: f64,
    },
}

fn emit<T: serde::Serialize>(json_mode: bool, value: &T, human: &str) -> Result<()> {
    if json_mode {
        println!("{}", serde_json::to_string_pretty(value)?);
    } else {
        println!("{human}");
    }
    Ok(())
}

fn mutate_and_save<F, R>(path: &Path, f: F) -> Result<(R, TimelineProject)>
where
    F: FnOnce(&mut TimelineProject) -> Result<R>,
{
    let mut project = load_project(path)?;
    let before = project.clone();
    let out = f(&mut project)?;
    push_undo_snapshot(path, &before)?;
    save_project(path, &project)?;
    Ok((out, project))
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let json_mode = cli.json;

    match cli.command {
        Commands::Init {
            project,
            name,
            preset,
        } => {
            let p = TimelineProject::new_with_preset(name, preset.into());
            save_project(&project, &p)?;
            let insp = p.inspect();
            let msg = format!(
                "Initialized '{}' ({}x{} @ {}fps) at {}",
                insp.name,
                insp.width,
                insp.height,
                insp.fps,
                project.display()
            );
            emit(json_mode, &insp, &msg)?;
        }
        Commands::Inspect { project } => {
            let p = load_project(&project)?;
            let insp = p.inspect();
            let msg = format!(
                "{} | {}x{} @ {}fps | {:.2}s | clips={} sfx={} bgm={} subs={} fx={} issues={}",
                insp.name,
                insp.width,
                insp.height,
                insp.fps,
                insp.total_duration_sec,
                insp.video_clip_count,
                insp.sfx_count,
                insp.bgm_count,
                insp.subtitle_count,
                insp.effect_count,
                insp.issues.len()
            );
            emit(json_mode, &insp, &msg)?;
        }
        Commands::Probe { media } => {
            let info = probe_media(&media)?;
            let msg = format!(
                "{} | format={} | {:.2}s | {:?}x{:?} @ {:?}fps | audio={}",
                info.path,
                info.format_name,
                info.duration_sec,
                info.width,
                info.height,
                info.fps,
                info.has_audio
            );
            emit(json_mode, &info, &msg)?;
        }
        Commands::Timeline { action } => match action {
            TimelineCommands::AddClip {
                project,
                source,
                in_sec,
                out_sec,
                volume,
                mute,
                fit_mode,
            } => {
                let (id, p) = mutate_and_save(&project, |p| {
                    Ok(p.add_video_clip(source, in_sec, out_sec, volume, mute, fit_mode.into())?)
                })?;
                let payload = json!({ "added_id": id, "timeline": p.inspect() });
                emit(json_mode, &payload, &format!("Added video clip {id}"))?;
            }
            TimelineCommands::Split {
                project,
                id,
                offset,
            } => {
                let ((left, right), p) =
                    mutate_and_save(&project, |p| Ok(p.split_video_clip(&id, offset)?))?;
                let payload =
                    json!({ "left_id": left, "right_id": right, "timeline": p.inspect() });
                emit(
                    json_mode,
                    &payload,
                    &format!("Split into {left} and {right}"),
                )?;
            }
            TimelineCommands::AddSfx {
                project,
                source,
                at,
                hit_point,
                trim_start,
                duration,
                volume_db,
                asset_id,
            } => {
                let (id, p) = mutate_and_save(&project, |p| {
                    Ok(p.add_sfx(
                        source, at, hit_point, trim_start, duration, volume_db, asset_id,
                    )?)
                })?;
                let payload = json!({ "added_id": id, "timeline": p.inspect() });
                emit(json_mode, &payload, &format!("Added SFX {id} at {at:.2}s"))?;
            }
            TimelineCommands::AddBgm {
                project,
                source,
                start,
                end,
                volume_db,
                loop_audio,
                fade_in,
                fade_out,
                asset_id,
            } => {
                let (id, p) = mutate_and_save(&project, |p| {
                    Ok(p.add_bgm(
                        source, start, end, volume_db, loop_audio, fade_in, fade_out, asset_id,
                    )?)
                })?;
                let payload = json!({ "added_id": id, "timeline": p.inspect() });
                emit(json_mode, &payload, &format!("Added BGM {id}"))?;
            }
            TimelineCommands::AddSubtitle {
                project,
                start,
                end,
                text,
                style,
                position,
            } => {
                let (id, p) = mutate_and_save(&project, |p| {
                    Ok(p.add_subtitle(start, end, text, style.into(), position.into())?)
                })?;
                let payload = json!({ "added_id": id, "timeline": p.inspect() });
                emit(json_mode, &payload, &format!("Added subtitle {id}"))?;
            }
            TimelineCommands::AddFx {
                project,
                kind,
                start,
                duration,
                opacity,
                intensity,
            } => {
                let eff = match kind {
                    CliEffectKind::FlashWhite => EffectKind::FlashWhite {
                        duration_sec: duration,
                        opacity,
                    },
                    CliEffectKind::Shake => EffectKind::Shake {
                        duration_sec: duration,
                        intensity,
                    },
                    CliEffectKind::FadeIn => EffectKind::FadeIn {
                        duration_sec: duration,
                    },
                    CliEffectKind::FadeOut => EffectKind::FadeOut {
                        duration_sec: duration,
                    },
                };
                let (id, p) = mutate_and_save(&project, |p| Ok(p.add_effect(eff, start)?))?;
                let payload = json!({ "added_id": id, "timeline": p.inspect() });
                emit(json_mode, &payload, &format!("Added effect {id}"))?;
            }
            TimelineCommands::SetLut {
                project,
                path,
                intensity,
            } => {
                let cfg = path.map(|lut_path| LutConfig {
                    path: lut_path,
                    intensity,
                });
                let (_, p) = mutate_and_save(&project, |p| Ok(p.set_lut(cfg)?))?;
                let payload = json!({ "timeline": p.inspect() });
                emit(json_mode, &payload, "Updated LUT configuration")?;
            }
            TimelineCommands::Remove { project, id } => {
                let (removed, p) = mutate_and_save(&project, |p| Ok(p.remove_by_id(&id)?))?;
                let payload = json!({ "removed": removed, "timeline": p.inspect() });
                emit(
                    json_mode,
                    &payload,
                    &if removed {
                        format!("Removed {id}")
                    } else {
                        format!("Item {id} not found")
                    },
                )?;
            }
            TimelineCommands::Undo { project } => {
                let p = undo(&project)?;
                let insp = p.inspect();
                emit(json_mode, &insp, "Undid last timeline mutation")?;
            }
            TimelineCommands::Redo { project } => {
                let p = redo(&project)?;
                let insp = p.inspect();
                emit(json_mode, &insp, "Redid timeline mutation")?;
            }
            TimelineCommands::Validate { project } => {
                let p = load_project(&project)?;
                let issues = validate_project(&p);
                let msg = if issues.is_empty() {
                    "No issues found".to_string()
                } else {
                    format!("Found {} issue(s)", issues.len())
                };
                emit(json_mode, &issues, &msg)?;
            }
        },
        Commands::Asset { action } => match action {
            AssetCommands::SynthStarter { dir } => {
                let files = synthesize_starter_sfx(&dir)?;
                let paths: Vec<String> = files
                    .iter()
                    .map(|p| p.to_string_lossy().to_string())
                    .collect();
                let payload = json!({ "created": paths });
                emit(
                    json_mode,
                    &payload,
                    &format!("Synthesized {} starter CC0 SFX files", paths.len()),
                )?;
            }
            AssetCommands::Analyze { wav } => {
                let a = analyze_wav(&wav)?;
                let msg = format!(
                    "{} | dur={:.3}s peak={:.1}dBFS rms={:.1}dBFS trim=[{:.3},{:.3}] hit={:.3}s",
                    wav.display(),
                    a.duration_sec,
                    a.peak_dbfs,
                    a.rms_dbfs,
                    a.trim_start_sec,
                    a.trim_end_sec,
                    a.hit_point_sec
                );
                emit(json_mode, &a, &msg)?;
            }
            AssetCommands::Import {
                dir,
                catalog,
                pack_id,
                license,
                tier,
            } => {
                let mut cat = AssetCatalog::load(&catalog)?;
                let count = cat.import_directory(&dir, &pack_id, license.into(), tier.into())?;
                cat.save(&catalog)?;
                let payload = json!({
                    "imported": count,
                    "total_entries": cat.entries.len(),
                    "catalog": catalog.to_string_lossy()
                });
                emit(
                    json_mode,
                    &payload,
                    &format!("Imported {count} asset(s) into {}", catalog.display()),
                )?;
            }
            AssetCommands::Search {
                catalog,
                query,
                asset_type,
                tier,
                redistribute_only,
                ai_train_only,
                max_duration,
                limit,
            } => {
                let cat = AssetCatalog::load(&catalog)?;
                let matches = cat.search(&AssetQuery {
                    query,
                    asset_type: asset_type.map(Into::into),
                    tier: tier.map(Into::into),
                    redistribute_only,
                    ai_train_only,
                    max_duration_sec: max_duration,
                    limit,
                });
                emit(
                    json_mode,
                    &matches,
                    &format!("Matched {} asset(s)", matches.len()),
                )?;
            }
        },
        Commands::Preview { action } => match action {
            PreviewCommands::ContactSheet {
                media,
                out,
                start,
                end,
                cols,
                rows,
                width,
                no_timestamps,
            } => {
                let res = generate_contact_sheet(
                    &media,
                    &out,
                    &ContactSheetOptions {
                        start_sec: start,
                        end_sec: end,
                        cols,
                        rows,
                        tile_width: width,
                        show_timestamps: !no_timestamps,
                    },
                )?;
                emit(
                    json_mode,
                    &res,
                    &format!(
                        "Wrote {}x{} contact sheet to {}",
                        res.cols, res.rows, res.output_path
                    ),
                )?;
            }
        },
        Commands::Audit { action } => match action {
            AuditCommands::Audio {
                media,
                silence_db,
                min_silence,
            } => {
                let report = audit_audio(&media, silence_db, min_silence)?;
                let msg = format!(
                    "{} | mean={:?}dB max={:?}dB clip={} quiet={} silences={}",
                    report.path,
                    report.mean_volume_db,
                    report.max_volume_db,
                    report.clipping_warning,
                    report.too_quiet_warning,
                    report.silent_spans.len()
                );
                emit(json_mode, &report, &msg)?;
            }
        },
        Commands::Render {
            project,
            out,
            crf,
            preset,
            font_name,
        } => {
            let p = load_project(&project)?;
            let res = render_project(
                &p,
                &RenderOptions {
                    output_path: out,
                    crf,
                    preset,
                    font_name,
                },
            )?;
            emit(
                json_mode,
                &res,
                &format!(
                    "Rendered {:.2}s video to {}",
                    res.duration_sec, res.output_path
                ),
            )?;
        }
        Commands::Mcp => {
            run_stdio_server()?;
        }
    }

    Ok(())
}
