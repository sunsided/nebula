//! A texture that fills up tile by tile and sample by sample.

use eframe::wgpu;

use super::{LINES_FORMAT, THROUGH_FORMAT, VIEW_STRIDE};

/// Edge length of a tile. Small enough that a slow GPU finishes one well within a frame.
pub const TILE: u32 = 128;

/// A pair of textures (lines and transmittance) with one or six layers.
pub struct Target {
    /// Width and height in texels.
    pub size: [u32; 2],
    /// The views for the sky pass: lines, then transmittance.
    pub sampled: [wgpu::TextureView; 2],
    /// The views for the bake pass, for each layer.
    layers: Vec<[wgpu::TextureView; 2]>,
    /// The texture with the emission lines.
    pub lines: wgpu::Texture,
    /// View slot of the first layer.
    slot: u32,
    /// Samples for each texel when the target is done.
    samples: u32,
    /// Tiles that are done, over all samples and layers.
    done: u32,
}

/// The place of one tile in the order of work.
struct Tile {
    /// Which sample of each texel.
    sample: u32,
    /// Which layer.
    layer: usize,
    /// Left and top edge in tiles.
    at: [u32; 2],
}

impl Target {
    /// Makes a plain texture.
    pub fn flat(device: &wgpu::Device, size: [u32; 2], slot: u32, samples: u32) -> Self {
        Self::new(device, size, 1, 1, slot, samples)
    }

    /// Makes a cube map with `levels` levels of detail. The bake fills only the largest one.
    pub fn layered_cube(
        device: &wgpu::Device,
        size: u32,
        levels: u32,
        slot: u32,
        samples: u32,
    ) -> Self {
        Self::new(device, [size, size], 6, levels, slot, samples)
    }

