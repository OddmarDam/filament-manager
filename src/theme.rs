//! The app's look: fonts, colours, spacing and the few building blocks (cards, pills, primary
//! buttons) every window shares. Colours come from here so they stay readable in both themes.

use eframe::egui::{self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Frame, Margin, RichText, Shadow, Stroke, TextStyle, Theme, Ui, vec2};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// Dark, light, or whatever the desktop uses.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub enum Look {
    #[default]
    System,
    Dark,
    Light,
}

impl Look {
    pub const ALL: [Look; 3] = [Look::System, Look::Dark, Look::Light];
    pub fn name(self) -> &'static str {
        match self {
            Look::System => "Same as the desktop",
            Look::Dark => "Dark",
            Look::Light => "Light",
        }
    }
    pub fn apply(self, ctx: &egui::Context) {
        ctx.set_theme(match self {
            Look::System => egui::ThemePreference::System,
            Look::Dark => egui::ThemePreference::Dark,
            Look::Light => egui::ThemePreference::Light,
        });
    }
}

const SEMIBOLD: &str = "semibold";

struct Palette {
    bg: Color32,
    card: Color32,
    field: Color32,
    border: Color32,
    button: Color32,
    hover: Color32,
    press: Color32,
    text: Color32,
    strong: Color32,
    weak: Color32,
    accent: Color32,
    positive: Color32,
    select: Color32,
    select_text: Color32,
    red: Color32,
    amber: Color32,
    green: Color32,
    blue: Color32,
}

const fn rgb(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

const DARK: Palette = Palette {
    bg: rgb(0x15171c),
    card: rgb(0x1e2128),
    field: rgb(0x0f1115),
    border: rgb(0x31363f),
    button: rgb(0x292d36),
    hover: rgb(0x343a45),
    press: rgb(0x23272f),
    text: rgb(0xc9ced8),
    strong: rgb(0xf2f4f8),
    weak: rgb(0x8c94a3),
    accent: rgb(0x2f6fed),
    positive: rgb(0x1b7a45),
    select: rgb(0x23406f),
    select_text: rgb(0xe3edff),
    red: rgb(0xf47a75),
    amber: rgb(0xeab04d),
    green: rgb(0x5cc98a),
    blue: rgb(0x82aefa),
};

const LIGHT: Palette = Palette {
    bg: rgb(0xf4f5f8),
    card: rgb(0xffffff),
    field: rgb(0xffffff),
    border: rgb(0xd5d9e1),
    button: rgb(0xffffff),
    hover: rgb(0xe9edf4),
    press: rgb(0xdde3ed),
    text: rgb(0x323844),
    strong: rgb(0x12151b),
    weak: rgb(0x646c7b),
    accent: rgb(0x2563eb),
    positive: rgb(0x1b7a45),
    select: rgb(0xd6e4ff),
    select_text: rgb(0x12397f),
    red: rgb(0xa92620),
    amber: rgb(0x7d4c00),
    green: rgb(0x14673a),
    blue: rgb(0x2458b8),
};

fn palette(ui: &Ui) -> &'static Palette {
    if ui.visuals().dark_mode { &DARK } else { &LIGHT }
}

pub fn red(ui: &Ui) -> Color32 {
    palette(ui).red
}
pub fn amber(ui: &Ui) -> Color32 {
    palette(ui).amber
}
pub fn green(ui: &Ui) -> Color32 {
    palette(ui).green
}
pub fn blue(ui: &Ui) -> Color32 {
    palette(ui).blue
}
pub fn accent(ui: &Ui) -> Color32 {
    palette(ui).accent
}

