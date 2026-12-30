//! The window: camera, controls and the schedule of the bake.

use eframe::egui::{self, Align2, Key, RichText, Ui, vec2};
use eframe::{egui_wgpu, wgpu};

use crate::camera::{Basis, Camera};
use crate::gpu::{Renderer, Sky};
use crate::look::{Look, Spikes};
use crate::palette::PALETTES;
use crate::recipe::{Kind, Knobs, Recipe};
use crate::rng::Rng;
use crate::theme::{self, MUTED};
use crate::widgets::{hero_button, kind_card, knob, progress_line, section, swatch};

/// Edge lengths for the full cube.
const CUBE_SIZES: [u32; 3] = [1024, 2048, 4096];
/// The edge length at the start. Browsers have less memory to spare.
const START_CUBE: u32 = if cfg!(target_arch = "wasm32") {
    1024
} else {
    2048
};
/// The camera counts as still after this time without a change, in seconds.
const REST_TIME: f64 = 0.12;
/// Width of the panel content in points.
const PANEL_WIDTH: f32 = 296.0;

/// The state of the window.
pub struct App {
    /// The nebula.
    recipe: Recipe,
    /// Colours and stars.
    look: Look,
    /// What the screen shows now.
    camera: Camera,
    /// Where the camera glides to.
    target: Camera,
    /// Time of the last camera change, in seconds.
    moved_at: f64,
    /// Blend weight of the full cube, 0..=1.
    cube_weight: f32,
    /// Blend weight of the screen target, 0..=1.
    screen_weight: f32,
    /// GPU time for the bake in each frame, in milliseconds.
    gpu_time: f32,
    /// Edge length of the full cube.
    cube_size: u32,
    /// True if the panel is visible.
    panel: bool,
    /// The skybox export.
    #[cfg(not(target_arch = "wasm32"))]
    export: export::Export,
}

/// Draws the sky below the user interface.
struct SkyCallback;

impl egui_wgpu::CallbackTrait for SkyCallback {
    fn paint(
        &self,
        _info: egui::PaintCallbackInfo,
        pass: &mut wgpu::RenderPass<'static>,
        resources: &egui_wgpu::CallbackResources,
    ) {
        if let Some(renderer) = resources.get::<Renderer>() {
            renderer.draw(pass);
        }
    }
}

impl App {
    /// Makes the GPU resources and the first nebula.
    ///
    /// # Errors
    ///
    /// Returns an error if eframe runs without wgpu.
    pub fn new(cc: &eframe::CreationContext<'_>) -> Result<Self, String> {
        theme::apply(&cc.egui_ctx);
        let gpu = cc
            .wgpu_render_state
            .as_ref()
            .ok_or("eframe has no wgpu renderer")?;
        let recipe = Recipe {
            kind: Kind::Pillars,
            seed: 1,
            knobs: Knobs::default(),
        };
        let mut renderer = Renderer::new(&gpu.device, &gpu.queue, gpu.target_format, START_CUBE);
        renderer.set_params(&recipe.params());
        gpu.renderer.write().callback_resources.insert(renderer);

        Ok(Self {
            recipe,
            look: Look {
                palette: recipe.kind.palette(),
                ..Look::default()
            },
            camera: Camera::default(),
            target: Camera::default(),
            moved_at: 0.0,
            cube_weight: 0.0,
            screen_weight: 0.0,
            gpu_time: 4.0,
            cube_size: START_CUBE,
            panel: true,
            #[cfg(not(target_arch = "wasm32"))]
            export: export::Export::default(),
        })
    }

    /// Selects a kind, together with the palette that suits it.
    fn choose(&mut self, kind: Kind) {
        self.recipe.kind = kind;
        self.look.palette = kind.palette();
        self.target = Camera::default();
    }

