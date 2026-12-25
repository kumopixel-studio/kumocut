//! `wgpu` + WGSL GPU shader rendering engine for `kumocut`.
//!
//! Provides headless GPU initialization (with automatic fallback adapter support),
//! 18 MIT-licensed `gl-transitions` ported to WGSL, 10 post-processing effects,
//! RGBA alpha-over compositing, and full `TimelineProject` single-frame rendering.

pub mod shaders;

use std::collections::HashMap;
use std::num::NonZeroU64;

use bytemuck::{Pod, Zeroable};
use kumocut_timeline::{
    BlendMode, ChromaKeyConfig, EffectKind, FitMode, KeyframeProperty, OverlayClip, TimelineError,
    TimelineProject, TransitionKind, VectorOverlayItem, effective_transition_overlap_sec,
    evaluate_keyframes,
};
use thiserror::Error;

use crate::shaders::{ALL_TRANSITION_KINDS, POST_FX_WGSL, transition_index, transition_wgsl};

#[derive(Debug, Error)]
pub enum GpuRenderError {
    #[error("no suitable GPU adapter found (including software fallback)")]
    AdapterNotFound,
    #[error("GPU device initialization failed: {0}")]
    DeviceError(String),
    #[error("invalid frame dimensions: {width}x{height}")]
    InvalidDimensions { width: u32, height: u32 },
    #[error("RGBA buffer size mismatch: expected {expected} bytes, got {actual} bytes")]
    BufferSizeMismatch { expected: usize, actual: usize },
    #[error("invalid color specification: '{0}'")]
    InvalidColor(String),
    #[error("GPU readback failed: {0}")]
    Readback(String),
    #[error("timeline error: {0}")]
    Timeline(#[from] TimelineError),
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct TransitionUniforms {
    pub progress: f32,
    pub width: f32,
    pub height: f32,
    pub ratio: f32,
    pub p0: f32,
    pub p1: f32,
    pub p2: f32,
    pub p3: f32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
struct EffectUniforms {
    kind: u32,
    _pad0: u32,
    progress: f32,
    intensity: f32,
    width: f32,
    height: f32,
    p0: f32,
    p1: f32,
}

pub struct GpuRenderer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    sampler: wgpu::Sampler,
    transition_bind_group_layout: wgpu::BindGroupLayout,
    transition_pipelines: Vec<wgpu::RenderPipeline>,
    effect_bind_group_layout: wgpu::BindGroupLayout,
    effect_pipeline: wgpu::RenderPipeline,
    adapter_info: wgpu::AdapterInfo,
}

impl std::fmt::Debug for GpuRenderer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GpuRenderer")
            .field("adapter_name", &self.adapter_info.name)
            .field("backend", &self.adapter_info.backend)
            .field("device_type", &self.adapter_info.device_type)
            .finish()
    }
}

impl GpuRenderer {
    /// Initializes a headless `wgpu` renderer, trying a default hardware/system adapter
    /// first and automatically falling back to `force_fallback_adapter: true` (e.g. DX12 WARP
    /// on Windows or software Vulkan on headless Linux) when needed.
    pub fn new_headless() -> Result<Self, GpuRenderError> {
        let instance =
            wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());

        let (adapter, device, queue) = Self::acquire_adapter_and_device(&instance, false)
            .or_else(|_| Self::acquire_adapter_and_device(&instance, true))?;

