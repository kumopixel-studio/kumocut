use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tract_onnx::prelude::*;

use crate::asr::default_whisper_model_dir;
use crate::ffmpeg::{RenderError, ensure_ffmpeg, run_command};
use crate::probe::probe_media;

pub const YUNET_MODEL_FILENAME: &str = "face_detection_yunet_2023mar.onnx";
pub const YUNET_MODEL_URL: &str = "https://github.com/opencv/opencv_zoo/raw/main/models/face_detection_yunet/face_detection_yunet_2023mar.onnx";

const INPUT_W: usize = 640;
const INPUT_H: usize = 640; // Native OpenCV Zoo YuNet 2023mar exported shape (strides 8/16/32 -> 80x80, 40x40, 20x20).

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FaceLandmarks {
    pub right_eye: [f32; 2],
    pub left_eye: [f32; 2],
    pub nose: [f32; 2],
    pub right_mouth: [f32; 2],
    pub left_mouth: [f32; 2],
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DetectedFace {
    /// Normalized `[x1, y1, x2, y2]` in `0.0..=1.0`.
    pub bbox_norm: [f32; 4],
    pub score: f32,
    #[serde(default)]
    pub landmarks: Option<FaceLandmarks>,
    /// Temporal luma-difference activity around the mouth region (`0.0..=1.0+`) for active-speaker locking.
    #[serde(default)]
    pub mouth_motion: f32,
    #[serde(default)]
    pub track_id: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FrameFaces {
    pub time_sec: f64,
    pub faces: Vec<DetectedFace>,
}

/// Returns the default local path for the cached MIT-licensed YuNet ONNX model.
pub fn default_face_model_path() -> PathBuf {
    default_whisper_model_dir().join(YUNET_MODEL_FILENAME)
}

/// Downloads the MIT-licensed OpenCV Zoo YuNet ONNX model (~233 KB) with atomic `.part` rename.
pub fn download_face_model(dest_dir: Option<&Path>) -> Result<PathBuf, RenderError> {
    let dest = dest_dir
        .map(|d| d.join(YUNET_MODEL_FILENAME))
        .unwrap_or_else(default_face_model_path);
    download_face_model_from_url(YUNET_MODEL_URL, &dest)
}

pub fn download_face_model_from_url(url: &str, dest: &Path) -> Result<PathBuf, RenderError> {
    if dest.exists() && dest.metadata().map(|m| m.len() > 1024).unwrap_or(false) {
        return Ok(dest.to_path_buf());
    }
    if let Some(parent) = dest.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }

    let _ = rustls::crypto::CryptoProvider::install_default(rustls_rustcrypto::provider());
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(120)))
        .build()
        .into();

    let mut resp = agent
        .get(url)
        .call()
        .map_err(|e| RenderError::Http(format!("GET {url}: {e}")))?;
    let part = dest.with_extension("onnx.part");
    let mut reader = resp.body_mut().as_reader();
    let mut file = fs::File::create(&part)?;
    let bytes = std::io::copy(&mut reader, &mut file)
        .map_err(|e| RenderError::Http(format!("download stream {url}: {e}")))?;
    if bytes < 1024 {
        let _ = fs::remove_file(&part);
        return Err(RenderError::Http(format!(
            "unexpectedly small face model download ({bytes} bytes) from {url}"
        )));
    }
    drop(file);
    fs::rename(&part, dest)?;
    Ok(dest.to_path_buf())
}

type TractPlan = SimplePlan<TypedFact, Box<dyn TypedOp>, Graph<TypedFact, Box<dyn TypedOp>>>;

pub struct YuNetDetector {
    plan: TractPlan,
    output_indices: [usize; 12],
}

