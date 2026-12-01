//! Textured-quad GPU pipeline for Kitty Graphics Protocol inline terminal images.
//!
//! Pure safe `wgpu` (`#![forbid(unsafe_code)]`): caches uploaded RGBA8 textures by `(id, width,
//! height, ptr)` across frames, clips every placement strictly to its pane grid rect via scissor
//! rect, and does zero GPU work when no inline images are visible.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use twitty_core::layout::Rect;

/// One visible inline image placement in physical surface pixels.
#[derive(Clone, Debug)]
pub struct ImageDraw {
    pub id: u32,
    pub width: u32,
    pub height: u32,
    pub rgba: Arc<[u8]>,
    pub rect: Rect,
    pub clip: Rect,
}

#[repr(C)]
#[derive(Copy, Clone, Debug, bytemuck::Pod, bytemuck::Zeroable)]
struct ScreenUniform {
    screen_size: [f32; 2],
    _pad: [f32; 2],
}

#[repr(C)]
#[derive(Copy, Clone, Debug, bytemuck::Pod, bytemuck::Zeroable)]
struct ImageInstance {
    rect: [f32; 4],
}

type TextureKey = (u32, u32, u32, usize);

struct CachedTexture {
    _texture: wgpu::Texture,
    bind_group: wgpu::BindGroup,
}

struct PreparedDraw {
    key: TextureKey,
    scissor: [u32; 4],
}

pub(crate) struct ImageRenderer {
    pipeline: wgpu::RenderPipeline,
    screen_buffer: wgpu::Buffer,
    screen_bind_group: wgpu::BindGroup,
    tex_bind_group_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    texture_format: wgpu::TextureFormat,
    surface_size: (u32, u32),
    textures: HashMap<TextureKey, CachedTexture>,
    instance_buffer: Option<wgpu::Buffer>,
    instance_capacity: usize,
    prepared: Vec<PreparedDraw>,
}

