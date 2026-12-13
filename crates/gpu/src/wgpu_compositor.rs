use std::collections::HashMap;
use std::sync::Mutex;

use crate::reference::{effective_transform, validate_layer};
use crate::shaders::{ADJUST_WGSL, GRADE_WGSL, LAYER_WGSL, SCOPES_WGSL};
use vicut_core::{BlendMode, MaskKind, MediaTime, TransitionDirection, TransitionType};
use vicut_engine_api::{
    CanvasSize, CompositeLayer, Compositor, EngineError, EngineResult, Lut3d, Scopes, VideoFrame,
};

fn blend_mode_id(mode: BlendMode) -> f32 {
    match mode {
        BlendMode::Normal => 0.0,
        BlendMode::Multiply => 1.0,
        BlendMode::Screen => 2.0,
        BlendMode::Overlay => 3.0,
        BlendMode::Darken => 4.0,
        BlendMode::Lighten => 5.0,
        BlendMode::Difference => 6.0,
    }
}

fn transition_ids(layer: &CompositeLayer) -> (f32, f32, f32) {
    match layer.transition {
        None => (-1.0, 0.0, 0.0),
        Some(t) => {
            let kind = match t.kind {
                TransitionType::CrossDissolve => 0.0,
                TransitionType::Fade => 1.0,
                TransitionType::Wipe => 2.0,
                TransitionType::Slide => 3.0,
                TransitionType::Zoom => 4.0,
                TransitionType::Blur => 5.0,
            };
            let dir = match t.direction {
                TransitionDirection::Left => 0.0,
                TransitionDirection::Right => 1.0,
                TransitionDirection::Up => 2.0,
                TransitionDirection::Down => 3.0,
            };
            (kind, dir, t.progress)
        }
    }
}

fn grade_floats(grade: &vicut_core::ColorGrade) -> [f32; 11] {
    let g = grade.clamped();
    [
        g.exposure,
        g.brightness,
        g.contrast,
        g.saturation,
        g.temperature,
        g.highlights,
        g.shadows,
        g.whites,
        g.blacks,
        g.vibrance,
        g.tint,
    ]
}

/// Pack uniform floats sequentially (4 bytes each). The WGSL side
/// declares `array<vec4<f32>, N>` (128-bit stride is mandatory in
/// uniform address space) and reads value `i` as lane `i & 3` of
/// element `i >> 2`, so packed order matches exactly.
fn uniform_bytes(values: &[f32]) -> Vec<u8> {
    let mut bytes = vec![0u8; values.len() * 4];
    for (i, v) in values.iter().enumerate() {
        bytes[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
    }
    bytes
}

fn block_on_with_poll<F: std::future::Future>(poll: &dyn Fn(), fut: F) -> Option<F::Output> {
    use std::task::{Context, Poll};
    use std::time::{Duration, Instant};
    let waker = std::task::Waker::noop();
    let mut cx = Context::from_waker(waker);
    let mut fut = Box::pin(fut);
    // Bounded wait: a wedged adapter/device request surfaces as a
    // typed timeout at the call site instead of spinning forever.
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match fut.as_mut().poll(&mut cx) {
            Poll::Ready(v) => return Some(v),
            Poll::Pending => {
                poll();
                if Instant::now() >= deadline {
                    return None;
                }
                std::thread::yield_now();
            }
        }
    }
}

struct GpuState {
    canvas_a: Option<wgpu::Texture>,
    canvas_b: Option<wgpu::Texture>,
    canvas_size: (u32, u32),
    pool_tex: HashMap<(u32, u32), Vec<wgpu::Texture>>,
    lut_cache: Option<(Lut3d, wgpu::Texture)>,
    uniform: wgpu::Buffer,
}