impl YuNetDetector {
    pub fn load(model_path: &Path) -> Result<Self, RenderError> {
        if !model_path.exists() {
            return Err(RenderError::Probe(format!(
                "YuNet face model not found at {} (run `kumocut media download-face-model`)",
                model_path.display()
            )));
        }
        let raw_model = tract_onnx::onnx()
            .with_ignore_output_shapes(true)
            .model_for_path(model_path)
            .map_err(|e| RenderError::Probe(format!("load YuNet ONNX: {e}")))?
            .with_input_fact(
                0,
                InferenceFact::dt_shape(
                    f32::datum_type(),
                    tvec!(1, 3, INPUT_H as i64, INPUT_W as i64),
                ),
            )
            .map_err(|e| RenderError::Probe(format!("set YuNet input shape: {e}")))?;

        let typed = raw_model
            .into_typed()
            .map_err(|e| RenderError::Probe(format!("type-infer YuNet ONNX: {e:?}")))?;

        let names = [
            "cls_8", "cls_16", "cls_32", "obj_8", "obj_16", "obj_32", "bbox_8", "bbox_16",
            "bbox_32", "kps_8", "kps_16", "kps_32",
        ];
        let mut output_indices = [0_usize; 12];
        let out_outlets = typed
            .output_outlets()
            .map_err(|e| RenderError::Probe(format!("query YuNet output outlets: {e}")))?;
        for (slot, target_name) in names.iter().enumerate() {
            let mut found = None;
            for (oi, out_id) in out_outlets.iter().enumerate() {
                let node_name = &typed.node(out_id.node).name;
                if node_name == *target_name || node_name.contains(target_name) {
                    found = Some(oi);
                    break;
                }
            }
            output_indices[slot] = found.unwrap_or(slot);
        }

        let plan = typed
            .into_optimized()
            .map_err(|e| RenderError::Probe(format!("optimize YuNet ONNX: {e}")))?
            .into_runnable()
            .map_err(|e| RenderError::Probe(format!("compile YuNet ONNX plan: {e}")))?;

        Ok(Self {
            plan,
            output_indices,
        })
    }

