//! The renderer: marches the nebula into textures in small tiles, then draws the sky from them.
//!
//! ```mermaid
//! flowchart LR
//!     R[Recipe] --> P[preview cube, at once]
//!     R --> F[full cube, tile by tile]
//!     C[Camera at rest] --> S[screen target, native resolution]
//!     P --> K[sky pass]
//!     F --> K
//!     S --> K
//!     T[stars, per pixel] --> K
//! ```
//!
//! The cubes cover every direction, so the sky can turn at full frame rate. As soon as the
//! camera rests, the screen target takes over with one texel for each pixel.

use bytemuck::{Pod, Zeroable};
use eframe::wgpu;

use crate::camera::{Basis, FACES};
use crate::recipe::Params;

mod glow;
mod pipelines;
mod target;
pub mod timer;
mod volume;

use glow::Glow;
use pipelines::{
    BakeLayouts, bake_groups, bake_pipeline, light_pipeline, noise_pipeline, sky_group,
    sky_pipeline, uniform,
};
use target::Target;
use timer::Timer;
use volume::{LIGHT_SIZE, NOISE_SIZE};

/// Emission lines and scattered starlight.
const LINES_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
/// Transmittance.
const THROUGH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R16Float;

/// Distance between two views in the view buffer. Every backend accepts this alignment.
const VIEW_STRIDE: u32 = 256;
/// First view of the preview cube, the full cube and the screen target.
const PREVIEW_SLOT: u32 = 0;
/// See [`PREVIEW_SLOT`].
const FULL_SLOT: u32 = 6;
/// See [`PREVIEW_SLOT`].
const SCREEN_SLOT: u32 = 12;
/// Number of views in the view buffer.
const SLOTS: u32 = 13;

/// Edge length of the preview cube.
const PREVIEW_SIZE: u32 = 256;
/// Samples for each texel of the preview cube.
const PREVIEW_SAMPLES: u32 = 2;
/// Samples for each texel of the full cube.
const FULL_SAMPLES: u32 = 6;
/// Samples for each pixel of the screen target.
pub const SCREEN_SAMPLES: u32 = 32;

/// Samples of the screen target that come before the first pass of the cube.
const FIRST_LOOK: u32 = 4;

/// Number of bright stars with diffraction spikes.
pub const HEROES: usize = 24;

/// The uniform block of one bake view. The layout must match `View` in `bake.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct View {
    /// Basis vector, and the width in pixels.
    right: [f32; 4],
    /// Basis vector, and the height in pixels.
    up: [f32; 4],
    /// View direction, and the angle of one pixel.
    forward: [f32; 4],
    /// Number of march steps.
    quality: [f32; 4],
}

/// The uniform block of `sky.wgsl`. The layout must match `Sky` there.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct Sky {
    /// Basis vector, and the viewport width in pixels.
    right: [f32; 4],
    /// Basis vector, and the viewport height in pixels.
    up: [f32; 4],
    /// View direction, and the angle of one pixel.
    forward: [f32; 4],
    /// Weight of the full cube, weight of the screen target, exposure, contrast.
    pub mixing: [f32; 4],
    /// Saturation, star density, star brightness, number of spike axes.
    pub look: [f32; 4],
    /// Viewport origin in pixels, seed, size of the star discs.
    pub frame: [f32; 4],
    /// Colours of the four emission channels.
    pub palette: [[f32; 4]; 4],
    /// Direction and brightness of the bright stars. Negative: behind the dust.
    pub heroes: [[f32; 4]; HEROES],
    /// Direction and angular radius of the planet. Radius 0: no planet.
    pub planet: [f32; 4],
    /// Direction to the sun of the planet, and strength of the glow.
    pub sun: [f32; 4],
}

impl Sky {
    /// Sets the view for a viewport of `size` pixels.
    pub fn set_view(&mut self, basis: Basis, size: [u32; 2]) {
        let view = View::new(basis, size, 0.0);
        self.right = view.right;
        self.up = view.up;
        self.forward = view.forward;
    }
}

impl View {
    /// Packs a basis for a target of `size` pixels.
    #[expect(
        clippy::cast_precision_loss,
        reason = "texture sizes are far below 2^24"
    )]
    fn new(basis: Basis, size: [u32; 2], steps: f32) -> Self {
        let pack = |v: [f32; 3], w| [v[0], v[1], v[2], w];
        let [width, height] = size.map(|s| s as f32);
        let half_height = basis.up.iter().map(|c| c * c).sum::<f32>().sqrt();

        Self {
            right: pack(basis.right, width),
            up: pack(basis.up, height),
            forward: pack(basis.forward, 2.0 * half_height / height),
            quality: [steps, 0.0, 0.0, 0.0],
        }
    }
}

