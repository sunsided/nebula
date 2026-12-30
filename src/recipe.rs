//! What a nebula *is*: a kind, a seed and a few knobs. The same recipe always gives the same sky.

use bytemuck::{Pod, Zeroable};

use crate::rng::Rng;

/// Number of light slots in the shader.
const MAX_LIGHTS: usize = 4;
/// Number of capsule slots in the shader. Each capsule uses two vectors.
const MAX_CAPSULES: usize = 12;

/// The families of nebulae. The order matches the `KIND_*` constants in `bake.wgsl`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    /// Columns of cold gas under a star cluster, as in the Eagle Nebula.
    Pillars,
    /// A dark silhouette in front of a glowing curtain.
    Horsehead,
    /// The lit wall of a star-forming cavity, as in the Carina Nebula.
    Cliffs,
    /// A hollow shell with a cluster in its centre.
    Rosette,
    /// The shell of a dying star, as in the Ring and Helix nebulae.
    Planetary,
    /// Two lobes that stream out of a dark waist.
    Butterfly,
    /// Filaments of a supernova shock, as in the Veil and Crab nebulae.
    Remnant,
    /// Combed dust that scatters the light of blue stars, as in the Pleiades.
    Reflection,
    /// Clouds in every direction, seen from the inside.
    Immersive,
}

impl Kind {
    /// All kinds, in shader order.
    pub const ALL: [Self; 9] = [
        Self::Pillars,
        Self::Horsehead,
        Self::Cliffs,
        Self::Rosette,
        Self::Planetary,
        Self::Butterfly,
        Self::Remnant,
        Self::Reflection,
        Self::Immersive,
    ];

    /// The display name, also used for file names in lower case.
    pub fn name(self) -> &'static str {
        match self {
            Self::Pillars => "Pillars",
            Self::Horsehead => "Horsehead",
            Self::Cliffs => "Cliffs",
            Self::Rosette => "Rosette",
            Self::Planetary => "Planetary",
            Self::Butterfly => "Butterfly",
            Self::Remnant => "Remnant",
            Self::Reflection => "Reflection",
            Self::Immersive => "Immersive",
        }
    }

    /// A short description for the card in the user interface.
    pub fn blurb(self) -> &'static str {
        match self {
            Self::Pillars => "Eagle · M16",
            Self::Horsehead => "Barnard 33",
            Self::Cliffs => "Carina",
            Self::Rosette => "NGC 2237",
            Self::Planetary => "Ring · Helix",
            Self::Butterfly => "NGC 6302",
            Self::Remnant => "Veil · Crab",
            Self::Reflection => "Pleiades",
            Self::Immersive => "All around you",
        }
    }

    /// The palette that suits this kind best, as an index into [`crate::palette::PALETTES`].
    pub fn palette(self) -> usize {
        match self {
            Self::Pillars | Self::Rosette => 0,
            Self::Horsehead | Self::Reflection => 2,
            Self::Cliffs => 3,
            Self::Butterfly | Self::Immersive => 4,
            Self::Planetary | Self::Remnant => 1,
        }
    }
}

/// The knobs that change the gas. Every value is a factor, and 1.0 is neutral.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Knobs {
    /// How strongly the gas is stirred.
    pub turbulence: f32,
    /// How much fine structure the gas has.
    pub roughness: f32,
    /// Amount of gas.
    pub density: f32,
    /// How much light the dust absorbs. At 0.0, nothing casts a shadow.
    pub dust: f32,
    /// How far the hot stars ionise the gas.
    pub ionisation: f32,
    /// Brightness of the faint gas in the rest of the sky.
    pub haze: f32,
}

impl Default for Knobs {
    fn default() -> Self {
        Self {
            turbulence: 1.0,
            roughness: 1.0,
            density: 1.0,
            dust: 1.0,
            ionisation: 1.0,
            haze: 1.0,
        }
    }
}

/// The full description of one nebula.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Recipe {
    /// The family.
    pub kind: Kind,
    /// Chooses the individual within the family.
    pub seed: u32,
    /// Fine tuning.
    pub knobs: Knobs,
}