    /// Runs pure-Rust YuNet inference on an `INPUT_W x INPUT_H` RGB24 frame buffer.
    pub fn detect_rgb(
        &self,
        rgb: &[u8],
        score_thresh: f32,
    ) -> Result<Vec<DetectedFace>, RenderError> {
        let plane = INPUT_W * INPUT_H;
        if rgb.len() < plane * 3 {
            return Err(RenderError::Probe(format!(
                "RGB buffer too small: got {}, need {}",
                rgb.len(),
                plane * 3
            )));
        }

        // OpenCV YuNet expects raw BGR float32 values in 0..=255, layout [1, 3, H, W].
        let mut bgr_nchw = vec![0.0_f32; plane * 3];
        for i in 0..plane {
            let r = rgb[i * 3] as f32;
            let g = rgb[i * 3 + 1] as f32;
            let b = rgb[i * 3 + 2] as f32;
            bgr_nchw[i] = b;
            bgr_nchw[plane + i] = g;
            bgr_nchw[plane * 2 + i] = r;
        }
        let tensor = Tensor::from_shape(&[1, 3, INPUT_H, INPUT_W], &bgr_nchw)
            .map_err(|e| RenderError::Probe(format!("build YuNet tensor: {e}")))?;
        let outputs = self
            .plan
            .run(tvec!(tensor.into()))
            .map_err(|e| RenderError::Probe(format!("run YuNet inference: {e}")))?;

        let strides = [8_usize, 16, 32];
        let mut candidates: Vec<DetectedFace> = Vec::new();
        for (si, &stride) in strides.iter().enumerate() {
            let cls_t = outputs[self.output_indices[si]]
                .to_array_view::<f32>()
                .map_err(|e| RenderError::Probe(format!("read cls_{stride}: {e}")))?;
            let obj_t = outputs[self.output_indices[3 + si]]
                .to_array_view::<f32>()
                .map_err(|e| RenderError::Probe(format!("read obj_{stride}: {e}")))?;
            let box_t = outputs[self.output_indices[6 + si]]
                .to_array_view::<f32>()
                .map_err(|e| RenderError::Probe(format!("read bbox_{stride}: {e}")))?;
            let kps_t = outputs[self.output_indices[9 + si]]
                .to_array_view::<f32>()
                .map_err(|e| RenderError::Probe(format!("read kps_{stride}: {e}")))?;

            let cls = cls_t.as_slice().unwrap_or(&[]);
            let obj = obj_t.as_slice().unwrap_or(&[]);
            let bbox = box_t.as_slice().unwrap_or(&[]);
            let kps = kps_t.as_slice().unwrap_or(&[]);

            let cols = INPUT_W / stride;
            let rows = INPUT_H / stride;
            let sf = stride as f32;
            let wf = INPUT_W as f32;
            let hf = INPUT_H as f32;

            for r in 0..rows {
                for c in 0..cols {
                    let idx = r * cols + c;
                    if idx >= cls.len() || idx >= obj.len() || idx * 4 + 3 >= bbox.len() {
                        continue;
                    }
                    let cs = cls[idx].clamp(0.0, 1.0);
                    let os = obj[idx].clamp(0.0, 1.0);
                    let score = (cs * os).sqrt();
                    if score < score_thresh {
                        continue;
                    }

                    let cx = (c as f32 + bbox[idx * 4]) * sf;
                    let cy = (r as f32 + bbox[idx * 4 + 1]) * sf;
                    let bw = bbox[idx * 4 + 2].clamp(-6.0, 6.0).exp() * sf;
                    let bh = bbox[idx * 4 + 3].clamp(-6.0, 6.0).exp() * sf;
                    let x1 = ((cx - bw * 0.5) / wf).clamp(0.0, 1.0);
                    let y1 = ((cy - bh * 0.5) / hf).clamp(0.0, 1.0);
                    let x2 = ((cx + bw * 0.5) / wf).clamp(0.0, 1.0);
                    let y2 = ((cy + bh * 0.5) / hf).clamp(0.0, 1.0);
                    if x2 <= x1 + 0.01 || y2 <= y1 + 0.01 {
                        continue;
                    }

                    let landmarks = if idx * 10 + 9 < kps.len() {
                        let pt = |m: usize| -> [f32; 2] {
                            let lx = ((c as f32 + kps[idx * 10 + m * 2]) * sf / wf).clamp(0.0, 1.0);
                            let ly =
                                ((r as f32 + kps[idx * 10 + m * 2 + 1]) * sf / hf).clamp(0.0, 1.0);
                            [round4(lx), round4(ly)]
                        };
                        Some(FaceLandmarks {
                            right_eye: pt(0),
                            left_eye: pt(1),
                            nose: pt(2),
                            right_mouth: pt(3),
                            left_mouth: pt(4),
                        })
                    } else {
                        None
                    };

                    candidates.push(DetectedFace {
                        bbox_norm: [round4(x1), round4(y1), round4(x2), round4(y2)],
                        score: round4(score),
                        landmarks,
                        mouth_motion: 0.0,
                        track_id: 0,
                    });
                }
            }
        }

        Ok(nms(candidates, 0.30, 12))
    }
}