        let adapter_info = adapter.get_info();

        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("kumocut_linear_sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            ..Default::default()
        });

        let transition_bind_group_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("kumocut_transition_bgl"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Uniform,
                            has_dynamic_offset: false,
                            min_binding_size: NonZeroU64::new(
                                std::mem::size_of::<TransitionUniforms>() as u64,
                            ),
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: true },
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 2,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: true },
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 3,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                        count: None,
                    },
                ],
            });

        let transition_pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("kumocut_transition_pl"),
                bind_group_layouts: &[Some(&transition_bind_group_layout)],
                immediate_size: 0,
            });

        let mut transition_pipelines = Vec::with_capacity(ALL_TRANSITION_KINDS.len());
        for kind in ALL_TRANSITION_KINDS {
            let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("kumocut_transition_shader"),
                source: wgpu::ShaderSource::Wgsl(transition_wgsl(kind).into()),
            });
            let pipeline = Self::create_fullscreen_pipeline(
                &device,
                &transition_pipeline_layout,
                &shader,
                "kumocut_transition_pipeline",
            );
            transition_pipelines.push(pipeline);
        }

        let effect_bind_group_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("kumocut_effect_bgl"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Uniform,
                            has_dynamic_offset: false,
                            min_binding_size: NonZeroU64::new(
                                std::mem::size_of::<EffectUniforms>() as u64,
                            ),
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: true },
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 2,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                        count: None,
                    },
                ],
            });

        let effect_pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("kumocut_effect_pl"),
                bind_group_layouts: &[Some(&effect_bind_group_layout)],
                immediate_size: 0,
            });
        let effect_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("kumocut_post_fx_shader"),
            source: wgpu::ShaderSource::Wgsl(POST_FX_WGSL.into()),
        });
        let effect_pipeline = Self::create_fullscreen_pipeline(
            &device,
            &effect_pipeline_layout,
            &effect_shader,
            "kumocut_effect_pipeline",
        );

        Ok(Self {
            device,
            queue,
            sampler,
            transition_bind_group_layout,
            transition_pipelines,
            effect_bind_group_layout,
            effect_pipeline,
            adapter_info,
        })
    }

    pub fn adapter_info(&self) -> &wgpu::AdapterInfo {
        &self.adapter_info
    }

    fn acquire_adapter_and_device(
        instance: &wgpu::Instance,
        force_fallback_adapter: bool,
    ) -> Result<(wgpu::Adapter, wgpu::Device, wgpu::Queue), GpuRenderError> {
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: None,
            force_fallback_adapter,
            apply_limit_buckets: false,
        }))
        .map_err(|_| GpuRenderError::AdapterNotFound)?;

        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("kumocut_headless_device"),
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits()),
            experimental_features: wgpu::ExperimentalFeatures::disabled(),
            memory_hints: wgpu::MemoryHints::default(),
            trace: wgpu::Trace::Off,
            default_queue: wgpu::QueueDescriptor::default(),
        }))
        .map_err(|e| GpuRenderError::DeviceError(e.to_string()))?;

        Ok((adapter, device, queue))
    }

    fn create_fullscreen_pipeline(
        device: &wgpu::Device,
        layout: &wgpu::PipelineLayout,
        shader: &wgpu::ShaderModule,
        label: &str,
    ) -> wgpu::RenderPipeline {
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(label),
            layout: Some(layout),
            vertex: wgpu::VertexState {
                module: shader,
                entry_point: Some("vs_main"),
                buffers: &[],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: shader,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                strip_index_format: None,
                front_face: wgpu::FrontFace::Ccw,
                cull_mode: None,
                unclipped_depth: false,
                polygon_mode: wgpu::PolygonMode::Fill,
                conservative: false,
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        })
    }

    fn validate_rgba_buffer(rgba: &[u8], width: u32, height: u32) -> Result<(), GpuRenderError> {
        if width == 0 || height == 0 {
            return Err(GpuRenderError::InvalidDimensions { width, height });
        }
        let expected = (width as usize)
            .checked_mul(height as usize)
            .and_then(|n| n.checked_mul(4))
            .ok_or(GpuRenderError::InvalidDimensions { width, height })?;
        if rgba.len() != expected {
            return Err(GpuRenderError::BufferSizeMismatch {
                expected,
                actual: rgba.len(),
            });
        }
        Ok(())
    }

    fn upload_rgba_texture(
        &self,
        rgba: &[u8],
        width: u32,
        height: u32,
        label: &str,
    ) -> wgpu::Texture {
        let size = wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        };
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(4 * width),
                rows_per_image: Some(height),
            },
            size,
        );
        texture
    }

    fn create_render_target(&self, width: u32, height: u32) -> wgpu::Texture {
        self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("kumocut_render_target"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
            texture_binding_view_dimension: None,
        })
    }

    fn readback_texture(
        &self,
        texture: &wgpu::Texture,
        width: u32,
        height: u32,
    ) -> Result<Vec<u8>, GpuRenderError> {
        let unpadded_bytes_per_row = 4 * width;
        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let padded_bytes_per_row = unpadded_bytes_per_row.div_ceil(align) * align;
        let buffer_size = u64::from(padded_bytes_per_row) * u64::from(height);

        let readback_buf = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("kumocut_readback_buffer"),
            size: buffer_size,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });

        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("kumocut_readback_encoder"),
            });
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &readback_buf,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded_bytes_per_row),
                    rows_per_image: Some(height),
                },
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        self.queue.submit(Some(encoder.finish()));

        let slice = readback_buf.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |res| {
            let _ = tx.send(res);
        });
        let _ = self.device.poll(wgpu::PollType::wait_indefinitely());
        rx.recv()
            .map_err(|e| GpuRenderError::Readback(e.to_string()))?
            .map_err(|e| GpuRenderError::Readback(e.to_string()))?;

        let mapped = slice
            .get_mapped_range()
            .map_err(|e| GpuRenderError::Readback(e.to_string()))?;
        let mut out = vec![0u8; (unpadded_bytes_per_row as usize) * (height as usize)];
        for row in 0..height as usize {
            let src_start = row * (padded_bytes_per_row as usize);
            let src_end = src_start + (unpadded_bytes_per_row as usize);
            let dst_start = row * (unpadded_bytes_per_row as usize);
            let dst_end = dst_start + (unpadded_bytes_per_row as usize);
            out[dst_start..dst_end].copy_from_slice(&mapped[src_start..src_end]);
        }
        drop(mapped);
        readback_buf.unmap();
        Ok(out)
    }

    /// Renders a GPU transition between two equal-sized RGBA8 frames at `progress` in `[0.0, 1.0]`.
    pub fn render_transition_rgba(
        &mut self,
        kind: TransitionKind,
        from_rgba: &[u8],
        to_rgba: &[u8],
        width: u32,
        height: u32,
        progress: f32,
    ) -> Result<Vec<u8>, GpuRenderError> {
        Self::validate_rgba_buffer(from_rgba, width, height)?;
        Self::validate_rgba_buffer(to_rgba, width, height)?;

        let from_tex = self.upload_rgba_texture(from_rgba, width, height, "kumocut_from_tex");
        let to_tex = self.upload_rgba_texture(to_rgba, width, height, "kumocut_to_tex");
        let target_tex = self.create_render_target(width, height);

        let from_view = from_tex.create_view(&wgpu::TextureViewDescriptor::default());
        let to_view = to_tex.create_view(&wgpu::TextureViewDescriptor::default());
        let target_view = target_tex.create_view(&wgpu::TextureViewDescriptor::default());

        let uniforms = TransitionUniforms {
            progress: progress.clamp(0.0, 1.0),
            width: width as f32,
            height: height as f32,
            ratio: (width as f32) / (height as f32).max(1.0),
            p0: 0.0,
            p1: 0.0,
            p2: 0.0,
            p3: 0.0,
        };
        let uniform_buf = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("kumocut_transition_uniforms"),
            size: std::mem::size_of::<TransitionUniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.queue
            .write_buffer(&uniform_buf, 0, bytemuck::bytes_of(&uniforms));

        let bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("kumocut_transition_bg"),
            layout: &self.transition_bind_group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniform_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&from_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&to_view),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
            ],
        });

        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("kumocut_transition_encoder"),
            });
        {
            let mut rpass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("kumocut_transition_pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &target_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            rpass.set_pipeline(&self.transition_pipelines[transition_index(kind)]);
            rpass.set_bind_group(0, &bind_group, &[]);
            rpass.draw(0..3, 0..1);
        }
        self.queue.submit(Some(encoder.finish()));

        self.readback_texture(&target_tex, width, height)
    }

    /// Applies a GPU post-processing effect (`EffectKind`) to an RGBA8 frame at `progress` in `[0.0, 1.0]`.
    pub fn apply_effect_rgba(
        &mut self,
        kind: &EffectKind,
        frame_rgba: &[u8],
        width: u32,
        height: u32,
        progress: f32,
    ) -> Result<Vec<u8>, GpuRenderError> {
        Self::validate_rgba_buffer(frame_rgba, width, height)?;

        let (kind_id, intensity) = match *kind {
            EffectKind::FlashWhite { opacity, .. } => (0u32, opacity),
            EffectKind::FlashRed { opacity, .. } => (1u32, opacity),
            EffectKind::Shake { intensity, .. } => (2u32, intensity),
            EffectKind::FadeIn { .. } => (3u32, 1.0),
            EffectKind::FadeOut { .. } => (4u32, 1.0),
            EffectKind::ZoomPunch { scale, .. } => (5u32, scale),
            EffectKind::Vignette { intensity, .. } => (6u32, intensity),
            EffectKind::ChromaticAberration { intensity, .. } => (7u32, intensity),
            EffectKind::Grayscale { .. } => (8u32, 1.0),
            EffectKind::Blur { radius, .. } => (9u32, radius),
            EffectKind::GlowBloom { intensity, .. } => (0u32, (intensity * 0.35).clamp(0.05, 0.8)),
            EffectKind::WhipBlur { strength, .. } => (9u32, (strength * 0.35).clamp(1.0, 24.0)),
            EffectKind::FlashExposure { intensity, .. } => {
                (0u32, (intensity * 0.85).clamp(0.05, 1.0))
            }
            EffectKind::LightSweep { intensity, .. } => (0u32, (intensity * 0.45).clamp(0.05, 0.8)),
            EffectKind::FilmHalation { intensity, .. } => {
                (0u32, (intensity * 0.4).clamp(0.05, 0.7))
            }
            EffectKind::RgbGlitch { intensity, .. } => (7u32, intensity),
            EffectKind::CameraImpact { intensity, .. } => {
                (2u32, (intensity * 120.0).clamp(4.0, 28.0))
            }
            EffectKind::ColorPulse { intensity, .. } => {
                (0u32, (intensity * 0.45).clamp(0.05, 0.85))
            }
        };

        let frame_tex = self.upload_rgba_texture(frame_rgba, width, height, "kumocut_fx_src_tex");
        let target_tex = self.create_render_target(width, height);
        let frame_view = frame_tex.create_view(&wgpu::TextureViewDescriptor::default());
        let target_view = target_tex.create_view(&wgpu::TextureViewDescriptor::default());

        let uniforms = EffectUniforms {
            kind: kind_id,
            _pad0: 0,
            progress: progress.clamp(0.0, 1.0),
            intensity,
            width: width as f32,
            height: height as f32,
            p0: 0.0,
            p1: 0.0,
        };
        let uniform_buf = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("kumocut_fx_uniforms"),
            size: std::mem::size_of::<EffectUniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.queue
            .write_buffer(&uniform_buf, 0, bytemuck::bytes_of(&uniforms));

        let bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("kumocut_fx_bg"),
            layout: &self.effect_bind_group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniform_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&frame_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
            ],
        });

        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("kumocut_fx_encoder"),
            });
        {
            let mut rpass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("kumocut_fx_pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &target_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            rpass.set_pipeline(&self.effect_pipeline);
            rpass.set_bind_group(0, &bind_group, &[]);
            rpass.draw(0..3, 0..1);
        }
        self.queue.submit(Some(encoder.finish()));

        self.readback_texture(&target_tex, width, height)
    }

    /// Straight-RGBA alpha-over composites `overlay_rgba` onto `base_rgba` at `(x, y)` with `opacity`.
    #[allow(clippy::too_many_arguments)]
    pub fn composite_rgba(
        &mut self,
        base_rgba: &mut [u8],
        canvas_w: u32,
        canvas_h: u32,
        overlay_rgba: &[u8],
        ov_w: u32,
        ov_h: u32,
        x: i32,
        y: i32,
        opacity: f32,
    ) -> Result<(), GpuRenderError> {
        Self::validate_rgba_buffer(base_rgba, canvas_w, canvas_h)?;
        Self::validate_rgba_buffer(overlay_rgba, ov_w, ov_h)?;
        composite_blend_rgba(
            base_rgba,
            canvas_w,
            canvas_h,
            overlay_rgba,
            ov_w,
            ov_h,
            x,
            y,
            opacity,
            BlendMode::Normal,
        );
        Ok(())
    }

    /// Renders a single frame of `project` at `time_sec` using decoded source RGBA frames and
    /// rasterized vector overlays (`(&VectorOverlayItem, rgba, width, height)`).
    pub fn render_project_frame_rgba(
        &mut self,
        project: &TimelineProject,
        time_sec: f64,
        decoded_sources: &HashMap<String, (Vec<u8>, u32, u32)>,
        vector_overlays: &[(&VectorOverlayItem, &[u8], u32, u32)],
    ) -> Result<Vec<u8>, GpuRenderError> {
        let canvas_w = project.canvas.width;
        let canvas_h = project.canvas.height;
        if canvas_w == 0 || canvas_h == 0 {
            return Err(GpuRenderError::InvalidDimensions {
                width: canvas_w,
                height: canvas_h,
            });
        }

        let bg = parse_hex_rgba(&project.canvas.background_color).unwrap_or([0, 0, 0, 255]);
        let mut frame = create_solid_canvas(canvas_w, canvas_h, bg);

        let spans = project.inspect().video_clips;

        // Check if `time_sec` falls inside a transition overlap between clip i and clip i+1.
        let mut rendered_transition = false;
        for (i, tr) in project.transitions.iter().filter_map(|t| {
            let idx = t.after_clip_index;
            if idx + 1 < project.video_track.len() && idx + 1 < spans.len() {
                Some((idx, t))
            } else {
                None
            }
        }) {
            let left_clip = &project.video_track[i];
            let right_clip = &project.video_track[i + 1];
            let overlap = effective_transition_overlap_sec(
                left_clip.duration_sec(),
                right_clip.duration_sec(),
                tr.duration_sec,
            );
            if overlap <= 0.0 {
                continue;
            }
            let overlap_start = spans[i + 1].timeline_start_sec;
            let overlap_end = overlap_start + overlap;
            if time_sec >= overlap_start && time_sec <= overlap_end {
                let left_local_t = (time_sec - spans[i].timeline_start_sec).max(0.0);
                let right_local_t = (time_sec - spans[i + 1].timeline_start_sec).max(0.0);
                let left_buf = render_clip_to_canvas(
                    left_clip,
                    left_local_t,
                    canvas_w,
                    canvas_h,
                    bg,
                    decoded_sources,
                )?;
                let right_buf = render_clip_to_canvas(
                    right_clip,
                    right_local_t,
                    canvas_w,
                    canvas_h,
                    bg,
                    decoded_sources,
                )?;
                let progress = ((time_sec - overlap_start) / overlap).clamp(0.0, 1.0) as f32;
                frame = self.render_transition_rgba(
                    tr.kind, &left_buf, &right_buf, canvas_w, canvas_h, progress,
                )?;
                rendered_transition = true;
                break;
            }
        }

        if !rendered_transition {
            for (i, span) in spans.iter().enumerate() {
                if time_sec >= span.timeline_start_sec && time_sec <= span.timeline_end_sec {
                    let clip = &project.video_track[i];
                    let local_t = (time_sec - span.timeline_start_sec).max(0.0);
                    frame = render_clip_to_canvas(
                        clip,
                        local_t,
                        canvas_w,
                        canvas_h,
                        bg,
                        decoded_sources,
                    )?;
                    break;
                }
            }
        }

        // Composite active overlay_track clips in declaration order.
        for ov in &project.overlay_track {
            let dur = ov.duration_sec();
            if dur <= 0.0
                || time_sec < ov.timeline_start_sec
                || time_sec > ov.timeline_start_sec + dur
            {
                continue;
            }
            if let Some((src_rgba, src_w, src_h)) = decoded_sources.get(&ov.source) {
                Self::validate_rgba_buffer(src_rgba, *src_w, *src_h)?;
                composite_overlay_clip(
                    &mut frame,
                    canvas_w,
                    canvas_h,
                    ov,
                    time_sec - ov.timeline_start_sec,
                    src_rgba,
                    *src_w,
                    *src_h,
                );
            }
        }

        // Apply active post-processing effects via GPU shaders.
        for fx in &project.effects {
            let dur = fx.kind.duration_sec();
            if dur <= 0.0 || time_sec < fx.start_sec || time_sec > fx.start_sec + dur {
                continue;
            }
            let progress = ((time_sec - fx.start_sec) / dur).clamp(0.0, 1.0) as f32;
            frame = self.apply_effect_rgba(&fx.kind, &frame, canvas_w, canvas_h, progress)?;
        }

        // Composite active vector overlays.
        for &(item, ov_rgba, ov_w, ov_h) in vector_overlays {
            if time_sec < item.start_sec || time_sec > item.end_sec {
                continue;
            }
            Self::validate_rgba_buffer(ov_rgba, ov_w, ov_h)?;
            let local_t = (time_sec - item.start_sec).max(0.0);
            let norm_x = evaluate_keyframes(&item.keyframes, KeyframeProperty::X, local_t, item.x);
            let norm_y = evaluate_keyframes(&item.keyframes, KeyframeProperty::Y, local_t, item.y);
            let opacity =
                evaluate_keyframes(&item.keyframes, KeyframeProperty::Opacity, local_t, 1.0)
                    .clamp(0.0, 1.0) as f32;
            let x_px = (norm_x * f64::from(canvas_w) - f64::from(ov_w) * 0.5).round() as i32;
            let y_px = (norm_y * f64::from(canvas_h) - f64::from(ov_h) * 0.5).round() as i32;
            self.composite_rgba(
                &mut frame, canvas_w, canvas_h, ov_rgba, ov_w, ov_h, x_px, y_px, opacity,
            )?;
        }

        Ok(frame)
    }
}

