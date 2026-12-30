//! False-colour palettes: which colour each emission line gets.

/// A mapping from emission lines to colours. A palette change needs no new bake.
pub struct Palette {
    /// The display name.
    pub name: &'static str,
    /// Where the mapping comes from.
    pub hint: &'static str,
    /// Colours of S II, H-alpha, O III and scattered starlight.
    pub lines: [[f32; 3]; 4],
}

/// All palettes. [`crate::recipe::Kind::palette`] refers to them by index.
pub const PALETTES: [Palette; 7] = [
    Palette {
        name: "Hubble",
        hint: "S II, Hα and O III as red, green and blue, then balanced to gold and teal",
        lines: [
            [0.96, 0.30, 0.08],
            [0.80, 0.62, 0.20],
            [0.03, 0.44, 0.66],
            [0.66, 0.50, 0.38],
        ],
    },
    Palette {
        name: "Bicolour",
        hint: "Hα as red, O III as teal",
        lines: [
            [0.90, 0.16, 0.08],
            [0.96, 0.27, 0.22],
            [0.05, 0.66, 0.74],
            [0.50, 0.62, 0.95],
        ],
    },
    Palette {
        name: "Natural",
        hint: "Close to a long exposure in visible light",
        lines: [
            [0.85, 0.10, 0.10],
            [0.98, 0.20, 0.27],
            [0.12, 0.62, 0.55],
            [0.34, 0.56, 1.0],
        ],
    },
    Palette {
        name: "Webb",
        hint: "Near infrared: rusty dust under a deep blue sky",
        lines: [
            [0.95, 0.33, 0.09],
            [0.88, 0.50, 0.26],
            [0.06, 0.27, 0.72],
            [0.86, 0.56, 0.38],
        ],
    },
    Palette {
        name: "Orchid",
        hint: "Magenta hydrogen and violet oxygen",
        lines: [
            [0.95, 0.34, 0.22],
            [0.80, 0.20, 0.42],
            [0.20, 0.34, 0.90],
            [0.60, 0.56, 0.98],
        ],
    },
    Palette {
        name: "Spitzer",
        hint: "Mid infrared: green shock fronts and red dust",
        lines: [
            [1.0, 0.22, 0.08],
            [0.36, 0.76, 0.22],
            [0.10, 0.44, 0.72],
            [0.92, 0.42, 0.20],
        ],
    },
    Palette {
        name: "Silver",
        hint: "One narrow band, as a monochrome plate",
        lines: [
            [0.90, 0.92, 0.96],
            [0.90, 0.92, 0.96],
            [0.62, 0.68, 0.78],
            [0.80, 0.80, 0.80],
        ],
    },
];
