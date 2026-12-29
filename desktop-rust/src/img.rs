//! Decoding pictures at the size they are shown, and the thumbnails on disk.
use crate::base::*;
use crate::fsx::{kind_of, stat, Kind};
use crate::rpa;
use fast_image_resize as fir;
use std::io::{BufReader, Read, Seek};
use std::path::{Path, PathBuf};
use std::fs::File;

/// RGBA, premultiplied where it is shown (`to_color`), plain otherwise.
pub struct Pic { pub w: usize, pub h: usize, pub px: Vec<u8> }

impl Pic {
    pub fn to_color(mut self) -> egui::ColorImage {
        for p in self.px.chunks_exact_mut(4) { if p[3] != 255 { let a = p[3] as u16; for c in &mut p[..3] { *c = (*c as u16 * a / 255) as u8 } } }
        // same bytes, seen as egui's colour type: no copy (Color32 is four u8, alignment is checked by bytemuck)
        let pixels = match bytemuck::allocation::try_cast_vec(self.px) { Ok(v) => v, Err((_, v)) => v.chunks_exact(4).map(|c| egui::Color32::from_rgba_premultiplied(c[0], c[1], c[2], c[3])).collect() };
        egui::ColorImage { size: [self.w, self.h], pixels }
    }
    /// Scaled to exactly w x h (averaging when smaller), from the part `crop` = (x, y, w, h).
    pub fn resized(&self, w: usize, h: usize, crop: Option<(f64, f64, f64, f64)>) -> Pic {
        let mut out = Pic { w: w.max(1), h: h.max(1), px: vec![0; w.max(1) * h.max(1) * 4] };
        let src = fir::images::ImageRef::new(self.w as u32, self.h as u32, &self.px, fir::PixelType::U8x4).unwrap();
        let mut dst = fir::images::Image::from_slice_u8(out.w as u32, out.h as u32, &mut out.px, fir::PixelType::U8x4).unwrap();
        let mut o = fir::ResizeOptions::new().resize_alg(fir::ResizeAlg::Convolution(fir::FilterType::Bilinear)).use_alpha(self.px.chunks_exact(4).any(|p| p[3] != 255));
        if let Some((x, y, cw, ch)) = crop { o = o.crop(x, y, cw, ch) }
        let _ = fir::Resizer::new().resize(&src, &mut dst, &o);
        out
    }
    /// The middle, filling w x h.
    pub fn cover(&self, w: usize, h: usize) -> Pic {
        let k = (w as f64 / self.w as f64).max(h as f64 / self.h as f64);
        let (cw, ch) = ((w as f64 / k).min(self.w as f64), (h as f64 / k).min(self.h as f64));
        self.resized(w, h, Some(((self.w as f64 - cw) / 2.0, (self.h as f64 - ch) / 2.0, cw, ch)))
    }
    pub fn fit(&self, w: usize, h: usize) -> Pic {
        let k = (w as f64 / self.w as f64).min(h as f64 / self.h as f64).min(1.0);
        self.resized((self.w as f64 * k).round() as usize, (self.h as f64 * k).round() as usize, None)
    }
    /// Cut to a circle with a soft edge.
    pub fn round(mut self) -> Pic {
        let (cx, cy, r) = (self.w as f32 / 2.0, self.h as f32 / 2.0, self.w.min(self.h) as f32 / 2.0);
        for y in 0..self.h { for x in 0..self.w {
            let d = ((x as f32 + 0.5 - cx).powi(2) + (y as f32 + 0.5 - cy).powi(2)).sqrt();
            self.px[(y * self.w + x) * 4 + 3] = ((r - d + 0.5).clamp(0.0, 1.0) * 255.0) as u8;
        } }
        self
    }
    /// EXIF orientation 1..8 applied.
    fn upright(self, o: u32) -> Pic {
        if !(2..=8).contains(&o) { return self }
        let (w, h) = (self.w, self.h);
        let (nw, nh) = if o >= 5 { (h, w) } else { (w, h) };
        let mut px = vec![0u8; self.px.len()];
        for y in 0..nh { for x in 0..nw {
            let (sx, sy) = match o { 2 => (w - 1 - x, y), 3 => (w - 1 - x, h - 1 - y), 4 => (x, h - 1 - y), 5 => (y, x), 6 => (y, h - 1 - x), 7 => (w - 1 - y, h - 1 - x), _ => (w - 1 - y, x) };
            let (d, s) = ((y * nw + x) * 4, (sy * w + sx) * 4);
            px[d..d + 4].copy_from_slice(&self.px[s..s + 4]);
        } }
        Pic { w: nw, h: nh, px }
    }
    pub fn jpeg(&self, quality: u8, over: [u8; 3]) -> Option<Vec<u8>> {
        let mut rgb = Vec::with_capacity(self.w * self.h * 3);
        for p in self.px.chunks_exact(4) { let a = p[3] as u32; for c in 0..3 { rgb.push(((p[c] as u32 * a + over[c] as u32 * (255 - a)) / 255) as u8) } }
        let mut out = vec![];
        jpeg_encoder::Encoder::new(&mut out, quality).encode(&rgb, self.w as u16, self.h as u16, jpeg_encoder::ColorType::Rgb).ok()?;
        Some(out)
    }
}

