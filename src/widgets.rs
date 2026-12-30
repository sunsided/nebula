//! Hand-painted widgets: gradient cards, palette swatches and slider rows.

use std::ops::RangeInclusive;

use eframe::egui::{
    self, Align2, Color32, FontId, Mesh, Rect, Response, RichText, Role, Sense, Shape, Stroke,
    StrokeKind, Ui, WidgetInfo, pos2, vec2,
};

use crate::palette::Palette;
use crate::recipe::Kind;
use crate::theme::{GOLD, MUTED, TEAL, TEXT};

/// A small section heading in capitals.
pub fn section(ui: &mut Ui, text: &str) {
    ui.add_space(8.0);
    ui.label(
        RichText::new(text.to_uppercase())
            .small()
            .strong()
            .color(MUTED)
            .extra_letter_spacing(1.6),
    );
}

/// A label, a slider and a value on one line. A double click resets the value to `neutral`.
/// Returns true if the value changed.
pub fn knob(
    ui: &mut Ui,
    label: &str,
    hint: &str,
    value: &mut f32,
    range: RangeInclusive<f32>,
    neutral: f32,
) -> bool {
    let before = *value;
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(78.0, 18.0), Sense::hover());
        ui.painter().text(
            rect.left_center(),
            Align2::LEFT_CENTER,
            label,
            FontId::proportional(13.5),
            TEXT,
        );
        ui.spacing_mut().slider_width = 138.0;
        let slider = egui::Slider::new(value, range)
            .max_decimals(2)
            .min_decimals(2);
        let response = ui
            .add(slider)
            .on_hover_text(format!("{hint}\nDouble-click: reset"));
        if response.double_clicked() {
            *value = neutral;
        }
    });

    (*value - before).abs() > f32::EPSILON
}

/// A card for one kind of nebula, in the colours of its palette.
pub fn kind_card(
    ui: &mut Ui,
    kind: Kind,
    palette: &Palette,
    selected: bool,
    width: f32,
) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(width, 54.0), Sense::click());
    response.widget_info(|| WidgetInfo::selected(Role::Button, true, selected, kind.name()));

    let glow = if selected {
        0.62
    } else if response.hovered() {
        0.46
    } else {
        0.26
    };
    let [sulphur, hydrogen, oxygen, starlight] = palette.lines.map(|c| colour(c, glow));
    // Reflection nebulae show scattered starlight and almost no lines.
    let first = if kind == Kind::Reflection {
        [starlight; 2]
    } else {
        [sulphur, hydrogen]
    };
    paint_gradient(ui, rect, &[first[0], first[1], oxygen]);
    outline(ui, rect, selected, &response);

    let painter = ui.painter();
    let left = rect.left() + 9.0;
    painter.text(
        pos2(left, rect.top() + 19.0),
        Align2::LEFT_CENTER,
        kind.name(),
        FontId::proportional(13.0),
        Color32::WHITE,
    );
    painter.text(
        pos2(left, rect.top() + 36.0),
        Align2::LEFT_CENTER,
        kind.blurb(),
        FontId::proportional(10.0),
        Color32::from_white_alpha(170),
    );

    response
}

/// A swatch that shows the colours of a palette.
pub fn swatch(ui: &mut Ui, palette: &Palette, selected: bool, width: f32) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(width, 24.0), Sense::click());
    response.widget_info(|| WidgetInfo::selected(Role::Button, true, selected, palette.name));
    let [sulphur, hydrogen, oxygen, _] = palette.lines.map(|c| colour(c, 0.95));
    paint_gradient(ui, rect, &[sulphur, hydrogen, oxygen]);
    outline(ui, rect, selected, &response);

    response.on_hover_text(format!("{}\n{}", palette.name, palette.hint))
}

/// The large button with a warm gradient.
pub fn hero_button(ui: &mut Ui, text: &str) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 38.0), Sense::click());
    response.widget_info(|| WidgetInfo::labeled(Role::Button, true, text));
    let glow = if response.is_pointer_button_down_on() {
        0.7
    } else if response.hovered() {
        1.0
    } else {
        0.86
    };
    let stops = [
        GOLD,
        Color32::from_rgb(240, 104, 112),
        Color32::from_rgb(120, 92, 214),
    ];
    paint_gradient(ui, rect, &stops.map(|c| c.gamma_multiply(glow)));
    outline(ui, rect, false, &response);
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        text,
        FontId::proportional(15.0),
        Color32::WHITE,
    );

    response
}

/// A thin bar along the bottom edge of `area`.
pub fn progress_line(ui: &Ui, area: Rect, fraction: f32) {
    let top = area.bottom() - 2.0;
    let right = egui::lerp(area.x_range(), fraction);
    let bar = Rect::from_min_max(pos2(area.left(), top), pos2(right, area.bottom()));
    ui.painter().rect_filled(bar, 0.0, TEAL.gamma_multiply(0.8));
}

/// Converts a palette colour, with `gain` as the brightness.
///
/// Palette values are display values already, so there is no gamma curve.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the value is clamped to 0..=255"
)]
fn colour(rgb: [f32; 3], gain: f32) -> Color32 {
    let [r, g, b] = rgb.map(|c| (c * gain * 255.0).clamp(0.0, 255.0) as u8);

    Color32::from_rgb(r, g, b)
}

/// Fills `rect` with colours from left to right, with round corners.
fn paint_gradient(ui: &Ui, rect: Rect, stops: &[Color32]) {
    let radius = 8.0;
    let last = f32::from(u8::try_from(stops.len() - 1).unwrap_or(1));
    let at = |t: f32| {
        let x = t.clamp(0.0, 1.0) * last;
        let mut result = stops[0];
        for (i, pair) in (0_u8..).zip(stops.windows(2)) {
            if x >= f32::from(i) {
                result = pair[0].lerp_to_gamma(pair[1], (x - f32::from(i)).min(1.0));
            }
        }
        result
    };

    // One column for each two points follows the round corners closely.
    let mut mesh = Mesh::default();
    let mut x = rect.left();
    while x <= rect.right() {
        let edge = (x - rect.left()).min(rect.right() - x);
        let inset = if edge < radius {
            radius - (radius * radius - (radius - edge).powi(2)).max(0.0).sqrt()
        } else {
            0.0
        };
        let fill = at((x - rect.left()) / rect.width());
        let base = mesh.vertices.len();
        mesh.colored_vertex(pos2(x, rect.top() + inset), fill);
        mesh.colored_vertex(pos2(x, rect.bottom() - inset), fill);
        if let (Ok(b), true) = (u32::try_from(base), base >= 2) {
            mesh.add_triangle(b - 2, b - 1, b);
            mesh.add_triangle(b - 1, b, b + 1);
        }
        x += 1.0;
    }
    ui.painter().add(Shape::mesh(mesh));
}

/// The border of a painted widget: gold for a selection, white for hover and keyboard focus.
fn outline(ui: &Ui, rect: Rect, selected: bool, response: &Response) {
    let stroke = if selected {
        Stroke::new(1.8, GOLD)
    } else if response.hovered() || response.has_focus() {
        Stroke::new(1.4, Color32::from_white_alpha(150))
    } else {
        Stroke::new(1.0, Color32::from_white_alpha(28))
    };
    ui.painter()
        .rect_stroke(rect, 8.0, stroke, StrokeKind::Middle);
}
