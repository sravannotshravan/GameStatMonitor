//! Arranging the dashboard: with editing on, panes are dragged to move them, dragged by the
//! corner to resize them, removed with their × and added from a menu. The others make room
//! while the mouse moves, so what you see is what you get.

use eframe::egui::{self, Align2, Color32, CornerRadius, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, Vec2, pos2, vec2};

use super::{BG, C_FPS, DIM, EDGE, GOOD, PANEL, TEXT, panel, text};
use crate::layout::{COLUMNS, Layout, MAX_ROWS, Pane};

enum Action {
    /// Where in the pane it was grabbed, and its size then.
    Move { grab: Vec2, size: Vec2 },
    /// The pane's rectangle when the corner was grabbed.
    Resize { from: Rect },
}

struct Drag {
    pane: Pane,
    action: Action,
    /// Layout and grid step before the drag: every new position is worked out from these, so
    /// panes making room can't push the drag itself around.
    before: Layout,
    step: Vec2,
}

#[derive(Default)]
pub struct Editor {
    pub on: bool,
    /// The layout changed and should be saved.
    pub dirty: bool,
    adding: bool,
    drag: Option<Drag>,
    undo: Vec<Layout>,
}

/// Where each pane goes, and the distance from one grid cell to the next.
fn grid(l: &Layout, body: Rect, pad: f32) -> (Vec<(Pane, Rect)>, Vec2) {
    let (placed, rows) = l.pack();
    let (cols, rows) = (l.columns.max(1) as f32, rows.max(1) as f32);
    let cell = vec2((body.width() - pad * (cols - 1.0)) / cols, (body.height() - pad * (rows - 1.0)) / rows);
    let step = cell + Vec2::splat(pad);
    let rects = placed
        .into_iter()
        .map(|(pane, c, r, w, h)| (pane, Rect::from_min_size(body.min + vec2(c as f32, r as f32) * step, vec2(w as f32, h as f32) * step - Vec2::splat(pad))))
        .collect();
    (rects, step)
}

impl Editor {
    fn change(&mut self, l: &mut Layout, new: Layout) {
        if *l != new {
            self.undo.push(std::mem::replace(l, new));
            self.dirty = true;
        }
    }