pub struct Exif(exif::Exif);
impl Exif {
    pub fn read(path: &str) -> Option<Exif> { let f = File::open(path).ok()?; exif::Reader::new().read_from_container(&mut BufReader::new(f)).ok().map(Exif) }
    fn num(&self, t: exif::Tag) -> Option<u32> { self.0.get_field(t, exif::In::PRIMARY)?.value.get_uint(0) }
    pub fn text(&self, t: exif::Tag) -> Option<String> {
        let f = self.0.get_field(t, exif::In::PRIMARY)?;
        let s = if let exif::Value::Ascii(v) = &f.value { String::from_utf8_lossy(v.first()?).trim().to_string() } else { f.display_value().to_string() };
        (!s.is_empty()).then_some(s)
    }
    pub fn real(&self, t: exif::Tag, i: usize) -> Option<f64> {
        match &self.0.get_field(t, exif::In::PRIMARY)?.value { exif::Value::Rational(v) => v.get(i).map(|r| r.to_f64()), exif::Value::SRational(v) => v.get(i).map(|r| r.to_f64()), _ => None }.filter(|v| v.is_finite())
    }
    pub fn int(&self, t: exif::Tag) -> Option<u32> { self.num(t) }
    pub fn orientation(&self) -> u32 { self.num(exif::Tag::Orientation).unwrap_or(1) }
    /// Date taken as local time, in ms.
    pub fn taken(&self) -> Option<i64> {
        let s = self.text(exif::Tag::DateTimeOriginal)?;
        let d = chrono::NaiveDateTime::parse_from_str(s.get(..19)?, "%Y:%m:%d %H:%M:%S").ok()?;
        d.and_local_timezone(chrono::Local).earliest().map(|t| t.timestamp_millis())
    }
}

fn is_jpeg(f: &mut File) -> bool { let mut b = [0; 3]; let r = f.read_exact(&mut b).is_ok() && b == [0xFF, 0xD8, 0xFF]; let _ = f.rewind(); r }

/// The picture's size as shown (rotation applied), without decoding it.
pub fn dimensions(path: &str) -> Option<(usize, usize, u32)> {
    if is_heic(path) { return heic(path, None).map(|p| (p.w, p.h, 1)) }
    let r = image::ImageReader::open(path).ok()?.with_guessed_format().ok()?;
    let (w, h) = r.into_dimensions().ok()?;
    let o = if matches!(ext(path).as_str(), "jpg" | "jpeg") { Exif::read(path).map(|e| e.orientation()).unwrap_or(1) } else { 1 };
    Some(if o >= 5 { (h as usize, w as usize, o) } else { (w as usize, h as usize, o) })
}

/// Decodes to about the size asked for: at least `min_short` on the shorter side (a cover) or `box_` (a fit), when the
/// original has it. JPEGs are decoded at 1/8, 1/4 or 1/2 directly, which needs a fraction of the memory.
fn decode_near(path: &str, need: impl Fn(usize, usize) -> f64) -> Option<Pic> {
    if is_heic(path) { return heic(path, Some(&need)) }
    let mut f = File::open(path).ok()?;
    if is_jpeg(&mut f) {
        let o = Exif::read(path).map(|e| e.orientation()).unwrap_or(1);
        if let Some(p) = jpeg(&f, &need, o) { return Some(p.upright(o)) }
        return other(path, &need).map(|p| p.upright(o));
    }
    other(path, &need)
}

