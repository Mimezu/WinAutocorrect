//! The look (Mosaic's `ui/theme.rs`, docs/research/05 §1.2): near-black layered surfaces, one
//! muted purple accent, a compressed type scale, Segoe UI + Segoe Fluent Icons loaded from the
//! system (nothing bundled; every family falls back to egui's own fonts). Plus WowHelper's
//! type-scale consts and a few helper widgets (switch, chip, field, small button, keycap, note,
//! status). Rule: never a new colour; every state is this palette at another opacity or layer.
//! Pure parts (tested): the contrast of every text tone on every surface.

use std::sync::Arc;

use egui::{Align, Color32, CornerRadius, FontFamily, FontId, Layout, Margin, RichText, Sense, Stroke, TextEdit, TextStyle, pos2, vec2};

pub const BG: Color32 = Color32::from_rgb(0x08, 0x08, 0x08);
pub const SURFACE: Color32 = Color32::from_rgb(0x0f, 0x0f, 0x0f);
pub const SURFACE2: Color32 = Color32::from_rgb(0x16, 0x16, 0x16);
pub const SURFACE3: Color32 = Color32::from_rgb(0x1e, 0x1e, 0x1e);
pub const SURFACE4: Color32 = Color32::from_rgb(0x26, 0x26, 0x26);
pub const BORDER: Color32 = Color32::from_rgb(0x24, 0x24, 0x24);
pub const BORDER2: Color32 = Color32::from_rgb(0x2e, 0x2e, 0x2e);
pub const TEXT: Color32 = Color32::from_rgb(0xe0, 0xe0, 0xe0);
pub const TEXT2: Color32 = Color32::from_rgb(0xa0, 0xa0, 0xa0);
pub const TEXT3: Color32 = Color32::from_rgb(0x60, 0x60, 0x60);
/// barely visible: decorative marks (grip lines, an empty search's glyph)
pub const TEXT4: Color32 = Color32::from_rgb(0x33, 0x33, 0x33);
pub const GREEN: Color32 = Color32::from_rgb(0x4c, 0xaf, 0x7d);
pub const RED: Color32 = Color32::from_rgb(0xe0, 0x55, 0x55);
pub const ACCENT: Color32 = Color32::from_rgb(0x8b, 0x6f, 0xd4);
/// descriptions and notes: quieter than labels, still readable on the cards
pub const MUTED: Color32 = Color32::from_rgb(0x8c, 0x8c, 0x8c);
pub const DIM: Color32 = Color32::from_rgb(0x74, 0x74, 0x74);
pub const CARD: Color32 = Color32::from_rgb(0x1b, 0x1b, 0x1b);

/// Type scale (WowHelper's six steps): a page's title, a part's title, body, small, a caption.
pub const PAGE: f32 = 18.0;
pub const TITLE: f32 = 15.0;
pub const BODY: f32 = 13.0;
pub const SMALL: f32 = 12.0;
pub const CAPTION: f32 = 11.0;
pub const PAD: f32 = 16.0;
pub const GAP: f32 = 8.0;
pub const ROW_H: f32 = 26.0;

pub fn accent_lo(a: Color32) -> Color32 {
    Color32::from_rgba_unmultiplied(a.r(), a.g(), a.b(), 31)
}
pub fn accent_glow(a: Color32) -> Color32 {
    Color32::from_rgba_unmultiplied(a.r(), a.g(), a.b(), 64)
}

/// Segoe Fluent Icons code points.
pub mod icon {
    pub const SETTINGS: &str = "\u{E713}";
    pub const SEARCH: &str = "\u{E721}";
    pub const CLOSE: &str = "\u{E711}";
    pub const CHECK: &str = "\u{E73E}";
    pub const KEYBOARD: &str = "\u{E765}";
    pub const MORE: &str = "\u{E712}";
    pub const EDIT: &str = "\u{E70F}";
    pub const BULB: &str = "\u{E82F}";
    pub const GLOBE: &str = "\u{E774}";
    pub const DICTIONARY: &str = "\u{E82D}";
    pub const APPS: &str = "\u{E71D}";
    pub const SHIELD: &str = "\u{EA18}";
    pub const DELETE: &str = "\u{E74D}";
    pub const REFRESH: &str = "\u{E72C}";
    pub const FOLDER: &str = "\u{E8B7}";
    pub const ADD: &str = "\u{E710}";
    pub const INFO: &str = "\u{E946}";
    pub const DOWNLOAD: &str = "\u{E896}";
}

pub fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("sb".into()))
}
pub fn icons(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("icons".into()))
}

