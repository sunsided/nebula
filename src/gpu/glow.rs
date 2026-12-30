//! Glow around bright gas: a chain of ever smaller, ever softer copies of the preview cube.

use eframe::wgpu;

use super::pipelines::{fullscreen_pipeline, group, linear_sampler};
use super::target::{Target, layer_view};
use super::{LINES_FORMAT, PREVIEW_SLOT, VIEW_STRIDE, View};
use crate::camera::FACES;

/// Levels of the preview cube, from 256 to 8 texels per edge.
pub const LEVELS: u32 = 6;

/// Fills the small levels of the preview cube.
pub struct Glow {
    /// Blurs one level into the next.
    pipeline: wgpu::RenderPipeline,
    /// One target view and its bind group, in the order of work.
    passes: Vec<(wgpu::TextureView, wgpu::BindGroup)>,
}

impl Glow {
    /// Prepares one pass for each face of each small level of `cube`.
    pub fn new(device: &wgpu::Device, views: &wgpu::Buffer, cube: &Target) -> Self {
        let source = wgpu::include_wgsl!("../../shaders/blur.wgsl");
        let targets = [Some(LINES_FORMAT.into())];
        let pipeline = fullscreen_pipeline(device, source, "fs_main", None, &targets);
        let layout = pipeline.get_bind_group_layout(0);
        let sampler = linear_sampler(device, wgpu::AddressMode::ClampToEdge);

        let mut passes = Vec::new();
        for level in 1..LEVELS {
            let above = cube.lines.create_view(&wgpu::TextureViewDescriptor {
                dimension: Some(wgpu::TextureViewDimension::Cube),
                base_mip_level: level - 1,
                mip_level_count: Some(1),
                ..Default::default()
            });
            for (face, _) in (0_u32..).zip(FACES) {
                let view = wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: views,
                    offset: u64::from((PREVIEW_SLOT + face) * VIEW_STRIDE),
                    size: wgpu::BufferSize::new(size_of::<View>() as u64),
                });
                let resources = vec![
                    view,
                    wgpu::BindingResource::TextureView(&above),
                    wgpu::BindingResource::Sampler(&sampler),
                ];
                let target = layer_view(&cube.lines, face, level);
                passes.push((target, group(device, &layout, resources)));
            }
        }

        Self { pipeline, passes }
    }

    /// Records all passes.
    pub fn spread(&self, encoder: &mut wgpu::CommandEncoder) {
        for (view, group) in &self.passes {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("glow"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations::default(),
                })],
                ..Default::default()
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, group, &[]);
            pass.draw(0..3, 0..1);
        }
    }
}
