use super::*;
use vicut_engine_api::{CanvasSize, EngineError, EngineResult, Scopes, VideoFrame};

/// Canonical CPU scopes over a final BGRA frame.
pub fn compute_scopes(frame: &VideoFrame) -> Scopes {
    let mut scopes = Scopes::EMPTY;
    for y in 0..frame.height {
        for x in 0..frame.width {
            let i = (y as usize * frame.width as usize + x as usize) * 4;
            scopes.accumulate_bgra(&frame.bgra[i..i + 4], y, frame.height);
        }
    }
    scopes
}

impl WgpuCompositor {
    pub(crate) fn compute_scopes_gpu(
        &self,
        src: &wgpu::Texture,
        canvas: CanvasSize,
    ) -> EngineResult<Scopes> {
        const BINS_U32: u64 = 9216;
        let bins = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("vicut-scopes-bins"),
            size: BINS_U32 * 4,
            usage: wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::COPY_SRC
                | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.queue
            .write_buffer(&bins, 0, &vec![0u8; (BINS_U32 * 4) as usize]);
        let storage_tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("vicut-scopes-src"),
            size: wgpu::Extent3d {
                width: canvas.width,
                height: canvas.height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let uniform = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("vicut-scopes-uniforms"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut u_bytes = Vec::with_capacity(16);
        u_bytes.extend_from_slice(&canvas.width.to_le_bytes());
        u_bytes.extend_from_slice(&canvas.height.to_le_bytes());
        u_bytes.extend_from_slice(&0u32.to_le_bytes());
        u_bytes.extend_from_slice(&0u32.to_le_bytes());
        self.queue.write_buffer(&uniform, 0, &u_bytes);

        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        encoder.copy_texture_to_texture(
            wgpu::TexelCopyTextureInfo {
                texture: src,
                mip_level: 0,
                aspect: wgpu::TextureAspect::All,
                origin: wgpu::Origin3d::ZERO,
            },
            wgpu::TexelCopyTextureInfo {
                texture: &storage_tex,
                mip_level: 0,
                aspect: wgpu::TextureAspect::All,
                origin: wgpu::Origin3d::ZERO,
            },
            wgpu::Extent3d {
                width: canvas.width,
                height: canvas.height,
                depth_or_array_layers: 1,
            },
        );
        let bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("vicut-scopes-bg"),
            layout: &self.scopes_pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(
                        &storage_tex.create_view(&wgpu::TextureViewDescriptor::default()),
                    ),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: &bins,
                        offset: 0,
                        size: None,
                    }),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: &uniform,
                        offset: 0,
                        size: None,
                    }),
                },
            ],
        });
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("vicut-scopes-pass"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&self.scopes_pipeline);
            pass.set_bind_group(0, &bind_group, &[]);
            pass.dispatch_workgroups(canvas.width.div_ceil(16), canvas.height.div_ceil(16), 1);
        }
        let staging = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("vicut-scopes-readback"),
            size: BINS_U32 * 4,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        encoder.copy_buffer_to_buffer(&bins, 0, &staging, 0, BINS_U32 * 4);
        self.queue.submit(Some(encoder.finish()));
        let (tx, rx) = std::sync::mpsc::channel::<Result<(), wgpu::BufferAsyncError>>();
        staging.map_async(wgpu::MapMode::Read, .., move |r| {
            let _ = tx.send(r);
        });
        let _ = self.device.poll(wgpu::PollType::Wait);
        rx.recv()
            .map_err(|_| EngineError::BackendFailure("wgpu scopes readback channel closed".into()))?
            .map_err(|e| EngineError::BackendFailure(format!("wgpu scopes map failed: {e:?}")))?;
        let view = staging.get_mapped_range(..);
        let mut scopes = Scopes::EMPTY;
        let word = |i: usize| -> u32 {
            u32::from_le_bytes([
                view[i * 4],
                view[i * 4 + 1],
                view[i * 4 + 2],
                view[i * 4 + 3],
            ])
        };
        for ch in 0..3 {
            for b in 0..256 {
                scopes.rgb_hist[ch][b] = word(ch * 256 + b);
            }
        }
        for b in 0..256 {
            scopes.luma_hist[b] = word(768 + b);
        }
        for col in 0..64 {
            for row in 0..64 {
                scopes.waveform[col][row] = word(1024 + col * 64 + row);
                scopes.vectorscope[col][row] = word(5120 + col * 64 + row);
            }
        }
        drop(view);
        staging.unmap();
        Ok(scopes)
    }
}