/// The fonts, from `%WINDIR%\Fonts`: Segoe UI, Segoe UI Semibold ("sb"), Segoe Fluent Icons
/// else Segoe MDL2 ("icons"), the emoji font appended. Missing files fall through to the defaults.
pub fn install(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let fdir = std::path::PathBuf::from(std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into())).join("Fonts");
    let load = |n: &str| std::fs::read(fdir.join(n)).ok();
    let mut prop = vec![];
    if let Some(b) = load("segoeui.ttf") {
        fonts.font_data.insert("segoe".into(), Arc::new(egui::FontData::from_owned(b)));
        prop.push("segoe".to_string());
    }
    let mut sb = vec![];
    if let Some(b) = load("seguisb.ttf") {
        fonts.font_data.insert("segoe_sb".into(), Arc::new(egui::FontData::from_owned(b)));
        sb.push("segoe_sb".to_string());
    }
    let mut ic = vec![];
    for n in ["SegoeIcons.ttf", "segmdl2.ttf"] {
        if let Some(b) = load(n) {
            fonts.font_data.insert(n.into(), Arc::new(egui::FontData::from_owned(b)));
            ic.push(n.to_string());
            break;
        }
    }
    let mut emoji = vec![];
    if let Some(b) = load("seguiemj.ttf") {
        fonts.font_data.insert("emoji".into(), Arc::new(egui::FontData::from_owned(b)));
        emoji.push("emoji".to_string());
    }
    let defaults = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    let mut p: Vec<String> = prop.clone();
    p.extend(ic.clone());
    p.extend(emoji.clone());
    p.extend(defaults.clone());
    fonts.families.insert(FontFamily::Proportional, p);
    let mut s: Vec<String> = sb.clone();
    s.extend(prop.clone());
    s.extend(ic.clone());
    s.extend(defaults.clone());
    fonts.families.insert(FontFamily::Name("sb".into()), s);
    let mut i: Vec<String> = ic.clone();
    i.extend(prop.clone());
    i.extend(defaults.clone());
    fonts.families.insert(FontFamily::Name("icons".into()), i);
    ctx.set_fonts(fonts);
}

pub fn apply_style(ctx: &egui::Context) {
    let accent = ACCENT;
    ctx.all_styles_mut(|st| {
        st.text_styles = [(TextStyle::Small, FontId::proportional(10.5)), (TextStyle::Body, FontId::proportional(13.0)), (TextStyle::Button, FontId::proportional(13.0)), (TextStyle::Heading, semibold(15.0)), (TextStyle::Monospace, FontId::monospace(12.0))].into();
        st.spacing.item_spacing = egui::vec2(6.0, 4.0);
        st.spacing.button_padding = egui::vec2(8.0, 3.0);
        st.spacing.interact_size.y = 24.0;
        st.spacing.menu_margin = egui::Margin::same(4);
        st.spacing.scroll.bar_width = 6.0;
        st.spacing.scroll.floating = true;
        st.spacing.scroll.bar_inner_margin = 2.0;
        st.interaction.tooltip_delay = 0.35;
        st.interaction.selectable_labels = false;
        st.animation_time = 0.14;
        let v = &mut st.visuals;
        *v = egui::Visuals::dark();
        v.override_text_color = None;
        v.panel_fill = SURFACE;
        v.window_fill = SURFACE3;
        // text fields: a darker well than the dialog around them (dialogs are SURFACE3)
        v.extreme_bg_color = SURFACE;
        v.faint_bg_color = SURFACE2;
        v.code_bg_color = SURFACE3;
        v.window_stroke = Stroke::new(1.0, BORDER2);
        v.window_corner_radius = CornerRadius::same(8);
        v.menu_corner_radius = CornerRadius::same(6);
        v.window_shadow = egui::Shadow { offset: [0, 8], blur: 24, spread: 0, color: Color32::from_black_alpha(140) };
        v.popup_shadow = egui::Shadow { offset: [0, 6], blur: 18, spread: 0, color: Color32::from_black_alpha(140) };
        v.hyperlink_color = accent.lerp_to_gamma(Color32::WHITE, 0.45);
        v.selection.bg_fill = accent_lo(accent).gamma_multiply(2.0);
        v.selection.stroke = Stroke::new(1.0, accent);
        v.text_cursor.stroke = Stroke::new(1.5, accent);
        v.slider_trailing_fill = true;
        v.handle_shape = egui::style::HandleShape::Circle;
        let r = CornerRadius::same(4);
        let w = &mut v.widgets;
        w.noninteractive.bg_fill = SURFACE;
        w.noninteractive.weak_bg_fill = SURFACE;
        w.noninteractive.bg_stroke = Stroke::new(1.0, BORDER);
        w.noninteractive.fg_stroke = Stroke::new(1.0, TEXT2);
        w.noninteractive.corner_radius = r;
        // buttons and fields read as such on the cards (Mosaic's settings-modal visuals)
        w.inactive.bg_fill = SURFACE4;
        w.inactive.weak_bg_fill = SURFACE4;
        w.inactive.bg_stroke = Stroke::new(1.0, BORDER2);
        w.inactive.fg_stroke = Stroke::new(1.0, TEXT2);
        w.inactive.corner_radius = r;
        w.hovered.bg_fill = SURFACE3;
        w.hovered.weak_bg_fill = Color32::from_rgb(0x30, 0x30, 0x30);
        w.hovered.bg_stroke = Stroke::new(1.0, Color32::from_rgb(0x40, 0x40, 0x40));
        w.hovered.fg_stroke = Stroke::new(1.0, TEXT);
        w.hovered.corner_radius = r;
        w.hovered.expansion = 0.0;
        w.active.bg_fill = SURFACE4;
        w.active.weak_bg_fill = SURFACE4;
        w.active.bg_stroke = Stroke::new(1.0, accent);
        w.active.fg_stroke = Stroke::new(1.0, TEXT);
        w.active.corner_radius = r;
        w.active.expansion = 0.0;
        w.open.bg_fill = SURFACE3;
        w.open.weak_bg_fill = SURFACE3;
        w.open.bg_stroke = Stroke::new(1.0, BORDER2);
        w.open.fg_stroke = Stroke::new(1.0, TEXT);
        w.open.corner_radius = r;
    });
}