/// How far the textures have progressed.
#[derive(Clone, Copy)]
pub struct Progress {
    /// True when the full cube covers the whole sky.
    pub cube_ready: bool,
    /// True when the screen target covers the whole view.
    pub screen_ready: bool,
    /// Finished part of all work, 0..=1.
    pub fraction: f32,
}

/// Owns every texture and pipeline.
pub struct Renderer {
    /// The device that made all resources.
    device: wgpu::Device,
    /// Uploads uniforms and submits the bake.
    queue: wgpu::Queue,
    /// Marches the volume.
    bake: wgpu::RenderPipeline,
    /// Draws the sky.
    sky: wgpu::RenderPipeline,
    /// Fills the light volume.
    light: wgpu::RenderPipeline,
    /// Bind groups of the bake pass: recipe, view and noise, then the light volume.
    bake_groups: [wgpu::BindGroup; 2],
    /// Transmittance from each point to each star.
    light_volume: wgpu::TextureView,
    /// Makes the small levels of the preview cube.
    glow: Glow,
    /// Keeps the bake within its time limit.
    timer: Timer,
    /// Bind group of the sky pass. Depends on the textures.
    sky_group: wgpu::BindGroup,
    /// Holds [`Params`].
    params: wgpu::Buffer,
    /// Holds [`SLOTS`] views, [`VIEW_STRIDE`] bytes apart.
    views: wgpu::Buffer,
    /// Holds [`Sky`].
    sky_uniform: wgpu::Buffer,
    /// Small cube that follows every change at once.
    preview: Target,
    /// Large cube for a moving camera.
    full: Target,
    /// Native resolution for a camera at rest.
    screen: Target,
    /// The view in the screen target. `None` while the camera moves.
    screen_view: Option<Basis>,
    /// March steps for the full cube and the screen target.
    steps: f32,
}

