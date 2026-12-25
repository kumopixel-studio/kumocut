use std::io::{self, BufRead, Write};
use std::path::Path;

use anyhow::{Context, Result, anyhow};
use serde_json::{Value, json};

use kumocut_assets::{AssetCatalog, AssetQuery, AssetTier, AssetType, analyze_wav};
use kumocut_render::{
    ContactSheetOptions, RenderOptions, audit_audio, generate_contact_sheet, probe_media,
    render_project,
};
use kumocut_timeline::{
    EffectKind, FitMode, LutConfig, ProjectPreset, SubtitlePosition, SubtitleStyle,
    TimelineProject, load_project, push_undo_snapshot, redo, save_project, undo,
};

pub fn run_stdio_server() -> Result<()> {
    let stdin = io::stdin();
    let stdout = io::stdout();
    serve(stdin.lock(), stdout.lock())
}

pub fn serve<R: BufRead, W: Write>(reader: R, mut writer: W) -> Result<()> {
    for line in reader.lines() {
        let line = line?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let req: Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(e) => {
                let err_resp = json!({
                    "jsonrpc": "2.0",
                    "id": Value::Null,
                    "error": {
                        "code": -32700,
                        "message": format!("parse error: {e}")
                    }
                });
                write_json_line(&mut writer, &err_resp)?;
                continue;
            }
        };

        let id = req.get("id").cloned();
        let method = req.get("method").and_then(Value::as_str).unwrap_or("");
        let params = req.get("params").cloned().unwrap_or_else(|| json!({}));

        // Notifications have no `id` and expect no reply.
        if id.is_none() || method.starts_with("notifications/") {
            continue;
        }
        let id = id.unwrap();

        let response = match method {
            "initialize" => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "protocolVersion": "2024-11-05",
                    "capabilities": {
                        "tools": {}
                    },
                    "serverInfo": {
                        "name": "kumocut",
                        "version": env!("CARGO_PKG_VERSION")
                    }
                }
            }),
            "ping" => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {}
            }),
            "tools/list" => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "tools": tool_definitions()
                }
            }),
            "tools/call" => {
                let tool_name = params.get("name").and_then(Value::as_str).unwrap_or("");
                let arguments = params
                    .get("arguments")
                    .cloned()
                    .unwrap_or_else(|| json!({}));
                match call_tool(tool_name, &arguments) {
                    Ok(payload) => json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "content": [{
                                "type": "text",
                                "text": serde_json::to_string_pretty(&payload)?
                            }],
                            "isError": false
                        }
                    }),
                    Err(err) => json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "content": [{
                                "type": "text",
                                "text": format!("{err:#}")
                            }],
                            "isError": true
                        }
                    }),
                }
            }
            _ => json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": {
                    "code": -32601,
                    "message": format!("method not found: {method}")
                }
            }),
        };

        write_json_line(&mut writer, &response)?;
    }
    Ok(())
}

fn write_json_line<W: Write>(writer: &mut W, value: &Value) -> Result<()> {
    serde_json::to_writer(&mut *writer, value)?;
    writer.write_all(b"\n")?;
    writer.flush()?;
    Ok(())
}

fn req_str<'a>(args: &'a Value, key: &str) -> Result<&'a str> {
    args.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("missing required string argument '{key}'"))
}

fn req_f64(args: &Value, key: &str) -> Result<f64> {
    args.get(key)
        .and_then(Value::as_f64)
        .ok_or_else(|| anyhow!("missing required number argument '{key}'"))
}

fn opt_str<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key).and_then(Value::as_str)
}

fn opt_f64(args: &Value, key: &str) -> Option<f64> {
    args.get(key).and_then(Value::as_f64)
}

fn opt_bool(args: &Value, key: &str, default: bool) -> bool {
    args.get(key).and_then(Value::as_bool).unwrap_or(default)
}

