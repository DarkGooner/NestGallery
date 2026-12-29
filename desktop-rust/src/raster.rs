//! Draws egui's triangles on the processor, straight into the window's own buffer. No OpenGL / Direct3D driver is
//! loaded, which alone would cost more memory than the rest of the program. Pixels are 0xAARRGGBB, premultiplied.
use egui::{epaint::{ImageData, Primitive, Vertex}, ClippedPrimitive, Color32, TextureId, TexturesDelta};
use std::collections::HashMap;

/// A picture to draw.
pub struct Tex { pub w: usize, pub h: usize, pub px: Vec<u32>, pub opaque: bool }
impl Tex {
    pub fn new(p: crate::img::Pic) -> Tex {
        let mut opaque = true;
        // rewritten in place: the picture's bytes become the texture's
        let mut b = p.px;
        for c in b.chunks_exact_mut(4) {
            let a = c[3] as u32;
            if a != 255 { opaque = false; for v in &mut c[..3] { *v = (*v as u32 * a / 255) as u8 } }
            c.swap(0, 2);
        }
        let px = bytemuck::allocation::try_cast_vec(b).unwrap_or_else(|(_, v)| v.chunks_exact(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect());
        Tex { w: p.w, h: p.h, px, opaque }
    }
    pub fn bytes(&self) -> usize { self.px.capacity() * 4 }
}

enum Src<'a> { Alpha(&'a [u8]), Color(&'a [u32], bool) }
struct Look<'a> { w: usize, h: usize, src: Src<'a> }

#[derive(Default)]
pub struct Raster { fonts: HashMap<TextureId, (usize, usize, Vec<u8>)> }

#[inline(always)] fn argb(c: Color32) -> u32 { let [r, g, b, a] = c.to_array(); u32::from_le_bytes([b, g, r, a]) }
/// Every channel times a / 255.
#[inline(always)] fn scale(c: u32, a: u32) -> u32 {
    let a = a + (a >> 7);                                                      // 0..=256
    (((c & 0xFF00FF) * a >> 8) & 0xFF00FF) | (((c >> 8) & 0xFF00FF) * a & 0xFF00FF00)
}
/// Source over destination; a channel stops at 255 instead of spilling into the next one.
#[inline(always)] fn over(d: &mut u32, s: u32) {
    let k = scale(*d, 255 - (s >> 24));
    let sum = |a: u32, b: u32| { let t = (a & 0xFF00FF) + (b & 0xFF00FF); let o = t & 0x1000100; (t | (o - (o >> 8))) & 0xFF00FF };
    *d = sum(s, k) | (sum(s >> 8, k >> 8) << 8);
}
#[inline(always)] fn mul(s: u32, c: u32) -> u32 {
    let (s, c) = (s.to_le_bytes(), c.to_le_bytes());
    let m = |i: usize| ((s[i] as u32 * c[i] as u32 + 127) / 255) as u8;
    u32::from_le_bytes([m(0), m(1), m(2), m(3)])
}
#[inline(always)] fn mix(a: u32, b: u32, f: u32) -> u32 {
    let g = 256 - f;
    ((((a & 0xFF00FF) * g + (b & 0xFF00FF) * f) >> 8) & 0xFF00FF) | ((((a >> 8) & 0xFF00FF) * g + ((b >> 8) & 0xFF00FF) * f) & 0xFF00FF00)
}

impl Raster {
    pub fn textures(&mut self, d: &TexturesDelta) {
        for (id, t) in &d.set {
            // only the letters: pictures have their own cache (see tex.rs)
            let ImageData::Font(f) = &t.image else { continue };
            let (w, h) = (f.size[0], f.size[1]);
            let a = f.srgba_pixels(None).map(|c| c.a());
            match t.pos {
                None => { self.fonts.insert(*id, (w, h, a.collect())); }
                Some([x, y]) => if let Some(b) = self.fonts.get_mut(id) { for (i, v) in a.enumerate() { b.2[(y + i / w) * b.0 + x + i % w] = v } }
            }
        }
        for id in &d.free { self.fonts.remove(id); }
    }