/// The uniform block of `bake.wgsl`. The layout must match `Params` there.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct Params {
    /// Offset into noise space, and the kind.
    origin: [f32; 4],
    /// Turbulence, octave gain, density, dust opacity.
    matter: [f32; 4],
    /// Ionisation, haze, camera distance, bounding radius.
    scene: [f32; 4],
    /// Symmetry axis, and the number of capsules.
    axis: [f32; 4],
    /// Free parameters of each kind.
    shape: [f32; 4],
    /// Position and power of each hot star. Power 0 marks an empty slot.
    lights: [[f32; 4]; MAX_LIGHTS],
    /// Pairs of end point and radius.
    capsules: [[f32; 4]; 2 * MAX_CAPSULES],
}

impl Params {
    /// Adds a capsule between two points with a radius at each end. Ignores it if no slot is free.
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "the count is a small whole number that only this function changes"
    )]
    fn capsule(&mut self, a: [f32; 3], ra: f32, b: [f32; 3], rb: f32) {
        let slot = self.axis[3] as usize * 2;
        if let Some([start, end]) = self.capsules.get_mut(slot..slot + 2) {
            *start = [a[0], a[1], a[2], ra];
            *end = [b[0], b[1], b[2], rb];
            self.axis[3] += 1.0;
        }
    }

    /// Puts a hot star into the first free slot. Ignores it if no slot is free.
    fn light(&mut self, at: [f32; 3], power: f32) {
        if let Some(slot) = self.lights.iter_mut().find(|l| l[3] <= 0.0) {
            *slot = [at[0], at[1], at[2], power];
        }
    }

    /// Direction from the camera to each hot star, and the power of the star. `eye` is the
    /// distance of the camera from the start position.
    pub fn visible_lights(&self, eye: [f32; 3]) -> impl Iterator<Item = ([f32; 3], f32)> + '_ {
        let camera = self.scene[2];

        self.lights.iter().filter(|l| l[3] > 0.0).map(move |l| {
            (
                normalize([l[0] - eye[0], l[1] - eye[1], l[2] - camera - eye[2]]),
                l[3],
            )
        })
    }
}

impl Recipe {
    /// Turns the recipe into shader parameters.
    pub fn params(&self) -> Params {
        // The kind is part of the seed, so that two kinds never share a layout.
        let mut rng = Rng::new(u64::from(self.seed) << 8 | u64::from(self.kind as u8));
        let k = self.knobs;
        let mut p = Params {
            origin: [
                rng.range(-90.0, 90.0),
                rng.range(-90.0, 90.0),
                rng.range(-90.0, 90.0),
                f32::from(self.kind as u8),
            ],
            matter: [
                k.turbulence * rng.range(0.85, 1.2),
                (0.57 * k.roughness).min(0.72),
                k.density,
                k.dust,
            ],
            scene: [k.ionisation, k.haze, 2.6, 2.0],
            ..Params::zeroed()
        };

        match self.kind {
            Kind::Pillars => pillars(&mut p, &mut rng),
            Kind::Horsehead => horsehead(&mut p, &mut rng),
            Kind::Cliffs => cliffs(&mut p, &mut rng),
            Kind::Rosette => rosette(&mut p, &mut rng),
            Kind::Planetary => planetary(&mut p, &mut rng),
            Kind::Butterfly => butterfly(&mut p, &mut rng),
            Kind::Remnant => remnant(&mut p, &mut rng),
            Kind::Reflection => reflection(&mut p, &mut rng),
            Kind::Immersive => immersive(&mut p, &mut rng),
        }

        p
    }
}

/// Two to five columns of falling height that lean towards one cluster.
fn pillars(p: &mut Params, rng: &mut Rng) {
    let side = rng.sign();
    let lean = side * rng.range(0.05, 0.30);
    p.scene[3] = 2.4;
    p.shape[0] = rng.range(-1.0, -0.78);

    let count = rng.count(2, 5);
    let mut x = -side * rng.range(0.4, 0.75);
    p.scene[2] = 2.2;
    let mut top = rng.range(0.80, 1.05);
    for _ in 0..count {
        let girth = rng.range(0.13, 0.21);
        let z = rng.range(-0.25, 0.25);
        let tip = [x + lean * (top + 1.0) * 0.6, top, z];
        let waist = [x + rng.range(-0.05, 0.05), top * 0.5 - 0.5, z];
        let foot = [x - rng.range(-0.1, 0.1), -1.25, z];
        p.capsule(tip, girth * rng.range(0.55, 0.85), waist, girth);
        p.capsule(waist, girth, foot, girth * 2.0);

        // A knob on the side: a clump that shields the gas behind it.
        if rng.chance(0.6) {
            let y = rng.range(-0.3, top - 0.2);
            let out = rng.sign() * girth * 1.5;
            p.capsule(
                [x, y - 0.1, z],
                girth * 0.6,
                [x + out, y + 0.1, z],
                girth * 0.35,
            );
        }

        x += side * rng.range(0.36, 0.55);
        top -= rng.range(0.12, 0.42);
    }

    // The cluster stands behind the towers, so their edges burn and their bodies stay dark.
    p.light(
        [side * rng.range(-0.1, 0.45), rng.range(0.70, 1.0), -0.75],
        1.2,
    );
    p.light(
        [-side * rng.range(0.7, 1.1), 1.0, rng.range(-0.3, 0.1)],
        0.6,
    );
    p.light([side * rng.range(0.4, 1.0), 1.2, 0.9], 0.55);
}