/// Decodes frames at `320x192` `rgb24`, runs pure-Rust YuNet detection + 5 landmarks,
/// links faces across frames via IoU tracking (`track_id`), and computes per-face mouth motion.
pub fn detect_faces_in_clip(
    path: &Path,
    in_sec: f64,
    out_sec: f64,
    sample_fps: f64,
    model_path: Option<&Path>,
) -> Result<Vec<FrameFaces>, RenderError> {
    ensure_ffmpeg()?;
    if !path.exists() {
        return Err(RenderError::Probe(format!(
            "media file does not exist: {}",
            path.display()
        )));
    }
    let resolved_model = model_path
        .map(Path::to_path_buf)
        .unwrap_or_else(default_face_model_path);
    let detector = YuNetDetector::load(&resolved_model)?;

    let info = probe_media(path)?;
    let src_w = info.width.unwrap_or(INPUT_W as u32).max(1) as f32;
    let src_h = info.height.unwrap_or(INPUT_H as u32).max(1) as f32;
    // Aspect-preserving top-left letterbox onto 640x640 prevents vertical face distortion!
    let scale_factor = (INPUT_W as f32 / src_w).min(INPUT_H as f32 / src_h);
    let content_w_norm = ((src_w * scale_factor) / INPUT_W as f32).clamp(0.05, 1.0);
    let content_h_norm = ((src_h * scale_factor) / INPUT_H as f32).clamp(0.05, 1.0);

    let start = in_sec.max(0.0);
    let dur = (out_sec - start).max(0.1);
    let fps = sample_fps.clamp(1.0, 10.0);
    let frame_bytes = INPUT_W * INPUT_H * 3;

    let args = vec![
        "-v".to_string(),
        "error".to_string(),
        "-ss".to_string(),
        format!("{start:.4}"),
        "-t".to_string(),
        format!("{dur:.4}"),
        "-i".to_string(),
        path.to_string_lossy().to_string(),
        "-vf".to_string(),
        format!(
            "fps={fps:.4},scale={INPUT_W}:{INPUT_H}:force_original_aspect_ratio=decrease,pad={INPUT_W}:{INPUT_H}:0:0:black"
        ),
        "-an".to_string(),
        "-f".to_string(),
        "rawvideo".to_string(),
        "-pix_fmt".to_string(),
        "rgb24".to_string(),
        "-".to_string(),
    ];
    let out = run_command("ffmpeg", &args)?;
    let n_frames = out.stdout.len() / frame_bytes;
    if n_frames == 0 {
        return Ok(Vec::new());
    }

    let mut results = Vec::with_capacity(n_frames);
    let mut prev_luma: Option<Vec<f32>> = None;
    let mut cur_luma = vec![0.0_f32; INPUT_W * INPUT_H];
    let mut prev_tracks: Vec<(usize, [f32; 4])> = Vec::new();
    let mut next_track_id = 1_usize;

    for f in 0..n_frames {
        let base = f * frame_bytes;
        let rgb = &out.stdout[base..base + frame_bytes];
        for i in 0..(INPUT_W * INPUT_H) {
            cur_luma[i] = 0.299 * rgb[i * 3] as f32
                + 0.587 * rgb[i * 3 + 1] as f32
                + 0.114 * rgb[i * 3 + 2] as f32;
        }

        let mut faces = detector.detect_rgb(rgb, 0.50)?;
        // Un-letterbox coordinates from top-left 640x640 canvas back to source normalized 0..=1.
        for face in &mut faces {
            face.bbox_norm = [
                round4((face.bbox_norm[0] / content_w_norm).clamp(0.0, 1.0)),
                round4((face.bbox_norm[1] / content_h_norm).clamp(0.0, 1.0)),
                round4((face.bbox_norm[2] / content_w_norm).clamp(0.0, 1.0)),
                round4((face.bbox_norm[3] / content_h_norm).clamp(0.0, 1.0)),
            ];
            if let Some(ref mut lm) = face.landmarks {
                let unpad = |pt: &mut [f32; 2]| {
                    pt[0] = round4((pt[0] / content_w_norm).clamp(0.0, 1.0));
                    pt[1] = round4((pt[1] / content_h_norm).clamp(0.0, 1.0));
                };
                unpad(&mut lm.right_eye);
                unpad(&mut lm.left_eye);
                unpad(&mut lm.nose);
                unpad(&mut lm.right_mouth);
                unpad(&mut lm.left_mouth);
            }
        }

        // Match each face to prior frame track via IoU; assign fresh ID otherwise.
        let mut used_prev = vec![false; prev_tracks.len()];
        let mut new_tracks = Vec::with_capacity(faces.len());
        for face in &mut faces {
            let mut best_i = None;
            let mut best_iou = 0.22_f32;
            for (pi, &(_, pb)) in prev_tracks.iter().enumerate() {
                if used_prev[pi] {
                    continue;
                }
                let score = bbox_iou(face.bbox_norm, pb);
                if score > best_iou {
                    best_iou = score;
                    best_i = Some(pi);
                }
            }
            if let Some(pi) = best_i {
                used_prev[pi] = true;
                face.track_id = prev_tracks[pi].0;
            } else {
                face.track_id = next_track_id;
                next_track_id += 1;
            }
            new_tracks.push((face.track_id, face.bbox_norm));

            // Compute mouth-ROI motion energy relative to previous frame (mapped into letterbox canvas).
            if let Some(pl) = &prev_luma {
                face.mouth_motion = round4(mouth_roi_motion(
                    face,
                    pl,
                    &cur_luma,
                    content_w_norm,
                    content_h_norm,
                ));
            }
        }
        prev_tracks = new_tracks;
        match &mut prev_luma {
            Some(pl) => pl.copy_from_slice(&cur_luma),
            None => prev_luma = Some(cur_luma.clone()),
        }

        results.push(FrameFaces {
            time_sec: ((f as f64 / fps) * 1000.0).round() / 1000.0,
            faces,
        });
    }

    Ok(results)
}

