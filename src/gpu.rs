//! The renderer: marches the nebula into textures in small tiles, then draws the sky from them.
//!
//! ```mermaid
//! flowchart LR
//!     R[Recipe] --> L[light volume and glow cube, at once]
//!     C[camera moves] --> F[flow: a small image in each frame, added to the last picture]
//!     C2[camera rests] --> S[screen target, tile by tile]
//!     L --> K[sky pass]
//!     F --> K
//!     S --> K
//!     T[stars, per pixel] --> K
//! ```
//!
//! Every picture has one texel for each pixel of the screen. Nothing is stretched.

use bytemuck::{Pod, Zeroable};
use eframe::wgpu;

use crate::camera::{FACES, Pose};
use crate::recipe::Params;

mod flow;
mod glow;
mod pair;
mod pipelines;
mod target;
pub mod timer;
mod volume;

use flow::{Flow, Gpu};
use glow::Glow;
use pair::Pair;
use pipelines::{
    BakeLayouts, bake_groups, bake_pipeline, light_pipeline, noise_pipeline, sky_group,
    sky_pipeline, uniform,
};
use target::Target;
use timer::Timer;
use volume::{LIGHT_SIZE, NOISE_SIZE};

/// Emission lines and scattered starlight.
const LINES_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
/// Transmittance, and one divided by the distance of the gas. The flow stores a count instead.
const THROUGH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rg16Float;

/// Distance between two views in the view buffer. Every backend accepts this alignment.
const VIEW_STRIDE: u32 = 256;
/// First view of the first glow cube. The blur between its levels uses the same views.
const PREVIEW_SLOT: u32 = 0;
/// First view of each glow cube. A cube uses six views.
const PREVIEW_SLOTS: [u32; 2] = [PREVIEW_SLOT, 6];
/// View of the small image for a moving camera.
const FLOW_SLOT: u32 = 12;
/// View of the screen target.
const SCREEN_SLOT: u32 = 13;
/// Number of views in the view buffer.
const SLOTS: u32 = 14;

/// Edge length of a glow cube.
const PREVIEW_SIZE: u32 = 256;
/// Samples for each texel of a glow cube.
const PREVIEW_SAMPLES: u32 = 2;
/// March steps for a glow cube.
const PREVIEW_STEPS: f32 = 56.0;
/// Distance that the camera may move before the glow is out of date.
const PREVIEW_REACH: f32 = 0.05;
/// Samples for each pixel of the screen target.
pub const SCREEN_SAMPLES: u32 = 32;
/// Samples of the screen target before it replaces the flow.
const FIRST_LOOK: u32 = 6;
/// Time to blend from the flow to the screen target, in seconds.
const REST_FADE: f32 = 0.4;
/// March steps for the screen target.
const STEPS: f32 = 110.0;
/// March steps for the flow.
const FLOW_STEPS: f32 = 72.0;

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
    /// Number of march steps, and the distance of the camera from the start position.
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
    /// Weight of the picture at rest, index of the moving picture, exposure, contrast.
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
    /// Distance of the camera from the start position.
    eye: [f32; 4],
    /// 1 if the star flares follow the camera, 0 if they are fixed to the sky. Three free values.
    pub lens: [f32; 4],
    /// Position and blend weight of both glow cubes.
    glows: [[f32; 4]; 2],
}

impl Sky {
    /// Sets the view for a viewport of `size` pixels.
    pub fn set_view(&mut self, pose: Pose, size: [u32; 2]) {
        let view = View::new(pose, size, 0.0);
        let [x, y, z] = pose.eye;
        self.eye = [x, y, z, 0.0];
        self.right = view.right;
        self.up = view.up;
        self.forward = view.forward;
    }
}