impl ImageRenderer {
    pub fn new(device: &wgpu::Device, surface_format: wgpu::TextureFormat) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("kitty image shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("image.wgsl").into()),
        });

        let screen_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("kitty image screen uniform"),
            size: std::mem::size_of::<ScreenUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let screen_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("kitty image screen bgl"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });

        let screen_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("kitty image screen bg"),
            layout: &screen_bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: screen_buffer.as_entire_binding(),
            }],
        });

        let tex_bind_group_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("kitty image texture bgl"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: true },
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                        count: None,
                    },
                ],
            });

        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("kitty image sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            ..Default::default()
        });

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("kitty image pipeline layout"),
            bind_group_layouts: &[Some(&screen_bgl), Some(&tex_bind_group_layout)],
            immediate_size: 0,
        });

        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("kitty image render pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<ImageInstance>() as wgpu::BufferAddress,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &[wgpu::VertexAttribute {
                        offset: 0,
                        shader_location: 0,
                        format: wgpu::VertexFormat::Float32x4,
                    }],
                })],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: surface_format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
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
        });

        let texture_format = if surface_format.is_srgb() {
            wgpu::TextureFormat::Rgba8UnormSrgb
        } else {
            wgpu::TextureFormat::Rgba8Unorm
        };

        Self {
            pipeline,
            screen_buffer,
            screen_bind_group,
            tex_bind_group_layout,
            sampler,
            texture_format,
            surface_size: (1, 1),
            textures: HashMap::new(),
            instance_buffer: None,
            instance_capacity: 0,
            prepared: Vec::new(),
        }
    }

    pub fn resize(&mut self, queue: &wgpu::Queue, width: u32, height: u32) {
        self.surface_size = (width.max(1), height.max(1));
        let u = ScreenUniform {
            screen_size: [width.max(1) as f32, height.max(1) as f32],
            _pad: [0.0, 0.0],
        };
        queue.write_buffer(&self.screen_buffer, 0, bytemuck::bytes_of(&u));
    }

    pub fn prepare(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, draws: &[ImageDraw]) {
        self.prepared.clear();
        if draws.is_empty() {
            if !self.textures.is_empty() {
                self.textures.clear();
            }
            return;
        }

        let (sw, sh) = self.surface_size;
        let mut active_keys = HashSet::with_capacity(draws.len());
        let mut instances = Vec::with_capacity(draws.len());

        for draw in draws {
            if draw.width == 0
                || draw.height == 0
                || draw.rect.w <= 0.0
                || draw.rect.h <= 0.0
                || draw.rgba.len() != (draw.width as usize) * (draw.height as usize) * 4
            {
                continue;
            }
            let x0 = (draw.clip.x.floor().max(0.0) as u32).min(sw);
            let y0 = (draw.clip.y.floor().max(0.0) as u32).min(sh);
            let x1 = (draw.clip.right().ceil().max(0.0) as u32).min(sw);
            let y1 = (draw.clip.bottom().ceil().max(0.0) as u32).min(sh);
            if x1 <= x0 || y1 <= y0 {
                continue;
            }

            let key: TextureKey = (
                draw.id,
                draw.width,
                draw.height,
                Arc::as_ptr(&draw.rgba) as *const () as usize,
            );
            active_keys.insert(key);
            self.textures.entry(key).or_insert_with(|| {
                let texture = device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("kitty terminal image"),
                    size: wgpu::Extent3d {
                        width: draw.width,
                        height: draw.height,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: self.texture_format,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                    view_formats: &[],
                });
                queue.write_texture(
                    wgpu::TexelCopyTextureInfo {
                        texture: &texture,
                        mip_level: 0,
                        origin: wgpu::Origin3d::ZERO,
                        aspect: wgpu::TextureAspect::All,
                    },
                    &draw.rgba,
                    wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(draw.width * 4),
                        rows_per_image: Some(draw.height),
                    },
                    wgpu::Extent3d {
                        width: draw.width,
                        height: draw.height,
                        depth_or_array_layers: 1,
                    },
                );
                let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
                let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("kitty image tex bg"),
                    layout: &self.tex_bind_group_layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::TextureView(&view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::Sampler(&self.sampler),
                        },
                    ],
                });
                CachedTexture {
                    _texture: texture,
                    bind_group,
                }
            });

            instances.push(ImageInstance {
                rect: [draw.rect.x, draw.rect.y, draw.rect.w, draw.rect.h],
            });
            self.prepared.push(PreparedDraw {
                key,
                scissor: [x0, y0, x1 - x0, y1 - y0],
            });
        }

        self.textures.retain(|k, _| active_keys.contains(k));

        if instances.is_empty() {
            return;
        }
        if instances.len() > self.instance_capacity {
            let cap = instances.len().next_power_of_two().max(8);
            self.instance_buffer = Some(device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("kitty image instances"),
                size: (cap * std::mem::size_of::<ImageInstance>()) as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
            self.instance_capacity = cap;
        }
        if let Some(buf) = &self.instance_buffer {
            queue.write_buffer(buf, 0, bytemuck::cast_slice(&instances));
        }
    }

    pub fn render<'a>(&'a self, pass: &mut wgpu::RenderPass<'a>) {
        if self.prepared.is_empty() {
            return;
        }
        let Some(buf) = &self.instance_buffer else {
            return;
        };
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.screen_bind_group, &[]);
        pass.set_vertex_buffer(0, buf.slice(..));
        for (idx, item) in self.prepared.iter().enumerate() {
            let Some(tex) = self.textures.get(&item.key) else {
                continue;
            };
            let [x, y, w, h] = item.scissor;
            pass.set_scissor_rect(x, y, w, h);
            pass.set_bind_group(1, &tex.bind_group, &[]);
            let i = idx as u32;
            pass.draw(0..6, i..i + 1);
        }
        pass.set_scissor_rect(0, 0, self.surface_size.0, self.surface_size.1);
    }
}