fn create_solid_canvas(width: u32, height: u32, rgba: [u8; 4]) -> Vec<u8> {
    let mut out = vec![0u8; (width as usize) * (height as usize) * 4];
    for px in out.as_chunks_mut::<4>().0 {
        px.copy_from_slice(&rgba);
    }
    out
}

fn parse_hex_rgba(raw: &str) -> Result<[u8; 4], GpuRenderError> {
    let s = raw
        .trim()
        .strip_prefix('#')
        .or_else(|| raw.trim().strip_prefix("0x"))
        .or_else(|| raw.trim().strip_prefix("0X"))
        .unwrap_or_else(|| raw.trim());
    match s.len() {
        6 => {
            let r = u8::from_str_radix(&s[0..2], 16)
                .map_err(|_| GpuRenderError::InvalidColor(raw.to_string()))?;
            let g = u8::from_str_radix(&s[2..4], 16)
                .map_err(|_| GpuRenderError::InvalidColor(raw.to_string()))?;
            let b = u8::from_str_radix(&s[4..6], 16)
                .map_err(|_| GpuRenderError::InvalidColor(raw.to_string()))?;
            Ok([r, g, b, 255])
        }
        8 => {
            let r = u8::from_str_radix(&s[0..2], 16)
                .map_err(|_| GpuRenderError::InvalidColor(raw.to_string()))?;
            let g = u8::from_str_radix(&s[2..4], 16)
                .map_err(|_| GpuRenderError::InvalidColor(raw.to_string()))?;
            let b = u8::from_str_radix(&s[4..6], 16)
                .map_err(|_| GpuRenderError::InvalidColor(raw.to_string()))?;
            let a = u8::from_str_radix(&s[6..8], 16)
                .map_err(|_| GpuRenderError::InvalidColor(raw.to_string()))?;
            Ok([r, g, b, a])
        }
        _ => Err(GpuRenderError::InvalidColor(raw.to_string())),
    }
}

