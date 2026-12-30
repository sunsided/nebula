//! The picture of a moving camera, built up from one small image in each frame.

use bytemuck::{Pod, Zeroable};
use eframe::wgpu;

use super::pipelines::{fullscreen_pipeline, group, linear_sampler, uniform};
use super::target::{TILE, Target};
use super::{FLOW_SLOT, LINES_FORMAT, THROUGH_FORMAT, VIEW_STRIDE, View};
use crate::camera::Pose;

/// Limits for the width of the small image, as a part of the full width.
const RATIO: std::ops::RangeInclusive<f32> = 0.125..=0.5;
/// Samples that an old pixel counts for while the camera moves. More is smoother but softer.
const MOVING_COUNT: f32 = 5.0;
/// The same for a camera at rest.
const RESTING_COUNT: f32 = 16.0;
/// Number of different sample places.
const PLACES: u32 = 256;

/// The uniform block of `flow.wgsl`. The layout must match `Flow` there.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Uniforms {
    /// Basis vectors and position of the current view, see `flow.wgsl`.
    now: [[f32; 4]; 4],
    /// The same for the old picture.
    old: [[f32; 4]; 4],
    /// Place of the samples in each pixel of the small image, then 1 if old pixels have no count.
    sampling: [f32; 4],
}

/// The picture so far, and everything to continue it.
pub struct Flow {
    /// The small image of the current frame.
    small: Target,
    /// The picture and its predecessor.
    pictures: [Target; 2],
    /// Index of the current picture.
    front: usize,
    /// The view of the current picture. `None` if there is no picture.
    pose: Option<Pose>,
    /// Width of the small image, as a part of the full width.
    ratio: f32,
    /// Counts the frames, for the sample places.
    frame: u32,
    /// Adds the small image to the picture.
    pipeline: wgpu::RenderPipeline,
    /// Holds [`Uniforms`].
    uniforms: wgpu::Buffer,
    /// Interpolates.
    sampler: wgpu::Sampler,
}

impl Flow {
    /// Makes the pipeline, and pictures of one pixel.
    pub fn new(device: &wgpu::Device) -> Self {
        let source = wgpu::include_wgsl!("../../shaders/flow.wgsl");
        let targets = [Some(LINES_FORMAT.into()), Some(THROUGH_FORMAT.into())];

        Self {
            small: Target::flat(device, [1, 1], FLOW_SLOT, 1),
            pictures: [(); 2].map(|()| Target::flat(device, [1, 1], FLOW_SLOT, 1)),
            front: 0,
            pose: None,
            ratio: 0.25,
            frame: 0,
            pipeline: fullscreen_pipeline(device, source, "fs_main", None, &targets),
            uniforms: uniform(device, "flow", size_of::<Uniforms>() as u64),
            sampler: linear_sampler(device, wgpu::AddressMode::ClampToEdge),
        }
    }

    /// Changes the size of the picture and drops it.
    pub fn resize(&mut self, device: &wgpu::Device, size: [u32; 2]) {
        self.small = Target::flat(device, size.map(|s| s.div_ceil(2)), FLOW_SLOT, 1);
        self.pictures = [(); 2].map(|()| Target::flat(device, size, FLOW_SLOT, 1));
        self.pose = None;
    }

    /// Drops the picture.
    pub fn clear(&mut self) {
        self.pose = None;
    }

    /// Both pictures. The current one has the index [`Flow::front`].
    pub fn pictures(&self) -> &[Target; 2] {
        &self.pictures
    }

    /// Index of the current picture. `None` if there is no picture.
    pub fn front(&self) -> Option<usize> {
        self.pose.map(|_| self.front)
    }

    /// Continues the picture from `target`, a complete picture of the view `pose`.
    ///
    /// Returns the source for [`Flow::advance`].
    fn source<'a>(&'a self, seed: Option<(&'a Target, Pose)>) -> (&'a Target, Option<Pose>) {
        match seed {
            Some((target, pose)) => (target, Some(pose)),
            None => (&self.pictures[self.front], self.pose),
        }
    }

