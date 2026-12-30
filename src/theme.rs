//! The look of the user interface: dark glass over the sky, with a warm and a cool accent.

use eframe::egui::{
    self, Color32, CornerRadius, FontFamily, FontId, Frame, Margin, Shadow, Stroke, TextStyle,
    Visuals,
};

/// Main accent: selection, sliders and the large button.
pub const GOLD: Color32 = Color32::from_rgb(255, 178, 92);
/// Second accent: progress and links.
pub const TEAL: Color32 = Color32::from_rgb(84, 208, 220);
/// Body text.
pub const TEXT: Color32 = Color32::from_rgb(228, 230, 240);
/// Secondary text.
pub const MUTED: Color32 = Color32::from_rgb(150, 154, 176);

/// Installs the theme. Needs to run only once.
pub fn apply(ctx: &egui::Context) {
    ctx.set_theme(egui::Theme::Dark);
    ctx.set_visuals(visuals());
    ctx.all_styles_mut(|style| {
        let font = |size| FontId::new(size, FontFamily::Proportional);
        style.spacing.item_spacing = egui::vec2(8.0, 7.0);
        style.spacing.button_padding = egui::vec2(10.0, 5.0);
        style.spacing.interact_size.y = 20.0;
        style.spacing.slider_rail_height = 4.0;
        style.spacing.scroll = egui::style::ScrollStyle::thin();
        style.text_styles = [
            (TextStyle::Heading, font(21.0)),
            (TextStyle::Body, font(13.5)),
            (TextStyle::Button, font(13.5)),
            (TextStyle::Small, font(10.5)),
            (
                TextStyle::Monospace,
                FontId::new(12.5, FontFamily::Monospace),
            ),
        ]
        .into();
    });
}

/// Dark visuals with translucent fills.
fn visuals() -> Visuals {
    let mut v = Visuals::dark();
    v.override_text_color = Some(TEXT);
    v.window_fill = Color32::from_rgba_unmultiplied(12, 13, 24, 240);
    v.window_stroke = Stroke::new(1.0, Color32::from_white_alpha(20));
    v.window_corner_radius = CornerRadius::same(12);
    v.menu_corner_radius = CornerRadius::same(10);
    v.extreme_bg_color = Color32::from_rgba_unmultiplied(0, 0, 0, 120);
    v.selection.bg_fill = GOLD.gamma_multiply(0.75);
    v.selection.stroke = Stroke::new(1.0, GOLD);
    v.slider_trailing_fill = true;
    v.handle_shape = egui::style::HandleShape::Circle;

    let w = &mut v.widgets;
    for state in [
        &mut w.noninteractive,
        &mut w.inactive,
        &mut w.hovered,
        &mut w.active,
        &mut w.open,
    ] {
        state.corner_radius = CornerRadius::same(7);
        state.bg_stroke = Stroke::new(1.0, Color32::from_white_alpha(16));
    }
    w.inactive.weak_bg_fill = Color32::from_white_alpha(12);
    w.inactive.bg_fill = Color32::from_white_alpha(28);
    w.hovered.weak_bg_fill = Color32::from_white_alpha(26);
    w.hovered.bg_fill = Color32::from_white_alpha(46);
    w.hovered.bg_stroke = Stroke::new(1.0, GOLD.gamma_multiply(0.7));
    w.active.weak_bg_fill = GOLD.gamma_multiply(0.5);
    w.active.bg_fill = GOLD;

    v
}

/// The frame of a floating pane.
pub fn glass() -> Frame {
    Frame::new()
        .fill(Color32::from_rgba_unmultiplied(10, 11, 22, 212))
        .stroke(Stroke::new(1.0, Color32::from_white_alpha(22)))
        .corner_radius(CornerRadius::same(16))
        .inner_margin(Margin::same(16))
        .shadow(Shadow {
            offset: [0, 8],
            blur: 32,
            spread: 0,
            color: Color32::from_black_alpha(150),
        })
}