    /// Draws the panes in `body` with `draw`, and handles editing. Returns the preview's place.
    pub fn show(&mut self, ui: &mut egui::Ui, l: &mut Layout, body: Rect, u: f32, draw: &dyn Fn(&egui::Painter, Pane, Rect)) -> Option<Rect> {
        let p = ui.painter().clone();
        let pad = u * 1.2;
        let (placed, step) = grid(l, body, pad);
        if placed.is_empty() {
            let s = if self.on { "No panes yet. Press + Add pane." } else { "No panes to show. Press Layout, then + Add pane." };
            text(&p, body.center(), Align2::CENTER_CENTER, s, u * 2.2, DIM);
        }
        if !self.on {
            for &(pane, r) in &placed {
                draw(&p, pane, r);
            }
            return placed.iter().find(|x| x.0 == Pane::Preview).map(|x| x.1);
        }

        let ctx = ui.ctx().clone();
        let mouse = ctx.pointer_interact_pos();
        let mut remove = None;
        let round = CornerRadius::same((u * 1.2) as u8);
        let dragged = self.drag.as_ref().map(|d| d.pane);
        for &(pane, target) in &placed {
            let id = egui::Id::new(("arrange", pane.id()));
            // Glide to the new place instead of jumping.
            let glide = |k: &str, v: f32| ctx.animate_value_with_time(id.with(k), v, 0.12);
            let r = Rect::from_min_size(pos2(glide("x", target.left()), glide("y", target.top())), vec2(glide("w", target.width()), glide("h", target.height())));

            let body_resp = ui.interact(r, id, Sense::drag()).on_hover_cursor(egui::CursorIcon::Grab);
            let corner = Rect::from_min_max(r.max - Vec2::splat(u * 3.6), r.max);
            let corner_resp = ui.interact(corner, id.with("corner"), Sense::drag()).on_hover_cursor(egui::CursorIcon::ResizeNwSe);
            let cross = Rect::from_center_size(pos2(r.right() - u * 0.6, r.top() + u * 0.6), Vec2::splat(u * 3.0));
            let cross_resp = ui.interact(cross, id.with("remove"), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
            cross_resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, format!("Remove {}", pane.label())));
            if cross_resp.clicked() {
                remove = Some(pane);
            }
            if self.drag.is_none() {
                if let Some(at) = mouse {
                    let action = if corner_resp.drag_started() {
                        Some(Action::Resize { from: target })
                    } else if body_resp.drag_started() {
                        Some(Action::Move { grab: at - target.min, size: target.size() })
                    } else {
                        None
                    };
                    if let Some(action) = action {
                        self.adding = false;
                        self.drag = Some(Drag { pane, action, before: l.clone(), step });
                    }
                }
            }

            if dragged == Some(pane) && matches!(self.drag, Some(Drag { action: Action::Move { .. }, .. })) {
                // Its landing place; the pane itself is drawn last, under the mouse.
                p.rect(r, round, C_FPS.gamma_multiply(0.10), Stroke::new(2.0, C_FPS), StrokeKind::Inside);
                continue;
            }
            draw(&p, pane, r);
            let hot = dragged == Some(pane) || (dragged.is_none() && (body_resp.hovered() || corner_resp.hovered() || cross_resp.hovered()));
            p.rect_stroke(r, round, Stroke::new(if hot { 2.0 } else { 1.0 }, if hot { C_FPS } else { DIM.gamma_multiply(0.6) }), StrokeKind::Inside);
            // Corner grip.
            let gc = if hot { C_FPS } else { DIM };
            for k in [1.0, 1.8, 2.6] {
                let m = r.max - Vec2::splat(u * 0.7);
                p.line_segment([m - vec2(u * k, 0.0), m - vec2(0.0, u * k)], Stroke::new((u * 0.22).max(1.5), gc));
            }
            // Remove button.
            let red = Color32::from_rgb(248, 81, 73);
            let (fill, line) = if cross_resp.hovered() { (red, Color32::WHITE) } else { (BG, TEXT) };
            p.circle(cross.center(), u * 1.4, fill, Stroke::new(1.0, if cross_resp.hovered() { red } else { DIM }));
            let k = u * 0.55;
            for d in [vec2(k, k), vec2(k, -k)] {
                p.line_segment([cross.center() - d, cross.center() + d], Stroke::new((u * 0.22).max(1.5), line));
            }
        }

