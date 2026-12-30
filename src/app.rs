//! The window: camera, controls and the schedule of the bake.

use eframe::egui::{self, Align2, Key, RichText, Ui, vec2};
use eframe::{egui_wgpu, wgpu};

use crate::camera::{Camera, Pose};
use crate::gpu::Renderer;
use crate::look::{Look, Spikes};
use crate::palette::PALETTES;
use crate::recipe::{Kind, Knobs, Recipe};
use crate::rng::Rng;
use crate::theme::{self, MUTED};
use crate::widgets::{hero_button, kind_card, knob, progress_line, section, swatch};

/// Edge lengths for the full cube.
#[cfg(not(target_arch = "wasm32"))]
const CUBE_SIZES: [u32; 3] = [1024, 2048, 4096];
/// The camera counts as still after this time without a change, in seconds.
const REST_TIME: f64 = 0.12;
/// How far the drift goes to each side.
const DRIFT_REACH: f32 = 0.75;
/// How far the ship can fly from the start, for each axis.
const RANGE: [f32; 3] = [1.8, 1.2, 1.9];
/// Width of the panel content in points.
const PANEL_WIDTH: f32 = 296.0;

/// The state of the window.
pub struct App {
    /// The nebula in the panel.
    recipe: Recipe,
    /// The nebula on the screen. Follows `recipe` when no control is held.
    shown: Recipe,
    /// Colours and stars.
    look: Look,
    /// What the screen shows now.
    camera: Camera,
    /// Where the camera glides to.
    target: Camera,
    /// Time of the last camera change, in seconds.
    moved_at: f64,
    /// Flight speed now, in units for each second.
    velocity: [f32; 3],
    /// Top flight speed. The gas has a radius of about 2 units.
    speed: f32,
    /// True if the ship drifts past the nebula on its own.
    drift: bool,
    /// Direction of the drift: -1.0 is left, 1.0 is right.
    drift_side: f32,
    /// GPU time for the bake in each frame, in milliseconds.
    gpu_time: f32,
    /// Edge length of the faces of an exported skybox.
    #[cfg(not(target_arch = "wasm32"))]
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
        let mut renderer = Renderer::new(&gpu.device, &gpu.queue, gpu.target_format);
        renderer.set_params(&recipe.params());
        gpu.renderer.write().callback_resources.insert(renderer);