/// A neck, a head and a muzzle that rise out of a dust bank.
fn horsehead(p: &mut Params, rng: &mut Rng) {
    let face = rng.sign();
    let size = rng.range(1.1, 1.4);
    let base = rng.range(-0.75, -0.55);
    let x = -face * rng.range(0.0, 0.25);
    let at = |dx: f32, dy: f32, z: f32| [x + face * dx * size, base + dy * size, z];
    p.scene[3] = 2.4;
    p.shape[0] = base;
    p.shape[1] = rng.range(-1.0, 1.0);

    let nod = rng.range(-0.06, 0.08);
    p.capsule(
        at(-0.10, -0.15, 0.0),
        0.27 * size,
        at(-0.05, 0.38, 0.0),
        0.15 * size,
    );
    p.capsule(
        at(-0.05, 0.38, 0.0),
        0.15 * size,
        at(0.05, 0.68, 0.02),
        0.135 * size,
    );
    p.capsule(
        at(0.05, 0.68, 0.02),
        0.135 * size,
        at(0.34, 0.54 + nod, 0.05),
        0.075 * size,
    );
    // The mane, and an ear.
    p.capsule(
        at(-0.14, 0.30, -0.02),
        0.09 * size,
        at(-0.10, 0.70, 0.0),
        0.05 * size,
    );
    p.capsule(
        at(0.0, 0.76, 0.0),
        0.05 * size,
        at(-0.05, 0.88, 0.0),
        0.02 * size,
    );

    p.light([face * rng.range(-0.3, 0.6), 1.35, -0.45], 0.8);
    // A young star inside the bank lights a small reflection nebula.
    p.light([-face * rng.range(0.45, 0.8), base - 0.02, 0.45], 0.10);
}

/// A sloped wall below a cluster, with a few towers on its crest.
fn cliffs(p: &mut Params, rng: &mut Rng) {
    p.scene[3] = 2.4;
    p.shape[0] = rng.range(-0.32, -0.08);
    p.shape[1] = rng.range(-0.35, 0.35);
    for _ in 0..rng.count(2, 4) {
        let x = rng.range(-0.95, 0.95);
        let z = rng.range(-0.3, 0.4);
        let foot = p.shape[0] - p.shape[1] * x - 0.3;
        let height = rng.range(0.45, 0.85);
        let lean = rng.range(-0.12, 0.12);
        p.capsule([x + lean, foot + height, z], 0.05, [x, foot, z], 0.17);
    }

    // Behind the crest, with a weak fill from the front.
    p.light([rng.range(-0.6, 0.6), rng.range(0.60, 0.90), -0.65], 1.0);
    p.light([rng.range(-1.1, 1.1), 0.75, rng.range(-0.3, 0.2)], 0.25);
    p.light([rng.range(-0.8, 0.8), 1.25, 0.9], 0.60);
}

/// A loose cluster in the middle of a cavity.
fn rosette(p: &mut Params, rng: &mut Rng) {
    p.shape[0] = rng.range(0.38, 0.6);
    // The cluster is close to its gas, so the inner wall is oxygen-rich.
    p.scene[0] *= 5.0;
    for _ in 0..rng.count(2, 4) {
        let at = rng.in_ball(0.2);
        p.light(at, rng.range(0.10, 0.28));
    }
}

/// One white dwarf. The view angle decides if the shell looks like a ring or an hourglass.
fn planetary(p: &mut Params, rng: &mut Rng) {
    let axis = tilted_axis(rng, 0.0, 1.0);
    p.axis = [axis[0], axis[1], axis[2], 0.0];
    let girth = rng.range(0.72, 0.95);
    p.shape = [
        girth,
        girth * rng.range(1.0, 1.55),
        rng.range(18.0, 34.0),
        0.0,
    ];
    p.scene[2] = 2.15;
    p.light([0.0; 3], 0.12);
}

