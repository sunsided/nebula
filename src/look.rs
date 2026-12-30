//! How the finished gas is developed into an image. Changes here need no new bake.

use bytemuck::Zeroable;

use crate::gpu::{HEROES, Sky};
use crate::palette::PALETTES;
use crate::recipe::{Recipe, normalize};
use crate::rng::Rng;

/// The diffraction pattern on bright stars.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Spikes {
    /// No spikes.
    Off,
    /// Four spikes from a cross-shaped mirror support.
    Hubble,
    /// Six spikes from a hexagonal mirror.
    Webb,
}

impl Spikes {
    /// The number of lines through the star. Each line gives two spikes.
    fn axes(self) -> f32 {
        match self {
            Self::Off => 0.0,
            Self::Hubble => 2.0,
            Self::Webb => 3.0,
        }
    }
}

/// Colour and star settings.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Look {
    /// Index into [`PALETTES`].
    pub palette: usize,
    /// Brightness factor before the tone curve.
    pub exposure: f32,
    /// Exponent of the tone curve. Higher values make the sky darker.
    pub contrast: f32,
    /// 0.0 is grey, 1.0 is neutral.
    pub saturation: f32,
    /// Number of stars, 0.0..=2.0.
    pub star_density: f32,
    /// Brightness of the stars.
    pub star_brightness: f32,
    /// Size of a star disc, in pixels.
    pub star_size: f32,
    /// Pattern on bright stars.
    pub spikes: Spikes,
    /// Strength of the glow around bright gas.
    pub glow: f32,
    /// Shows a planet, for scale.
    pub planet: bool,
}

impl Default for Look {
    fn default() -> Self {
        Self {
            palette: 0,
            exposure: 1.0,
            contrast: 1.6,
            saturation: 1.1,
            star_density: 1.0,
            star_brightness: 1.0,
            star_size: 1.0,
            spikes: Spikes::Hubble,
            glow: 1.0,
            planet: false,
        }
    }
}

impl Look {
    /// Fills everything in the sky uniform except the view, the viewport and the mix weights.
    ///
    /// # Panics
    ///
    /// Panics if `palette` is not an index into [`PALETTES`].
    #[expect(clippy::cast_precision_loss, reason = "the seed has 16 bits here")]
    pub fn sky(&self, recipe: &Recipe, eye: [f32; 3]) -> Sky {
        let mut sky = Sky::zeroed();
        sky.mixing = [0.0, 0.0, self.exposure, self.contrast];
        sky.look = [
            self.saturation,
            self.star_density,
            self.star_brightness,
            self.spikes.axes(),
        ];
        sky.frame = [0.0, 0.0, (recipe.seed & 0xFFFF) as f32, self.star_size];
        sky.palette = PALETTES[self.palette].lines.map(|[r, g, b]| [r, g, b, 1.0]);
        sky.heroes = heroes(recipe, eye);
        let (planet, sun) = planet(recipe, eye);
        sky.planet = if self.planet { planet } else { [0.0; 4] };
        sky.sun = [sun[0], sun[1], sun[2], self.glow];

        sky
    }
}

/// The hot stars of the nebula, then random bright stars in the rest of the sky.
fn heroes(recipe: &Recipe, eye: [f32; 3]) -> [[f32; 4]; HEROES] {
    let params = recipe.params();
    let mut rng = Rng::new(u64::from(recipe.seed) ^ 0x5EED_57A2);
    let mut lights = params.visible_lights(eye);

    [(); HEROES].map(|()| {
        if let Some(([x, y, z], power)) = lights.next() {
            return [x, y, z, -(0.25 + 0.9 * power).min(1.8)];
        }

        let [x, y, z] = normalize(rng.in_ball(1.0));
        let power = 0.12 + 0.9 * rng.unit().powi(4);
        // Dark dust hides what is behind it, and only few stars are in front.
        let side = if rng.chance(0.12) { 1.0 } else { -1.0 };
        [x, y, z, power * side]
    })
}

/// Direction and angular radius of the planet, and the direction to the brightest star.
fn planet(recipe: &Recipe, eye: [f32; 3]) -> ([f32; 4], [f32; 3]) {
    let mut rng = Rng::new(u64::from(recipe.seed) ^ 0x9_1A2E);
    let params = recipe.params();
    let brightest = params
        .visible_lights(eye)
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map_or([0.0, 0.0, -1.0], |(dir, _)| dir);

    // Low and to one side, away from the bright centre.
    let side = if brightest[0] > 0.0 { -1.0 } else { 1.0 };
    let [x, y, z] = normalize([side * rng.range(0.50, 0.72), rng.range(-0.36, -0.12), -1.0]);

    // Closer than the nebula, so it passes by faster.
    let distance = 1.2;
    let radius = distance * rng.range(0.014, 0.040);
    let to = [
        x * distance - eye[0],
        y * distance - eye[1],
        z * distance - eye[2],
    ];
    let far = to
        .iter()
        .map(|c| c * c)
        .sum::<f32>()
        .sqrt()
        .max(radius * 1.5);
    let [x, y, z] = to.map(|c| c / far);

    ([x, y, z, radius / far], brightest)
}
