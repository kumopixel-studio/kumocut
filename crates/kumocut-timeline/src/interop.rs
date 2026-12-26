use std::collections::BTreeMap;
use std::fmt::Write;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::model::{
    AudioBedKind, ProtectedZoneKind, SubtitlePosition, SubtitleSource, SubtitleStyle,
    TimelineProject, effective_transition_overlap_sec,
};
use crate::ops::TimelineError;

fn xml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

fn rational_fps(fps: f64) -> (i64, i64) {
    let safe = if fps.is_finite() && fps > 0.0 {
        fps
    } else {
        30.0
    };
    if (safe - 23.976).abs() < 0.02 {
        (24000, 1001)
    } else if (safe - 29.97).abs() < 0.02 {
        (30000, 1001)
    } else if (safe - 59.94).abs() < 0.02 {
        (60000, 1001)
    } else {
        (safe.round().max(1.0) as i64, 1)
    }
}

fn fcpxml_time(sec: f64, fps: f64) -> String {
    let (num, den) = rational_fps(fps);
    let safe_sec = if sec.is_finite() { sec.max(0.0) } else { 0.0 };
    let frames = (safe_sec * (num as f64) / (den as f64)).round() as i64;
    if frames == 0 {
        "0s".to_string()
    } else if den == 1 {
        format!("{frames}/{num}s")
    } else {
        format!("{}/{num}s", frames * den)
    }
}