    /// Picks a random nebula. The moment of the click is the source of the randomness.
    fn discover(&mut self, ctx: &egui::Context) {
        let time = ctx.input(|i| i.time);
        let mut rng = Rng::new(time.to_bits() ^ u64::from(self.recipe.seed));
        let kind = Kind::ALL[rng.bits() as usize % Kind::ALL.len()];
        self.choose(kind);
        self.recipe.seed = rng.bits() % 100_000;
        self.recipe.knobs = Knobs {
            turbulence: rng.range(0.75, 1.35),
            dust: rng.range(0.7, 1.2),
            ionisation: rng.range(0.6, 2.0),
            haze: rng.range(0.6, 1.6),
            ..Knobs::default()
        };
        if rng.chance(0.4) {
            // The last palette is monochrome and too plain for a surprise.
            self.look.palette = rng.bits() as usize % (PALETTES.len() - 1);
        }
    }

    /// Reads mouse and keyboard, and moves the camera.
    fn control(&mut self, ui: &mut Ui, area: egui::Rect) {
        let response = ui.interact(
            area,
            ui.scope_id().with("sky"),
            egui::Sense::click_and_drag(),
        );
        let per_point = self.camera.fov / area.height();
        let drag = response.drag_delta() * per_point;
        self.target.yaw -= drag.x;
        self.target.pitch = (self.target.pitch + drag.y).clamp(-1.55, 1.55);
        if response.double_clicked() {
            self.target = Camera::default();
        }

        if response.contains_pointer() {
            let zoom = ui.input(|i| i.zoom_delta() * (i.smooth_scroll_delta().y * 0.0025).exp());
            let fov = self.target.fov / zoom;
            self.target.fov = fov.clamp(6_f32.to_radians(), 100_f32.to_radians());
        }

        let ctx = ui.ctx().clone();
        if ctx.memory(|m| m.focused().is_none()) {
            if ctx.input(|i| i.key_pressed(Key::Space)) {
                self.discover(&ctx);
            }
            if ctx.input(|i| i.key_pressed(Key::H)) {
                self.panel = !self.panel;
            }
        }
    }

    /// Lets the camera glide to its target.
    fn glide(&mut self, ctx: &egui::Context) {
        if self.camera == self.target {
            return;
        }

        let (dt, now) = ctx.input(|i| (i.stable_dt.min(0.05), i.time));
        let blend = 1.0 - (-dt * 16.0).exp();
        let (from, to) = (self.camera, self.target);
        let gap =
            (to.yaw - from.yaw).abs() + (to.pitch - from.pitch).abs() + (to.fov - from.fov).abs();
        self.camera = if gap < 2e-4 {
            to
        } else {
            Camera {
                yaw: egui::lerp(from.yaw..=to.yaw, blend),
                pitch: egui::lerp(from.pitch..=to.pitch, blend),
                fov: egui::lerp(from.fov..=to.fov, blend),
            }
        };
        self.moved_at = now;
        ctx.request_repaint();
    }

