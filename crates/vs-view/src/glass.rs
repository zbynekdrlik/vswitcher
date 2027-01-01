use std::sync::Arc;

use anyhow::{Context, bail};
use tracing::info;
use vs_look::Rect;
use wgpu::util::{DeviceExt, TextureDataOrder};
use wgpu::{CurrentSurfaceTexture, DeviceType, PresentMode, TextureFormat};
use winit::window::Window;

use crate::feed::Card;

/// The window as the card sees it: pictures are put on it side by side.
pub(crate) struct Glass {
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    card: Card,
    pipeline: wgpu::RenderPipeline,
    sampler: wgpu::Sampler,
}

/// A picture on the card.
pub(crate) struct Sheet(wgpu::BindGroup);

impl Glass {
    /// `card` is a part of the name of the card. Without it, it is the strongest one that reaches the screen.
    pub(crate) fn new(window: Arc<Window>, card: Option<&str>) -> anyhow::Result<Self> {
        let size = window.inner_size();
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::VULKAN,
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let surface = instance.create_surface(window)?;
        let adapter = adapter(&instance, &surface, card.unwrap_or_default())?;
        let about = adapter.get_info();
        info!("shown by {} ({})", about.name, about.driver_info);
        let card = pollster::block_on(Card::open(&adapter))?;
        let device = &card.device;

        let can = surface.get_capabilities(&adapter);
        // The colours are made as they are to be seen, so the card must not change them.
        let is_plain =
            |f: &TextureFormat| matches!(f, TextureFormat::Bgra8Unorm | TextureFormat::Rgba8Unorm);
        let format = (can.formats.into_iter().find(is_plain)).context("no plain 8-bit window")?;
        // With the first the screen takes the newest picture, with the second, which every card has, one after another.
        // Neither is ever torn on a screen of this card. On one that another card drives X may copy the pictures when it
        // likes, and then nothing here can help (vswitcher#142).
        let newest = can.present_modes.contains(&PresentMode::Mailbox);
        let config = wgpu::SurfaceConfiguration {
            format,
            present_mode: if newest {
                PresentMode::Mailbox
            } else {
                PresentMode::Fifo
            },
            desired_maximum_frame_latency: 1,
            ..surface
                .get_default_config(&adapter, size.width.max(1), size.height.max(1))
                .context("the card cannot draw on this window")?
        };
        surface.configure(device, &config);

        let shader = device.create_shader_module(wgpu::include_wgsl!("glass.wgsl"));
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: None,
            layout: None,
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("corner"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("pixel"),
                compilation_options: Default::default(),
                targets: &[Some(format.into())],
            }),
            multiview_mask: None,
            cache: None,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        Ok(Self {
            surface,
            config,
            card,
            pipeline,
            sampler,
        })
    }

    pub(crate) fn card(&self) -> &Card {
        &self.card
    }

    pub(crate) fn size(&self) -> (u32, u32) {
        (self.config.width, self.config.height)
    }

    pub(crate) fn resize(&mut self, width: u32, height: u32) {
        (self.config.width, self.config.height) = (width.max(1), height.max(1));
        self.surface.configure(&self.card.device, &self.config);
    }

    /// Puts a picture on the card: red, green, blue and one more byte, row by row.
    pub(crate) fn sheet(&self, width: u32, height: u32, pixels: &[u8]) -> Sheet {
        let what = wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
            texture_binding_view_dimension: None,
        };
        let order = TextureDataOrder::LayerMajor;
        let Card { device, queue, .. } = &self.card;
        self.hang(&device.create_texture_with_data(queue, &what, order, pixels))
    }

    /// Takes a picture that is on this card already.
    pub(crate) fn hang(&self, texture: &wgpu::Texture) -> Sheet {
        let view = texture.create_view(&Default::default());
        Sheet(
            self.card
                .device
                .create_bind_group(&wgpu::BindGroupDescriptor {
                    label: None,
                    layout: &self.pipeline.get_bind_group_layout(0),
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
                }),
        )
    }

    /// Shows the pictures at their places, on black. `false` means that the window could not be drawn on now,
    /// and it should be tried again.
    pub(crate) fn draw(&mut self, sheets: &[(&Sheet, Rect)]) -> anyhow::Result<bool> {
        let shown = match self.surface.get_current_texture() {
            // When the size does not fit any more, `resize` comes too.
            CurrentSurfaceTexture::Success(shown) | CurrentSurfaceTexture::Suboptimal(shown) => {
                shown
            }
            CurrentSurfaceTexture::Outdated => {
                self.surface.configure(&self.card.device, &self.config);
                return Ok(false);
            }
            CurrentSurfaceTexture::Timeout | CurrentSurfaceTexture::Occluded => return Ok(true),
            CurrentSurfaceTexture::Lost | CurrentSurfaceTexture::Validation => {
                bail!("the window cannot be drawn on any more")
            }
        };
        let view = shown.texture.create_view(&Default::default());
        let mut work = self.card.device.create_command_encoder(&Default::default());
        let mut pass = work.begin_render_pass(&wgpu::RenderPassDescriptor {
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        pass.set_pipeline(&self.pipeline);
        for (sheet, place) in sheets {
            let [x, y, width, height] =
                [place.x, place.y, place.width, place.height].map(|at| at as f32);
            pass.set_viewport(x, y, width, height, 0.0, 1.0);
            pass.set_bind_group(0, &sheet.0, &[]);
            pass.draw(0..3, 0..1);
        }
        drop(pass);
        self.card.queue.submit([work.finish()]);
        self.card.queue.present(shown);
        Ok(true)
    }
}

/// The strongest card with this in its name that reaches the window.
fn adapter(
    instance: &wgpu::Instance,
    surface: &wgpu::Surface<'_>,
    name: &str,
) -> anyhow::Result<wgpu::Adapter> {
    let all = pollster::block_on(instance.enumerate_adapters(wgpu::Backends::VULKAN));
    let names: Vec<_> = all.iter().map(|a| a.get_info().name).collect();
    let fits =
        |a: &wgpu::Adapter| a.get_info().name.contains(name) && a.is_surface_supported(surface);
    (all.into_iter().filter(fits))
        .max_by_key(|a| strength(a.get_info().device_type))
        .with_context(|| format!("no card {name:?} reaches the screen, there are {names:?}"))
}

fn strength(kind: DeviceType) -> u8 {
    match kind {
        DeviceType::DiscreteGpu => 4,
        DeviceType::IntegratedGpu => 3,
        DeviceType::VirtualGpu => 2,
        DeviceType::Other => 1,
        DeviceType::Cpu => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_card_is_stronger_than_the_processor() {
        let kinds = [
            DeviceType::Cpu,
            DeviceType::Other,
            DeviceType::VirtualGpu,
            DeviceType::IntegratedGpu,
            DeviceType::DiscreteGpu,
        ];
        assert!(kinds.map(strength).is_sorted_by(|a, b| a < b));
    }
}
