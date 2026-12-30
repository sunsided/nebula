//! Images without a window: test shots and skybox export.

use std::error::Error;
use std::path::Path;

use eframe::wgpu;
use miniscreenshot_wgpu::{Screenshot, capture};

use crate::camera::{Camera, FACES, Pose};
use crate::gpu::{Renderer, SCREEN_SAMPLES};
use crate::look::Look;
use crate::recipe::{Kind, Knobs, Recipe};

/// Colour format of every exported image.
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

/// File names of the cube faces, in the order of [`FACES`].
const FACE_NAMES: [&str; 6] = ["px", "nx", "py", "ny", "pz", "nz"];

/// A device without a window.
pub struct Studio {
    /// Makes the textures.
    device: wgpu::Device,
    /// Runs the work.
    queue: wgpu::Queue,
    /// Draws the images.
    renderer: Renderer,
    /// Samples for each pixel. Fewer samples give a fast draft.
    pub samples: u32,
}

impl Studio {
    /// Opens the fastest GPU.
    ///
    /// # Errors
    ///
    /// Returns an error if there is no usable GPU.
    pub fn open() -> Result<Self, Box<dyn Error + Send + Sync>> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        }))?;
        let (device, queue) =
            pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))?;

        Ok(Self::on(&device, &queue))
    }

    /// Shares a device that is already open.
    pub fn on(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        Self {
            device: device.clone(),
            queue: queue.clone(),
            renderer: Renderer::new(device, queue, FORMAT),
            samples: SCREEN_SAMPLES,
        }
    }

    /// Renders one image of `size` pixels. `live` draws the star flares as on the screen. Without it,
    /// they are fixed to the sky, so that cube faces agree.
    ///
    /// # Errors
    ///
    /// Returns an error if the image is too large for the GPU, or if the GPU fails.
    pub fn shoot(
        &mut self,
        recipe: &Recipe,
        look: &Look,
        view: Pose,
        size: [u32; 2],
        live: bool,
    ) -> Result<Screenshot, Box<dyn Error + Send + Sync>> {
        let limit = self.device.limits().max_texture_dimension_2d;
        if size.iter().any(|&s| s > limit) {
            let [width, height] = size;
            return Err(
                format!("{width}x{height} is too large: the limit is {limit} pixels").into(),
            );
        }

        self.renderer.set_params(&recipe.params());
        self.renderer.finish_view(view, size, self.samples)?;

        let mut sky = look.sky(recipe, view.eye);
        sky.set_view(view, size);
        sky.lens[0] = f32::from(live);
        self.renderer.set_sky(sky);

        Ok(capture(&self.device, &self.queue, &self.draw(size))?)
    }

    /// Writes the six faces of a sky box to the directory `dir`.
    ///
    /// # Errors
    ///
    /// Returns an error if the GPU fails or a file cannot be written.
    pub fn export(
        &mut self,
        recipe: &Recipe,
        look: &Look,
        size: u32,
        eye: [f32; 3],
        dir: &Path,
    ) -> Result<(), Box<dyn Error + Send + Sync>> {
        std::fs::create_dir_all(dir)?;
        for (face, name) in FACES.into_iter().zip(FACE_NAMES) {
            let image = self.shoot(recipe, look, Pose { eye, basis: face }, [size, size], false)?;
            image.save(dir.join(format!("{name}.png")))?;
        }

        Ok(())
    }

    /// Draws the sky into a new texture.
    fn draw(&self, [width, height]: [u32; 2]) -> wgpu::Texture {
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("shot"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("shot"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations::default(),
            })],
            ..Default::default()
        });
        self.renderer.draw(&mut pass);
        drop(pass);
        self.queue.submit([encoder.finish()]);

        texture
    }
}

/// What [`shots`] writes.
pub struct Job {
    /// Part of the kind name in lower case. Empty selects all kinds.
    pub only: String,
    /// The first seed.
    pub first_seed: u32,
    /// Number of seeds for each kind.
    pub seeds: u32,
    /// Width and height in pixels, not zero.
    pub size: [u32; 2],
    /// Samples for each pixel, not zero.
    pub samples: u32,
    /// Writes the six cube faces instead of one view.
    pub skybox: bool,
}

impl Default for Job {
    fn default() -> Self {
        Self {
            only: String::new(),
            first_seed: 1,
            seeds: 1,
            size: [1920, 1080],
            samples: SCREEN_SAMPLES,
            skybox: false,
        }
    }
}

/// Writes one image for each kind and seed to `dir`.
///
/// # Errors
///
/// Returns an error if no kind matches, if there is no GPU or if a file cannot be written.
#[expect(clippy::cast_precision_loss, reason = "image sizes are far below 2^24")]
pub fn shots(dir: &Path, job: &Job) -> Result<(), Box<dyn Error + Send + Sync>> {
    let kinds = Kind::ALL.map(|kind| (kind, kind.name().to_lowercase()));
    if !kinds.iter().any(|(_, name)| name.contains(&job.only)) {
        let names = kinds.map(|(_, name)| name).join(", ");
        return Err(format!("No kind matches `{}`. The kinds are: {names}", job.only).into());
    }

    std::fs::create_dir_all(dir)?;
    let mut studio = Studio::open()?;
    studio.samples = job.samples;
    let view = Camera::default().pose(job.size[0] as f32 / job.size[1] as f32);
    for (kind, name) in kinds {
        if !name.contains(&job.only) {
            continue;
        }

        for seed in (job.first_seed..).take(job.seeds as usize) {
            let recipe = Recipe {
                kind,
                seed,
                knobs: Knobs::default(),
            };
            let look = Look {
                palette: kind.palette(),
                ..Look::default()
            };
            if job.skybox {
                studio.export(
                    &recipe,
                    &look,
                    job.size[0],
                    [0.0; 3],
                    &dir.join(format!("{name}-{seed}")),
                )?;
                continue;
            }

            let image = studio.shoot(&recipe, &look, view, job.size, true)?;
            image.save(dir.join(format!("{name}-{seed}.png")))?;
        }
    }

    Ok(())
}