    /// The view for `area` in points, and its size in pixels.
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss,
        reason = "window sizes are small positive numbers"
    )]
    fn view(&self, area: egui::Rect, scale: f32) -> (Basis, [u32; 2]) {
        let size = [area.width(), area.height()].map(|s| ((s * scale).round() as u32).max(1));

        (self.camera.basis(size[0] as f32 / size[1] as f32), size)
    }

    /// Continues the bake, uploads the uniforms and queues the sky for drawing.
    fn render(&mut self, ui: &Ui, area: egui::Rect, renderer: &mut Renderer) {
        let ctx = ui.ctx();
        let (dt, now) = ctx.input(|i| (i.stable_dt, i.time));
        let scale = ctx.pixels_per_point();
        let (basis, size) = self.view(area, scale);
        let still = now - self.moved_at > REST_TIME;
        renderer.set_screen(still.then_some(basis), size);

        let busy = renderer.progress().fraction < 1.0;
        if busy {
            renderer.advance(self.gpu_time, dt);
            ctx.request_repaint();
        }

        let progress = renderer.progress();
        self.cube_weight = fade(self.cube_weight, progress.cube_ready, dt);
        self.screen_weight = fade(self.screen_weight, progress.screen_ready, dt);

        let mut sky: Sky = self.look.sky(&self.recipe);
        sky.set_view(basis, size);
        sky.mixing[0] = self.cube_weight;
        sky.mixing[1] = self.screen_weight;
        sky.frame[0] = area.left() * scale;
        sky.frame[1] = area.top() * scale;
        renderer.set_sky(&sky);
        ui.painter()
            .add(egui_wgpu::Callback::new_paint_callback(area, SkyCallback));

        if busy && still {
            progress_line(ui, area, progress.fraction);
        }
        if !still {
            ctx.request_repaint();
        }
    }

    /// The floating panel with all controls.
    fn panel(&mut self, ctx: &egui::Context, area: egui::Rect) {
        egui::Area::new(egui::Id::unique("panel"))
            .fixed_pos(area.min + vec2(16.0, 16.0))
            .show(ctx, |ui| {
                theme::glass().show(ui, |ui| {
                    ui.set_width(PANEL_WIDTH);
                    ui.label(
                        RichText::new("NEBULA")
                            .heading()
                            .strong()
                            .extra_letter_spacing(7.0),
                    );
                    ui.add_space(2.0);
                    if hero_button(ui, "Discover a new nebula").clicked() {
                        self.discover(ctx);
                    }

                    let height = (area.height() - 180.0).max(120.0);
                    egui::ScrollArea::vertical()
                        .max_height(height)
                        .show(ui, |ui| {
                            self.kinds(ui);
                            self.palettes(ui);
                            self.gas(ui);
                            self.image(ui);
                            self.quality(ui);
                        });

                    ui.add_space(4.0);
                    let keys = "drag look · scroll zoom · space discover · H hide";
                    ui.label(RichText::new(keys).small().color(MUTED));
                });
            });
    }

    /// The grid of kinds, and the seed.
    fn kinds(&mut self, ui: &mut Ui) {
        section(ui, "Kind");
        let width = (PANEL_WIDTH - 24.0) / 3.0;
        egui::Grid::new("kinds")
            .spacing(vec2(6.0, 6.0))
            .show(ui, |ui| {
                for row in Kind::ALL.chunks(3) {
                    for &kind in row {
                        let palette = &PALETTES[kind.palette()];
                        if kind_card(ui, kind, palette, kind == self.recipe.kind, width).clicked() {
                            self.choose(kind);
                        }
                    }
                    ui.end_row();
                }
            });

        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label("Seed");
            ui.add(egui::DragValue::new(&mut self.recipe.seed).speed(0.1));
            if ui.button("Previous").clicked() {
                self.recipe.seed = self.recipe.seed.wrapping_sub(1);
            }
            if ui.button("Next").clicked() {
                self.recipe.seed = self.recipe.seed.wrapping_add(1);
            }
        });
    }

    /// The row of palettes.
    fn palettes(&mut self, ui: &mut Ui) {
        section(
            ui,
            &format!("Palette · {}", PALETTES[self.look.palette].name),
        );
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 5.0;
            for (i, palette) in PALETTES.iter().enumerate() {
                if swatch(ui, palette, i == self.look.palette, 34.0).clicked() {
                    self.look.palette = i;
                }
            }
        });
    }

    /// Sliders that start a new bake.
    fn gas(&mut self, ui: &mut Ui) {
        section(ui, "Gas");
        let k = &mut self.recipe.knobs;
        knob(
            ui,
            "Turbulence",
            "How strongly the gas is stirred",
            &mut k.turbulence,
            0.0..=2.5,
            1.0,
        );
        knob(
            ui,
            "Roughness",
            "Amount of fine structure",
            &mut k.roughness,
            0.6..=1.3,
            1.0,
        );
        knob(
            ui,
            "Density",
            "Amount of gas",
            &mut k.density,
            0.2..=3.0,
            1.0,
        );
        knob(
            ui,
            "Dust",
            "How much light the dust absorbs",
            &mut k.dust,
            0.0..=2.0,
            1.0,
        );
        knob(
            ui,
            "Ionisation",
            "Reach of the hot stars: more oxygen, less sulphur",
            &mut k.ionisation,
            0.1..=6.0,
            1.0,
        );
        knob(
            ui,
            "Haze",
            "Faint gas in the rest of the sky",
            &mut k.haze,
            0.0..=3.0,
            1.0,
        );
    }

    /// Sliders that apply at once.
    fn image(&mut self, ui: &mut Ui) {
        section(ui, "Image");
        let neutral = Look::default();
        let l = &mut self.look;
        knob(
            ui,
            "Exposure",
            "Brightness of the gas",
            &mut l.exposure,
            0.1..=4.0,
            neutral.exposure,
        );
        knob(
            ui,
            "Contrast",
            "Higher values make the sky darker",
            &mut l.contrast,
            0.6..=2.5,
            neutral.contrast,
        );
        knob(
            ui,
            "Saturation",
            "Strength of the colours",
            &mut l.saturation,
            0.0..=1.8,
            neutral.saturation,
        );

        knob(
            ui,
            "Glow",
            "Light that spreads around bright gas",
            &mut l.glow,
            0.0..=3.0,
            neutral.glow,
        );
        ui.checkbox(&mut l.planet, "Planet, for scale");

        section(ui, "Stars");
        knob(
            ui,
            "Number",
            "Number of stars",
            &mut l.star_density,
            0.0..=4.0,
            neutral.star_density,
        );
        knob(
            ui,
            "Brightness",
            "Brightness of the stars",
            &mut l.star_brightness,
            0.0..=3.0,
            neutral.star_brightness,
        );
        knob(
            ui,
            "Size",
            "Size of a star in screen pixels",
            &mut l.star_size,
            0.7..=2.5,
            neutral.star_size,
        );
        ui.horizontal(|ui| {
            ui.label("Spikes");
            for (spikes, name) in [
                (Spikes::Off, "Off"),
                (Spikes::Hubble, "Hubble"),
                (Spikes::Webb, "Webb"),
            ] {
                ui.selectable_value(&mut l.spikes, spikes, name);
            }
        });
    }

    /// The size of the cube, and the export.
    fn quality(&mut self, ui: &mut Ui) {
        section(ui, "Skybox");
        ui.horizontal(|ui| {
            ui.label("Face size").on_hover_text(
                "Sharpness while the camera moves. A still view always has full screen resolution.",
            );
            for size in CUBE_SIZES {
                ui.selectable_value(&mut self.cube_size, size, size.to_string());
            }
        });
        knob(
            ui,
            "GPU time",
            "Milliseconds for the bake in each frame. The rest belongs to your game.",
            &mut self.gpu_time,
            1.0..=14.0,
            4.0,
        );
        #[cfg(not(target_arch = "wasm32"))]
        {
            let view = self.view(ui.ctx().viewport_rect(), ui.ctx().pixels_per_point());
            self.export
                .show(ui, &self.recipe, &self.look, self.cube_size, view);
        }
    }
}