        if let (Some(d), Some(at)) = (&self.drag, mouse) {
            match d.action {
                Action::Move { grab, size } => {
                    let ghost = Rect::from_min_size(at - grab, size);
                    let cell = (ghost.min - body.min) / d.step;
                    *l = d.before.moved_near(d.pane, (cell.x, cell.y));
                    p.rect_filled(ghost.translate(Vec2::splat(u * 0.6)), round, Color32::from_black_alpha(120));
                    draw(&p, d.pane, ghost);
                    p.rect_stroke(ghost, round, Stroke::new(2.0, C_FPS), StrokeKind::Inside);
                    ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
                }
                Action::Resize { from } => {
                    let cells = (at - from.min + Vec2::splat(pad)) / d.step;
                    let n = |v: f32, max: usize| (v.round().max(1.0) as usize).min(max);
                    let (w, h) = (n(cells.x, l.columns), n(cells.y, MAX_ROWS));
                    *l = d.before.resized(d.pane, w, h);
                    let ghost = Rect::from_min_max(from.min, pos2(at.x.max(from.left() + u * 4.0), at.y.max(from.top() + u * 4.0)));
                    p.rect(ghost, round, C_FPS.gamma_multiply(0.08), Stroke::new(1.5, C_FPS), StrokeKind::Inside);
                    let tag = Rect::from_center_size(ghost.center(), vec2(u * 13.0, u * 4.4));
                    p.rect(tag, CornerRadius::same((u * 0.8) as u8), BG, Stroke::new(1.0, C_FPS), StrokeKind::Inside);
                    text(&p, tag.center(), Align2::CENTER_CENTER, format!("{w} wide × {h} high"), u * 1.7, TEXT);
                    ctx.set_cursor_icon(egui::CursorIcon::ResizeNwSe);
                }
            }
        }
        if !ctx.input(|i| i.pointer.primary_down()) {
            if let Some(d) = self.drag.take() {
                let new = std::mem::replace(l, d.before);
                self.change(l, new);
            }
        }
        if let Some(pane) = remove {
            self.change(l, l.without(pane));
        }
        None // the live preview would cover the editing controls
    }

    /// The bar shown in place of the header while editing.
    pub fn bar(&mut self, ui: &mut egui::Ui, l: &mut Layout, r: Rect, u: f32) {
        let p = ui.painter().clone();
        panel(&p, r, u);
        let ip = r.shrink(u * 1.6);
        let mid = ip.center().y;
        text(&p, pos2(ip.left(), mid - u * 1.5), Align2::LEFT_CENTER, "Edit layout", u * 3.0, TEXT);
        text(&p, pos2(ip.left(), mid + u * 1.7), Align2::LEFT_CENTER, "Drag a pane to move it. Drag its corner to resize it.", u * 1.6, DIM);

        let mut x = ip.right();
        let mut slot = |w: f32| {
            let s = Rect::from_min_max(pos2(x - u * w, mid - u * 2.0), pos2(x, mid + u * 2.0));
            x = s.left() - u;
            s
        };
        let btn = |ui: &mut egui::Ui, r: Rect, s: &str, on: bool, fill: Option<Color32>| {
            let c = if fill.is_some() { Color32::BLACK } else { TEXT };
            let b = egui::Button::new(RichText::new(s).size(u * 1.8).color(c)).fill(fill.unwrap_or(PANEL)).stroke(Stroke::new(1.0, EDGE)).corner_radius(CornerRadius::same((u * 0.6) as u8));
            ui.add_enabled_ui(on, |ui| ui.put(r, b)).inner.clicked()
        };
        if btn(ui, slot(10.0), "Done", true, Some(GOOD)) {
            (self.on, self.adding, self.drag) = (false, false, None);
            self.undo.clear();
        }
        let add = slot(15.0);
        if btn(ui, add, "+ Add pane", true, Some(C_FPS)) {
            self.adding = !self.adding;
        }
        if btn(ui, slot(9.0), "Reset", *l != Layout::default(), None) {
            self.change(l, Layout::default());
        }
        if btn(ui, slot(9.0), "Undo", !self.undo.is_empty(), None) {
            if let Some(old) = self.undo.pop() {
                *l = old;
                self.dirty = true;
            }
        }
        let (more, label, less) = (slot(4.0), slot(11.0), slot(4.0));
        text(&p, label.center(), Align2::CENTER_CENTER, format!("{} columns", l.columns), u * 1.7, TEXT);
        for (r, s, on, n) in [(more, "+", l.columns < *COLUMNS.end(), l.columns + 1), (less, "−", l.columns > *COLUMNS.start(), l.columns.saturating_sub(1))] {
            if btn(ui, r, s, on, None) {
                self.change(l, Layout { columns: n, ..l.clone() });
            }
        }
        if self.adding {
            self.menu(ui.ctx(), l, add.left_bottom() + vec2(0.0, u * 0.8), u);
        }
    }

    fn menu(&mut self, ctx: &egui::Context, l: &mut Layout, at: Pos2, u: f32) {
        let hidden: Vec<Pane> = l.items.iter().filter(|i| !i.visible).map(|i| i.pane).collect();
        egui::Area::new(egui::Id::new("add-pane")).order(egui::Order::Foreground).fixed_pos(at).constrain(true).show(ctx, |ui| {
            egui::Frame::new().fill(PANEL).stroke(Stroke::new(1.0, C_FPS)).corner_radius(CornerRadius::same((u * 0.8) as u8)).inner_margin(u).show(ui, |ui| {
                ui.set_width(u * 24.0);
                if hidden.is_empty() {
                    ui.label(RichText::new("Every pane is already on the dashboard.").size(u * 1.7).color(DIM));
                }
                for pane in hidden {
                    let b = egui::Button::new(RichText::new(pane.label()).size(u * 1.8).color(TEXT)).fill(BG).min_size(vec2(u * 24.0, u * 3.8));
                    if ui.add(b).clicked() {
                        self.change(l, l.with(pane));
                    }
                }
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    /// The editor on a 1600x900 area, driven with mouse events.
    struct Rig {
        ctx: egui::Context,
        ed: Editor,
        l: Layout,
        t: f64,
        at: RefCell<Vec<(Pane, Rect)>>,
    }

    const BODY: Rect = Rect { min: pos2(10.0, 100.0), max: pos2(1610.0, 1000.0) };

    impl Rig {
        fn new() -> Rig {
            let mut r = Rig { ctx: egui::Context::default(), ed: Editor { on: true, ..Default::default() }, l: Layout::default(), t: 0.0, at: Default::default() };
            r.settle();
            r
        }
        fn frame(&mut self, events: Vec<egui::Event>) {
            self.t += 0.05;
            self.at.borrow_mut().clear();
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1620.0, 1010.0))), time: Some(self.t), events, ..Default::default() };
            let (ed, l, at) = (&mut self.ed, &mut self.l, &self.at);
            let _ = self.ctx.run_ui(input, |ui| {
                ed.show(ui, l, BODY, 10.0, &|_, pane, r| at.borrow_mut().push((pane, r)));
            });
        }
        /// Let panes finish gliding.
        fn settle(&mut self) {
            for _ in 0..6 {
                self.frame(vec![]);
            }
        }
        fn rect(&self, p: Pane) -> Rect {
            self.at.borrow().iter().find(|x| x.0 == p).unwrap().1
        }
        fn button(&mut self, pos: Pos2, pressed: bool) {
            self.frame(vec![egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() }]);
        }
        fn drag(&mut self, from: Pos2, to: Pos2) {
            self.frame(vec![egui::Event::PointerMoved(from)]);
            self.button(from, true);
            for i in 1..=8 {
                self.frame(vec![egui::Event::PointerMoved(from + (to - from) * (i as f32 / 8.0))]);
            }
            self.button(to, false);
            self.settle();
        }
        fn size(&self, p: Pane) -> (usize, usize) {
            self.l.items.iter().find(|i| i.pane == p).map(|i| (i.w, i.h)).unwrap()
        }
    }

    #[test]
    fn dragging_moves_a_pane_and_undo_brings_it_back() {
        let mut r = Rig::new();
        let before = r.l.clone();
        let (from, to) = (r.rect(Pane::Network), r.rect(Pane::GpuLoad));
        r.drag(from.center(), to.center());
        assert!((r.rect(Pane::Network).min - to.min).length() < 2.0, "{:?} {:?}", r.rect(Pane::Network), to);
        assert!(r.ed.dirty && r.l.items.iter().filter(|i| i.visible).count() == 13);
        assert_eq!(r.ed.undo, [before]);
    }

    #[test]
    fn dropping_in_place_changes_nothing() {
        let mut r = Rig::new();
        let c = r.rect(Pane::Temps).center();
        r.drag(c, c + vec2(15.0, 10.0));
        assert!(r.l == Layout::default() && !r.ed.dirty && r.ed.undo.is_empty());
    }

    #[test]
    fn dragging_the_corner_resizes_in_whole_cells() {
        let mut r = Rig::new();
        let g = r.rect(Pane::GpuLoad);
        let grip = g.max - vec2(8.0, 8.0);
        r.drag(grip, grip + vec2(g.width() + 12.0, g.height()));
        assert_eq!(r.size(Pane::GpuLoad), (2, 2));
        // Pulled far past the edges, it stops at the limits.
        let grip = r.rect(Pane::GpuLoad).max - vec2(8.0, 8.0);
        r.drag(grip, grip + vec2(5000.0, 5000.0));
        assert_eq!(r.size(Pane::GpuLoad), (4, MAX_ROWS));
        let g = r.rect(Pane::GpuLoad);
        r.drag(g.max - vec2(8.0, 8.0), g.min - vec2(300.0, 300.0));
        assert_eq!(r.size(Pane::GpuLoad), (1, 1));
    }

    #[test]
    fn cross_removes_only_its_pane() {
        let mut r = Rig::new();
        let v = r.rect(Pane::Vram);
        let at = pos2(v.right() - 8.0, v.top() + 8.0);
        r.frame(vec![egui::Event::PointerMoved(at)]);
        r.button(at, true);
        r.button(at, false);
        r.settle();
        assert!(!r.at.borrow().iter().any(|x| x.0 == Pane::Vram));
        assert_eq!(r.at.borrow().len(), 12);
    }

    #[test]
    fn nothing_moves_when_not_editing() {
        let mut r = Rig::new();
        r.ed.on = false;
        let (a, b) = (r.rect(Pane::Network).center(), r.rect(Pane::GpuLoad).center());
        r.drag(a, b);
        assert!(r.l == Layout::default() && !r.ed.dirty);
    }
}
