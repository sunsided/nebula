//! A small repeatable random generator (`SplitMix64`).

/// The generator state. The same seed gives the same sequence on every platform.
pub struct Rng(u64);

impl Rng {
    /// Starts a sequence.
    pub fn new(seed: u64) -> Self {
        Self(seed)
    }

    /// The next 32 random bits.
    pub fn bits(&mut self) -> u32 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);

        ((z ^ (z >> 31)) >> 32) as u32
    }

    /// A number in 0..1.
    #[expect(clippy::cast_precision_loss, reason = "24 bits are exact in f32")]
    pub fn unit(&mut self) -> f32 {
        (self.bits() >> 8) as f32 / 16_777_216.0
    }

    /// A number in `lo..hi`.
    pub fn range(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * self.unit()
    }

    /// A whole number in `lo..=hi`.
    pub fn count(&mut self, lo: u32, hi: u32) -> u32 {
        lo + self.bits() % (hi - lo + 1)
    }

    /// True with probability `p`.
    pub fn chance(&mut self, p: f32) -> bool {
        self.unit() < p
    }

    /// Either -1.0 or 1.0.
    pub fn sign(&mut self) -> f32 {
        if self.chance(0.5) { -1.0 } else { 1.0 }
    }

    /// A point in a ball around the origin.
    pub fn in_ball(&mut self, radius: f32) -> [f32; 3] {
        // The fraction of misses is about one half, so this loop ends quickly.
        loop {
            let v = [(); 3].map(|()| self.range(-1.0, 1.0));
            if v.iter().map(|c| c * c).sum::<f32>() <= 1.0 {
                return v.map(|c| c * radius);
            }
        }
    }
}
