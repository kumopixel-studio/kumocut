use std::path::{Path, PathBuf};

use cosmic_text::{FontSystem, SwashCache};
use kumocut_timeline::VectorOverlayItem;
use thiserror::Error;

pub mod components;

#[derive(Debug, Error)]
pub enum TextRenderError {
    #[error("invalid canvas dimensions {width}x{height}")]
    InvalidCanvasSize { width: u32, height: u32 },
    #[error("invalid overlay time range [{start_sec}, {end_sec}]")]
    InvalidTimeRange { start_sec: f64, end_sec: f64 },
    #[error("failed to load font file {path}: {source}")]
    FontLoad {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("failed to allocate pixmap {width}x{height}")]
    PixmapAllocation { width: u32, height: u32 },
    #[error("failed to encode overlay image: {0}")]
    ImageEncode(#[from] image::ImageError),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

/// Straight-alpha RGBA8 rasterized vector overlay ready for GPU or FFmpeg compositing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RasterizedOverlay {
    pub width: u32,
    pub height: u32,
    pub x_px: i32,
    pub y_px: i32,
    /// Straight RGBA8 pixel buffer (`width * height * 4` bytes).
    pub rgba: Vec<u8>,
}

/// Pure-Rust vector overlay and typography renderer backed by `cosmic-text` and `tiny-skia`.
pub struct TextRenderer {
    font_system: FontSystem,
    swash_cache: SwashCache,
}

impl std::fmt::Debug for TextRenderer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TextRenderer").finish_non_exhaustive()
    }
}

impl Default for TextRenderer {
    fn default() -> Self {
        Self::new()
    }
}

impl TextRenderer {
    /// Creates a new `TextRenderer` loading available system fonts.
    pub fn new() -> Self {
        Self {
            font_system: FontSystem::new(),
            swash_cache: SwashCache::new(),
        }
    }

    /// Loads an additional `.ttf` / `.otf` / `.ttc` font file into the font database.
    pub fn load_font_file(&mut self, path: &Path) -> Result<(), TextRenderError> {
        self.font_system
            .db_mut()
            .load_font_file(path)
            .map_err(|source| TextRenderError::FontLoad {
                path: path.to_path_buf(),
                source,
            })
    }

    /// Rasterizes a `VectorOverlayItem` at `time_sec` for a canvas of `canvas_w x canvas_h`.
    pub fn rasterize_vector_overlay(
        &mut self,
        item: &VectorOverlayItem,
        canvas_w: u32,
        canvas_h: u32,
        time_sec: f64,
    ) -> Result<RasterizedOverlay, TextRenderError> {
        components::rasterize_item(
            &mut self.font_system,
            &mut self.swash_cache,
            item,
            canvas_w,
            canvas_h,
            time_sec,
        )
    }
}

/// Convenience helper that creates a `TextRenderer` (optionally loading a custom font file)
/// and rasterizes a single `VectorOverlayItem`.
pub fn rasterize_vector_overlay(
    item: &VectorOverlayItem,
    canvas_w: u32,
    canvas_h: u32,
    time_sec: f64,
    custom_font: Option<&Path>,
) -> Result<RasterizedOverlay, TextRenderError> {
    let mut renderer = TextRenderer::new();
    if let Some(font_path) = custom_font {
        renderer.load_font_file(font_path)?;
    }
    renderer.rasterize_vector_overlay(item, canvas_w, canvas_h, time_sec)
}

/// Saves a `RasterizedOverlay` to a PNG file on disk (creating parent directories if needed).
pub fn save_overlay_png(overlay: &RasterizedOverlay, path: &Path) -> Result<(), TextRenderError> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }
    let img: image::RgbaImage =
        image::ImageBuffer::from_raw(overlay.width, overlay.height, overlay.rgba.clone()).ok_or(
            TextRenderError::PixmapAllocation {
                width: overlay.width,
                height: overlay.height,
            },
        )?;
    img.save_with_format(path, image::ImageFormat::Png)?;
    Ok(())
}
