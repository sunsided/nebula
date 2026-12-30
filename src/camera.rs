//! Where the viewer looks, and the bases of the six cube faces.

/// A view direction with a zoom. The position is always the centre of the sky.
#[derive(Clone, Copy, PartialEq)]
pub struct Camera {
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
