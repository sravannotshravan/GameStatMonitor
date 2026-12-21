//! Draws the overlays into plain RGBA images for the video export, using the same egui drawing
//! code as the on-screen overlays. egui runs without a window here; its triangles are filled in
//! software, so this needs no GPU and works in the background export process.

use std::collections::HashMap;

use eframe::egui::{self, pos2, vec2, Color32, Pos2, Rect, Vec2};
use eframe::egui::epaint::{ClippedPrimitive, Primitive, Vertex};

struct Tex {
    w: usize,
    h: usize,
    px: Vec<Color32>,
}

pub struct Renderer {
    ctx: egui::Context,
    textures: HashMap<egui::TextureId, Tex>,
}

impl Default for Renderer {
    fn default() -> Self {
        Self::new()
    }
}

impl Renderer {
    pub fn new() -> Self {
        let ctx = egui::Context::default();
        ctx.set_visuals(egui::Visuals::dark());
        Renderer { ctx, textures: HashMap::new() }
    }

    fn run(&mut self, w: usize, h: usize, ppp: f32, draw: &mut dyn FnMut(&mut egui::Ui) -> Vec2) -> (Vec<ClippedPrimitive>, Vec2) {
        let mut input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(w as f32 / ppp, h as f32 / ppp))),
            ..Default::default()
        };
        input.viewports.entry(input.viewport_id).or_default().native_pixels_per_point = Some(ppp);
        let mut size = Vec2::ZERO;
        let out = self.ctx.run_ui(input, |ui| {
            egui::CentralPanel::default().frame(egui::Frame::NONE).show(ui, |ui| {
                size = draw(ui);
            });
        });
        for (&id, deltas) in &out.textures_delta.set {
            for delta in deltas.iter() {
                let egui::ImageData::Color(img) = &delta.image;
                let (iw, ih) = (img.resolution()[0], img.resolution()[1]);
                let px = img.pixels();
                match delta.pos {
                    None => {
                        self.textures.insert(id, Tex { w: iw, h: ih, px: px.to_vec() });
                    }
                    Some([x0, y0]) => {
                        if let Some(t) = self.textures.get_mut(&id) {
                            for y in 0..ih {
                                for x in 0..iw {
                                    if x0 + x < t.w && y0 + y < t.h {
                                        t.px[(y0 + y) * t.w + x0 + x] = px[y * iw + x];
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        for id in out.textures_delta.free.iter() {
            self.textures.remove(&id);
        }
        (self.ctx.tessellate(out.shapes, out.pixels_per_point), size)
    }

    /// Content size in points for `draw`, without drawing anything.
    pub fn measure(&mut self, draw: &mut dyn FnMut(&mut egui::Ui) -> Vec2) -> Vec2 {
        self.run(4096, 4096, 1.0, draw).1
    }

    /// Draw onto a transparent `w`×`h` pixel canvas at `ppp` pixels per point. `draw` paints at
    /// the canvas origin and returns its size in points; the result is placed inside the canvas
    /// by `frac` (0,0 = top left, 1,1 = bottom right). Returns premultiplied RGBA bytes.
    pub fn render(&mut self, w: usize, h: usize, ppp: f32, frac: (f32, f32), draw: &mut dyn FnMut(&mut egui::Ui) -> Vec2) -> Vec<u8> {
        let (prims, size) = self.run(w, h, ppp, draw);
        let off = vec2(((w as f32 - size.x * ppp) * frac.0).max(0.0).round(), ((h as f32 - size.y * ppp) * frac.1).max(0.0).round());
        let mut canvas = vec![[0f32; 4]; w * h];
        for p in &prims {
            let Primitive::Mesh(mesh) = &p.primitive else { continue };
            let clip = Rect::from_min_max(
                (p.clip_rect.min.to_vec2() * ppp + off).to_pos2(),
                (p.clip_rect.max.to_vec2() * ppp + off).to_pos2(),
            )
            .intersect(Rect::from_min_size(Pos2::ZERO, vec2(w as f32, h as f32)));
            let tex = self.textures.get(&mesh.texture_id);
            for tri in mesh.indices.chunks_exact(3) {
                let v = [&mesh.vertices[tri[0] as usize], &mesh.vertices[tri[1] as usize], &mesh.vertices[tri[2] as usize]];
                raster(&mut canvas, w, clip, off, v, tex);
            }
        }
        let mut out = Vec::with_capacity(w * h * 4);
        for c in canvas {
            out.extend(c.iter().map(|v| (v * 255.0).round().clamp(0.0, 255.0) as u8));
        }
        out
    }
}

fn edge(a: Pos2, b: Pos2, p: Pos2) -> f32 {
    (b.x - a.x) * (p.y - a.y) - (b.y - a.y) * (p.x - a.x)
}

fn sample(t: &Tex, u: f32, v: f32) -> [f32; 4] {
    // Bilinear, like the GPU's linear filter.
    let x = (u * t.w as f32 - 0.5).clamp(0.0, (t.w - 1) as f32);
    let y = (v * t.h as f32 - 0.5).clamp(0.0, (t.h - 1) as f32);
    let (x0, y0) = (x.floor() as usize, y.floor() as usize);
    let (x1, y1) = ((x0 + 1).min(t.w - 1), (y0 + 1).min(t.h - 1));
    let (fx, fy) = (x - x0 as f32, y - y0 as f32);
    let px = |x: usize, y: usize| {
        let c = t.px[y * t.w + x];
        [c.r() as f32, c.g() as f32, c.b() as f32, c.a() as f32]
    };
    let (a, b, c, d) = (px(x0, y0), px(x1, y0), px(x0, y1), px(x1, y1));
    let mut o = [0.0; 4];
    for i in 0..4 {
        o[i] = (a[i] * (1.0 - fx) + b[i] * fx) * (1.0 - fy) + (c[i] * (1.0 - fx) + d[i] * fx) * fy;
        o[i] /= 255.0;
    }
    o
}

fn raster(canvas: &mut [[f32; 4]], w: usize, clip: Rect, off: Vec2, v: [&Vertex; 3], tex: Option<&Tex>) {
    let p = [v[0].pos + off, v[1].pos + off, v[2].pos + off];
    let area = edge(p[0], p[1], p[2]);
    if area.abs() < 1e-6 {
        return;
    }
    let minx = p.iter().map(|q| q.x).fold(f32::MAX, f32::min).max(clip.min.x).floor() as i32;
    let maxx = p.iter().map(|q| q.x).fold(f32::MIN, f32::max).min(clip.max.x).ceil() as i32;
    let miny = p.iter().map(|q| q.y).fold(f32::MAX, f32::min).max(clip.min.y).floor() as i32;
    let maxy = p.iter().map(|q| q.y).fold(f32::MIN, f32::max).min(clip.max.y).ceil() as i32;
    let col = |c: Color32| [c.r() as f32 / 255.0, c.g() as f32 / 255.0, c.b() as f32 / 255.0, c.a() as f32 / 255.0];
    let c = [col(v[0].color), col(v[1].color), col(v[2].color)];
    for y in miny.max(0)..maxy {
        for x in minx.max(0)..maxx {
            let q = pos2(x as f32 + 0.5, y as f32 + 0.5);
            let w0 = edge(p[1], p[2], q) / area;
            let w1 = edge(p[2], p[0], q) / area;
            let w2 = 1.0 - w0 - w1;
            if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 {
                continue;
            }
            let mut src = [0.0; 4];
            for i in 0..4 {
                src[i] = c[0][i] * w0 + c[1][i] * w1 + c[2][i] * w2;
            }
            if let Some(t) = tex {
                let u = v[0].uv.x * w0 + v[1].uv.x * w1 + v[2].uv.x * w2;
                let vv = v[0].uv.y * w0 + v[1].uv.y * w1 + v[2].uv.y * w2;
                let s = sample(t, u, vv);
                for i in 0..4 {
                    src[i] *= s[i];
                }
            }
            if src[3] <= 0.0 && src[0] <= 0.0 && src[1] <= 0.0 && src[2] <= 0.0 {
                continue;
            }
            // Premultiplied "over", as egui's own renderer blends.
            let d = &mut canvas[y as usize * w + x as usize];
            let k = 1.0 - src[3];
            for i in 0..4 {
                d[i] = src[i] + d[i] * k;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::overlay::{self, Stats};
    use crate::settings::Settings;

    #[test]
    fn stats_overlay_renders_text() {
        let mut r = Renderer::new();
        let s = Settings::default();
        let st = Stats { fps: Some(144.0), low1: Some(98.0), low01: Some(70.0), gpu_ok: true, gpu_load: 64.0, gpu_temp: 71.0, ..Default::default() };
        let size = r.measure(&mut |ui| overlay::draw_stats(ui, &s, &st));
        assert!(size.x > 100.0 && size.y > 10.0, "{size:?}");
        let (w, h) = ((size.x + 8.0) as usize, (size.y + 8.0) as usize);
        let px = r.render(w, h, 1.0, (0.0, 0.0), &mut |ui| overlay::draw_stats(ui, &s, &st));
        assert_eq!(px.len(), w * h * 4);
        // Background plus text: many covered pixels, and some bright (text) ones.
        let covered = px.chunks(4).filter(|p| p[3] > 0).count();
        let bright = px.chunks(4).filter(|p| p[0].max(p[1]).max(p[2]) > 150).count();
        assert!(covered > w * h / 2, "covered {covered} of {}", w * h);
        assert!(bright > 50, "bright {bright}");
        // Premultiplied: no channel above alpha.
        assert!(px.chunks(4).all(|p| p[0] <= p[3] && p[1] <= p[3] && p[2] <= p[3]));
    }
}