/// Moves a blend weight towards 1 while `ready`. Falls to 0 at once if not.
fn fade(weight: f32, ready: bool, dt: f32) -> f32 {
    if ready {
        (weight + dt * 5.0).min(1.0)
    } else {
        0.0
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        let Some(gpu) = frame.wgpu_render_state() else {
            return;
        };
        let area = ui.max_rect();
        let ctx = ui.ctx().clone();
        let before = (self.recipe, self.cube_size);
        self.control(ui, area);
        if self.panel {
            self.panel(&ctx, area);
        } else {
            let hint = egui::Area::new(egui::Id::unique("hint"))
                .anchor(Align2::LEFT_BOTTOM, vec2(16.0, -14.0));
            hint.show(&ctx, |ui| {
                if ui.small_button("Show controls (H)").clicked() {
                    self.panel = true;
                }
            });
        }
        self.glide(&ctx);

        #[cfg(not(target_arch = "wasm32"))]
        self.export.start_if_asked(gpu, &self.recipe, &self.look);

        let mut egui_renderer = gpu.renderer.write();
        if let Some(renderer) = egui_renderer.callback_resources.get_mut::<Renderer>() {
            if self.cube_size != before.1 {
                renderer.set_cube_size(self.cube_size);
            }
            if self.recipe != before.0 {
                renderer.set_params(&self.recipe.params());
            }
            self.render(ui, area, renderer);
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
mod export;