fn opt_u32(args: &Value, key: &str, default: u32) -> u32 {
    args.get(key)
        .and_then(Value::as_u64)
        .map(|v| v as u32)
        .unwrap_or(default)
}

fn parse_preset(raw: Option<&str>) -> Result<ProjectPreset> {
    match raw.unwrap_or("short-drama-9x16") {
        "short-drama-9x16" | "9x16" => Ok(ProjectPreset::ShortDrama9x16),
        "landscape-16x9" | "16x9" => Ok(ProjectPreset::Landscape16x9),
        "square-1x1" | "1x1" => Ok(ProjectPreset::Square1x1),
        other => Err(anyhow!("unknown preset: {other}")),
    }
}

fn parse_fit_mode(raw: Option<&str>) -> Result<FitMode> {
    match raw.unwrap_or("cover") {
        "cover" => Ok(FitMode::Cover),
        "contain" => Ok(FitMode::Contain),
        other => Err(anyhow!("unknown fit_mode: {other}")),
    }
}

fn parse_subtitle_style(raw: Option<&str>) -> Result<SubtitleStyle> {
    match raw.unwrap_or("default") {
        "default" => Ok(SubtitleStyle::Default),
        "punch" => Ok(SubtitleStyle::Punch),
        "title_card" | "title-card" => Ok(SubtitleStyle::TitleCard),
        other => Err(anyhow!("unknown subtitle style: {other}")),
    }
}

fn parse_subtitle_position(raw: Option<&str>) -> Result<SubtitlePosition> {
    match raw.unwrap_or("bottom") {
        "bottom" => Ok(SubtitlePosition::Bottom),
        "center" => Ok(SubtitlePosition::Center),
        "top" => Ok(SubtitlePosition::Top),
        other => Err(anyhow!("unknown subtitle position: {other}")),
    }
}

fn parse_asset_type(raw: &str) -> Result<AssetType> {
    match raw {
        "sfx" => Ok(AssetType::Sfx),
        "bgm" => Ok(AssetType::Bgm),
        "lut" => Ok(AssetType::Lut),
        "overlay" => Ok(AssetType::Overlay),
        "font" => Ok(AssetType::Font),
        "other" => Ok(AssetType::Other),
        other => Err(anyhow!("unknown asset_type: {other}")),
    }
}

fn parse_asset_tier(raw: &str) -> Result<AssetTier> {
    match raw {
        "core" => Ok(AssetTier::Core),
        "archive" => Ok(AssetTier::Archive),
        other => Err(anyhow!("unknown tier: {other}")),
    }
}

fn mutate_project<F, R>(project_path: &Path, f: F) -> Result<(R, Value)>
where
    F: FnOnce(&mut TimelineProject) -> Result<R>,
{
    let mut project = load_project(project_path)
        .with_context(|| format!("failed to load project {}", project_path.display()))?;
    let before = project.clone();
    let result = f(&mut project)?;
    push_undo_snapshot(project_path, &before)?;
    save_project(project_path, &project)?;
    let inspection = serde_json::to_value(project.inspect())?;
    Ok((result, inspection))
}

