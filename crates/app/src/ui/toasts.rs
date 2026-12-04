//! Toasts in the settings window (Mosaic's `ui/mod.rs` toasts): bottom centre, stacked 40 px
//! apart, 32 high, a green or red bar on the left, 3.2 s. Frames are asked only while one fades
//! in (0.14 s) or out (the last 0.3 s); in between it is a still picture. A toast may carry one
//! clickable word (the first-run "Import" offer).
//! Pure parts (tested): the life cycle and the next-frame delay.

use std::time::{Duration, Instant};

use egui::{Pos2, Rect, Vec2};

use super::theme;

pub const LIFE: f32 = 3.2;
const FADE_IN: f32 = 0.14;
const FADE_OUT: f32 = 0.3;

pub struct Toast {
    pub text: String,
    pub ok: bool,
    /// A clickable word after the text; the toast lives until clicked or dismissed.
    pub action: Option<String>,
    pub at: Instant,
}

#[derive(Default)]
pub struct Toasts {
    items: Vec<Toast>,
}

impl Toasts {
    pub fn push(&mut self, text: impl Into<String>, ok: bool) {
        self.items.push(Toast { text: text.into(), ok, action: None, at: Instant::now() });
        self.items.truncate(4);
    }

    /// A toast with a clickable word; it stays until the word is clicked or the × is.
    pub fn offer(&mut self, text: impl Into<String>, action: impl Into<String>) {
        self.items.push(Toast { text: text.into(), ok: true, action: Some(action.into()), at: Instant::now() });
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Age in seconds for the life cycle: an offer stays young.
    fn age(t: &Toast) -> f32 {
        if t.action.is_some() { FADE_IN } else { t.at.elapsed().as_secs_f32() }
    }

    /// Drop the dead ones; `now` is the time to judge by.
    pub fn retire(&mut self) {
        self.items.retain(|t| Self::age(t) < LIFE);
    }

    /// Seconds until the next frame is needed, if any toast is animating (an offer never is).
    pub fn next_frame(&self) -> Option<f32> {
        self.items.iter().filter(|t| t.action.is_none()).map(Self::age).map(|age| if (FADE_IN..=LIFE - FADE_OUT).contains(&age) { LIFE - FADE_OUT - age } else { 0.016 }).fold(None, |m: Option<f32>, v| Some(m.map_or(v, |m| m.min(v))))
    }

    /// Draw; returns the clicked offer's action word, if any.
    pub fn draw(&mut self, ctx: &egui::Context) -> Option<String> {
        self.retire();
        if self.items.is_empty() {
            return None;
        }
        let screen = ctx.content_rect();
        let layer = egui::LayerId::new(egui::Order::Foreground, egui::Id::new("toasts"));
        let painter = ctx.layer_painter(layer);
        let mut y = screen.max.y - 44.0;
        let mut clicked = None;
        let mut dismissed = None;
        for (i, t) in self.items.iter().enumerate().rev() {
            let age = Self::age(t);
            let a = (age / FADE_IN).min(1.0).min((LIFE - age) / FADE_OUT).clamp(0.0, 1.0);
            let g = painter.layout_no_wrap(t.text.clone(), egui::FontId::proportional(12.5), theme::TEXT);
            if let Some(word) = &t.action {
                // an offer: a small area with the clickable word and a close button
                let w = g.size().x + 32.0 + 16.0 + word.len() as f32 * 8.0 + 40.0;
                let r = Rect::from_center_size(Pos2::new(screen.center().x, y), Vec2::new(w, 32.0));
                let (mut act, mut close) = (false, false);
                egui::Area::new(egui::Id::new(("toast-offer", i))).order(egui::Order::Foreground).fixed_pos(r.min).interactable(true).show(ctx, |ui| {
                    egui::Frame::new().fill(theme::SURFACE4).stroke(egui::Stroke::new(1.0, theme::BORDER2)).corner_radius(8).inner_margin(egui::Margin { left: 16, right: 6, top: 6, bottom: 6 }).show(ui, |ui| {
                        ui.set_min_height(20.0);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            ui.label(egui::RichText::new(&t.text).size(12.5).color(theme::TEXT));
                            ui.label(egui::RichText::new("·").size(12.5).color(theme::TEXT3));
                            let l = ui.add(egui::Label::new(egui::RichText::new(word).size(12.5).color(theme::ACCENT)).sense(egui::Sense::click()));
                            if l.hovered() {
                                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                            }
                            act = l.clicked();
                            close = ui.add(egui::Button::new(egui::RichText::new(theme::icon::CLOSE).font(theme::icons(9.0)).color(theme::TEXT2)).frame(false).min_size(Vec2::new(20.0, 20.0))).clicked();
                        });
                    });
                    let fr = ui.min_rect();
                    ui.painter().rect_filled(Rect::from_min_size(fr.min + Vec2::new(0.0, 8.0), Vec2::new(3.0, fr.height() - 16.0)), 1.5, theme::GREEN);
                });
                if act {
                    clicked = Some(i);
                }
                if close {
                    dismissed = Some(i);
                }
            } else {
                let w = g.size().x + 32.0;
                let r = Rect::from_center_size(Pos2::new(screen.center().x, y - (1.0 - a) * 8.0), Vec2::new(w, 32.0));
                painter.rect_filled(r, 8.0, theme::SURFACE4.gamma_multiply(a));
                painter.rect_stroke(r, 8.0, egui::Stroke::new(1.0, theme::BORDER2.gamma_multiply(a)), egui::StrokeKind::Inside);
                painter.rect_filled(Rect::from_min_size(r.min + Vec2::new(0.0, 8.0), Vec2::new(3.0, 16.0)), 1.5, if t.ok { theme::GREEN } else { theme::RED }.gamma_multiply(a));
                painter.galley(r.left_center() + Vec2::new(16.0, -g.size().y / 2.0), g, theme::TEXT.gamma_multiply(a));
            }
            y -= 40.0;
        }
        let mut out = None;
        if let Some(i) = clicked {
            out = self.items.remove(i).action;
        } else if let Some(i) = dismissed {
            self.items.remove(i);
        }
        if let Some(next) = self.next_frame() {
            ctx.request_repaint_after(Duration::from_secs_f32(next.max(0.001)));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toasts_fade_then_go_and_offers_stay() {
        let mut t = Toasts::default();
        t.push("Saved", true);
        assert!(t.next_frame().is_some_and(|s| s <= 0.016), "fading in: a frame at once");
        t.items[0].at = Instant::now() - Duration::from_secs_f32(1.0);
        let n = t.next_frame().unwrap();
        assert!((n - (LIFE - FADE_OUT - 1.0)).abs() < 0.05, "still: the next frame when the fade out starts ({n})");
        t.items[0].at = Instant::now() - Duration::from_secs_f32(LIFE + 0.1);
        t.retire();
        assert!(t.is_empty());
        t.offer("Import your WoW names?", "Import");
        t.items[0].at = Instant::now() - Duration::from_secs(60);
        t.retire();
        assert_eq!(t.items.len(), 1, "an offer waits for its click");
        assert!(t.next_frame().is_none(), "and asks no frames");
        for _ in 0..10 {
            t.push("x", false);
        }
        assert!(t.items.len() <= 4);
    }
}