fn jpeg(f: &File, need: &dyn Fn(usize, usize) -> f64, o: u32) -> Option<Pic> {
    let mut d = jpeg_decoder::Decoder::new(BufReader::new(f));
    d.set_max_decoding_buffer_size(1 << 30);
    d.read_info().ok()?;
    let i = d.info()?;
    let (w, h) = (i.width as usize, i.height as usize);
    let k = (if o >= 5 { need(h, w) } else { need(w, h) }).min(1.0);
    if k < 0.9 { d.scale(((w as f64 * k).ceil() as usize).clamp(1, 65535) as u16, ((h as f64 * k).ceil() as usize).clamp(1, 65535) as u16).ok()?; }
    let data = d.decode().ok()?;
    let i = d.info()?;
    let (w, h) = (i.width as usize, i.height as usize);
    use jpeg_decoder::PixelFormat::*;
    let mut px = Vec::with_capacity(w * h * 4);
    match i.pixel_format {
        RGB24 => for c in data.chunks_exact(3) { px.extend_from_slice(&[c[0], c[1], c[2], 255]) },
        L8 => for c in &data { px.extend_from_slice(&[*c, *c, *c, 255]) },
        L16 => for c in data.chunks_exact(2) { px.extend_from_slice(&[c[1], c[1], c[1], 255]) },
        CMYK32 => for c in data.chunks_exact(4) { let k = c[3] as u32; let m = |v: u8| (v as u32 * k / 255) as u8; px.extend_from_slice(&[m(c[0]), m(c[1]), m(c[2]), 255]) },
    }
    (px.len() == w * h * 4).then_some(Pic { w, h, px })
}

fn other(path: &str, need: &dyn Fn(usize, usize) -> f64) -> Option<Pic> {
    let mut r = image::ImageReader::open(path).ok()?.with_guessed_format().ok()?;
    let mut l = image::Limits::default();
    l.max_alloc = Some(1 << 30);
    r.limits(l);
    let i = r.decode().ok()?.into_rgba8();
    let p = Pic { w: i.width() as usize, h: i.height() as usize, px: i.into_raw() };
    let k = need(p.w, p.h);
    Some(if k < 0.7 { p.resized((p.w as f64 * k).ceil() as usize, (p.h as f64 * k).ceil() as usize, None) } else { p })
}

/// The shorter side at least `px`.
pub fn decode_cover(path: &str, px: usize) -> Option<Pic> { decode_near(path, |w, h| px as f64 / w.min(h) as f64) }
/// Fits inside w x h, never enlarged.
pub fn decode_fit(path: &str, w: usize, h: usize) -> Option<Pic> {
    let p = decode_near(path, |iw, ih| (w as f64 / iw as f64).min(h as f64 / ih as f64))?;
    Some(if p.w > w || p.h > h { p.fit(w, h) } else { p })
}

fn is_heic(p: &str) -> bool { matches!(ext(p).as_str(), "heic" | "heif") }
/// HEIC / HEIF through Windows' own decoder (needs Microsoft's free "HEIF Image Extensions", on most PCs already).
#[cfg(windows)]
fn heic(path: &str, need: Option<&dyn Fn(usize, usize) -> f64>) -> Option<Pic> {
    use windows::{core::*, Win32::{Foundation::GENERIC_READ, Graphics::Imaging::*, System::Com::*}};
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let f: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let d = f.CreateDecoderFromFilename(&HSTRING::from(path), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand).ok()?;
        let frame = d.GetFrame(0).ok()?;
        let (mut w, mut h) = (0, 0);
        frame.GetSize(&mut w, &mut h).ok()?;
        let Some(need) = need else { return Some(Pic { w: w as usize, h: h as usize, px: vec![] }) };
        let k = need(w as usize, h as usize).min(1.0);
        let (tw, th) = (((w as f64 * k).ceil() as u32).max(1), ((h as f64 * k).ceil() as u32).max(1));
        let s = f.CreateBitmapScaler().ok()?;
        s.Initialize(&frame, tw, th, WICBitmapInterpolationModeFant).ok()?;
        let c = f.CreateFormatConverter().ok()?;
        c.Initialize(&s, &GUID_WICPixelFormat32bppRGBA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom).ok()?;
        let mut px = vec![0u8; tw as usize * th as usize * 4];
        c.CopyPixels(std::ptr::null(), tw * 4, &mut px).ok()?;
        Some(Pic { w: tw as usize, h: th as usize, px })
    }
}
#[cfg(not(windows))]
fn heic(_: &str, _: Option<&dyn Fn(usize, usize) -> f64>) -> Option<Pic> { None }

// ---- thumbnails ------------------------------------------------------------------------------------------------------------

pub fn thumb_dir() -> PathBuf { cache_dir().join("thumbs") }
fn thumb_file(path: &str, bucket: usize) -> Option<PathBuf> {
    let (modified, len) = stat(path)?;
    let h = sha1_smol::Sha1::from(format!("{path}|{len}|{modified}")).digest().to_string();
    Some(thumb_dir().join(&h[..2]).join(format!("{}-{bucket}.jpg", &h[..24])))
}

