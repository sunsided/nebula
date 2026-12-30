//! Two small cubes for the glow around bright gas: one in use, and one in the making.

use super::target::Target;
use crate::camera::Pose;

/// Time to blend from one cube to the next, in seconds.
const FADE_TIME: f32 = 0.4;

/// A double buffer of cubes with the place where each cube was taken.
pub struct Pair {
    /// Both cubes.
    pub targets: [Target; 2],
    /// Where each cube was taken. `None` if the cube is free.
    poses: [Option<Pose>; 2],
    /// Index of the cube in use.
    front: usize,
    /// Blend weight of the front cube, 0..=1.
    fade: f32,
}

impl Pair {
    /// Makes a pair without content.
    pub fn new(targets: [Target; 2]) -> Self {
        Self {
            targets,
            poses: [None; 2],
            front: 0,
            fade: 1.0,
        }
    }

    /// Drops both cubes.
    pub fn clear(&mut self) {
        self.poses = [None; 2];
        self.fade = 1.0;
    }

    /// The place of the cube in use.
    pub fn pose(&self) -> Option<Pose> {
        self.poses[self.front]
    }

    /// True if there is nothing to blend and nothing in the making.
    pub fn is_idle(&self) -> bool {
        self.poses[1 - self.front].is_none()
    }

    /// Starts a cube at `pose`. Returns its index. The pair must be idle.
    pub fn begin(&mut self, pose: Pose) -> usize {
        let back = 1 - self.front;
        self.targets[back].restart();
        self.poses[back] = Some(pose);

        back
    }

    /// The cube in the making.
    pub fn back(&mut self) -> Option<&mut Target> {
        let back = 1 - self.front;
        let baking = self.fade >= 1.0 && self.poses[back].is_some();

        baking.then(|| &mut self.targets[back])
    }

    /// Continues the blend after `dt` seconds. Returns the index of a cube that is just complete.
    pub fn settle(&mut self, dt: f32) -> Option<usize> {
        let back = 1 - self.front;
        if self.fade < 1.0 {
            self.fade = (self.fade + dt / FADE_TIME).min(1.0);
            if self.fade >= 1.0 {
                self.poses[back] = None;
            }
            return None;
        }
        if self.poses[back].is_none() || !self.targets[back].is_done() {
            return None;
        }

        self.fade = if self.pose().is_some() { 0.0 } else { 1.0 };
        self.front = back;

        Some(back)
    }

    /// Position and blend weight of both cubes.
    pub fn layers(&self) -> [[f32; 4]; 2] {
        [0, 1].map(|i| {
            let weight = if i == self.front {
                self.fade
            } else {
                1.0 - self.fade
            };
            self.poses[i].map_or([0.0; 4], |Pose { eye: [x, y, z], .. }| [x, y, z, weight])
        })
    }
}