// ───────────────────────── widgets (Mosaic's settings controls) ─────────────────────────

/// A line under a control: a hint, a warning or an error.
pub fn note(ui: &mut egui::Ui, text: impl Into<String>, color: Color32) {
    ui.add(egui::Label::new(RichText::new(text.into()).size(11.5).color(color)).wrap());
}

/// A status line with a coloured dot (working / failing).
pub fn status(ui: &mut egui::Ui, text: impl Into<String>, color: Color32) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let (r, _) = ui.allocate_exact_size(vec2(7.0, 14.0), Sense::hover());
        ui.painter().circle_filled(r.center(), 3.0, color);
        ui.add(egui::Label::new(RichText::new(text.into()).size(11.5).color(if color == RED { RED } else { MUTED })).wrap());
    });
}

/// Compact controls sit at the right edge of their column.
pub fn right<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    ui.allocate_ui_with_layout(vec2(ui.available_width(), ui.spacing().interact_size.y), Layout::right_to_left(Align::Center), add).inner
}

/// An on / off switch (34x18 pill, animated, the accent when on, a focus ring).
pub fn switch(ui: &mut egui::Ui, on: &mut bool) -> egui::Response {
    let accent = ACCENT;
    let (rect, mut r) = ui.allocate_exact_size(vec2(34.0, 18.0), Sense::click());
    if r.clicked() {
        *on = !*on;
        r.mark_changed();
    }
    let enabled = ui.is_enabled();
    r.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Checkbox, enabled, *on, ""));
    if ui.is_rect_visible(rect) {
        let t = ui.ctx().animate_bool_responsive(r.id, *on);
        let off = if r.hovered() { BORDER2.lerp_to_gamma(TEXT3, 0.5) } else { SURFACE4.lerp_to_gamma(TEXT4, 0.6) };
        let mut fill = off.lerp_to_gamma(accent, t);
        let mut knob = TEXT2.lerp_to_gamma(Color32::WHITE, t);
        if !enabled {
            fill = fill.gamma_multiply(0.45);
            knob = knob.gamma_multiply(0.45);
        }
        let p = ui.painter();
        p.rect_filled(rect, 9.0, fill);
        if r.has_focus() {
            p.rect_stroke(rect.expand(2.0), 11.0, Stroke::new(1.5, accent.lerp_to_gamma(Color32::WHITE, 0.3)), egui::StrokeKind::Outside);
        }
        let x = egui::lerp(rect.left() + 9.0..=rect.right() - 9.0, t);
        p.circle_filled(pos2(x, rect.center().y), 7.0, knob);
    }
    r
}

pub fn switch_row(ui: &mut egui::Ui, on: &mut bool) -> egui::Response {
    right(ui, |ui| switch(ui, on))
}

/// One of a few choices, side by side (the chosen one lit).
pub fn chip(ui: &mut egui::Ui, on: bool, label: &str) -> egui::Response {
    let accent = ACCENT;
    let b = egui::Button::new(RichText::new(label).size(12.0).color(if on { Color32::WHITE } else { TEXT2 })).fill(if on { accent.gamma_multiply(0.55) } else { SURFACE3 }).stroke(Stroke::new(1.0, if on { accent.gamma_multiply(0.8) } else { BORDER2 })).corner_radius(5.0).min_size(vec2(0.0, 24.0));
    ui.add(b)
}