impl Renderer {
    /// Makes a renderer that draws to `format`, with a full cube of `cube_size` texels per edge.
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
        cube_size: u32,
    ) -> Self {
        let params = uniform(device, "params", size_of::<Params>() as u64);
        let views = uniform(device, "views", u64::from(SLOTS * VIEW_STRIDE));
        let sky_uniform = uniform(device, "sky", size_of::<Sky>() as u64);

        let preview = Target::layered_cube(
            device,
            PREVIEW_SIZE,
            glow::LEVELS,
            PREVIEW_SLOT,
            PREVIEW_SAMPLES,
        );
        let full = Target::cube(device, cube_size, FULL_SLOT, FULL_SAMPLES);
        let screen = Target::flat(device, [1, 1], SCREEN_SLOT, SCREEN_SAMPLES);

        let noise_volume = volume::create(device, "noise", NOISE_SIZE);
        let light_volume = volume::create(device, "light", LIGHT_SIZE);
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        let noise = noise_pipeline(device);
        volume::fill(&mut encoder, &noise_volume, NOISE_SIZE, &noise, None);
        queue.submit([encoder.finish()]);

        let layouts = BakeLayouts::new(device);
        let bake_groups = bake_groups(
            device,
            &layouts,
            [&params, &views],
            [&noise_volume, &light_volume],
        );

        let sky_pipeline = sky_pipeline(device, format);
        let sky_group = sky_group(
            device,
            &sky_pipeline,
            &sky_uniform,
            [&preview, &full, &screen],
        );

        let renderer = Self {
            device: device.clone(),
            queue: queue.clone(),
            bake: bake_pipeline(device, &layouts),
            light: light_pipeline(device, &layouts),
            glow: Glow::new(device, &views, &preview),
            timer: Timer::new(device, queue),
            sky: sky_pipeline,
            bake_groups,
            light_volume,
            sky_group,
            params,
            views,
            sky_uniform,
            preview,
            full,
            screen,
            screen_view: None,
            steps: 110.0,
        };
        renderer.write_cube_views();

        renderer
    }

    /// Starts a new nebula. The old one stays visible only until the preview is done.
    pub fn set_params(&mut self, params: &Params) {
        self.queue
            .write_buffer(&self.params, 0, bytemuck::bytes_of(params));
        self.preview.restart();
        self.full.restart();
        self.screen.restart();
    }

    /// Changes the edge length of the full cube.
    pub fn set_cube_size(&mut self, size: u32) {
        self.full = Target::cube(&self.device, size, FULL_SLOT, FULL_SAMPLES);
        self.write_cube_views();
        self.rebind();
    }

    /// Tells the screen target what to show. `None` means that the camera moves.
    pub fn set_screen(&mut self, view: Option<Basis>, size: [u32; 2]) {
        let size = size.map(|s| s.clamp(1, self.device.limits().max_texture_dimension_2d));
        if self.screen_view == view && (view.is_none() || self.screen.size == size) {
            return;
        }

        self.screen_view = view;
        self.screen.restart();
        let Some(basis) = view else { return };
        if self.screen.size != size {
            self.screen = Target::flat(&self.device, size, SCREEN_SLOT, SCREEN_SAMPLES);
            self.rebind();
        }

        self.write_view(SCREEN_SLOT, &View::new(basis, size, self.steps));
    }

    /// Continues the bake for about `limit` milliseconds of GPU time. `frame` is the last frame
    /// time in seconds.
    ///
    /// The preview always finishes in one call. After it come a first look at the screen target,
    /// one pass of the cube, the rest of the screen target, and the rest of the cube.
    pub fn advance(&mut self, limit: f32, frame: f32) {
        let mut encoder = self.encoder();
        if self.preview.is_done() {
            let budget = self.timer.budget(limit, frame);
            self.timer.start(&mut encoder);
            let mut left = budget;
            let mut bake = |target: &mut Target, passes: u32| {
                left -= target.bake(&mut encoder, &self.bake, &self.bake_groups, passes, left);
            };
            let look = self.screen_view.is_some();
            if look {
                bake(&mut self.screen, FIRST_LOOK);
            }
            bake(&mut self.full, 1);
            if look {
                bake(&mut self.screen, SCREEN_SAMPLES);
            }
            bake(&mut self.full, FULL_SAMPLES);
            self.timer.stop(&mut encoder, budget - left);
        } else {
            self.bake_preview(&mut encoder);
        }

        self.queue.submit([encoder.finish()]);
    }

    /// Records everything that a new nebula needs first: shadows, the preview cube and the glow.
    fn bake_preview(&mut self, encoder: &mut wgpu::CommandEncoder) {
        let group = &self.bake_groups[0];
        volume::fill(
            encoder,
            &self.light_volume,
            LIGHT_SIZE,
            &self.light,
            Some(group),
        );
        let preview = &mut self.preview;
        preview.bake(
            encoder,
            &self.bake,
            &self.bake_groups,
            PREVIEW_SAMPLES,
            u32::MAX,
        );
        self.glow.spread(encoder);
    }

    /// A new command encoder.
    fn encoder(&self) -> wgpu::CommandEncoder {
        self.device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("bake"),
            })
    }

    /// Bakes only the screen target until it has `samples` samples, for offline images.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn finish_screen(&mut self, samples: u32) -> Result<(), wgpu::PollError> {
        let start = std::time::Instant::now();
        let mut encoder = self.encoder();
        self.bake_preview(&mut encoder);
        self.queue.submit([encoder.finish()]);
        self.device.poll(wgpu::PollType::wait_indefinitely())?;
        log::info!("first look: {:.1?}", start.elapsed());

        while !self.screen.has(samples) {
            let mut encoder = self.encoder();
            // Short submissions keep the desktop responsive.
            self.screen
                .bake(&mut encoder, &self.bake, &self.bake_groups, samples, 64);
            self.queue.submit([encoder.finish()]);
            self.device.poll(wgpu::PollType::wait_indefinitely())?;
        }
        log::info!("{samples} samples: {:.1?}", start.elapsed());

        Ok(())
    }

    /// The state of the textures.
    pub fn progress(&self) -> Progress {
        let screen = if self.screen_view.is_some() {
            self.screen.fraction()
        } else {
            0.0
        };

        Progress {
            cube_ready: self.full.is_covered(),
            screen_ready: self.screen_view.is_some() && self.screen.is_covered(),
            fraction: f32::midpoint(self.full.fraction(), screen),
        }
    }

    /// Uploads the uniforms of the sky pass.
    pub fn set_sky(&self, sky: &Sky) {
        self.queue
            .write_buffer(&self.sky_uniform, 0, bytemuck::bytes_of(sky));
    }

    /// Draws the sky into the current viewport.
    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        pass.set_pipeline(&self.sky);
        pass.set_bind_group(0, &self.sky_group, &[]);
        pass.draw(0..3, 0..1);
    }

    /// Uploads the views of both cubes.
    fn write_cube_views(&self) {
        for (slot, face) in (0_u32..).zip(FACES) {
            self.write_view(
                PREVIEW_SLOT + slot,
                &View::new(face, self.preview.size, 56.0),
            );
            self.write_view(
                FULL_SLOT + slot,
                &View::new(face, self.full.size, self.steps),
            );
        }
    }

    /// Uploads one view.
    fn write_view(&self, slot: u32, view: &View) {
        let offset = u64::from(slot * VIEW_STRIDE);
        self.queue
            .write_buffer(&self.views, offset, bytemuck::bytes_of(view));
    }

    /// Makes the sky bind group again after a texture changed.
    fn rebind(&mut self) {
        let targets = [&self.preview, &self.full, &self.screen];
        self.sky_group = sky_group(&self.device, &self.sky, &self.sky_uniform, targets);
    }
}