fn call_tool(name: &str, args: &Value) -> Result<Value> {
    match name {
        "project_init" => {
            let project_path = Path::new(req_str(args, "project")?);
            let title = opt_str(args, "name").unwrap_or("untitled");
            let preset = parse_preset(opt_str(args, "preset"))?;
            let project = TimelineProject::new_with_preset(title, preset);
            save_project(project_path, &project)?;
            Ok(serde_json::to_value(project.inspect())?)
        }
        "timeline_inspect" => {
            let project_path = Path::new(req_str(args, "project")?);
            let project = load_project(project_path)?;
            Ok(serde_json::to_value(project.inspect())?)
        }
        "timeline_add_clip" => {
            let project_path = Path::new(req_str(args, "project")?);
            let source = req_str(args, "source")?.to_string();
            let in_sec = req_f64(args, "in_sec")?;
            let out_sec = req_f64(args, "out_sec")?;
            let volume = opt_f64(args, "volume").unwrap_or(1.0) as f32;
            let mute = opt_bool(args, "mute", false);
            let fit_mode = parse_fit_mode(opt_str(args, "fit_mode"))?;
            let (id, inspection) = mutate_project(project_path, |p| {
                Ok(p.add_video_clip(source, in_sec, out_sec, volume, mute, fit_mode)?)
            })?;
            Ok(json!({ "added_id": id, "timeline": inspection }))
        }
        "timeline_split_clip" => {
            let project_path = Path::new(req_str(args, "project")?);
            let id = req_str(args, "id")?;
            let offset = req_f64(args, "offset_sec")?;
            let ((left, right), inspection) =
                mutate_project(project_path, |p| Ok(p.split_video_clip(id, offset)?))?;
            Ok(json!({ "left_id": left, "right_id": right, "timeline": inspection }))
        }
        "timeline_add_sfx" => {
            let project_path = Path::new(req_str(args, "project")?);
            let source = req_str(args, "source")?.to_string();
            let at_sec = req_f64(args, "at_sec")?;
            let hit_point_sec = opt_f64(args, "hit_point_sec").unwrap_or(0.0);
            let trim_start_sec = opt_f64(args, "trim_start_sec").unwrap_or(0.0);
            let duration_sec = opt_f64(args, "duration_sec");
            let volume_db = opt_f64(args, "volume_db").unwrap_or(-6.0) as f32;
            let asset_id = opt_str(args, "asset_id").map(ToString::to_string);
            let (id, inspection) = mutate_project(project_path, |p| {
                Ok(p.add_sfx(
                    source,
                    at_sec,
                    hit_point_sec,
                    trim_start_sec,
                    duration_sec,
                    volume_db,
                    asset_id,
                )?)
            })?;
            Ok(json!({ "added_id": id, "timeline": inspection }))
        }
        "timeline_add_bgm" => {
            let project_path = Path::new(req_str(args, "project")?);
            let source = req_str(args, "source")?.to_string();
            let start_sec = opt_f64(args, "start_sec").unwrap_or(0.0);
            let end_sec = opt_f64(args, "end_sec");
            let volume_db = opt_f64(args, "volume_db").unwrap_or(-18.0) as f32;
            let loop_audio = opt_bool(args, "loop_audio", true);
            let fade_in_sec = opt_f64(args, "fade_in_sec").unwrap_or(0.3);
            let fade_out_sec = opt_f64(args, "fade_out_sec").unwrap_or(0.5);
            let asset_id = opt_str(args, "asset_id").map(ToString::to_string);
            let (id, inspection) = mutate_project(project_path, |p| {
                Ok(p.add_bgm(
                    source,
                    start_sec,
                    end_sec,
                    volume_db,
                    loop_audio,
                    fade_in_sec,
                    fade_out_sec,
                    asset_id,
                )?)
            })?;
            Ok(json!({ "added_id": id, "timeline": inspection }))
        }
        "timeline_add_subtitle" => {
            let project_path = Path::new(req_str(args, "project")?);
            let start_sec = req_f64(args, "start_sec")?;
            let end_sec = req_f64(args, "end_sec")?;
            let text = req_str(args, "text")?;
            let style = parse_subtitle_style(opt_str(args, "style"))?;
            let position = parse_subtitle_position(opt_str(args, "position"))?;
            let (id, inspection) = mutate_project(project_path, |p| {
                Ok(p.add_subtitle(start_sec, end_sec, text, style, position)?)
            })?;
            Ok(json!({ "added_id": id, "timeline": inspection }))
        }
        "timeline_add_effect" => {
            let project_path = Path::new(req_str(args, "project")?);
            let kind_str = req_str(args, "kind")?;
            let start_sec = req_f64(args, "start_sec")?;
            let duration_sec = req_f64(args, "duration_sec")?;
            let kind = match kind_str {
                "flash_white" | "flash-white" => EffectKind::FlashWhite {
                    duration_sec,
                    opacity: opt_f64(args, "opacity").unwrap_or(0.85) as f32,
                },
                "shake" => EffectKind::Shake {
                    duration_sec,
                    intensity: opt_f64(args, "intensity").unwrap_or(12.0) as f32,
                },
                "fade_in" | "fade-in" => EffectKind::FadeIn { duration_sec },
                "fade_out" | "fade-out" => EffectKind::FadeOut { duration_sec },
                other => return Err(anyhow!("unknown effect kind: {other}")),
            };
            let (id, inspection) =
                mutate_project(project_path, |p| Ok(p.add_effect(kind, start_sec)?))?;
            Ok(json!({ "added_id": id, "timeline": inspection }))
        }
        "timeline_set_lut" => {
            let project_path = Path::new(req_str(args, "project")?);
            let lut_path = opt_str(args, "path");
            let intensity = opt_f64(args, "intensity").unwrap_or(1.0) as f32;
            let cfg = lut_path.map(|p| LutConfig {
                path: p.to_string(),
                intensity,
            });
            let (_, inspection) = mutate_project(project_path, |p| Ok(p.set_lut(cfg)?))?;
            Ok(json!({ "timeline": inspection }))
        }
        "timeline_remove" => {
            let project_path = Path::new(req_str(args, "project")?);
            let id = req_str(args, "id")?;
            let (removed, inspection) = mutate_project(project_path, |p| Ok(p.remove_by_id(id)?))?;
            Ok(json!({ "removed": removed, "timeline": inspection }))
        }
        "timeline_undo" => {
            let project_path = Path::new(req_str(args, "project")?);
            let project = undo(project_path)?;
            Ok(serde_json::to_value(project.inspect())?)
        }
        "timeline_redo" => {
            let project_path = Path::new(req_str(args, "project")?);
            let project = redo(project_path)?;
            Ok(serde_json::to_value(project.inspect())?)
        }
        "media_probe" => {
            let path = Path::new(req_str(args, "path")?);
            Ok(serde_json::to_value(probe_media(path)?)?)
        }
        "asset_search" => {
            let catalog_path = Path::new(req_str(args, "catalog")?);
            let catalog = AssetCatalog::load(catalog_path)?;
            let query = AssetQuery {
                query: opt_str(args, "query").map(ToString::to_string),
                asset_type: opt_str(args, "asset_type")
                    .map(parse_asset_type)
                    .transpose()?,
                tier: opt_str(args, "tier").map(parse_asset_tier).transpose()?,
                redistribute_only: opt_bool(args, "redistribute_only", false),
                ai_train_only: opt_bool(args, "ai_train_only", false),
                max_duration_sec: opt_f64(args, "max_duration_sec"),
                limit: opt_u32(args, "limit", 25) as usize,
            };
            let matches = catalog.search(&query);
            Ok(serde_json::to_value(matches)?)
        }
        "asset_analyze" => {
            let path = Path::new(req_str(args, "path")?);
            Ok(serde_json::to_value(analyze_wav(path)?)?)
        }
        "preview_contact_sheet" => {
            let media = Path::new(req_str(args, "media")?);
            let out = Path::new(req_str(args, "out")?);
            let opts = ContactSheetOptions {
                start_sec: opt_f64(args, "start_sec").unwrap_or(0.0),
                end_sec: opt_f64(args, "end_sec"),
                cols: opt_u32(args, "cols", 4),
                rows: opt_u32(args, "rows", 3),
                tile_width: opt_u32(args, "tile_width", 320),
                show_timestamps: opt_bool(args, "show_timestamps", true),
            };
            Ok(serde_json::to_value(generate_contact_sheet(
                media, out, &opts,
            )?)?)
        }
        "audit_audio" => {
            let media = Path::new(req_str(args, "media")?);
            let silence_db = opt_f64(args, "silence_threshold_db").unwrap_or(-40.0);
            let min_silence = opt_f64(args, "min_silence_sec").unwrap_or(0.8);
            Ok(serde_json::to_value(audit_audio(
                media,
                silence_db,
                min_silence,
            )?)?)
        }
        "render_video" => {
            let project_path = Path::new(req_str(args, "project")?);
            let out = Path::new(req_str(args, "out")?);
            let project = load_project(project_path)?;
            let mut opts = RenderOptions::new(out);
            if let Some(crf) = args.get("crf").and_then(Value::as_u64) {
                opts.crf = crf.min(51) as u8;
            }
            if let Some(preset) = opt_str(args, "preset") {
                opts.preset = preset.to_string();
            }
            if let Some(font) = opt_str(args, "font_name") {
                opts.font_name = Some(font.to_string());
            }
            Ok(serde_json::to_value(render_project(&project, &opts)?)?)
        }
        other => Err(anyhow!("unknown tool: {other}")),
    }
}