fn file_uri(path: &str) -> String {
    let normalized = path.replace('\\', "/");
    let raw = if normalized.len() >= 2 && normalized.as_bytes()[1] == b':' {
        format!("file:///{normalized}")
    } else if normalized.starts_with('/') {
        format!("file://{normalized}")
    } else {
        format!("file:///{normalized}")
    };
    let mut out = String::with_capacity(raw.len());
    for b in raw.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~' | b'/' | b':' | b'@')
        {
            out.push(b as char);
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

fn file_stem_label(path: &str) -> String {
    Path::new(path)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(path)
        .to_string()
}

fn format_smpte(sec: f64, fps: f64) -> String {
    let nominal = if fps.is_finite() && fps > 0.0 {
        fps.round().max(1.0) as u64
    } else {
        30
    };
    let safe_sec = if sec.is_finite() { sec.max(0.0) } else { 0.0 };
    let total_frames = (safe_sec * nominal as f64).round() as u64;
    let ff = total_frames % nominal;
    let total_secs = total_frames / nominal;
    let ss = total_secs % 60;
    let mm = (total_secs / 60) % 60;
    let hh = total_secs / 3600;
    format!("{hh:02}:{mm:02}:{ss:02}:{ff:02}")
}

fn edl_reel_name(idx: usize) -> String {
    format!("KUMO{:04}", (idx + 1).min(9999))
}

/// Exports a `TimelineProject` as Final Cut Pro / DaVinci Resolve FCPXML 1.10.
pub fn export_fcpxml(project: &TimelineProject) -> String {
    let fps = project.canvas.fps;
    let (fps_num, fps_den) = rational_fps(fps);
    let w = project.canvas.width;
    let h = project.canvas.height;
    let insp = project.inspect();
    let total_dur = project.total_duration_sec().max(0.0);

    // Deduplicate all referenced media paths into `<asset>` entries.
    struct AssetMeta {
        id: String,
        name: String,
        src: String,
        duration_sec: f64,
        has_video: bool,
        has_audio: bool,
    }
    let mut asset_map: BTreeMap<String, AssetMeta> = BTreeMap::new();
    let mut next_asset_num = 1_usize;
    let mut register_asset = |path: &str, dur_hint: f64, has_video: bool, has_audio: bool| {
        if let Some(existing) = asset_map.get_mut(path) {
            existing.duration_sec = existing.duration_sec.max(dur_hint);
            existing.has_video |= has_video;
            existing.has_audio |= has_audio;
            return existing.id.clone();
        }
        let id = format!("a{next_asset_num}");
        next_asset_num += 1;
        let meta = AssetMeta {
            id: id.clone(),
            name: file_stem_label(path),
            src: file_uri(path),
            duration_sec: dur_hint.max(1.0 / (fps_num as f64 / fps_den as f64)),
            has_video,
            has_audio,
        };
        asset_map.insert(path.to_string(), meta);
        id
    };

    let video_asset_ids: Vec<String> = project
        .video_track
        .iter()
        .map(|c| register_asset(&c.source, c.out_sec, true, !c.mute))
        .collect();
    let bgm_asset_ids: Vec<String> = project
        .bgm_track
        .iter()
        .map(|b| {
            let dur = b.end_sec.unwrap_or(total_dur).max(b.source_in_sec + 1.0);
            register_asset(&b.source, dur, false, true)
        })
        .collect();
    let bed_asset_ids: Vec<String> = project
        .audio_beds
        .iter()
        .map(|b| {
            let dur = b.end_sec.unwrap_or(total_dur).max(b.source_in_sec + 1.0);
            register_asset(&b.source, dur, false, true)
        })
        .collect();
    let sfx_asset_ids: Vec<String> = project
        .sfx_track
        .iter()
        .map(|s| {
            let dur = s.trim_start_sec + s.duration_sec.unwrap_or(1.0);
            register_asset(&s.source, dur, false, true)
        })
        .collect();

    let mut out = String::new();
    let _ = writeln!(out, r#"<?xml version="1.0" encoding="UTF-8"?>"#);
    let _ = writeln!(out, r#"<!DOCTYPE fcpxml>"#);
    let _ = writeln!(out, r#"<fcpxml version="1.10">"#);
    let _ = writeln!(out, r#"  <resources>"#);
    let _ = writeln!(
        out,
        r#"    <format id="r1" name="FFVideoFormat{h}p{fps_num}" frameDuration="{fps_den}/{fps_num}s" width="{w}" height="{h}"/>"#
    );

    let mut assets_sorted: Vec<&AssetMeta> = asset_map.values().collect();
    assets_sorted.sort_by(|a, b| a.id.cmp(&b.id));
    for a in assets_sorted {
        let _ = writeln!(
            out,
            r#"    <asset id="{}" name="{}" src="{}" start="0s" duration="{}" hasVideo="{}" hasAudio="{}" format="r1"/>"#,
            a.id,
            xml_escape(&a.name),
            xml_escape(&a.src),
            fcpxml_time(a.duration_sec, fps),
            if a.has_video { "1" } else { "0" },
            if a.has_audio { "1" } else { "0" },
        );
    }

    if !project.subtitle_track.is_empty() {
        let _ = writeln!(
            out,
            r#"    <effect id="fx_title" name="Basic Title" uid=".../Titles.localized/Bumper:Opener.localized/Basic Title.localized/Basic Title.moti"/>"#
        );
    }
    if !project.transitions.is_empty() {
        let _ = writeln!(
            out,
            r#"    <effect id="fx_cross" name="Cross Dissolve" uid=".../Transitions.localized/Dissolves.localized/Cross Dissolve.motr"/>"#
        );
    }
    let _ = writeln!(out, r#"  </resources>"#);
    let _ = writeln!(out, r#"  <library>"#);
    let _ = writeln!(out, r#"    <event name="{}">"#, xml_escape(&project.name));
    let _ = writeln!(
        out,
        r#"      <project name="{}">"#,
        xml_escape(&project.name)
    );
    let _ = writeln!(
        out,
        r#"        <sequence format="r1" duration="{}" tcStart="0s" tcFormat="NDF">"#,
        fcpxml_time(total_dur, fps)
    );
    let _ = writeln!(out, r#"          <spine>"#);

    let mut text_style_counter = 1_usize;
    let first_clip_start = insp
        .video_clips
        .first()
        .map(|s| (project.video_track[0].in_sec, s.timeline_start_sec))
        .unwrap_or((0.0, 0.0));

    let emit_connected_items = |out: &mut String,
                                anchor_src_in: f64,
                                anchor_tl_start: f64,
                                text_style_counter: &mut usize| {
        // Subtitles -> title lane 1
        for sub in &project.subtitle_track {
            let local_off = (anchor_src_in + (sub.start_sec - anchor_tl_start)).max(0.0);
            let dur = (sub.end_sec - sub.start_sec).max(0.05);
            let ts_id = format!("ts{}", *text_style_counter);
            *text_style_counter += 1;
            let clean = sub.text.replace("**", "");
            let name = match sub.source {
                SubtitleSource::Standard => clean.clone(),
                SubtitleSource::LiveDialogue => format!("[Live] {clean}"),
                SubtitleSource::AiNarration => format!("[Narration] {clean}"),
            };
            let _ = writeln!(
                out,
                r#"              <title lane="1" ref="fx_title" offset="{}" name="{}" start="0s" duration="{}">"#,
                fcpxml_time(local_off, fps),
                xml_escape(&name),
                fcpxml_time(dur, fps),
            );
            let _ = writeln!(
                out,
                r#"                <text><text-style ref="{ts_id}">{}</text-style></text>"#,
                xml_escape(&clean)
            );
            let _ = writeln!(
                out,
                r#"                <text-style-def id="{ts_id}"><text-style font="Helvetica" fontSize="48" fontColor="1 1 1 1" alignment="center"/></text-style-def>"#
            );
            let _ = writeln!(out, r#"              </title>"#);
        }

        // BGM -> lane -1
        for (bgm, aid) in project.bgm_track.iter().zip(bgm_asset_ids.iter()) {
            let local_off = (anchor_src_in + (bgm.start_sec - anchor_tl_start)).max(0.0);
            let end_sec = bgm.end_sec.unwrap_or(total_dur).min(total_dur);
            let dur = (end_sec - bgm.start_sec).max(0.05);
            let _ = writeln!(
                out,
                r#"              <asset-clip lane="-1" ref="{aid}" offset="{}" name="{}" start="{}" duration="{}" audioRole="music"/>"#,
                fcpxml_time(local_off, fps),
                xml_escape(&file_stem_label(&bgm.source)),
                fcpxml_time(bgm.source_in_sec, fps),
                fcpxml_time(dur, fps),
            );
        }

        // Audio beds -> lane -2
        for (bed, aid) in project.audio_beds.iter().zip(bed_asset_ids.iter()) {
            let local_off = (anchor_src_in + (bed.start_sec - anchor_tl_start)).max(0.0);
            let end_sec = bed.end_sec.unwrap_or(total_dur).min(total_dur);
            let dur = (end_sec - bed.start_sec).max(0.05);
            let role = match bed.kind {
                AudioBedKind::Voiceover => "dialogue",
                AudioBedKind::Ambience => "effects",
                AudioBedKind::MusicStem => "music",
            };
            let _ = writeln!(
                out,
                r#"              <asset-clip lane="-2" ref="{aid}" offset="{}" name="{}" start="{}" duration="{}" audioRole="{role}"/>"#,
                fcpxml_time(local_off, fps),
                xml_escape(&file_stem_label(&bed.source)),
                fcpxml_time(bed.source_in_sec, fps),
                fcpxml_time(dur, fps),
            );
        }

        // SFX -> lane -3
        for (sfx, aid) in project.sfx_track.iter().zip(sfx_asset_ids.iter()) {
            let (tl_start, trim_start) = sfx.effective_placement();
            let local_off = (anchor_src_in + (tl_start - anchor_tl_start)).max(0.0);
            let dur = sfx.duration_sec.unwrap_or(1.0).max(0.05);
            let _ = writeln!(
                out,
                r#"              <asset-clip lane="-3" ref="{aid}" offset="{}" name="{}" start="{}" duration="{}" audioRole="effects"/>"#,
                fcpxml_time(local_off, fps),
                xml_escape(&file_stem_label(&sfx.source)),
                fcpxml_time(trim_start, fps),
                fcpxml_time(dur, fps),
            );
        }

        // Timeline markers
        for m in &project.markers {
            let local_off = (anchor_src_in + (m.time_sec - anchor_tl_start)).max(0.0);
            let note_attr = m
                .note
                .as_deref()
                .map(|n| format!(r#" note="{}""#, xml_escape(n)))
                .unwrap_or_default();
            let _ = writeln!(
                out,
                r#"              <marker start="{}" duration="{}" value="{}"{note_attr}/>"#,
                fcpxml_time(local_off, fps),
                fcpxml_time(1.0 / (fps_num as f64 / fps_den as f64), fps),
                xml_escape(&m.label),
            );
        }

        // Protected documentary zones as range markers
        for pz in &project.protected_zones {
            let local_off = (anchor_src_in + (pz.start_sec - anchor_tl_start)).max(0.0);
            let dur = (pz.end_sec - pz.start_sec).max(0.05);
            let kind_tag = match pz.kind {
                ProtectedZoneKind::LiveDialogue => "LiveDialogue",
                ProtectedZoneKind::AmbientSilence => "AmbientSilence",
                ProtectedZoneKind::NaturalSound => "NaturalSound",
            };
            let label = match pz.label.as_deref() {
                Some(l) if !l.is_empty() => format!("[Protected:{kind_tag}] {l}"),
                _ => format!("[Protected:{kind_tag}]"),
            };
            let _ = writeln!(
                out,
                r#"              <marker start="{}" duration="{}" value="{}"/>"#,
                fcpxml_time(local_off, fps),
                fcpxml_time(dur, fps),
                xml_escape(&label),
            );
        }
    };

    if project.video_track.is_empty() {
        let _ = writeln!(
            out,
            r#"            <gap name="Gap" offset="0s" start="0s" duration="{}">"#,
            fcpxml_time(total_dur.max(1.0), fps)
        );
        emit_connected_items(&mut out, 0.0, 0.0, &mut text_style_counter);
        let _ = writeln!(out, r#"            </gap>"#);
    } else {
        for (i, clip) in project.video_track.iter().enumerate() {
            let span = &insp.video_clips[i];
            let aid = &video_asset_ids[i];
            let clip_name = file_stem_label(&clip.source);
            let _ = writeln!(
                out,
                r#"            <asset-clip ref="{aid}" offset="{}" name="{}" start="{}" duration="{}" format="r1" tcFormat="NDF">"#,
                fcpxml_time(span.timeline_start_sec, fps),
                xml_escape(&clip_name),
                fcpxml_time(clip.in_sec, fps),
                fcpxml_time(span.duration_sec, fps),
            );
            if i == 0 {
                emit_connected_items(
                    &mut out,
                    first_clip_start.0,
                    first_clip_start.1,
                    &mut text_style_counter,
                );
            }
            let _ = writeln!(out, r#"            </asset-clip>"#);

            if i + 1 < project.video_track.len()
                && let Some(tr) = project.transitions.iter().find(|t| t.after_clip_index == i)
            {
                let ov = effective_transition_overlap_sec(
                    span.duration_sec,
                    insp.video_clips[i + 1].duration_sec,
                    tr.duration_sec,
                );
                if ov > 0.001 {
                    let tr_offset = (span.timeline_end_sec - ov * 0.5).max(0.0);
                    let _ = writeln!(
                        out,
                        r#"            <transition name="Cross Dissolve" offset="{}" duration="{}">"#,
                        fcpxml_time(tr_offset, fps),
                        fcpxml_time(ov, fps),
                    );
                    let _ = writeln!(
                        out,
                        r#"              <filter-video ref="fx_cross" name="Cross Dissolve"/>"#
                    );
                    let _ = writeln!(out, r#"            </transition>"#);
                }
            }
        }
    }

    let _ = writeln!(out, r#"          </spine>"#);
    let _ = writeln!(out, r#"        </sequence>"#);
    let _ = writeln!(out, r#"      </project>"#);
    let _ = writeln!(out, r#"    </event>"#);
    let _ = writeln!(out, r#"  </library>"#);
    let _ = writeln!(out, r#"</fcpxml>"#);
    out
}

/// Exports a `TimelineProject` as a standard CMX 3600 EDL with SMPTE timecodes, dissolves, and `* LOC:` markers.
pub fn export_edl(project: &TimelineProject) -> String {
    let fps = project.canvas.fps;
    let nominal_fps = if fps.is_finite() && fps > 0.0 {
        fps.round().max(1.0)
    } else {
        30.0
    };
    let insp = project.inspect();

    let mut out = String::new();
    let clean_title = project.name.replace(['\r', '\n'], " ");
    let _ = writeln!(out, "TITLE: {clean_title}");
    let _ = writeln!(out, "FCM: NON-DROP FRAME");
    let _ = writeln!(out);

    for (i, clip) in project.video_track.iter().enumerate() {
        let evt = i + 1;
        let span = &insp.video_clips[i];
        let reel = edl_reel_name(i);
        let clip_name = file_stem_label(&clip.source);
        let src_in = format_smpte(clip.in_sec, fps);
        let src_out = format_smpte(clip.out_sec, fps);
        let rec_in = format_smpte(span.timeline_start_sec, fps);
        let rec_out = format_smpte(span.timeline_end_sec, fps);

        let prev_tr_ov = if i > 0 {
            project
                .transitions
                .iter()
                .find(|t| t.after_clip_index == i - 1)
                .map(|t| {
                    effective_transition_overlap_sec(
                        insp.video_clips[i - 1].duration_sec,
                        span.duration_sec,
                        t.duration_sec,
                    )
                })
                .unwrap_or(0.0)
        } else {
            0.0
        };

        if prev_tr_ov > 0.001 {
            let ov_frames = (prev_tr_ov * nominal_fps).round().clamp(1.0, 999.0) as u32;
            let _ = writeln!(
                out,
                "{evt:03}  {reel:<8} V     D    {ov_frames:03} {src_in} {src_out} {rec_in} {rec_out}"
            );
        } else {
            let _ = writeln!(
                out,
                "{evt:03}  {reel:<8} V     C        {src_in} {src_out} {rec_in} {rec_out}"
            );
        }
        let _ = writeln!(out, "* FROM CLIP NAME: {clip_name}");
        let _ = writeln!(out, "* SOURCE FILE: {}", clip.source);
    }

    for m in &project.markers {
        let tc = format_smpte(m.time_sec, fps);
        let label = m.label.replace(['\r', '\n'], " ");
        let _ = writeln!(out, "* LOC: {tc} YELLOW  {label}");
    }
    for pz in &project.protected_zones {
        let tc = format_smpte(pz.start_sec, fps);
        let kind_tag = match pz.kind {
            ProtectedZoneKind::LiveDialogue => "LiveDialogue",
            ProtectedZoneKind::AmbientSilence => "AmbientSilence",
            ProtectedZoneKind::NaturalSound => "NaturalSound",
        };
        let label = pz.label.as_deref().unwrap_or("").replace(['\r', '\n'], " ");
        let _ = writeln!(out, "* LOC: {tc} CYAN    [Protected:{kind_tag}] {label}");
    }

    out
}

fn format_sub_ts(sec: f64, sep: char) -> String {
    let safe = if sec.is_finite() { sec.max(0.0) } else { 0.0 };
    let total_ms = (safe * 1000.0).round() as u64;
    let ms = total_ms % 1000;
    let total_s = total_ms / 1000;
    let s = total_s % 60;
    let m = (total_s / 60) % 60;
    let h = total_s / 3600;
    format!("{h:02}:{m:02}:{s:02}{sep}{ms:03}")
}

fn format_chapter_ts(sec: f64) -> String {
    let total_s = if sec.is_finite() {
        sec.max(0.0).round() as u64
    } else {
        0
    };
    let s = total_s % 60;
    let m = (total_s / 60) % 60;
    let h = total_s / 3600;
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

/// Exports timeline subtitles as SubRip (`.srt`), stripping `**` highlight markup and preserving optional `secondary_text` as line 2.
pub fn export_srt(project: &TimelineProject) -> String {
    let mut items: Vec<_> = project.subtitle_track.iter().collect();
    items.sort_by(|a, b| a.start_sec.total_cmp(&b.start_sec));
    let mut out = String::new();
    for (idx, item) in items.iter().enumerate() {
        let _ = writeln!(out, "{}", idx + 1);
        let _ = writeln!(
            out,
            "{} --> {}",
            format_sub_ts(item.start_sec, ','),
            format_sub_ts(item.end_sec.max(item.start_sec + 0.05), ',')
        );
        let primary = item.text.replace("**", "");
        let _ = writeln!(out, "{primary}");
        if let Some(sec) = item
            .secondary_text
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let _ = writeln!(out, "{}", sec.replace("**", ""));
        }
        let _ = writeln!(out);
    }
    out
}

/// Exports timeline subtitles as WebVTT (`.vtt`), preserving optional `secondary_text` as line 2.
pub fn export_vtt(project: &TimelineProject) -> String {
    let mut items: Vec<_> = project.subtitle_track.iter().collect();
    items.sort_by(|a, b| a.start_sec.total_cmp(&b.start_sec));
    let mut out = String::from("WEBVTT\n\n");
    for item in items {
        let _ = writeln!(
            out,
            "{} --> {}",
            format_sub_ts(item.start_sec, '.'),
            format_sub_ts(item.end_sec.max(item.start_sec + 0.05), '.')
        );
        let primary = item.text.replace("**", "");
        let _ = writeln!(out, "{primary}");
        if let Some(sec) = item
            .secondary_text
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let _ = writeln!(out, "{}", sec.replace("**", ""));
        }
        let _ = writeln!(out);
    }
    out
}

/// Exports YouTube / Bilibili description chapters (`MM:SS Title`), derived from `ChapterBar` overlays and timeline markers.
pub fn export_chapters_text(project: &TimelineProject) -> String {
    let mut entries: Vec<(f64, String)> = Vec::new();
    let mut seen_ch: BTreeMap<(usize, String), ()> = BTreeMap::new();

    for ov in &project.vector_overlays {
        if let crate::model::VectorOverlayKind::ChapterBar {
            chapters,
            active_index,
            ..
        } = &ov.kind
            && let Some(label) = chapters.get(*active_index)
        {
            let clean = label.trim().to_string();
            if !clean.is_empty() && seen_ch.insert((*active_index, clean.clone()), ()).is_none() {
                entries.push((ov.start_sec.max(0.0), clean));
            }
        }
    }

    for m in &project.markers {
        let clean = m.label.replace(['\r', '\n'], " ").trim().to_string();
        if !clean.is_empty() {
            entries.push((m.time_sec.max(0.0), clean));
        }
    }

    entries.sort_by(|a, b| a.0.total_cmp(&b.0));

    if let Some(first) = entries.first_mut()
        && first.0 >= 1.0
    {
        entries.insert(0, (0.0, "开场".to_string()));
    } else if let Some(first) = entries.first_mut() {
        first.0 = 0.0;
    }

    if entries.is_empty() {
        entries.push((0.0, project.name.replace(['\r', '\n'], " ")));
    }

    let mut out = String::new();
    for (t, title) in entries {
        let _ = writeln!(out, "{} {title}", format_chapter_ts(t));
    }
    out
}

/// Applies ordered secondary translations onto existing subtitle cues sorted chronologically.
/// Empty strings are skipped so callers can selectively leave cues monolingual.
pub fn apply_bilingual_translations(
    project: &mut TimelineProject,
    translations: &[String],
) -> usize {
    let mut idxs: Vec<usize> = (0..project.subtitle_track.len()).collect();
    idxs.sort_by(|&a, &b| {
        project.subtitle_track[a]
            .start_sec
            .total_cmp(&project.subtitle_track[b].start_sec)
    });
    let mut updated = 0_usize;
    for (pos, tr) in translations.iter().enumerate() {
        let Some(&sub_idx) = idxs.get(pos) else {
            break;
        };
        let clean = tr.trim();
        if clean.is_empty() {
            continue;
        }
        project.subtitle_track[sub_idx].secondary_text = Some(clean.to_string());
        updated += 1;
    }
    updated
}

fn parse_srt_ts(raw: &str) -> Option<f64> {
    let s = raw.trim().replace(',', ".");
    let mut parts = s.split(':');
    let h: f64 = parts.next()?.trim().parse().ok()?;
    let m: f64 = parts.next()?.trim().parse().ok()?;
    let sec: f64 = parts.next()?.trim().parse().ok()?;
    if parts.next().is_some() || !h.is_finite() || !m.is_finite() || !sec.is_finite() {
        return None;
    }
    Some(h * 3600.0 + m * 60.0 + sec)
}

/// Parses a standard or bilingual SubRip (`.srt`) string into `project.subtitle_track`.
/// Line 1 of each cue becomes `text`; remaining lines (joined by spaces) become `secondary_text`.
pub fn import_bilingual_srt(
    project: &mut TimelineProject,
    srt_text: &str,
    style: SubtitleStyle,
    position: SubtitlePosition,
) -> Result<Vec<String>, TimelineError> {
    let normalized = srt_text
        .strip_prefix('\u{feff}')
        .unwrap_or(srt_text)
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    let mut ids = Vec::new();

    for block in normalized.split("\n\n") {
        let lines: Vec<&str> = block
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .collect();
        if lines.is_empty() {
            continue;
        }
        let Some(ts_idx) = lines.iter().position(|l| l.contains("-->")) else {
            continue;
        };
        let Some((st_s, en_s)) = lines[ts_idx].split_once("-->") else {
            continue;
        };
        let (Some(start), Some(end)) = (parse_srt_ts(st_s), parse_srt_ts(en_s)) else {
            continue;
        };
        if end <= start + 0.05 {
            continue;
        }
        let text_lines = &lines[ts_idx + 1..];
        if text_lines.is_empty() {
            continue;
        }
        let primary = text_lines[0].to_string();
        let secondary = if text_lines.len() >= 2 {
            let joined = text_lines[1..].join(" ");
            if joined.trim().is_empty() {
                None
            } else {
                Some(joined)
            }
        } else {
            None
        };
        let id = project.add_subtitle(start, end, primary, style, position)?;
        if let Some(sec) = secondary
            && let Some(item) = project.subtitle_track.iter_mut().find(|s| s.id == id)
        {
            item.secondary_text = Some(sec);
        }
        ids.push(id);
    }
    Ok(ids)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SubtitleNormalizeReport {
    pub subtitles_scanned: usize,
    pub empty_removed: usize,
    pub overlaps_fixed: usize,
    pub out_of_bounds_clamped: usize,
    pub long_holds_trimmed: usize,
}

fn round2_t(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

/// Normalizes subtitle text/timing: removes empties, sorts chronologically, clamps to video bounds,
/// optionally trims long holds, enforces `min_gap_sec` between same-position lines, and clamps `TimedWord`s.
pub fn normalize_subtitles(
    project: &mut TimelineProject,
    min_gap_sec: f64,
    max_duration_sec: f64,
) -> SubtitleNormalizeReport {
    let gap = min_gap_sec.clamp(0.0, 0.25);
    let subtitles_scanned = project.subtitle_track.len();
    let mut empty_removed = 0_usize;
    let mut overlaps_fixed = 0_usize;
    let mut out_of_bounds_clamped = 0_usize;
    let mut long_holds_trimmed = 0_usize;

    project.subtitle_track.retain_mut(|sub| {
        sub.text = sub.text.trim().to_string();
        if let Some(ref sec) = sub.secondary_text {
            let trimmed = sec.trim().to_string();
            sub.secondary_text = (!trimmed.is_empty()).then_some(trimmed);
        }
        if sub.text.is_empty() {
            empty_removed += 1;
            false
        } else {
            true
        }
    });

    project.subtitle_track.sort_by(|a, b| {
        a.start_sec
            .total_cmp(&b.start_sec)
            .then_with(|| a.end_sec.total_cmp(&b.end_sec))
    });

    let video_dur = project.total_duration_sec();
    for sub in &mut project.subtitle_track {
        if video_dur > 0.25 {
            let mut clamped = false;
            if sub.end_sec > video_dur {
                sub.end_sec = round2_t(video_dur);
                clamped = true;
            }
            if sub.start_sec < 0.0 {
                sub.start_sec = 0.0;
                clamped = true;
            }
            if sub.start_sec >= sub.end_sec - 0.10 {
                sub.start_sec = round2_t((sub.end_sec - 0.15).max(0.0));
                clamped = true;
            }
            if clamped {
                out_of_bounds_clamped += 1;
            }
        }
        if max_duration_sec > 0.5 && sub.end_sec - sub.start_sec > max_duration_sec {
            sub.end_sec = round2_t(sub.start_sec + max_duration_sec);
            long_holds_trimmed += 1;
        }
    }

    for i in 1..project.subtitle_track.len() {
        let same_pos = project.subtitle_track[i - 1].position == project.subtitle_track[i].position;
        if !same_pos {
            continue;
        }
        let prev_start = project.subtitle_track[i - 1].start_sec;
        let prev_end = project.subtitle_track[i - 1].end_sec;
        let cur_start = project.subtitle_track[i].start_sec;
        if prev_end + gap > cur_start {
            let new_prev_end = round2_t((cur_start - gap).max(prev_start + 0.15));
            project.subtitle_track[i - 1].end_sec = new_prev_end;
            if project.subtitle_track[i - 1].end_sec + gap > project.subtitle_track[i].start_sec {
                let new_cur_start = round2_t(project.subtitle_track[i - 1].end_sec + gap);
                project.subtitle_track[i].start_sec = new_cur_start;
                if project.subtitle_track[i].end_sec < new_cur_start + 0.20 {
                    project.subtitle_track[i].end_sec = round2_t(new_cur_start + 0.20);
                }
            }
            overlaps_fixed += 1;
        }
    }

    for sub in &mut project.subtitle_track {
        for w in &mut sub.words {
            w.start_sec = w.start_sec.clamp(sub.start_sec, sub.end_sec);
            w.end_sec = w.end_sec.clamp(w.start_sec, sub.end_sec);
        }
    }

    SubtitleNormalizeReport {
        subtitles_scanned,
        empty_removed,
        overlaps_fixed,
        out_of_bounds_clamped,
        long_holds_trimmed,
    }
}