    /// Makes the textures and their views.
    fn new(
        device: &wgpu::Device,
        size: [u32; 2],
        layers: u32,
        levels: u32,
        slot: u32,
        samples: u32,
    ) -> Self {
        let textures = [LINES_FORMAT, THROUGH_FORMAT].map(|format| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some("nebula"),
                size: wgpu::Extent3d {
                    width: size[0],
                    height: size[1],
                    depth_or_array_layers: layers,
                },
                mip_level_count: levels,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            })
        });
        let dimension = if layers == 6 {
            wgpu::TextureViewDimension::Cube
        } else {
            wgpu::TextureViewDimension::D2
        };

        Self {
            size,
            sampled: textures.each_ref().map(|t| {
                t.create_view(&wgpu::TextureViewDescriptor {
                    dimension: Some(dimension),
                    ..Default::default()
                })
            }),
            layers: (0..layers)
                .map(|layer| textures.each_ref().map(|t| layer_view(t, layer, 0)))
                .collect(),
            lines: textures[0].clone(),
            slot,
            samples,
            done: 0,
        }
    }

    /// Drops all progress. The old texels stay until new samples replace them.
    pub fn restart(&mut self) {
        self.done = 0;
    }

    /// True when every sample is in.
    pub fn is_done(&self) -> bool {
        self.has(self.samples)
    }

    /// True when every texel has at least `samples` samples, or all that this target takes.
    pub fn has(&self, samples: u32) -> bool {
        self.done >= samples.min(self.samples) * self.tiles_per_sample()
    }

    /// Finished part of the work, 0..=1.
    #[expect(clippy::cast_precision_loss, reason = "only for a progress bar")]
    pub fn fraction(&self) -> f32 {
        self.done as f32 / (self.samples * self.tiles_per_sample()) as f32
    }

    /// Records up to `budget` tiles, but stops after `samples` samples. Returns the tile count.
    pub fn bake(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        pipeline: &wgpu::RenderPipeline,
        groups: &[wgpu::BindGroup; 2],
        samples: u32,
        budget: u32,
    ) -> u32 {
        let start = self.done;
        let goal = samples.min(self.samples) * self.tiles_per_sample();
        let end = goal.min(start.saturating_add(budget)).max(start);

        while self.done < end {
            self.bake_run(encoder, pipeline, groups, end);
        }

        end - start
    }

    /// Starts a pass that replaces all texels of the first layer.
    pub fn replace<'e>(&self, encoder: &'e mut wgpu::CommandEncoder) -> wgpu::RenderPass<'e> {
        let attachments = self.layers[0].each_ref().map(|view| {
            Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations::default(),
            })
        });

        encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("replace"),
            color_attachments: &attachments,
            ..Default::default()
        })
    }

    /// Records sample number `sample` for the first `size` texels in one step.
    #[expect(
        clippy::cast_precision_loss,
        reason = "texture sizes are far below 2^24"
    )]
    pub fn bake_whole(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        pipeline: &wgpu::RenderPipeline,
        groups: &[wgpu::BindGroup; 2],
        sample: u32,
        size: [u32; 2],
    ) {
        let [w, h] = [0, 1].map(|i| size[i].min(self.size[i]));
        let mut pass = self.replace(encoder);
        pass.set_viewport(0.0, 0.0, w as f32, h as f32, 0.0, 1.0);
        pass.set_blend_constant(wgpu::Color::WHITE);
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &groups[0], &[self.slot * VIEW_STRIDE]);
        pass.set_bind_group(1, &groups[1], &[]);
        pass.draw(3 * sample..3 * sample + 3, 0..1);
    }

    /// Records tiles in one render pass, until `end` or until the layer or sample changes.
    fn bake_run(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        pipeline: &wgpu::RenderPipeline,
        groups: &[wgpu::BindGroup; 2],
        end: u32,
    ) {
        let first = self.tile(self.done);
        let attachments = self.layers[first.layer].each_ref().map(|view| {
            Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })
        });
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("bake"),
            color_attachments: &attachments,
            ..Default::default()
        });

        // A running mean: sample n gets the weight 1 / (n + 1).
        pass.set_blend_constant(grey(1.0 / f64::from(first.sample + 1)));
        pass.set_pipeline(pipeline);
        let slot = self.slot + u32::try_from(first.layer).unwrap_or(0);
        pass.set_bind_group(0, &groups[0], &[slot * VIEW_STRIDE]);
        pass.set_bind_group(1, &groups[1], &[]);

        while self.done < end {
            let tile = self.tile(self.done);
            if tile.layer != first.layer || tile.sample != first.sample {
                break;
            }

            let [x, y] = tile.at.map(|t| t * TILE);
            let [w, h] = [self.size[0] - x, self.size[1] - y].map(|s| s.min(TILE));
            pass.set_scissor_rect(x, y, w, h);
            pass.draw(3 * tile.sample..3 * tile.sample + 3, 0..1);
            self.done += 1;
        }
    }

    /// Columns and rows of tiles.
    fn grid(&self) -> [u32; 2] {
        self.size.map(|s| s.div_ceil(TILE))
    }

    /// Tiles on all layers.
    fn tiles_per_sample(&self) -> u32 {
        let [columns, rows] = self.grid();

        columns * rows * u32::try_from(self.layers.len()).unwrap_or(1)
    }

    /// Finds tile number `index` in the order of work.
    fn tile(&self, index: u32) -> Tile {
        let [columns, rows] = self.grid();
        let in_sample = index % self.tiles_per_sample();
        let in_layer = in_sample % (columns * rows);

        Tile {
            sample: index / self.tiles_per_sample(),
            layer: (in_sample / (columns * rows)) as usize,
            at: [in_layer % columns, in_layer / columns],
        }
    }
}

/// A view of one layer and level, to render to.
pub fn layer_view(texture: &wgpu::Texture, layer: u32, level: u32) -> wgpu::TextureView {
    texture.create_view(&wgpu::TextureViewDescriptor {
        dimension: Some(wgpu::TextureViewDimension::D2),
        base_mip_level: level,
        mip_level_count: Some(1),
        base_array_layer: layer,
        array_layer_count: Some(1),
        ..Default::default()
    })
}

/// A colour with four equal components.
fn grey(v: f64) -> wgpu::Color {
    wgpu::Color {
        r: v,
        g: v,
        b: v,
        a: v,
    }
}
