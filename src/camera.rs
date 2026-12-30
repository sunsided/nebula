//! Where the viewer looks, and the bases of the six cube faces.

/// A position, a view direction and a zoom.
#[derive(Clone, Copy, PartialEq)]
pub struct Camera {
    /// Distance from the start position. The gas has a radius of about 2.
    pub eye: [f32; 3],
    /// Turn to the right in radians. Zero looks at the nebula.
    pub yaw: f32,
    /// Turn upwards in radians, within ±1.55.
    pub pitch: f32,
    /// Vertical field of view in radians.
    pub fov: f32,
}

impl Default for Camera {
    fn default() -> Self {
        Self {
            eye: [0.0; 3],
            yaw: 0.0,
            pitch: 0.0,
            fov: 62_f32.to_radians(),
        }
    }
}

/// A pinhole basis. `right` and `up` are scaled by the tangent of half the field of view.
#[derive(Clone, Copy, PartialEq)]
pub struct Basis {
    /// Points to the right edge of the image.
    pub right: [f32; 3],
    /// Points to the top edge of the image.
    pub up: [f32; 3],
    /// Points to the centre of the image. Has length 1.
    pub forward: [f32; 3],
}

impl Camera {
    /// The place and the basis for an image with the given aspect ratio.
    pub fn pose(self, aspect: f32) -> Pose {
        Pose {
            eye: self.eye,
            basis: self.basis(aspect),
        }
    }

    /// The basis for an image with the given aspect ratio (width / height).
    pub fn basis(self, aspect: f32) -> Basis {
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        let tan = (self.fov * 0.5).tan();

        Basis {
            right: [cy, 0.0, sy].map(|c| c * tan * aspect),
            up: [-sy * sp, cp, cy * sp].map(|c| c * tan),
            forward: [sy * cp, sp, -cy * cp],
        }
    }
}

/// A place to take a picture from.
#[derive(Clone, Copy, PartialEq)]
pub struct Pose {
    /// See [`Camera::eye`].
    pub eye: [f32; 3],
    /// What the picture shows.
    pub basis: Basis,
}

impl Pose {
    /// Distance between two places.
    pub fn distance(self, other: Self) -> f32 {
        let squares = self.eye.iter().zip(other.eye).map(|(a, b)| (a - b).powi(2));

        squares.sum::<f32>().sqrt()
    }
}

/// The faces of a cube map in the order +X, -X, +Y, -Y, +Z, -Z, as `WebGPU` defines them.
pub const FACES: [Basis; 6] = [
    Basis {
        right: [0.0, 0.0, -1.0],
        up: [0.0, 1.0, 0.0],
        forward: [1.0, 0.0, 0.0],
    },
    Basis {
        right: [0.0, 0.0, 1.0],
        up: [0.0, 1.0, 0.0],
        forward: [-1.0, 0.0, 0.0],
    },
    Basis {
        right: [1.0, 0.0, 0.0],
        up: [0.0, 0.0, -1.0],
        forward: [0.0, 1.0, 0.0],
    },
    Basis {
        right: [1.0, 0.0, 0.0],
        up: [0.0, 0.0, 1.0],
        forward: [0.0, -1.0, 0.0],
    },
    Basis {
        right: [1.0, 0.0, 0.0],
        up: [0.0, 1.0, 0.0],
        forward: [0.0, 0.0, 1.0],
    },
    Basis {
        right: [-1.0, 0.0, 0.0],
        up: [0.0, 1.0, 0.0],
        forward: [0.0, 0.0, -1.0],
    },
];

#[cfg(test)]
mod tests {
    use super::{Basis, Camera};

    /// The dot product.
    fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
        a.iter().zip(b).map(|(x, y)| x * y).sum()
    }

    /// The axes stay at right angles, and a positive pitch looks up.
    #[test]
    fn basis_is_orthogonal() {
        for (yaw, pitch) in [(0.0, 0.0), (1.0, 0.5), (-2.5, -1.2)] {
            let Basis { right, up, forward } = Camera {
                eye: [0.0; 3],
                yaw,
                pitch,
                fov: 1.0,
            }
            .basis(1.5);

            assert!(dot(right, up).abs() < 1e-5);
            assert!(dot(right, forward).abs() < 1e-5);
            assert!(dot(up, forward).abs() < 1e-5);
            assert!((forward[1] - f32::sin(pitch)).abs() < 1e-5);
        }
    }
}