    /// Draws the whole window, in bands on several threads.
    pub fn paint(&self, prims: &[ClippedPrimitive], ppp: f32, buf: &mut [u32], w: usize, h: usize, clear: u32) {
        let bands = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1).clamp(1, 6);
        let rows = h.div_ceil(bands);
        let used: std::collections::HashSet<u64> = prims.iter().filter_map(|p| match &p.primitive { Primitive::Mesh(m) => match m.texture_id { TextureId::User(i) => Some(i), _ => None }, _ => None }).collect();
        crate::tex::with(&used, |own| {
            std::thread::scope(|sc| for (i, band) in buf.chunks_mut(w * rows).enumerate() {
                let mut go = move || {
                    let b = Band { px: band, w, y0: (i * rows) as i32, y1: ((i + 1) * rows).min(h) as i32 };
                    self.band(prims, ppp, b, clear, own)
                };
                if i + 1 < bands { let _ = std::thread::Builder::new().stack_size(256 << 10).spawn_scoped(sc, go); } else { go() }
            });
        });
    }

    fn band(&self, prims: &[ClippedPrimitive], ppp: f32, mut b: Band, clear: u32, own: &HashMap<u64, crate::tex::View>) {
        b.px.fill(clear);
        for p in prims {
            let Primitive::Mesh(m) = &p.primitive else { continue };
            let c = p.clip_rect;
            let clip = [(c.min.x * ppp).round().max(0.0) as i32, ((c.min.y * ppp).round() as i32).max(b.y0), ((c.max.x * ppp).round() as i32).min(b.w as i32), ((c.max.y * ppp).round() as i32).min(b.y1)];
            if clip[0] >= clip[2] || clip[1] >= clip[3] { continue }
            let look = match m.texture_id {
                TextureId::User(i) => own.get(&i).map(|v| Look { w: v.w, h: v.h, src: Src::Color(v.px, v.opaque) }),
                id => self.fonts.get(&id).map(|f| Look { w: f.0, h: f.1, src: Src::Alpha(&f.2) }),
            };
            let Some(look) = look else { continue };
            for t in m.indices.chunks_exact(3) {
                let v = [&m.vertices[t[0] as usize], &m.vertices[t[1] as usize], &m.vertices[t[2] as usize]];
                b.triangle(v, ppp, &clip, &look);
            }
        }
    }
}

/// Some rows of the window; bands are drawn at the same time.
struct Band<'a> { px: &'a mut [u32], w: usize, y0: i32, y1: i32 }