    /// Records one frame for the view `now`. Returns the work in tiles.
    ///
    /// `seed` replaces the old picture. `tiles` limits the work.
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss,
        reason = "image sizes are positive and far below 2^24"
    )]
    pub fn advance(
        &mut self,
        gpu: Gpu<'_>,
        encoder: &mut wgpu::CommandEncoder,
        now: Pose,
        still: bool,
        seed: Option<(&Target, Pose)>,
        tiles: u32,
    ) -> u32 {
        let full = self.pictures[0].size.map(|s| s as f32);
        let area = (TILE * TILE) as f32;
        let wanted = (tiles as f32 * area / (full[0] * full[1])).sqrt();
        self.ratio += (wanted.clamp(*RATIO.start(), *RATIO.end()) - self.ratio) * 0.1;
        let few = full.map(|s| (s * self.ratio).ceil() as u32);
        self.frame = (self.frame + 1) % PLACES;

        // Details of the full picture, although this image is small.
        let mut view = View::new(now, few, gpu.steps);
        view.forward[3] *= self.ratio * 1.4;
        gpu.queue.write_buffer(
            gpu.views,
            u64::from(FLOW_SLOT * VIEW_STRIDE),
            bytemuck::bytes_of(&view),
        );
        self.small
            .bake_whole(encoder, gpu.bake, gpu.bake_groups, self.frame, few);

        let (old, old_pose) = self.source(seed);
        // The same sequence as in `bake.wgsl`.
        let place = |step: f32| (0.5 + self.frame as f32 * step).fract();
        let count = if still { RESTING_COUNT } else { MOVING_COUNT };
        let uniforms = Uniforms {
            now: pack(now, few, count),
            old: old_pose.map_or([[0.0; 4]; 4], |pose| pack(pose, [1, 1], 1.0)),
            sampling: [
                place(0.754_877_7),
                place(0.569_840_3),
                f32::from(seed.is_some()),
                0.0,
            ],
        };
        gpu.queue
            .write_buffer(&self.uniforms, 0, bytemuck::bytes_of(&uniforms));

        let texture = wgpu::BindingResource::TextureView;
        let resources = vec![
            self.uniforms.as_entire_binding(),
            wgpu::BindingResource::Sampler(&self.sampler),
            texture(&self.small.sampled[0]),
            texture(&self.small.sampled[1]),
            texture(&old.sampled[0]),
            texture(&old.sampled[1]),
        ];
        let layout = self.pipeline.get_bind_group_layout(0);
        let sources = group(gpu.device, &layout, resources);
        let next = 1 - self.front;
        let mut pass = self.pictures[next].replace(encoder);
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &sources, &[]);
        pass.draw(0..3, 0..1);
        drop(pass);

        self.front = next;
        self.pose = Some(now);

        (few[0] * few[1]).div_ceil(TILE * TILE)
    }
}

/// The shared resources that [`Flow::advance`] needs.
#[derive(Clone, Copy)]
pub struct Gpu<'a> {
    /// Makes bind groups.
    pub device: &'a wgpu::Device,
    /// Uploads uniforms.
    pub queue: &'a wgpu::Queue,
    /// Holds all views.
    pub views: &'a wgpu::Buffer,
    /// Marches the volume.
    pub bake: &'a wgpu::RenderPipeline,
    /// Bind groups of `bake`.
    pub bake_groups: &'a [wgpu::BindGroup; 2],
    /// Number of march steps.
    pub steps: f32,
}

/// Packs a view for the shader. `last` goes next to the position.
fn pack(pose: Pose, size: [u32; 2], last: f32) -> [[f32; 4]; 4] {
    let view = View::new(pose, size, 0.0);
    let [x, y, z] = pose.eye;

    [view.right, view.up, view.forward, [x, y, z, last]]
}