fn render_clip_to_canvas(
    clip: &kumocut_timeline::VideoClip,
    local_t_sec: f64,
    canvas_w: u32,
    canvas_h: u32,
    bg: [u8; 4],
    decoded_sources: &HashMap<String, (Vec<u8>, u32, u32)>,
) -> Result<Vec<u8>, GpuRenderError> {
    let mut canvas = create_solid_canvas(canvas_w, canvas_h, bg);
    let Some((src_rgba, src_w, src_h)) = decoded_sources.get(&clip.source) else {
        return Ok(canvas);
    };
    GpuRenderer::validate_rgba_buffer(src_rgba, *src_w, *src_h)?;

    let kf_scale =
        evaluate_keyframes(&clip.keyframes, KeyframeProperty::Scale, local_t_sec, 1.0).max(0.01);
    let kf_x = evaluate_keyframes(&clip.keyframes, KeyframeProperty::X, local_t_sec, 0.0);
    let kf_y = evaluate_keyframes(&clip.keyframes, KeyframeProperty::Y, local_t_sec, 0.0);
    let kf_opacity =
        evaluate_keyframes(&clip.keyframes, KeyframeProperty::Opacity, local_t_sec, 1.0)
            .clamp(0.0, 1.0) as f32;
    let kf_rot_rad = evaluate_keyframes(
        &clip.keyframes,
        KeyframeProperty::RotationDeg,
        local_t_sec,
        0.0,
    )
    .to_radians();

    let base_scale =
        match clip.fit_mode {
            FitMode::Cover => (f64::from(canvas_w) / f64::from(*src_w))
                .max(f64::from(canvas_h) / f64::from(*src_h)),
            FitMode::Contain | FitMode::BlurFill => (f64::from(canvas_w) / f64::from(*src_w))
                .min(f64::from(canvas_h) / f64::from(*src_h)),
        };
    let total_scale = base_scale * kf_scale;
    let cx_dst = f64::from(canvas_w) * (0.5 + kf_x);
    let cy_dst = f64::from(canvas_h) * (0.5 + kf_y);
    let cx_src = f64::from(*src_w) * 0.5;
    let cy_src = f64::from(*src_h) * 0.5;
    let cos_r = kf_rot_rad.cos();
    let sin_r = kf_rot_rad.sin();

    for dy in 0..canvas_h {
        for dx in 0..canvas_w {
            let rx = f64::from(dx) + 0.5 - cx_dst;
            let ry = f64::from(dy) + 0.5 - cy_dst;
            let unrot_x = rx * cos_r + ry * sin_r;
            let unrot_y = -rx * sin_r + ry * cos_r;
            let sx = unrot_x / total_scale + cx_src - 0.5;
            let sy = unrot_y / total_scale + cy_src - 0.5;

            if sx < 0.0 || sy < 0.0 || sx > f64::from(*src_w - 1) || sy > f64::from(*src_h - 1) {
                continue;
            }
            let sample = sample_bilinear_rgba(src_rgba, *src_w, *src_h, sx, sy);
            let idx = ((dy as usize) * (canvas_w as usize) + (dx as usize)) * 4;
            blend_pixel(
                &mut canvas[idx..idx + 4],
                sample,
                kf_opacity,
                BlendMode::Normal,
            );
        }
    }

    Ok(canvas)
}