impl GpuState {
    fn canvas_pair(
        &mut self,
        device: &wgpu::Device,
        canvas: CanvasSize,
    ) -> (wgpu::Texture, wgpu::Texture) {
        let key = (canvas.width, canvas.height);
        if self.canvas_size != key || self.canvas_a.is_none() || self.canvas_b.is_none() {
            let make = |label: &str| {
                device.create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d {
                        width: canvas.width,
                        height: canvas.height,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                        | wgpu::TextureUsages::TEXTURE_BINDING
                        | wgpu::TextureUsages::COPY_SRC
                        | wgpu::TextureUsages::COPY_DST,
                    view_formats: &[],
                })
            };
            self.canvas_a = Some(make("vicut-canvas-a"));
            self.canvas_b = Some(make("vicut-canvas-b"));
            self.canvas_size = key;
        }
        (
            self.canvas_a.clone().expect("canvas a"),
            self.canvas_b.clone().expect("canvas b"),
        )
    }

    fn take_layer_texture(&mut self, device: &wgpu::Device, w: u32, h: u32) -> wgpu::Texture {
        if let Some(free) = self.pool_tex.get_mut(&(w, h)) {
            if let Some(tex) = free.pop() {
                return tex;
            }
        }
        device.create_texture(&wgpu::TextureDescriptor {
            label: Some("vicut-layer"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        })
    }

    fn return_layer_texture(&mut self, tex: wgpu::Texture) {
        let size = tex.size();
        let entry = self.pool_tex.entry((size.width, size.height)).or_default();
        // Bounded free list: at most 4 retained per size.
        if entry.len() < 4 {
            entry.push(tex);
        }
    }

    fn pooled_count(&self) -> usize {
        self.pool_tex.values().map(Vec::len).sum::<usize>()
            + usize::from(self.canvas_a.is_some())
            + usize::from(self.canvas_b.is_some())
    }
}

/// Self-contained wgpu compositor (offscreen textures + readback;
/// GPUI surface sharing is a later phase). All `&self` methods are
/// safe to call from a single worker thread; pool state lives
/// behind a mutex so the `Compositor` trait (`&self`) holds.
pub struct WgpuCompositor {
    pub(crate) device: wgpu::Device,
    pub(crate) queue: wgpu::Queue,
    backend_label: String,
    layer_pipeline: wgpu::RenderPipeline,
    adjust_pipeline: wgpu::RenderPipeline,
    pub(crate) scopes_pipeline: wgpu::ComputePipeline,
    sampler: wgpu::Sampler,
    dummy_lut: wgpu::Texture,
    state: Mutex<GpuState>,
}