/// A picture of the file whose shorter side is at least `px`: from the thumbnails on disk, else made and saved there.
pub fn thumbnail(path: &str, px: usize) -> Option<Pic> {
    if !rpa::ensure(path) { return None }
    if Path::new(path).starts_with(home().join("data")) { return decode_cover(path, px) }            // face covers are small already
    let bucket = if px <= 320 { 320 } else { 640 };
    let file = thumb_file(path, bucket)?;
    if let Some(p) = file.to_str().filter(|_| file.is_file()).and_then(|f| decode_cover(f, px)) { return Some(p) }
    let pic = if kind_of(path) == Kind::Video { crate::vlc::grab(path, bucket)? } else {
        let p = decode_cover(path, bucket)?;
        let short = p.w.min(p.h);
        if short > bucket * 5 / 4 { let k = bucket as f64 / short as f64; p.resized((p.w as f64 * k).round() as usize, (p.h as f64 * k).round() as usize, None) } else { p }
    };
    if pic.w < 65000 && pic.h < 65000 && let Some(j) = pic.jpeg(82, [0x1B, 0x20, 0x27]) {
        let _ = std::fs::create_dir_all(file.parent()?);
        let tmp = file.with_extension(format!("{}.tmp", THUMB_NO.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
        if std::fs::write(&tmp, j).is_ok() && std::fs::rename(&tmp, &file).is_err() { let _ = std::fs::remove_file(tmp); }
    }
    Some(pic)
}
static THUMB_NO: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

pub fn dir_bytes(d: &Path) -> u64 {
    std::fs::read_dir(d).map(|r| r.flatten().map(|e| e.metadata().map(|m| if m.is_dir() { dir_bytes(&e.path()) } else { m.len() }).unwrap_or(0)).sum()).unwrap_or(0)
}

// ---- animated GIF / WebP ------------------------------------------------------------------------------------------------------

/// Frames one at a time; the file is read again for each round, so a long animation never sits in memory.
pub struct Animation { path: String, frames: image::Frames<'static>, w: usize, h: usize }
impl Animation {
    fn frames(path: &str) -> Option<image::Frames<'static>> {
        use image::AnimationDecoder;
        let f = BufReader::new(File::open(path).ok()?);
        match ext(path).as_str() {
            "gif" => Some(image::codecs::gif::GifDecoder::new(f).ok()?.into_frames()),
            "webp" => { let d = image::codecs::webp::WebPDecoder::new(f).ok()?; d.has_animation().then(|| d.into_frames()) }
            _ => None,
        }
    }
    /// None for a still.
    pub fn open(path: &str, w: usize, h: usize) -> Option<Animation> {
        let mut two = Self::frames(path)?;
        two.next()?.ok()?; two.next()?.ok()?;
        Some(Animation { path: path.into(), frames: Self::frames(path)?, w, h })
    }
    pub fn next(&mut self) -> Option<(Pic, u64)> {
        let f = match self.frames.next() { Some(Ok(f)) => f, _ => { self.frames = Self::frames(&self.path)?; self.frames.next()?.ok()? } };
        let (n, d) = f.delay().numer_denom_ms();
        let ms = n as u64 / d.max(1) as u64;
        let i = f.into_buffer();
        let p = Pic { w: i.width() as usize, h: i.height() as usize, px: i.into_raw() };
        Some((if p.w > self.w || p.h > self.h { p.fit(self.w, self.h) } else { p }, if ms <= 10 { 100 } else { ms }))
    }
}

// ---- face crops ----------------------------------------------------------------------------------------------------------------

/// Where the eyes, nose and mouth corners go in a 112 px face crop.
const TEMPLATE: [f32; 10] = [38.2946, 51.6963, 73.5318, 51.5014, 56.0252, 71.7366, 41.5493, 92.3655, 70.7299, 92.2041];

/// crop pixel -> photo pixel: x' = a x - b y + tx, y' = b x + a y + ty
fn crop_to_photo(lm: &[f32], zoom: f32, size: f32) -> [f32; 4] {
    let dst: Vec<f64> = TEMPLATE.iter().map(|v| ((v - 56.0) * zoom + size / 2.0) as f64).collect();
    let src: Vec<f64> = lm.iter().map(|v| *v as f64).collect();
    let mean = |v: &[f64], o: usize| v.iter().skip(o).step_by(2).sum::<f64>() / 5.0;
    let (sx, sy, dx, dy) = (mean(&src, 0), mean(&src, 1), mean(&dst, 0), mean(&dst, 1));
    let (mut den, mut re, mut im) = (0.0, 0.0, 0.0);
    for i in 0..5 {
        let (ax, ay, bx, by) = (dst[2 * i] - dx, dst[2 * i + 1] - dy, src[2 * i] - sx, src[2 * i + 1] - sy);
        den += bx * bx + by * by; re += ax * bx + ay * by; im += ay * bx - ax * by;
    }
    if den < 1e-9 { return [1.0, 0.0, (sx - dx) as f32, (sy - dy) as f32] }
    let (a, b) = (re / den, im / den);                                       // photo -> crop, inverted below
    let (tx, ty) = (dx - (a * sx - b * sy), dy - (b * sx + a * sy));
    let d = a * a + b * b;
    let (ia, ib) = (a / d, -b / d);
    [ia as f32, ib as f32, -(ia * tx - ib * ty) as f32, -(ib * tx + ia * ty) as f32]
}

/// The face upright in a square; zooms in until the crop lies inside the photo, so its corners aren't black.
pub fn face_crop(p: &Pic, landmarks_norm: &[f32], size: usize) -> Pic {
    let lm: Vec<f32> = landmarks_norm.iter().enumerate().map(|(i, v)| v * if i % 2 == 0 { p.w } else { p.h } as f32).collect();
    let s = size as f32; let unit = s / 128.0;
    let mut m = [1.0, 0.0, 0.0, 0.0];
    for z in [0.72, 0.8, 0.88, 0.96, 1.05, 1.14] {
        m = crop_to_photo(&lm, z * unit, s);
        let ok = [(0.0, 0.0), (s, 0.0), (0.0, s), (s, s)].iter().all(|(x, y)| {
            let (px, py) = (m[0] * x - m[1] * y + m[2], m[1] * x + m[0] * y + m[3]);
            px >= -1.0 && py >= -1.0 && px <= p.w as f32 + 1.0 && py <= p.h as f32 + 1.0
        });
        if ok { break }
    }
    // averages over a grid when shrinking
    let step = (m[0] * m[0] + m[1] * m[1]).sqrt();
    let n = (step.ceil() as usize).clamp(1, 6);
    let mut out = Pic { w: size, h: size, px: vec![255; size * size * 4] };
    let at = |x: f32, y: f32, c: usize| -> f32 {
        let (x, y) = ((x - 0.5).clamp(0.0, p.w as f32 - 1.0), (y - 0.5).clamp(0.0, p.h as f32 - 1.0));
        let (x0, y0) = (x as usize, y as usize); let (x1, y1) = ((x0 + 1).min(p.w - 1), (y0 + 1).min(p.h - 1));
        let (fx, fy) = (x - x0 as f32, y - y0 as f32);
        let v = |x: usize, y: usize| p.px[(y * p.w + x) * 4 + c] as f32;
        (v(x0, y0) * (1.0 - fx) + v(x1, y0) * fx) * (1.0 - fy) + (v(x0, y1) * (1.0 - fx) + v(x1, y1) * fx) * fy
    };
    for y in 0..size { for x in 0..size {
        let mut acc = [0f32; 3];
        for j in 0..n { for i in 0..n {
            let (u, v) = (x as f32 + (i as f32 + 0.5) / n as f32, y as f32 + (j as f32 + 0.5) / n as f32);
            let (px, py) = (m[0] * u - m[1] * v + m[2], m[1] * u + m[0] * v + m[3]);
            for c in 0..3 { acc[c] += at(px, py, c) }
        } }
        for c in 0..3 { out.px[(y * size + x) * 4 + c] = (acc[c] / (n * n) as f32).round() as u8 }
    } }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn orientation() {
        // 2x1: red, green. 6 = shown rotated 90 degrees clockwise: red on top
        let p = Pic { w: 2, h: 1, px: vec![255, 0, 0, 255, 0, 255, 0, 255] }.upright(6);
        assert_eq!((p.w, p.h, p.px[0], p.px[5]), (1, 2, 255, 255));
    }
    #[test] fn crop_maps_landmarks() {
        let lm: Vec<f32> = TEMPLATE.iter().map(|v| v * 3.0 + 10.0).collect();
        let m = crop_to_photo(&lm, 1.0, 112.0);
        assert!((m[0] - 3.0).abs() < 1e-3 && m[1].abs() < 1e-3 && (m[2] - 10.0).abs() < 0.01, "{m:?}");
    }
}