#[allow(clippy::too_many_arguments)]
fn composite_overlay_clip(
    canvas: &mut [u8],
    canvas_w: u32,
    canvas_h: u32,
    ov: &OverlayClip,
    local_t_sec: f64,
    src_rgba: &[u8],
    src_w: u32,
    src_h: u32,
) {
    let norm_x = evaluate_keyframes(&ov.keyframes, KeyframeProperty::X, local_t_sec, ov.x);
    let norm_y = evaluate_keyframes(&ov.keyframes, KeyframeProperty::Y, local_t_sec, ov.y);
    let scale =
        evaluate_keyframes(&ov.keyframes, KeyframeProperty::Scale, local_t_sec, 1.0).max(0.01);
    let opacity = evaluate_keyframes(
        &ov.keyframes,
        KeyframeProperty::Opacity,
        local_t_sec,
        f64::from(ov.opacity),
    )
    .clamp(0.0, 1.0) as f32;
    let rot_rad = evaluate_keyframes(
        &ov.keyframes,
        KeyframeProperty::RotationDeg,
        local_t_sec,
        0.0,
    )
    .to_radians();

    let box_w = (ov.width * f64::from(canvas_w) * scale).max(1.0);
    let box_h = (ov.height * f64::from(canvas_h) * scale).max(1.0);
    let start_x = norm_x * f64::from(canvas_w);
    let start_y = norm_y * f64::from(canvas_h);
    let cx_dst = start_x + box_w * 0.5;
    let cy_dst = start_y + box_h * 0.5;
    let cos_r = rot_rad.cos();
    let sin_r = rot_rad.sin();

    let ck = ov
        .chroma_key
        .as_ref()
        .and_then(|cfg| parse_chroma_key(cfg).ok());

    for dy in 0..canvas_h {
        for dx in 0..canvas_w {
            let rx = f64::from(dx) + 0.5 - cx_dst;
            let ry = f64::from(dy) + 0.5 - cy_dst;
            let unrot_x = rx * cos_r + ry * sin_r + box_w * 0.5;
            let unrot_y = -rx * sin_r + ry * cos_r + box_h * 0.5;
            if unrot_x < 0.0 || unrot_y < 0.0 || unrot_x >= box_w || unrot_y >= box_h {
                continue;
            }
            let sx = (unrot_x / box_w) * f64::from(src_w - 1);
            let sy = (unrot_y / box_h) * f64::from(src_h - 1);
            let mut sample = sample_bilinear_rgba(src_rgba, src_w, src_h, sx, sy);
            if let Some((kr, kg, kb, sim, blend)) = ck {
                sample[3] = apply_chroma_key_alpha(sample, kr, kg, kb, sim, blend);
            }
            let idx = ((dy as usize) * (canvas_w as usize) + (dx as usize)) * 4;
            blend_pixel(&mut canvas[idx..idx + 4], sample, opacity, ov.blend_mode);
        }
    }
}