/// Lobes close to the image plane, with the star hidden in the waist.
fn butterfly(p: &mut Params, rng: &mut Rng) {
    let axis = tilted_axis(rng, 0.75, 1.0);
    p.axis = [axis[0], axis[1], axis[2], 0.0];
    p.shape = [rng.range(0.04, 0.08), rng.range(0.38, 0.62), 0.0, 0.0];
    p.scene[2] = 1.8;
    p.light([0.0; 3], 0.10);
}

/// A shell of shocks. Young remnants also have a glowing core.
fn remnant(p: &mut Params, rng: &mut Rng) {
    let young = rng.chance(0.4);
    p.matter[0] *= rng.range(0.7, 1.2);
    p.scene[2] = 2.1;
    p.shape = [
        if young {
            rng.range(0.13, 0.19)
        } else {
            rng.range(0.07, 0.13)
        },
        rng.unit(),
        if young { rng.range(0.6, 1.0) } else { 0.0 },
        0.0,
    ];
}

/// Several blue stars inside combed dust.
fn reflection(p: &mut Params, rng: &mut Rng) {
    let axis = tilted_axis(rng, 0.7, 1.0);
    p.axis = [axis[0], axis[1], axis[2], 0.0];
    // These stars are too cool to ionise much gas.
    p.scene[0] *= 0.0004;
    p.matter[3] *= 1.3;
    p.scene[2] = 1.9;
    for _ in 0..rng.count(3, 4) {
        let [x, y, z] = rng.in_ball(0.85);
        p.light([x, y * 0.8, z * 0.5 + 0.1], rng.range(0.7, 2.4));
    }
}

/// The camera stands inside the cloud, with clusters all around it.
fn immersive(p: &mut Params, rng: &mut Rng) {
    let axis = tilted_axis(rng, 0.8, 1.0);
    p.axis = [-axis[1], axis[0], axis[2], 0.0];
    p.scene[2] = 0.2;
    p.scene[3] = 2.6;
    for i in 0_u8..4 {
        let turn = (f32::from(i) + rng.range(-0.3, 0.3)) * std::f32::consts::TAU / 4.0;
        let far = rng.range(0.9, 1.6);
        p.light(
            [turn.sin() * far, rng.range(-0.5, 0.5), -turn.cos() * far],
            rng.range(0.25, 0.9),
        );
    }
}

/// A random unit vector. `min` and `max` limit how much of it lies in the image plane.
fn tilted_axis(rng: &mut Rng, min: f32, max: f32) -> [f32; 3] {
    let flat = rng.range(min, max);
    let turn = rng.range(0.0, std::f32::consts::TAU);

    [
        flat * turn.cos(),
        flat * turn.sin(),
        (1.0 - flat * flat).max(0.0).sqrt(),
    ]
}

/// Scales `v` to length 1. The vector must not be zero.
pub fn normalize(v: [f32; 3]) -> [f32; 3] {
    let len = v.iter().map(|c| c * c).sum::<f32>().sqrt();

    v.map(|c| c / len)
}

#[cfg(test)]
mod tests {
    use super::{Kind, Knobs, Recipe};

    /// Every kind and many seeds give finite parameters, and the same seed gives the same sky.
    #[test]
    fn params_are_finite_and_repeatable() {
        for kind in Kind::ALL {
            for seed in 0..500 {
                let recipe = Recipe {
                    kind,
                    seed,
                    knobs: Knobs::default(),
                };
                let params = recipe.params();
                let floats: &[f32] = bytemuck::cast_slice(std::slice::from_ref(&params));

                assert!(floats.iter().all(|f| f.is_finite()), "{kind:?} {seed}");
                assert_eq!(
                    bytemuck::bytes_of(&params),
                    bytemuck::bytes_of(&recipe.params()),
                    "{kind:?} {seed}"
                );
            }
        }
    }

    /// Two seeds of one kind give two different nebulae.
    #[test]
    fn seeds_differ() {
        let make = |seed| {
            Recipe {
                kind: Kind::Pillars,
                seed,
                knobs: Knobs::default(),
            }
            .params()
        };

        assert_ne!(bytemuck::bytes_of(&make(1)), bytemuck::bytes_of(&make(2)));
    }
}