fn mouth_roi_motion(
    face: &DetectedFace,
    prev_luma: &[f32],
    cur_luma: &[f32],
    content_w_norm: f32,
    content_h_norm: f32,
) -> f32 {
    let cw = (content_w_norm * (INPUT_W - 1) as f32).max(1.0);
    let ch = (content_h_norm * (INPUT_H - 1) as f32).max(1.0);
    let [x1, y1, x2, y2] = face.bbox_norm;
    let (mx1, my1, mx2, my2) = if let Some(ref lm) = face.landmarks {
        let min_x = lm.right_mouth[0].min(lm.left_mouth[0]);
        let max_x = lm.right_mouth[0].max(lm.left_mouth[0]);
        let mid_y = (lm.right_mouth[1] + lm.left_mouth[1]) * 0.5;
        let pad_x = ((max_x - min_x) * 0.35).max(0.015);
        let pad_y = ((y2 - y1) * 0.14).max(0.015);
        (
            ((min_x - pad_x).clamp(0.0, 1.0) * cw) as usize,
            ((mid_y - pad_y).clamp(0.0, 1.0) * ch) as usize,
            ((max_x + pad_x).clamp(0.0, 1.0) * cw) as usize,
            ((mid_y + pad_y).clamp(0.0, 1.0) * ch) as usize,
        )
    } else {
        let fh = y2 - y1;
        (
            ((x1 + (x2 - x1) * 0.2) * cw) as usize,
            ((y1 + fh * 0.62) * ch) as usize,
            ((x2 - (x2 - x1) * 0.2) * cw) as usize,
            ((y2 - fh * 0.05) * ch) as usize,
        )
    };
    if mx2 <= mx1 || my2 <= my1 {
        return 0.0;
    }
    let mut diff_sum = 0.0_f32;
    let mut count = 0_usize;
    for y in my1..=my2.min(INPUT_H - 1) {
        for x in mx1..=mx2.min(INPUT_W - 1) {
            let idx = y * INPUT_W + x;
            diff_sum += (cur_luma[idx] - prev_luma[idx]).abs();
            count += 1;
        }
    }
    if count == 0 {
        0.0
    } else {
        (diff_sum / (count as f32 * 25.0)).clamp(0.0, 2.0)
    }
}

fn nms(mut dets: Vec<DetectedFace>, iou_thresh: f32, max_keep: usize) -> Vec<DetectedFace> {
    dets.sort_by(|a, b| b.score.total_cmp(&a.score));
    let mut keep: Vec<DetectedFace> = Vec::new();
    for d in dets {
        if keep
            .iter()
            .any(|k| bbox_iou(k.bbox_norm, d.bbox_norm) > iou_thresh)
        {
            continue;
        }
        keep.push(d);
        if keep.len() >= max_keep {
            break;
        }
    }
    keep
}

fn bbox_iou(a: [f32; 4], b: [f32; 4]) -> f32 {
    let ix1 = a[0].max(b[0]);
    let iy1 = a[1].max(b[1]);
    let ix2 = a[2].min(b[2]);
    let iy2 = a[3].min(b[3]);
    let iw = (ix2 - ix1).max(0.0);
    let ih = (iy2 - iy1).max(0.0);
    let inter = iw * ih;
    let area_a = (a[2] - a[0]).max(0.0) * (a[3] - a[1]).max(0.0);
    let area_b = (b[2] - b[0]).max(0.0) * (b[3] - b[1]).max(0.0);
    let union = area_a + area_b - inter;
    if union <= 1e-6 { 0.0 } else { inter / union }
}

fn round4(v: f32) -> f32 {
    (v * 10000.0).round() / 10000.0
}