impl WgpuCompositor {
    /// Create a device: hardware adapters first; wgpu-hal falls
    /// back to software (WARP/llvmpipe) automatically when no
    /// hardware adapter exists — headless CI therefore executes
    /// the real WGSL. Typed `BackendFailure` when no adapter
    /// exists at all; callers fall back to [`ReferenceCompositor`]
    /// labelled. Blocks only via instance/device polling on the
    /// calling (worker) thread.
    pub fn new() -> EngineResult<Self> {
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor::default());
        let adapter = block_on_with_poll(
            &|| {},
            instance.request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                compatible_surface: None,
                force_fallback_adapter: false,
            }),
        )
        .ok_or_else(|| EngineError::BackendFailure("wgpu adapter request timed out".into()))?
        .map_err(|e| EngineError::BackendFailure(format!("no wgpu adapter available: {e}")))?;
        let info = adapter.get_info();
        let backend_label = format!("{} ({:?})", info.name, info.backend);
        let (device, queue) = block_on_with_poll(
            &|| {},
            adapter.request_device(&wgpu::DeviceDescriptor {
                label: Some("vicut-gpu"),
                required_features: wgpu::Features::empty(),
                required_limits: wgpu::Limits::downlevel_defaults(),
                memory_hints: Default::default(),
                trace: Default::default(),
            }),
        )
        .ok_or_else(|| EngineError::BackendFailure("wgpu device request timed out".into()))?
        .map_err(|e| EngineError::BackendFailure(format!("wgpu device request failed: {e}")))?;

        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("vicut-linear"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });

        let target = [Some(wgpu::ColorTargetState {
            format: wgpu::TextureFormat::Rgba8Unorm,
            blend: None,
            write_mask: wgpu::ColorWrites::ALL,
        })];
        let make_pipeline = |label: &str, source: String| {
            let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some(label),
                source: wgpu::ShaderSource::Wgsl(source.into()),
            });
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: None,
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs"),
                    buffers: &[],
                    compilation_options: Default::default(),
                },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some("fs"),
                    targets: &target,
                    compilation_options: Default::default(),
                }),
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                multiview: None,
                cache: None,
            })
        };
        let layer_pipeline = make_pipeline("vicut-layer", format!("{GRADE_WGSL}\n{LAYER_WGSL}"));
        let adjust_pipeline = make_pipeline("vicut-adjust", format!("{GRADE_WGSL}\n{ADJUST_WGSL}"));

        let scopes_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("vicut-scopes"),
            source: wgpu::ShaderSource::Wgsl(SCOPES_WGSL.into()),
        });
        let scopes_pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("vicut-scopes-pipeline"),
            layout: None,
            module: &scopes_module,
            entry_point: Some("main"),
            compilation_options: Default::default(),
            cache: None,
        });

        // Dummy 2x2x2 LUT bound when a layer has none.
        let dummy_lut = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("vicut-lut-dummy"),
            size: wgpu::Extent3d {
                width: 2,
                height: 2,
                depth_or_array_layers: 2,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D3,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let mut dummy_data = Vec::with_capacity(2 * 2 * 2 * 4);
        for b in 0..2u8 {
            for g in 0..2u8 {
                for r in 0..2u8 {
                    dummy_data.extend_from_slice(&[r * 255, g * 255, b * 255, 255]);
                }
            }
        }
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &dummy_lut,
                mip_level: 0,
                aspect: wgpu::TextureAspect::All,
                origin: wgpu::Origin3d::ZERO,
            },
            &dummy_data,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(8),
                rows_per_image: Some(2),
            },
            wgpu::Extent3d {
                width: 2,
                height: 2,
                depth_or_array_layers: 2,
            },
        );

        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("vicut-uniforms"),
            size: 80 * 4,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        Ok(Self {
            device,
            queue,
            backend_label,
            layer_pipeline,
            adjust_pipeline,
            scopes_pipeline,
            sampler,
            dummy_lut,
            state: Mutex::new(GpuState {
                canvas_a: None,
                canvas_b: None,
                canvas_size: (0, 0),
                pool_tex: HashMap::new(),
                lut_cache: None,
                uniform,
            }),
        })
    }

    /// Human-readable adapter label for Settings/status surfaces.
    pub fn backend_label(&self) -> &str {
        &self.backend_label
    }

    /// Retained pooled textures (layer free lists + canvas pair).
    /// The soak test asserts this stays bounded across composites.
    pub fn pooled_texture_count(&self) -> usize {
        self.state
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .pooled_count()
    }

    fn lut_texture(&self, lut: &Lut3d, state: &mut GpuState) -> wgpu::Texture {
        if let Some((cached, tex)) = &state.lut_cache {
            if cached == lut {
                return tex.clone();
            }
        }
        let size = lut.size;
        let tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("vicut-lut"),
            size: wgpu::Extent3d {
                width: size,
                height: size,
                depth_or_array_layers: size,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D3,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let mut bytes = Vec::with_capacity(lut.data.len() / 3 * 4);
        for i in (0..lut.data.len()).step_by(3) {
            bytes.push((lut.data[i].clamp(0.0, 1.0) * 255.0).round() as u8);
            bytes.push((lut.data[i + 1].clamp(0.0, 1.0) * 255.0).round() as u8);
            bytes.push((lut.data[i + 2].clamp(0.0, 1.0) * 255.0).round() as u8);
            bytes.push(255);
        }
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &tex,
                mip_level: 0,
                aspect: wgpu::TextureAspect::All,
                origin: wgpu::Origin3d::ZERO,
            },
            &bytes,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(size * 4),
                rows_per_image: Some(size),
            },
            wgpu::Extent3d {
                width: size,
                height: size,
                depth_or_array_layers: size,
            },
        );
        state.lut_cache = Some((lut.clone(), tex.clone()));
        tex
    }

    fn upload_layer(&self, tex: &wgpu::Texture, frame: &VideoFrame) {
        let row_bytes = frame.width as usize * 4;
        let padded = row_bytes.div_ceil(256) * 256;
        let layout = wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(padded as u32),
            rows_per_image: Some(frame.height),
        };
        let extent = wgpu::Extent3d {
            width: frame.width,
            height: frame.height,
            depth_or_array_layers: 1,
        };
        let mut staging = vec![0u8; padded * frame.height as usize];
        for y in 0..frame.height as usize {
            staging[y * padded..y * padded + row_bytes]
                .copy_from_slice(&frame.bgra[y * row_bytes..(y + 1) * row_bytes]);
        }
        // BGRA (engine) -> RGBA (Rgba8Unorm texture) swizzle. Row-tail
        // padding bytes are zero; swapping equal zeros is a no-op.
        for px in staging.chunks_exact_mut(4) {
            px.swap(0, 2);
        }
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: tex,
                mip_level: 0,
                aspect: wgpu::TextureAspect::All,
                origin: wgpu::Origin3d::ZERO,
            },
            &staging,
            layout,
            extent,
        );
    }

    fn readback(&self, src: &wgpu::Texture, canvas: CanvasSize) -> EngineResult<Vec<u8>> {
        let row_bytes = canvas.width as usize * 4;
        let padded = row_bytes.div_ceil(256) * 256;
        let total = padded
            .checked_mul(canvas.height as usize)
            .ok_or(EngineError::InvalidArgument("canvas byte length overflow"))?;
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("vicut-readback"),
            size: total as u64,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: src,
                mip_level: 0,
                aspect: wgpu::TextureAspect::All,
                origin: wgpu::Origin3d::ZERO,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded as u32),
                    rows_per_image: Some(canvas.height),
                },
            },
            wgpu::Extent3d {
                width: canvas.width,
                height: canvas.height,
                depth_or_array_layers: 1,
            },
        );
        self.queue.submit(Some(encoder.finish()));
        let (tx, rx) = std::sync::mpsc::channel::<Result<(), wgpu::BufferAsyncError>>();
        buffer.map_async(wgpu::MapMode::Read, .., move |r| {
            let _ = tx.send(r);
        });
        // Blocks this (worker) thread until the GPU answers — the
        // desktop calls composite only from its background executor.
        let _ = self.device.poll(wgpu::PollType::Wait);
        rx.recv()
            .map_err(|_| EngineError::BackendFailure("wgpu readback channel closed".into()))?
            .map_err(|e| EngineError::BackendFailure(format!("wgpu readback map failed: {e:?}")))?;
        let view = buffer.get_mapped_range(..);
        let mut out = vec![0u8; row_bytes * canvas.height as usize];
        for y in 0..canvas.height as usize {
            out[y * row_bytes..(y + 1) * row_bytes]
                .copy_from_slice(&view[y * padded..y * padded + row_bytes]);
        }
        drop(view);
        buffer.unmap();
        // RGBA (texture) -> BGRA (engine) swizzle, inverse of upload.
        for px in out.chunks_exact_mut(4) {
            px.swap(0, 2);
        }
        Ok(out)
    }

    fn run_layers(
        &self,
        layers: &[CompositeLayer],
        canvas: CanvasSize,
        adjustment: Option<&vicut_core::ColorGrade>,
    ) -> EngineResult<wgpu::Texture> {
        canvas.validate()?;
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        let (tex_a, tex_b) = state.canvas_pair(&self.device, canvas);

        // Start from a transparent canvas A.
        {
            let mut encoder = self
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
            let view = tex_a.create_view(&wgpu::TextureViewDescriptor::default());
            let _pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("vicut-clear"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                    depth_slice: None,
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            drop(_pass);
            self.queue.submit(Some(encoder.finish()));
        }

        let mut dst_is_a = true;
        let cw = canvas.width as f32;
        let ch = canvas.height as f32;

        for layer in layers {
            validate_layer(layer)?;

            let (transform, factor) = effective_transform(layer, canvas);
            let src_w = layer.frame.width as f32;
            let src_h = layer.frame.height as f32;
            let crop_w = src_w * (1.0 - transform.crop_left - transform.crop_right);
            let crop_h = src_h * (1.0 - transform.crop_top - transform.crop_bottom);
            let (sin, cos) = transform.rotation_deg.to_radians().sin_cos();
            let (t_kind, t_dir, progress) = transition_ids(layer);
            let corner_layer = if transform.corner_radius_px > 0.0 {
                transform.corner_radius_px
                    / transform
                        .scale_x
                        .abs()
                        .min(transform.scale_y.abs())
                        .max(1e-6)
            } else {
                0.0
            };
            let (shadow, shadow_on) = match transform.shadow {
                Some(s) => (s, 1.0f32),
                None => (
                    vicut_engine_api::DropShadow {
                        dx: 0.0,
                        dy: 0.0,
                        blur_px: 0.0,
                        r: 0.0,
                        g: 0.0,
                        b: 0.0,
                        opacity: 0.0,
                    },
                    0.0,
                ),
            };
            let (
                mask_kind,
                mask_cx,
                mask_cy,
                mask_hw,
                mask_hh,
                mask_feather_px,
                mask_invert,
                msin,
                mcos,
            ) = match layer.mask {
                Some(m) => {
                    let (s, c) = m.rotation_deg.to_radians().sin_cos();
                    let kind = match m.kind {
                        MaskKind::Rect => 0.0,
                        MaskKind::Ellipse => 1.0,
                    };
                    (
                        kind,
                        m.cx * cw,
                        m.cy * ch,
                        m.half_w * cw,
                        m.half_h * ch,
                        m.feather * cw.min(ch),
                        if m.invert { 1.0 } else { 0.0 },
                        s,
                        c,
                    )
                }
                None => (0.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 0.0, 1.0),
            };
            let chroma_on = if layer.chroma.is_some() { 1.0 } else { 0.0 };
            let (key_r, key_g, key_b, similarity, smoothness, spill) = match layer.chroma {
                Some(c) => (
                    c.key_r,
                    c.key_g,
                    c.key_b,
                    c.similarity,
                    c.smoothness,
                    c.spill,
                ),
                None => (0.0, 0.0, 0.0, 0.0, 1.0, 0.0),
            };

            let mut u = [0.0f32; 80];
            u[0] = cw;
            u[1] = ch;
            u[2] = src_w;
            u[3] = src_h;
            u[4] = crop_w;
            u[5] = crop_h;
            u[6] = transform.pos_x;
            u[7] = transform.pos_y;
            u[8] = transform.scale_x;
            u[9] = transform.scale_y;
            u[10] = transform.anchor_x * crop_w;
            u[11] = transform.anchor_y * crop_h;
            u[12] = transform.crop_left * src_w;
            u[13] = transform.crop_top * src_h;
            u[14] = cos;
            u[15] = sin;
            u[16] = if transform.flip_h { 1.0 } else { 0.0 };
            u[17] = if transform.flip_v { 1.0 } else { 0.0 };
            u[18] = corner_layer;
            u[19] = shadow_on;
            u[20] = shadow.blur_px;
            u[21] = layer.lut.as_ref().map(|l| l.size as f32).unwrap_or(0.0);
            u[22] = shadow.dx;
            u[23] = shadow.dy;
            u[28] = shadow.r;
            u[29] = shadow.g;
            u[30] = shadow.b;
            u[31] = shadow.opacity;
            u[32..43].copy_from_slice(&grade_floats(&layer.grade));
            u[43] = if layer.mask.is_some() {
                mask_kind
            } else {
                -1.0
            };
            u[44] = mask_invert;
            u[45] = mask_feather_px;
            u[47] = mask_cx;
            u[48] = mask_cy;
            u[49] = mask_hw;
            u[50] = mask_hh;
            u[51] = mcos;
            u[52] = msin;
            u[54] = key_r;
            u[55] = key_g;
            u[56] = key_b;
            u[57] = similarity;
            u[58] = smoothness;
            u[59] = spill;
            u[60] = chroma_on;
            u[61] = t_kind;
            u[62] = t_dir;
            u[63] = progress;
            u[64] = layer.opacity;
            u[65] = blend_mode_id(layer.blend);
            u[66] = factor;
            self.queue
                .write_buffer(&state.uniform, 0, &uniform_bytes(&u));

            let layer_tex =
                state.take_layer_texture(&self.device, layer.frame.width, layer.frame.height);
            self.upload_layer(&layer_tex, &layer.frame);
            let lut_tex = match &layer.lut {
                Some(lut) => self.lut_texture(lut, &mut state),
                None => self.dummy_lut.clone(),
            };
            let (dst_tex, out_tex) = if dst_is_a {
                (tex_a.clone(), tex_b.clone())
            } else {
                (tex_b.clone(), tex_a.clone())
            };
            let bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("vicut-layer-bg"),
                layout: &self.layer_pipeline.get_bind_group_layout(0),
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(
                            &dst_tex.create_view(&wgpu::TextureViewDescriptor::default()),
                        ),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(
                            &layer_tex.create_view(&wgpu::TextureViewDescriptor::default()),
                        ),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::TextureView(&lut_tex.create_view(
                            &wgpu::TextureViewDescriptor {
                                dimension: Some(wgpu::TextureViewDimension::D3),
                                ..Default::default()
                            },
                        )),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::Sampler(&self.sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding: 4,
                        resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                            buffer: &state.uniform,
                            offset: 0,
                            size: None,
                        }),
                    },
                ],
            });
            let mut encoder = self
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
            {
                let out_view = out_tex.create_view(&wgpu::TextureViewDescriptor::default());
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("vicut-layer-pass"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &out_view,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Load,
                            store: wgpu::StoreOp::Store,
                        },
                        depth_slice: None,
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                });
                pass.set_pipeline(&self.layer_pipeline);
                pass.set_bind_group(0, &bind_group, &[]);
                pass.draw(0..3, 0..1);
            }
            self.queue.submit(Some(encoder.finish()));
            state.return_layer_texture(layer_tex);
            dst_is_a = !dst_is_a;
        }

        let mut current = if dst_is_a {
            tex_a.clone()
        } else {
            tex_b.clone()
        };

        if let Some(grade) = adjustment {
            if !grade.is_identity() {
                let other = if dst_is_a {
                    tex_b.clone()
                } else {
                    tex_a.clone()
                };
                let mut u = [0.0f32; 16];
                u[..11].copy_from_slice(&grade_floats(grade));
                self.queue
                    .write_buffer(&state.uniform, 0, &uniform_bytes(&u));
                let bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("vicut-adjust-bg"),
                    layout: &self.adjust_pipeline.get_bind_group_layout(0),
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::TextureView(
                                &current.create_view(&wgpu::TextureViewDescriptor::default()),
                            ),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::Sampler(&self.sampler),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                                buffer: &state.uniform,
                                offset: 0,
                                size: None,
                            }),
                        },
                    ],
                });
                let mut encoder = self
                    .device
                    .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
                {
                    let out_view = other.create_view(&wgpu::TextureViewDescriptor::default());
                    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                        label: Some("vicut-adjust-pass"),
                        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                            view: &out_view,
                            resolve_target: None,
                            ops: wgpu::Operations {
                                load: wgpu::LoadOp::Load,
                                store: wgpu::StoreOp::Store,
                            },
                            depth_slice: None,
                        })],
                        depth_stencil_attachment: None,
                        timestamp_writes: None,
                        occlusion_query_set: None,
                    });
                    pass.set_pipeline(&self.adjust_pipeline);
                    pass.set_bind_group(0, &bind_group, &[]);
                    pass.draw(0..3, 0..1);
                }
                self.queue.submit(Some(encoder.finish()));
                current = other;
            }
        }
        Ok(current)
    }

    /// Composite plus GPU-computed scopes (scopes-enabled path).
    pub fn composite_with_scopes(
        &self,
        layers: &[CompositeLayer],
        canvas: CanvasSize,
        at: MediaTime,
        adjustment: &vicut_core::ColorGrade,
    ) -> EngineResult<(VideoFrame, Scopes)> {
        let final_tex = self.run_layers(layers, canvas, Some(adjustment))?;
        let scopes = self.compute_scopes_gpu(&final_tex, canvas)?;
        let bytes = self.readback(&final_tex, canvas)?;
        Ok((
            VideoFrame::new(canvas.width, canvas.height, at, bytes)?,
            scopes,
        ))
    }

    pub(crate) fn composite_inner(
        &self,
        layers: &[CompositeLayer],
        canvas: CanvasSize,
        at: MediaTime,
        adjustment: Option<&vicut_core::ColorGrade>,
    ) -> EngineResult<VideoFrame> {
        let final_tex = self.run_layers(layers, canvas, adjustment)?;
        let bytes = self.readback(&final_tex, canvas)?;
        VideoFrame::new(canvas.width, canvas.height, at, bytes)
    }
}

impl Compositor for WgpuCompositor {
    fn composite(
        &self,
        layers: &[CompositeLayer],
        canvas: CanvasSize,
        at: MediaTime,
    ) -> EngineResult<VideoFrame> {
        self.composite_inner(layers, canvas, at, None)
    }

    fn composite_with_adjustment(
        &self,
        layers: &[CompositeLayer],
        canvas: CanvasSize,
        at: MediaTime,
        adjustment: &vicut_core::ColorGrade,
    ) -> EngineResult<VideoFrame> {
        self.composite_inner(layers, canvas, at, Some(adjustment))
    }
}