/// Fonts, colours and spacing for both themes. Called once at startup.
pub fn install(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    fonts.font_data.insert("inter".into(), Arc::new(FontData::from_static(include_bytes!("../assets/fonts/Inter-Regular.ttf"))));
    fonts.font_data.insert("inter-semibold".into(), Arc::new(FontData::from_static(include_bytes!("../assets/fonts/Inter-SemiBold.ttf"))));
    // egui's own fonts stay as fallback for the symbols Inter doesn't have.
    let fallback = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    let with = |first: &str| std::iter::once(first.to_string()).chain(fallback.iter().cloned()).collect::<Vec<_>>();
    fonts.families.insert(FontFamily::Proportional, with("inter"));
    fonts.families.insert(FontFamily::Name(SEMIBOLD.into()), with("inter-semibold"));
    ctx.set_fonts(fonts);

    ctx.all_styles_mut(|s| {
        s.text_styles = [
            (TextStyle::Small, FontId::proportional(11.5)),
            (TextStyle::Body, FontId::proportional(13.5)),
            (TextStyle::Button, FontId::proportional(13.5)),
            (TextStyle::Monospace, FontId::monospace(13.0)),
            (TextStyle::Heading, FontId::new(18.0, FontFamily::Name(SEMIBOLD.into()))),
        ]
        .into();
        let sp = &mut s.spacing;
        sp.item_spacing = vec2(8.0, 6.0);
        sp.button_padding = vec2(10.0, 4.0);
        sp.interact_size.y = 26.0;
        sp.window_margin = Margin::same(14);
        sp.menu_margin = Margin::same(8);
        sp.icon_width = 16.0;
        sp.icon_width_inner = 9.0;
    });
    ctx.set_visuals_of(Theme::Dark, visuals(&DARK, egui::Visuals::dark()));
    ctx.set_visuals_of(Theme::Light, visuals(&LIGHT, egui::Visuals::light()));
}

fn visuals(p: &Palette, mut v: egui::Visuals) -> egui::Visuals {
    let line = Stroke::new(1.0, p.border);
    let w = &mut v.widgets;
    for (x, fill, stroke, text) in [
        (&mut w.noninteractive, p.card, line, p.text),
        (&mut w.inactive, p.button, line, p.strong),
        (&mut w.hovered, p.hover, Stroke::new(1.0, p.weak), p.strong),
        (&mut w.active, p.press, Stroke::new(1.0, p.accent), p.strong),
        (&mut w.open, p.hover, line, p.strong),
    ] {
        x.bg_fill = fill;
        x.weak_bg_fill = fill;
        x.bg_stroke = stroke;
        x.fg_stroke = Stroke::new(1.2, text);
        x.corner_radius = CornerRadius::same(7);
        x.expansion = 0.0;
    }
    // Empty checkboxes and radio buttons have no outline of their own to stand out with.
    v.widgets.inactive.bg_fill = if v.dark_mode { rgb(0x434a58) } else { p.hover };
    v.selection.bg_fill = p.select;
    v.selection.stroke = Stroke::new(1.0, p.select_text);
    v.weak_text_color = Some(p.weak);
    v.hyperlink_color = p.blue;
    v.warn_fg_color = p.amber;
    v.error_fg_color = p.red;
    v.panel_fill = p.bg;
    v.window_fill = p.card;
    v.window_stroke = line;
    v.window_corner_radius = CornerRadius::same(12);
    v.menu_corner_radius = CornerRadius::same(10);
    v.extreme_bg_color = p.field;
    v.faint_bg_color = if v.dark_mode { rgb(0x1a1d23) } else { rgb(0xedeff4) };
    v.code_bg_color = p.button;
    let shadow = Color32::from_black_alpha(if v.dark_mode { 110 } else { 38 });
    v.window_shadow = Shadow { offset: [0, 8], blur: 28, spread: 0, color: shadow };
    v.popup_shadow = Shadow { offset: [0, 4], blur: 16, spread: 0, color: shadow };
    v.indent_has_left_vline = false;
    v
}

/// Semibold text, for names and section titles.
pub fn bold(text: impl Into<String>) -> RichText {
    RichText::new(text).family(FontFamily::Name(SEMIBOLD.into())).strong()
}

/// The main button of a window: filled with the accent colour.
pub fn primary(ui: &Ui, text: impl Into<String>) -> egui::Button<'static> {
    egui::Button::new(RichText::new(text).color(Color32::WHITE)).fill(accent(ui)).stroke(Stroke::NONE)
}

/// A button for good news, e.g. an update that is ready.
pub fn positive(ui: &Ui, text: impl Into<String>) -> egui::Button<'static> {
    egui::Button::new(RichText::new(text).color(Color32::WHITE)).fill(palette(ui).positive).stroke(Stroke::NONE)
}

/// A raised, rounded box.
pub fn card(ui: &Ui) -> Frame {
    let p = palette(ui);
    Frame::new().fill(p.card).stroke(Stroke::new(1.0, p.border)).corner_radius(10).inner_margin(Margin::same(12))
}