impl Band<'_> {
    fn triangle(&mut self, v: [&Vertex; 3], ppp: f32, clip: &[i32; 4], t: &Look) {
        let p = v.map(|v| (v.pos.x * ppp, v.pos.y * ppp));
        let lo = p[0].1.min(p[1].1).min(p[2].1); let hi = p[0].1.max(p[1].1).max(p[2].1);
        // a pixel belongs to the triangle its centre is in, so neighbouring triangles never share or miss one
        let (y0, y1) = (((lo - 0.5).ceil() as i32).max(clip[1]), ((hi - 0.5).ceil() as i32).min(clip[3]));
        if y0 >= y1 { return }
        let area = (p[1].0 - p[0].0) * (p[2].1 - p[0].1) - (p[2].0 - p[0].0) * (p[1].1 - p[0].1);
        if area.abs() < 1e-6 { return }
        // d value / dx and / dy of anything that changes evenly over the triangle
        let grad = |a: [f32; 3]| {
            let (d1, d2) = (a[1] - a[0], a[2] - a[0]);
            ((d1 * (p[2].1 - p[0].1) - d2 * (p[1].1 - p[0].1)) / area, (d2 * (p[1].0 - p[0].0) - d1 * (p[2].0 - p[0].0)) / area)
        };
        let flat = v[0].color == v[1].color && v[1].color == v[2].color;
        let plain = v[0].uv == v[1].uv && v[1].uv == v[2].uv;
        if flat && v[0].color.a() == 0 && v[0].color == Color32::TRANSPARENT { return }
        let color = argb(v[0].color);
        let cg = if flat { [(0.0, 0.0); 4] } else { std::array::from_fn(|i| grad(v.map(|v| v.color.to_array()[i] as f32))) };
        let (tw, th) = (t.w as f32, t.h as f32);
        let (ug, vg) = if plain { ((0.0, 0.0), (0.0, 0.0)) } else { (grad(v.map(|v| v.uv.x * tw)), grad(v.map(|v| v.uv.y * th))) };
        for y in y0..y1 {
            let cy = y as f32 + 0.5;
            let (mut l, mut r) = (f32::MAX, f32::MIN);
            for (a, b) in [(0, 1), (1, 2), (2, 0)] {
                let (a, b) = if (p[a].1, p[a].0) <= (p[b].1, p[b].0) { (p[a], p[b]) } else { (p[b], p[a]) };       // same maths for both triangles of an edge
                if a.1 <= cy && cy < b.1 { let x = a.0 + (cy - a.1) * (b.0 - a.0) / (b.1 - a.1); l = l.min(x); r = r.max(x) }
            }
            let (x0, x1) = (((l - 0.5).ceil() as i32).max(clip[0]), ((r - 0.5).ceil() as i32).min(clip[2]));
            if x0 >= x1 { continue }
            let at = (y - self.y0) as usize * self.w;
            let row = &mut self.px[at + x0 as usize..at + x1 as usize];
            let (dx, dy) = (x0 as f32 + 0.5 - p[0].0, cy - p[0].1);
            if plain {
                if flat { if color >> 24 == 255 { row.fill(color) } else { for d in row { over(d, color) } } continue }
                let mut c: [f32; 4] = std::array::from_fn(|i| v[0].color.to_array()[i] as f32 + cg[i].0 * dx + cg[i].1 * dy);
                for d in row {
                    let q = |i: usize| (c[i] + 0.5) as u8;                       // `as` clamps to 0..=255
                    over(d, u32::from_le_bytes([q(2), q(1), q(0), q(3)]));
                    for i in 0..4 { c[i] += cg[i].0 }
                }
                continue;
            }
            let (u, w) = (v[0].uv.x * tw + ug.0 * dx + ug.1 * dy - 0.5, v[0].uv.y * th + vg.0 * dx + vg.1 * dy - 0.5);
            let exact = flat && (ug.0 - 1.0).abs() < 1e-3 && vg.0.abs() < 1e-4 && ug.1.abs() < 1e-3 && (vg.1 - 1.0).abs() < 1e-3 && (u - u.round()).abs() < 0.08 && (w - w.round()).abs() < 0.08;
            match &t.src {
                Src::Alpha(a) => {
                    let sy = (w.round() as i32).clamp(0, t.h as i32 - 1) as usize * t.w;
                    let mut u = u;
                    for d in row {
                        let s = if exact { a[sy + (u.round() as i32).clamp(0, t.w as i32 - 1) as usize] as u32 } else {
                            let x = (u.round() as i32).clamp(0, t.w as i32 - 1) as usize; a[sy + x] as u32
                        };
                        if s > 0 { over(d, if s == 255 { color } else { scale(color, s) }) }
                        u += ug.0;
                    }
                }
                Src::Color(s, opaque) => {
                    let white = flat && color == u32::MAX;
                    let mut e: [f32; 4] = std::array::from_fn(|i| v[0].color.to_array()[i] as f32 + cg[i].0 * dx + cg[i].1 * dy);
                    if exact {
                        let sy = (w.round() as i32).clamp(0, t.h as i32 - 1) as usize * t.w;
                        let sx = (u.round() as i32).max(0) as usize;
                        let n = row.len().min(t.w.saturating_sub(sx));
                        let from = &s[sy + sx..sy + sx + n];
                        if *opaque && white { row[..n].copy_from_slice(from) } else { for (d, c) in row.iter_mut().zip(from) { over(d, if white { *c } else { mul(*c | if *opaque { 0xFF << 24 } else { 0 }, color) }) } }
                        continue;
                    }
                    // between four pixels, in 1/65536 steps
                    let one = 65536.0;
                    let (mut fu, mut fv, su, sv) = ((u * one) as i64, (w * one) as i64, (ug.0 * one) as i64, (vg.0 * one) as i64);
                    let (mw, mh) = (t.w as i64 - 1, t.h as i64 - 1);
                    for d in row {
                        let (x, y) = (fu >> 16, fv >> 16);
                        let (x0, x1, y0, y1) = (x.clamp(0, mw) as usize, (x + 1).clamp(0, mw) as usize, y.clamp(0, mh) as usize * t.w, (y + 1).clamp(0, mh) as usize * t.w);
                        let (fx, fy) = ((fu >> 8 & 255) as u32, (fv >> 8 & 255) as u32);
                        let mut c = mix(mix(s[y0 + x0], s[y0 + x1], fx), mix(s[y1 + x0], s[y1 + x1], fx), fy);
                        if *opaque { c |= 0xFF << 24 }
                        if !flat { let q = |i: usize| (e[i] + 0.5) as u8; c = mul(c, u32::from_le_bytes([q(2), q(1), q(0), q(3)])); for i in 0..4 { e[i] += cg[i].0 } } else if !white { c = mul(c, color) }
                        over(d, c);
                        fu += su; fv += sv;
                    }
                }
            }
        }
    }
}
