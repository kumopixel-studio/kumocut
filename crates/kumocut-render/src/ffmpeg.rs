use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use kumocut_render_gpu::GpuRenderError;
use kumocut_text::TextRenderError;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum RenderError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("JSON parse error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("required binary '{0}' not found in PATH")]
    BinaryNotFound(String),
    #[error("command '{program}' failed (exit {code:?}): {stderr}")]
    CommandFailed {
        program: String,
        code: Option<i32>,
        stderr: String,
    },
    #[error("timeline error: {0}")]
    Timeline(String),
    #[error("media probe error: {0}")]
    Probe(String),
    #[error("GPU render error: {0}")]
    Gpu(#[from] GpuRenderError),
    #[error("vector text render error: {0}")]
    Text(#[from] TextRenderError),
    #[error("ASR error: {0}")]
    Asr(String),
    #[error("HTTP error: {0}")]
    Http(String),
}

pub fn ensure_ffmpeg() -> Result<(), RenderError> {
    check_binary("ffmpeg")
}

pub fn ensure_ffprobe() -> Result<(), RenderError> {
    check_binary("ffprobe")
}

fn check_binary(name: &str) -> Result<(), RenderError> {
    let status = Command::new(name).arg("-version").output();
    match status {
        Ok(out) if out.status.success() => Ok(()),
        _ => Err(RenderError::BinaryNotFound(name.to_string())),
    }
}

pub fn run_command(program: &str, args: &[String]) -> Result<Output, RenderError> {
    let output = Command::new(program).args(args).output().map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            RenderError::BinaryNotFound(program.to_string())
        } else {
            RenderError::Io(e)
        }
    })?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(RenderError::CommandFailed {
            program: program.to_string(),
            code: output.status.code(),
            stderr,
        });
    }
    Ok(output)
}

/// Escapes a filesystem path for use inside FFmpeg filter arguments (`ass=`, `lut3d=file=`, `drawtext=fontfile=`).
pub fn escape_ffmpeg_filter_path(path: &Path) -> String {
    let normalized = path.to_string_lossy().replace('\\', "/");
    let mut out = String::with_capacity(normalized.len() + 8);
    for ch in normalized.chars() {
        match ch {
            ':' | '\'' | '[' | ']' => {
                out.push('\\');
                out.push(ch);
            }
            _ => out.push(ch),
        }
    }
    out
}

/// Attempts to locate a usable system font file so `drawtext` does not rely on fontconfig.
pub fn find_default_font() -> Option<PathBuf> {
    let candidates = [
        // Windows
        r"C:\Windows\Fonts\arial.ttf",
        r"C:\Windows\Fonts\consola.ttf",
        r"C:\Windows\Fonts\segoeui.ttf",
        r"C:\Windows\Fonts\msyh.ttc",
        // macOS
        "/System/Library/Fonts/Supplemental/Arial.ttf",
        "/System/Library/Fonts/Menlo.ttc",
        "/Library/Fonts/Arial.ttf",
        // Linux
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
        "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
        "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
    ];
    for c in candidates {
        let p = PathBuf::from(c);
        if p.exists() {
            return Some(p);
        }
    }
    None
}