/// A row of chips at the right edge; returns the chosen value when one was clicked.
pub fn chips<T: Copy + PartialEq>(ui: &mut egui::Ui, current: T, choices: &[(T, &str)]) -> Option<T> {
    let mut picked = None;
    right(ui, |ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        // right to left
        for (v, l) in choices.iter().rev() {
            if chip(ui, current == *v, l).clicked() {
                picked = Some(*v);
            }
        }
    });
    picked
}

pub fn field(ui: &mut egui::Ui, text: &mut String, hint: &str) -> egui::Response {
    ui.add(TextEdit::singleline(text).hint_text(RichText::new(hint).color(TEXT3)).desired_width(f32::INFINITY).margin(Margin::symmetric(8, 5)))
}

pub fn small_button(ui: &mut egui::Ui, text: &str) -> egui::Response {
    ui.add(egui::Button::new(RichText::new(text).size(12.0).color(TEXT)).min_size(vec2(0.0, 24.0)))
}

pub fn small_button_enabled(ui: &mut egui::Ui, on: bool, text: &str) -> egui::Response {
    ui.add_enabled(on, egui::Button::new(RichText::new(text).size(12.0).color(TEXT)).min_size(vec2(0.0, 24.0)))
}

/// A small glyph button (delete, refresh): frameless, lit on hover.
pub fn icon_button(ui: &mut egui::Ui, glyph: &str, tip: &str) -> egui::Response {
    ui.add(egui::Button::new(RichText::new(glyph).font(icons(11.0)).color(TEXT2)).frame(false).min_size(vec2(22.0, 22.0))).on_hover_text(tip)
}

/// A key as a keycap.
pub fn keycap(ui: &mut egui::Ui, key: &str) {
    egui::Frame::new().fill(SURFACE4).stroke(Stroke::new(1.0, BORDER2)).corner_radius(4).inner_margin(Margin::symmetric(6, 2)).show(ui, |ui| {
        ui.label(RichText::new(key).monospace().size(11.5).color(TEXT));
    });
}

/// A dim one-line value (paths, versions), truncated.
pub fn mono_line(ui: &mut egui::Ui, text: &str) {
    ui.add(egui::Label::new(RichText::new(text).monospace().size(11.5).color(TEXT2)).truncate());
}

/// A section label inside a Whole row: uppercase, small, dim.
pub fn section(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text.to_uppercase()).font(semibold(10.5)).color(DIM).extra_letter_spacing(0.8));
}

#[cfg(test)]
mod contrast_tests {
    use super::*;

    fn lum(c: Color32) -> f64 {
        let f = |v: u8| {
            let v = v as f64 / 255.0;
            if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * f(c.r()) + 0.7152 * f(c.g()) + 0.0722 * f(c.b())
    }

    fn ratio(a: Color32, b: Color32) -> f64 {
        let (x, y) = (lum(a), lum(b));
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    }

    #[test]
    fn captions_and_pressed_labels_read() {
        // body and secondary text on every surface (WCAG AA for small text); descriptions
        // (MUTED) on the surfaces they sit on; TEXT3 is Mosaic's hint tone (placeholders,
        // disabled, decorative), never body text: it only has to stay visible (2.4:1 on the
        // lightest surface, 3.2:1 on the window's)
        for bg in [BG, SURFACE, SURFACE2, SURFACE3, SURFACE4, CARD] {
            assert!(ratio(TEXT2, bg) >= 4.5 && ratio(TEXT, bg) >= 7.0, "TEXT2 on {bg:?}: {:.2}", ratio(TEXT2, bg));
            assert!(ratio(TEXT3, bg) >= 2.4, "TEXT3 on {bg:?}: {:.2}", ratio(TEXT3, bg));
        }
        for bg in [BG, SURFACE, SURFACE2, SURFACE3, CARD] {
            assert!(ratio(MUTED, bg) >= 4.5, "MUTED on {bg:?}: {:.2}", ratio(MUTED, bg));
        }
        // a pressed button's label on what egui fills it with
        let ctx = egui::Context::default();
        apply_style(&ctx);
        let w = ctx.style_of(egui::Theme::Dark).visuals.widgets.active;
        for bg in [w.weak_bg_fill, BG, SURFACE] {
            assert!(ratio(w.fg_stroke.color, bg) >= 4.5, "pressed label on {bg:?}: {:.2}", ratio(w.fg_stroke.color, bg));
        }
        // white on a lit chip
        assert!(ratio(Color32::WHITE, ACCENT.gamma_multiply(0.55)) >= 4.5);
    }
}