fn tool_definitions() -> Value {
    json!([
        {
            "name": "project_init",
            "description": "Create a new declarative kumocut JSON timeline project.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string", "description": "Path to .timeline.json file" },
                    "name": { "type": "string" },
                    "preset": { "type": "string", "enum": ["short-drama-9x16", "landscape-16x9", "square-1x1"] }
                },
                "required": ["project"]
            }
        },
        {
            "name": "timeline_inspect",
            "description": "Inspect timeline structure, short IDs, computed clip spans, SFX effective start times, and validation issues.",
            "inputSchema": {
                "type": "object",
                "properties": { "project": { "type": "string" } },
                "required": ["project"]
            }
        },
        {
            "name": "timeline_add_clip",
            "description": "Append a video clip segment to the sequential video track.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "source": { "type": "string" },
                    "in_sec": { "type": "number" },
                    "out_sec": { "type": "number" },
                    "volume": { "type": "number" },
                    "mute": { "type": "boolean" },
                    "fit_mode": { "type": "string", "enum": ["cover", "contain"] }
                },
                "required": ["project", "source", "in_sec", "out_sec"]
            }
        },
        {
            "name": "timeline_split_clip",
            "description": "Split an existing video clip into two consecutive clips at offset_sec relative to the clip start.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "id": { "type": "string" },
                    "offset_sec": { "type": "number" }
                },
                "required": ["project", "id", "offset_sec"]
            }
        },
        {
            "name": "timeline_add_sfx",
            "description": "Place a sound effect aligned so hit_point_sec lands accurately on at_sec.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "source": { "type": "string" },
                    "at_sec": { "type": "number" },
                    "hit_point_sec": { "type": "number" },
                    "trim_start_sec": { "type": "number" },
                    "duration_sec": { "type": "number" },
                    "volume_db": { "type": "number" },
                    "asset_id": { "type": "string" }
                },
                "required": ["project", "source", "at_sec"]
            }
        },
        {
            "name": "timeline_add_bgm",
            "description": "Add background music with optional looping and fade in/out.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "source": { "type": "string" },
                    "start_sec": { "type": "number" },
                    "end_sec": { "type": "number" },
                    "volume_db": { "type": "number" },
                    "loop_audio": { "type": "boolean" },
                    "fade_in_sec": { "type": "number" },
                    "fade_out_sec": { "type": "number" },
                    "asset_id": { "type": "string" }
                },
                "required": ["project", "source"]
            }
        },
        {
            "name": "timeline_add_subtitle",
            "description": "Add a timed subtitle item. Wrap words in **double asterisks** to highlight them.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "start_sec": { "type": "number" },
                    "end_sec": { "type": "number" },
                    "text": { "type": "string" },
                    "style": { "type": "string", "enum": ["default", "punch", "title_card"] },
                    "position": { "type": "string", "enum": ["bottom", "center", "top"] }
                },
                "required": ["project", "start_sec", "end_sec", "text"]
            }
        },
        {
            "name": "timeline_add_effect",
            "description": "Add a timeline visual effect (flash_white, shake, fade_in, fade_out).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "kind": { "type": "string", "enum": ["flash_white", "shake", "fade_in", "fade_out"] },
                    "start_sec": { "type": "number" },
                    "duration_sec": { "type": "number" },
                    "opacity": { "type": "number" },
                    "intensity": { "type": "number" }
                },
                "required": ["project", "kind", "start_sec", "duration_sec"]
            }
        },
        {
            "name": "timeline_set_lut",
            "description": "Set or clear a 3D .cube color grading LUT on the project.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "path": { "type": "string" },
                    "intensity": { "type": "number" }
                },
                "required": ["project"]
            }
        },
        {
            "name": "timeline_remove",
            "description": "Remove any clip, SFX, BGM, subtitle, or effect by its short ID.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "id": { "type": "string" }
                },
                "required": ["project", "id"]
            }
        },
        {
            "name": "timeline_undo",
            "description": "Undo the most recent timeline mutation.",
            "inputSchema": {
                "type": "object",
                "properties": { "project": { "type": "string" } },
                "required": ["project"]
            }
        },
        {
            "name": "timeline_redo",
            "description": "Redo a previously undone timeline mutation.",
            "inputSchema": {
                "type": "object",
                "properties": { "project": { "type": "string" } },
                "required": ["project"]
            }
        },
        {
            "name": "media_probe",
            "description": "Inspect video/audio duration, dimensions, fps, codecs, and audio presence via ffprobe.",
            "inputSchema": {
                "type": "object",
                "properties": { "path": { "type": "string" } },
                "required": ["path"]
            }
        },
        {
            "name": "asset_search",
            "description": "Search an asset catalog with optional license compliance filters.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "catalog": { "type": "string" },
                    "query": { "type": "string" },
                    "asset_type": { "type": "string", "enum": ["sfx", "bgm", "lut", "overlay", "font", "other"] },
                    "tier": { "type": "string", "enum": ["core", "archive"] },
                    "redistribute_only": { "type": "boolean" },
                    "ai_train_only": { "type": "boolean" },
                    "max_duration_sec": { "type": "number" },
                    "limit": { "type": "integer" }
                },
                "required": ["catalog"]
            }
        },
        {
            "name": "asset_analyze",
            "description": "Analyze a WAV file to measure peak/RMS dBFS, silence trim boundaries, and hit_point_sec.",
            "inputSchema": {
                "type": "object",
                "properties": { "path": { "type": "string" } },
                "required": ["path"]
            }
        },
        {
            "name": "preview_contact_sheet",
            "description": "Generate a timestamped grid contact-sheet image for low-token visual self-check.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "media": { "type": "string" },
                    "out": { "type": "string" },
                    "start_sec": { "type": "number" },
                    "end_sec": { "type": "number" },
                    "cols": { "type": "integer" },
                    "rows": { "type": "integer" },
                    "tile_width": { "type": "integer" },
                    "show_timestamps": { "type": "boolean" }
                },
                "required": ["media", "out"]
            }
        },
        {
            "name": "audit_audio",
            "description": "Run volumedetect and silencedetect on a media file to detect clipping, low volume, or silent spans.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "media": { "type": "string" },
                    "silence_threshold_db": { "type": "number" },
                    "min_silence_sec": { "type": "number" }
                },
                "required": ["media"]
            }
        },
        {
            "name": "render_video",
            "description": "Render a kumocut TimelineProject JSON file into an MP4 video via FFmpeg.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "out": { "type": "string" },
                    "crf": { "type": "integer" },
                    "preset": { "type": "string" },
                    "font_name": { "type": "string" }
                },
                "required": ["project", "out"]
            }
        }
    ])
}