impl View {
    /// Packs a pose for a target of `size` pixels.
    #[expect(
        clippy::cast_precision_loss,
        reason = "texture sizes are far below 2^24"
    )]
    fn new(pose: Pose, size: [u32; 2], steps: f32) -> Self {
        let basis = pose.basis;
        let [x, y, z] = pose.eye;
        let pack = |v: [f32; 3], w| [v[0], v[1], v[2], w];
        let [width, height] = size.map(|s| s as f32);
        let half_height = basis.up.iter().map(|c| c * c).sum::<f32>().sqrt();

        Self {
            right: pack(basis.right, width),
            up: pack(basis.up, height),
            forward: pack(basis.forward, 2.0 * half_height / height),
            quality: [steps, x, y, z],
        }
    }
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
    /// Makes the small levels of each glow cube.
    glows: [Glow; 2],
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
    /// Small cubes with the glow.
    previews: Pair,
    /// The picture of a moving camera.
    flow: Flow,
    /// The picture of a camera at rest.
    screen: Target,
    /// The view in the screen target. `None` while the camera moves.
    screen_pose: Option<Pose>,
    /// Blend weight of the screen target, 0..=1.
    rest: f32,
}

impl Renderer {
    /// Makes a renderer that draws to `format`.
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, format: wgpu::TextureFormat) -> Self {
        let params = uniform(device, "params", size_of::<Params>() as u64);
        let views = uniform(device, "views", u64::from(SLOTS * VIEW_STRIDE));
        let sky_uniform = uniform(device, "sky", size_of::<Sky>() as u64);

        let previews = PREVIEW_SLOTS.map(|slot| {
            Target::layered_cube(device, PREVIEW_SIZE, glow::LEVELS, slot, PREVIEW_SAMPLES)
        });
        let flow = Flow::new(device);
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
        let [a, b] = flow.pictures();
        let sky_group = sky_group(
            device,
            &sky_pipeline,
            &sky_uniform,
            [a, b, &screen],
            previews.each_ref(),
        );

        let renderer = Self {
            device: device.clone(),
            queue: queue.clone(),
            bake: bake_pipeline(device, &layouts),
            light: light_pipeline(device, &layouts),
            glows: previews.each_ref().map(|p| Glow::new(device, &views, p)),
            timer: Timer::new(device, queue),
            sky: sky_pipeline,
            bake_groups,
            light_volume,
            sky_group,
            params,
            views,
            sky_uniform,
            previews: Pair::new(previews),
            flow,
            screen,
            screen_pose: None,
            rest: 0.0,
        };
        // The blur of both glow cubes reads the first views. Only their directions matter.
        let origin = Pose {
            eye: [0.0; 3],
            basis: FACES[0],
        };
        renderer.write_cube_views(PREVIEW_SLOT, origin);

        renderer
    }

    /// Starts a new nebula.
    pub fn set_params(&mut self, params: &Params) {
        self.queue
            .write_buffer(&self.params, 0, bytemuck::bytes_of(params));
        self.previews.clear();
        self.flow.clear();
        self.drop_screen();
    }

    /// Changes the size of all pictures.
    pub fn set_screen_size(&mut self, size: [u32; 2]) {
        let size = size.map(|s| s.clamp(1, self.device.limits().max_texture_dimension_2d));
        if self.screen.size == size {
            return;
        }

        self.screen = Target::flat(&self.device, size, SCREEN_SLOT, SCREEN_SAMPLES);
        self.flow.resize(&self.device, size);
        self.drop_screen();
        let [a, b] = self.flow.pictures();
        self.sky_group = sky_group(
            &self.device,
            &self.sky,
            &self.sky_uniform,
            [a, b, &self.screen],
            self.previews.targets.each_ref(),
        );
    }

    /// Continues the pictures of the view `now` for about `limit` milliseconds of GPU time.
    ///
    /// Call this for each frame while [`Renderer::progress`] is below 1. `still` is true if the
    /// camera rests. `frame` is the last frame time in seconds.
    pub fn advance(&mut self, now: Pose, still: bool, limit: f32, frame: f32) {
        let mut encoder = self.encoder();
        if self.previews.pose().is_none() {
            self.start_nebula(&mut encoder, now);
        }

        let budget = self.timer.budget(limit, frame);
        self.timer.start(&mut encoder);
        let mut used = self.bake_glow(&mut encoder, now);
        let left = budget.saturating_sub(used).max(1);
        used += if still {
            self.rest_at(&mut encoder, now, left)
        } else {
            self.move_to(&mut encoder, now, left)
        };
        self.timer.stop(&mut encoder, used);

        if let Some(index) = self.previews.settle(frame) {
            self.glows[index].spread(&mut encoder);
        }
        if still && self.screen.has(FIRST_LOOK) {
            self.rest = (self.rest + frame / REST_FADE).min(1.0);
        }
        self.queue.submit([encoder.finish()]);
    }

    /// Continues the glow cube, and starts a new one if the camera has left the old one. Returns the
    /// number of tiles.
    fn bake_glow(&mut self, encoder: &mut wgpu::CommandEncoder, now: Pose) -> u32 {
        let far = |pose: Pose| pose.distance(now) > PREVIEW_REACH;
        if self.previews.is_idle() && self.previews.pose().is_none_or(far) {
            let index = self.previews.begin(now);
            self.write_cube_views(PREVIEW_SLOTS[index], now);
        }

        self.previews.back().map_or(0, |cube| {
            cube.bake(encoder, &self.bake, &self.bake_groups, PREVIEW_SAMPLES, 1)
        })
    }

    /// Continues the picture of a moving camera. Returns the number of tiles.
    fn move_to(&mut self, encoder: &mut wgpu::CommandEncoder, now: Pose, budget: u32) -> u32 {
        // The picture at rest is the best start.
        let ready = self.rest >= 1.0;
        let seed = self.screen_pose.filter(|_| ready);
        let used = self.flow_step(encoder, now, false, seed, budget);
        self.drop_screen();

        used
    }

    /// Continues the picture of a camera at rest. Returns the number of tiles.
    fn rest_at(&mut self, encoder: &mut wgpu::CommandEncoder, now: Pose, budget: u32) -> u32 {
        if self.screen_pose != Some(now) {
            self.drop_screen();
            self.screen_pose = Some(now);
            let view = View::new(now, self.screen.size, STEPS);
            self.write_view(SCREEN_SLOT, &view);
        }

        // Until the picture is good enough, the flow continues with half of the time.
        let mut used = 0;
        if self.rest < 1.0 {
            used = self.flow_step(encoder, now, true, None, budget.div_ceil(2));
        }
        let left = budget.saturating_sub(used).max(1);
        let (bake, groups) = (&self.bake, &self.bake_groups);

        used + self
            .screen
            .bake(encoder, bake, groups, SCREEN_SAMPLES, left)
    }

    /// Records one step of the flow. `seed` is the view of the screen target, to start from it.
    fn flow_step(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        now: Pose,
        still: bool,
        seed: Option<Pose>,
        budget: u32,
    ) -> u32 {
        let gpu = Gpu {
            device: &self.device,
            queue: &self.queue,
            views: &self.views,
            bake: &self.bake,
            bake_groups: &self.bake_groups,
            steps: FLOW_STEPS,
        };
        let seed = seed.map(|pose| (&self.screen, pose));

        self.flow.advance(gpu, encoder, now, still, seed, budget)
    }

    /// Drops the picture at rest.
    fn drop_screen(&mut self) {
        self.screen.restart();
        self.screen_pose = None;
        self.rest = 0.0;
    }

    /// Records everything that a new nebula needs first: shadows, a glow cube and its blur.
    fn start_nebula(&mut self, encoder: &mut wgpu::CommandEncoder, pose: Pose) {
        let group = &self.bake_groups[0];
        volume::fill(
            encoder,
            &self.light_volume,
            LIGHT_SIZE,
            &self.light,
            Some(group),
        );
        let index = self.previews.begin(pose);
        self.write_cube_views(PREVIEW_SLOTS[index], pose);
        if let Some(cube) = self.previews.back() {
            let groups = &self.bake_groups;
            cube.bake(encoder, &self.bake, groups, PREVIEW_SAMPLES, u32::MAX);
        }
        self.previews.settle(0.0);
        self.glows[index].spread(encoder);
    }

    /// A new command encoder.
    fn encoder(&self) -> wgpu::CommandEncoder {
        self.device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("bake"),
            })
    }

    /// Bakes one view with `samples` samples and nothing else, for offline images.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn finish_view(
        &mut self,
        pose: Pose,
        size: [u32; 2],
        samples: u32,
    ) -> Result<(), wgpu::PollError> {
        let start = std::time::Instant::now();
        self.set_screen_size(size);
        self.drop_screen();
        self.write_view(SCREEN_SLOT, &View::new(pose, self.screen.size, STEPS));
        let mut encoder = self.encoder();
        self.start_nebula(&mut encoder, pose);
        self.queue.submit([encoder.finish()]);

        while !self.screen.has(samples) {
            let mut encoder = self.encoder();
            // Short submissions keep the desktop responsive.
            self.screen
                .bake(&mut encoder, &self.bake, &self.bake_groups, samples, 64);
            self.queue.submit([encoder.finish()]);
            self.device.poll(wgpu::PollType::wait_indefinitely())?;
        }
        self.screen_pose = Some(pose);
        self.rest = 1.0;
        log::info!("{samples} samples: {:.1?}", start.elapsed());

        Ok(())
    }

    /// Finished part of the picture at rest for the view `now`, 0..=1.
    pub fn progress(&self, now: Pose) -> f32 {
        if self.screen_pose == Some(now) && self.rest >= 1.0 && self.previews.is_idle() {
            self.screen.fraction()
        } else if self.screen_pose == Some(now) {
            self.screen.fraction().min(0.99)
        } else {
            0.0
        }
    }

    /// Uploads the uniforms of the sky pass.
    pub fn set_sky(&self, mut sky: Sky) {
        sky.mixing[0] = self.rest;
        sky.mixing[1] = f32::from(self.flow.front() == Some(1));
        sky.glows = self.previews.layers();
        self.queue
            .write_buffer(&self.sky_uniform, 0, bytemuck::bytes_of(&sky));
    }

    /// Draws the sky into the current viewport.
    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        pass.set_pipeline(&self.sky);
        pass.set_bind_group(0, &self.sky_group, &[]);
        pass.draw(0..3, 0..1);
    }

    /// Uploads the six views of a glow cube, from `slot` on.
    fn write_cube_views(&self, slot: u32, pose: Pose) {
        for (slot, basis) in (slot..).zip(FACES) {
            let view = View::new(Pose { basis, ..pose }, [PREVIEW_SIZE; 2], PREVIEW_STEPS);
            self.write_view(slot, &view);
        }
    }

    /// Uploads one view.
    fn write_view(&self, slot: u32, view: &View) {
        let offset = u64::from(slot * VIEW_STRIDE);
        self.queue
            .write_buffer(&self.views, offset, bytemuck::bytes_of(view));
    }
}

#[cfg(test)]
mod tests {
    use eframe::wgpu::naga::{front::wgsl, valid};

    /// Every shader compiles. Without this, a mistake shows only when the app starts.
    #[test]
    fn shaders_are_valid() {
        for (name, source) in [
            ("bake", include_str!("../shaders/bake.wgsl")),
            ("blur", include_str!("../shaders/blur.wgsl")),
            ("flow", include_str!("../shaders/flow.wgsl")),
            ("noise", include_str!("../shaders/noise.wgsl")),
            ("sky", include_str!("../shaders/sky.wgsl")),
        ] {
            let module = wgsl::parse_str(source)
                .unwrap_or_else(|e| panic!("{name}: {}", e.emit_to_string(source)));
            let flags = valid::ValidationFlags::all();
            let result =
                valid::Validator::new(flags, valid::Capabilities::empty()).validate(&module);

            assert!(result.is_ok(), "{name}: {result:?}");
        }
    }
}