        Ok(Self {
            recipe,
            shown: recipe,
            look: Look {
                palette: recipe.kind.palette(),
                ..Look::default()
            },
            camera: Camera::default(),
            target: Camera::default(),
            moved_at: 0.0,
            velocity: [0.0; 3],
            speed: 0.08,
            drift: false,
            drift_side: 1.0,
            gpu_time: 6.0,
            #[cfg(not(target_arch = "wasm32"))]
            cube_size: 2048,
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

    /// Reads mouse and keyboard, and moves the camera. Returns true while the mouse holds the sky.
    fn control(&mut self, ui: &mut Ui, area: egui::Rect) -> bool {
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

        response.is_pointer_button_down_on()
    }

    /// Flies the ship: W A S D, Q and E for down and up, or the drift.
    fn fly(&mut self, ctx: &egui::Context) {
        let dt = ctx.input(|i| i.stable_dt.min(0.05));
        let mut wish = [0.0_f32; 3];
        if ctx.memory(|m| m.focused().is_none()) {
            let axis = |plus, minus| {
                ctx.input(|i| f32::from(i.key_down(plus)) - f32::from(i.key_down(minus)))
            };
            wish = [
                axis(Key::D, Key::A),
                axis(Key::E, Key::Q),
                axis(Key::W, Key::S),
            ];
        }
        if self.drift {
            if self.target.eye[0] * self.drift_side > DRIFT_REACH {
                self.drift_side = -self.drift_side;
            }
            wish[0] += self.drift_side;
        }

        let (sin, cos) = self.camera.yaw.sin_cos();
        let [side, up, ahead] = wish.map(|w| w * self.speed);
        let [x, y, z] = self.camera.basis(1.0).forward.map(|c| c * ahead);
        // The drift follows the X axis. Manual flight follows the view.
        let wanted = if self.drift {
            [side, up, -ahead]
        } else {
            [side * cos + x, up + y, side * sin + z]
        };
        // The ship is heavy: it speeds up and slows down gently.
        let blend = 1.0 - (-dt * 2.0).exp();
        for (v, w) in self.velocity.iter_mut().zip(wanted) {
            *v += (w - *v) * blend;
        }
        if wish.iter().all(|w| w.abs() < f32::EPSILON)
            && self.velocity.iter().all(|v| v.abs() < 5e-4)
        {
            self.velocity = [0.0; 3];
            return;
        }

        for ((e, v), limit) in self.target.eye.iter_mut().zip(self.velocity).zip(RANGE) {
            *e = (*e + v * dt).clamp(-limit, limit);
        }
        self.camera.eye = self.target.eye;
        if self.drift {
            // The pilot keeps an eye on the nebula.
            self.target.yaw -= self.velocity[0] * dt / 2.2 * 0.7;
        }
        self.moved_at = ctx.input(|i| i.time);
        ctx.request_repaint();
    }

    /// Lets the camera glide to its target.
    fn glide(&mut self, ctx: &egui::Context) {
        if self.camera == self.target {
            return;
        }

        let (dt, now) = ctx.input(|i| (i.stable_dt.min(0.05), i.time));
        let blend = 1.0 - (-dt * 16.0).exp();
        let (from, to) = (self.camera, self.target);
        let jump = from.eye.iter().zip(to.eye).map(|(a, b)| (a - b).abs());
        let gap = jump.sum::<f32>()
            + (to.yaw - from.yaw).abs()
            + (to.pitch - from.pitch).abs()
            + (to.fov - from.fov).abs();
        self.camera = if gap < 2e-4 {
            to
        } else {
            let mut eye = from.eye;
            for (e, t) in eye.iter_mut().zip(to.eye) {
                *e += (t - *e) * blend;
            }
            Camera {
                eye,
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
    fn view(&self, area: egui::Rect, scale: f32) -> (Pose, [u32; 2]) {
        let size = [area.width(), area.height()].map(|s| ((s * scale).round() as u32).max(1));

        (self.camera.pose(size[0] as f32 / size[1] as f32), size)
    }

    /// Continues the bake, uploads the uniforms and queues the sky for drawing.
    fn render(&mut self, ui: &Ui, area: egui::Rect, renderer: &mut Renderer) {
        let ctx = ui.ctx();
        let (dt, now) = ctx.input(|i| (i.stable_dt, i.time));
        let scale = ctx.pixels_per_point();
        let (pose, size) = self.view(area, scale);
        let still = now - self.moved_at > REST_TIME;
        renderer.set_screen_size(size);

        let progress = renderer.progress(pose);
        let busy = progress < 1.0 || !still;
        if busy {
            renderer.advance(pose, still, self.gpu_time, dt);
            ctx.request_repaint();
        }

        let mut sky = self.look.sky(&self.shown, pose.eye);
        sky.set_view(pose, size);
        sky.lens[0] = 1.0;
        sky.frame[0] = area.left() * scale;
        sky.frame[1] = area.top() * scale;
        renderer.set_sky(sky);
        ui.painter()
            .add(egui_wgpu::Callback::new_paint_callback(area, SkyCallback));

        if busy && still {
            progress_line(ui, area, progress);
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
                            self.flight(ui);
                            self.quality(ui);
                        });

                    ui.add_space(4.0);
                    let keys = "drag look · scroll zoom · WASD QE fly · space new · H hide";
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

    /// The drift and the speed of the ship.
    fn flight(&mut self, ui: &mut Ui) {
        section(ui, "Flight");
        ui.checkbox(&mut self.drift, "Drift past the nebula");
        knob(
            ui,
            "Speed",
            "Top speed. Fast flight shows the gas a little softer.",
            &mut self.speed,
            0.01..=0.40,
            0.08,
        );
        if ui.button("Back to the start").clicked() {
            self.drift = false;
            self.velocity = [0.0; 3];
            self.target = Camera::default();
        }
    }

    /// The time limit, and the export.
    fn quality(&mut self, ui: &mut Ui) {
        section(ui, "Performance");
        knob(
            ui,
            "GPU time",
            "Milliseconds for the bake in each frame. The rest belongs to your game.",
            &mut self.gpu_time,
            1.0..=14.0,
            6.0,
        );
        #[cfg(not(target_arch = "wasm32"))]
        {
            section(ui, "Export");
            ui.horizontal(|ui| {
                ui.label("Skybox face size");
                for size in CUBE_SIZES {
                    ui.selectable_value(&mut self.cube_size, size, size.to_string());
                }
            });
            let view = self.view(ui.ctx().viewport_rect(), ui.ctx().pixels_per_point());
            self.export
                .show(ui, &self.recipe, &self.look, self.cube_size, view);
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        let Some(gpu) = frame.wgpu_render_state() else {
            return;
        };
        let area = ui.max_rect();
        let ctx = ui.ctx().clone();
        let looking = self.control(ui, area);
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
        self.fly(&ctx);
        self.glide(&ctx);

        #[cfg(not(target_arch = "wasm32"))]
        self.export.start_if_asked(gpu, &self.recipe, &self.look);

        let mut egui_renderer = gpu.renderer.write();
        if let Some(renderer) = egui_renderer.callback_resources.get_mut::<Renderer>() {
            // A new nebula costs far more than one frame, so a slider applies when it is released.
            let held = !looking && ctx.input(|i| i.pointer.any_down());
            if self.recipe != self.shown && !held {
                self.shown = self.recipe;
                renderer.set_params(&self.recipe.params());
            }
            self.render(ui, area, renderer);
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
mod export;