fn parse_chroma_key(cfg: &ChromaKeyConfig) -> Result<(f32, f32, f32, f32, f32), GpuRenderError> {
    let [r, g, b, _] = parse_hex_rgba(&cfg.color)?;
    Ok((
        f32::from(r) / 255.0,
        f32::from(g) / 255.0,
        f32::from(b) / 255.0,
        cfg.similarity.clamp(0.0, 1.0),
        cfg.blend.max(0.0),
    ))
}

fn apply_chroma_key_alpha(
    px: [u8; 4],
    kr: f32,
    kg: f32,
    kb: f32,
    similarity: f32,
    blend: f32,
) -> u8 {
    let r = f32::from(px[0]) / 255.0;
    let g = f32::from(px[1]) / 255.0;
    let b = f32::from(px[2]) / 255.0;
    let dist = (((r - kr).powi(2) + (g - kg).powi(2) + (b - kb).powi(2)) / 3.0).sqrt();
    let mult = if dist <= similarity {
        0.0
    } else if blend > 1e-5 && dist < similarity + blend {
        ((dist - similarity) / blend).clamp(0.0, 1.0)
    } else {
        1.0
    };
    (f32::from(px[3]) * mult).round().clamp(0.0, 255.0) as u8
}

fn sample_bilinear_rgba(rgba: &[u8], width: u32, height: u32, x: f64, y: f64) -> [u8; 4] {
    let max_x = (width - 1) as usize;
    let max_y = (height - 1) as usize;
    let x0 = (x.floor().max(0.0) as usize).min(max_x);
    let y0 = (y.floor().max(0.0) as usize).min(max_y);
    let x1 = (x0 + 1).min(max_x);
    let y1 = (y0 + 1).min(max_y);
    let fx = (x - x0 as f64).clamp(0.0, 1.0) as f32;
    let fy = (y - y0 as f64).clamp(0.0, 1.0) as f32;

    let stride = width as usize;
    let i00 = (y0 * stride + x0) * 4;
    let i10 = (y0 * stride + x1) * 4;
    let i01 = (y1 * stride + x0) * 4;
    let i11 = (y1 * stride + x1) * 4;

    let mut out = [0u8; 4];
    for c in 0..4 {
        let p00 = f32::from(rgba[i00 + c]);
        let p10 = f32::from(rgba[i10 + c]);
        let p01 = f32::from(rgba[i01 + c]);
        let p11 = f32::from(rgba[i11 + c]);
        let top = p00 + (p10 - p00) * fx;
        let bot = p01 + (p11 - p01) * fx;
        out[c] = (top + (bot - top) * fy).round().clamp(0.0, 255.0) as u8;
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn composite_blend_rgba(
    base_rgba: &mut [u8],
    canvas_w: u32,
    canvas_h: u32,
    overlay_rgba: &[u8],
    ov_w: u32,
    ov_h: u32,
    x: i32,
    y: i32,
    opacity: f32,
    blend_mode: BlendMode,
) {
    let op = opacity.clamp(0.0, 1.0);
    if op <= 0.0 {
        return;
    }

    let cw = canvas_w as i32;
    let ch = canvas_h as i32;
    let ow = ov_w as i32;
    let oh = ov_h as i32;

    let dst_x0 = x.max(0);
    let dst_y0 = y.max(0);
    let dst_x1 = (x + ow).min(cw);
    let dst_y1 = (y + oh).min(ch);
    if dst_x0 >= dst_x1 || dst_y0 >= dst_y1 {
        return;
    }

    for dy in dst_y0..dst_y1 {
        let sy = (dy - y) as usize;
        for dx in dst_x0..dst_x1 {
            let sx = (dx - x) as usize;
            let src_idx = (sy * (ov_w as usize) + sx) * 4;
            let dst_idx = ((dy as usize) * (canvas_w as usize) + (dx as usize)) * 4;
            let src = [
                overlay_rgba[src_idx],
                overlay_rgba[src_idx + 1],
                overlay_rgba[src_idx + 2],
                overlay_rgba[src_idx + 3],
            ];
            blend_pixel(&mut base_rgba[dst_idx..dst_idx + 4], src, op, blend_mode);
        }
    }
}

fn blend_pixel(dst: &mut [u8], src: [u8; 4], opacity: f32, mode: BlendMode) {
    let sa = (f32::from(src[3]) / 255.0) * opacity.clamp(0.0, 1.0);
    if sa <= 0.0 {
        return;
    }
    let da = f32::from(dst[3]) / 255.0;

    let sr = f32::from(src[0]) / 255.0;
    let sg = f32::from(src[1]) / 255.0;
    let sb = f32::from(src[2]) / 255.0;

    let dr = f32::from(dst[0]) / 255.0;
    let dg = f32::from(dst[1]) / 255.0;
    let db = f32::from(dst[2]) / 255.0;

    let blend_chan = |s: f32, d: f32| -> f32 {
        match mode {
            BlendMode::Normal => s,
            BlendMode::Screen => 1.0 - (1.0 - s) * (1.0 - d),
            BlendMode::Add => (s + d).min(1.0),
            BlendMode::Multiply => s * d,
            BlendMode::Overlay => {
                if d < 0.5 {
                    2.0 * s * d
                } else {
                    1.0 - 2.0 * (1.0 - s) * (1.0 - d)
                }
            }
        }
    };

    let br = blend_chan(sr, dr);
    let bg = blend_chan(sg, dg);
    let bb = blend_chan(sb, db);

    let out_a = sa + da * (1.0 - sa);
    if out_a <= 1e-6 {
        dst.copy_from_slice(&[0, 0, 0, 0]);
        return;
    }
    let out_r = (br * sa + dr * da * (1.0 - sa)) / out_a;
    let out_g = (bg * sa + dg * da * (1.0 - sa)) / out_a;
    let out_b = (bb * sa + db * da * (1.0 - sa)) / out_a;

    dst[0] = (out_r * 255.0).round().clamp(0.0, 255.0) as u8;
    dst[1] = (out_g * 255.0).round().clamp(0.0, 255.0) as u8;
    dst[2] = (out_b * 255.0).round().clamp(0.0, 255.0) as u8;
    dst[3] = (out_a * 255.0).round().clamp(0.0, 255.0) as u8;
}