/// A card as wide as the space it's in, with a title.
pub fn section<R>(ui: &mut Ui, title: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    let r = card(ui).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(bold(title));
        add(ui)
    });
    ui.add_space(4.0);
    r.inner
}

/// The strip behind the top and bottom bars.
pub fn bar(ui: &Ui, margin: Margin) -> Frame {
    Frame::new().fill(palette(ui).card).inner_margin(margin)
}

/// A panel of the main window.
pub fn pane(ui: &Ui) -> Frame {
    Frame::new().fill(palette(ui).bg).inner_margin(Margin::same(12))
}

fn tint(ui: &Ui, c: Color32) -> Color32 {
    ui.visuals().panel_fill.lerp_to_gamma(c, 0.16)
}

/// A small rounded tag in `c` on a tint of the same colour.
pub fn pill(ui: &mut Ui, text: impl Into<String>, c: Color32) -> egui::Response {
    // Painted, not a Frame: a frame would grow to the height of the table row it's in.
    let text = ui.painter().layout_no_wrap(text.into(), TextStyle::Small.resolve(ui.style()), c);
    let (rect, resp) = ui.allocate_exact_size(text.size() + vec2(16.0, 6.0), egui::Sense::hover());
    ui.painter().rect_filled(rect, 9.0, tint(ui, c));
    ui.painter().galley(rect.min + vec2(8.0, 3.0), text, c);
    resp
}

/// A message across the window; returns true when it was dismissed (only if `closable`).
pub fn banner(ui: &mut Ui, text: &str, c: Color32, closable: bool) -> bool {
    let f = Frame::new().fill(tint(ui, c)).corner_radius(8).inner_margin(Margin::symmetric(12, 6));
    f.show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal_top(|ui| {
            let w = ui.available_width() - if closable { 36.0 } else { 0.0 };
            ui.allocate_ui(vec2(w, 0.0), |ui| {
                ui.set_width(w);
                ui.add(egui::Label::new(RichText::new(text).color(c)).wrap());
            });
            closable && ui.add(egui::Button::new("×").small().frame(false)).on_hover_text("Dismiss").clicked()
        })
        .inner
    })
    .inner
}

/// How much is left on a spool: a thin bar, amber when nearly empty.
pub fn level(ui: &mut Ui, fraction: f32) {
    let c = if fraction < 0.2 { amber(ui) } else { accent(ui) };
    thin_bar(ui, fraction, c);
}

/// How far along something is.
pub fn progress(ui: &mut Ui, fraction: f32) {
    let c = accent(ui);
    thin_bar(ui, fraction, c);
}

fn thin_bar(ui: &mut Ui, fraction: f32, c: Color32) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 4.0), egui::Sense::hover());
    ui.painter().rect_filled(rect, 2.0, palette(ui).border);
    let filled = egui::Rect::from_min_size(rect.min, vec2(rect.width() * fraction.clamp(0.0, 1.0), rect.height()));
    ui.painter().rect_filled(filled, 2.0, c);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn luminance(c: Color32) -> f32 {
        let l = egui::Rgba::from(c);
        0.2126 * l.r() + 0.7152 * l.g() + 0.0722 * l.b()
    }
    fn contrast(a: Color32, b: Color32) -> f32 {
        let (a, b) = (luminance(a) + 0.05, luminance(b) + 0.05);
        a.max(b) / a.min(b)
    }

    #[test]
    fn text_is_readable_in_both_themes() {
        for (name, p) in [("dark", &DARK), ("light", &LIGHT)] {
            for (what, c) in [("text", p.text), ("weak", p.weak), ("red", p.red), ("amber", p.amber), ("green", p.green), ("blue", p.blue)] {
                for (on, bg) in [("bg", p.bg), ("card", p.card), ("tint", p.bg.lerp_to_gamma(c, 0.16))] {
                    if on == "tint" && (what == "text" || what == "weak") {
                        continue;
                    }
                    let r = contrast(c, bg);
                    assert!(r >= 4.5, "{name}: {what} on {on} has contrast {r:.2}");
                }
            }
            assert!(contrast(p.select_text, p.select) >= 4.5, "{name}: selection");
            assert!(contrast(Color32::WHITE, p.accent) >= 4.5, "{name}: primary button");
            assert!(contrast(Color32::WHITE, p.positive) >= 4.5, "{name}: positive button");
        }
    }
}
