//! The pictures of the HF bar and the IF display: a mean spectrum over a waterfall, drawn
//! 1:1 on the physical pixels of the screen (the strongest bin under each pixel), so no
//! line is lost and nothing aliases. From DecSIG (same author).

use eframe::egui::{Color32, ColorImage, Context, FontId, Painter, Pos2, Rect, TextureHandle, TextureOptions, Ui, pos2, vec2};
use std::collections::VecDeque;

pub const WELL: Color32 = Color32::from_rgb(16, 20, 24);
const AXIS: Color32 = Color32::from_rgb(44, 52, 60);
const TRACE: Color32 = Color32::from_rgb(111, 182, 255);
const FILL: Color32 = Color32::from_rgb(31, 59, 87);
pub const HEAD: Color32 = Color32::from_rgb(255, 176, 40);
pub const GOOD: Color32 = Color32::from_rgb(110, 220, 110);
pub const BAD: Color32 = Color32::from_rgb(230, 110, 110);
pub const DIM: Color32 = Color32::from_gray(154);

pub fn font(size: f32) -> FontId {
    FontId::monospace(size)
}

/// The name of a picture, at its top left.
pub fn title(p: &Painter, rect: Rect, text: &str) {
    let g = p.layout_no_wrap(text.into(), font(11.0), HEAD);
    let at = rect.min + vec2(4.0, 2.0);
    p.rect_filled(Rect::from_min_size(at, g.size()).expand2(vec2(3.0, 0.0)), 0.0, WELL);
    p.galley(at, g, HEAD);
}

/// A spectrum over its waterfall.
pub struct Strip {
    /// Rows that are not drawn yet.
    rows: Vec<Vec<f32>>,
    mean: Vec<f32>,
    waterfall: Waterfall,
    trace: Picture,
}

impl Strip {
    pub fn new() -> Self {
        Self { rows: vec![], mean: vec![], waterfall: Waterfall::new(), trace: Picture::default() }
    }

    /// Bins in a row.
    pub fn bins(&self) -> usize {
        self.mean.len()
    }

    pub fn push(&mut self, rows: &mut Vec<Vec<f32>>) {
        self.rows.append(rows);
    }

    /// The rows move up by this part of their width: the old rows keep their frequencies.
    pub fn moved(&mut self, part: f64) {
        self.rows.clear();
        if part.abs() >= 1.0 || self.mean.is_empty() {
            *self = Self::new();
            return;
        }
        let bins = (part * self.mean.len() as f64).round() as i64;
        shift(&mut self.mean, bins);
        self.waterfall.shift(bins);
    }

    /// Draw `part` (0 to 1) of the width; `gain` is the weight of a new row in the mean.
    pub fn draw(&mut self, ui: &Ui, rect: Rect, part: (f64, f64), gain: f32) {
        let (top, low) = rect.split_top_bottom_at_y((rect.top() + rect.height() * 0.42).round());
        for r in &self.rows {
            if self.mean.len() == r.len() {
                self.mean.iter_mut().zip(r).for_each(|(m, v)| *m += (v - *m) * gain);
            } else {
                self.mean.clone_from(r);
            }
        }
        let rows = std::mem::take(&mut self.rows);
        self.waterfall.show(ui, low, part, rows);
        self.spectrum(ui, top, part);
    }

    /// The mean spectrum over the waterfall, one column for each pixel.
    fn spectrum(&mut self, ui: &Ui, rect: Rect, part: (f64, f64)) {
        let (rect, [w, h]) = snap(ui.ctx(), rect);
        let mut img = ColorImage::filled([w, h], WELL);
        for y in [h / 3, h * 2 / 3] {
            img.pixels[y * w..(y + 1) * w].fill(AXIS);
        }
        let v = Waterfall::columns(&self.mean, part, w);
        let (lo, hi) = self.waterfall.range;
        let y = |p: f32| {
            let t = (10.0 * p.max(1e-20).log10() - lo) / (hi - lo).max(1.0);
            ((1.0 - t.clamp(0.0, 1.0)) * (h - 1) as f32) as usize
        };
        let mut last = v.first().map_or(0, |v| y(*v));
        for (x, p) in v.iter().enumerate() {
            let top = y(*p);
            for k in top..h {
                img.pixels[k * w + x] = FILL;
            }
            for k in top.min(last)..=top.max(last) {
                img.pixels[k * w + x] = TRACE;
            }
            last = top;
        }
        self.trace.show(ui, rect, img);
    }
}

/// A rectangle on whole physical pixels, and its size in pixels.
pub fn snap(ctx: &Context, r: Rect) -> (Rect, [usize; 2]) {
    let k = ctx.pixels_per_point();
    let a = pos2((r.min.x * k).ceil() / k, (r.min.y * k).ceil() / k);
    let w = ((r.max.x - a.x) * k).floor().max(1.0);
    let h = ((r.max.y - a.y) * k).floor().max(1.0);
    (Rect::from_min_size(a, vec2(w / k, h / k)), [w as usize, h as usize])
}

/// A texture that follows its size.
#[derive(Default)]
pub struct Picture(Option<TextureHandle>);

impl Picture {
    pub fn show(&mut self, ui: &Ui, rect: Rect, image: ColorImage) {
        self.set(ui, image);
        self.draw(ui, rect);
    }

    pub fn set(&mut self, ui: &Ui, image: ColorImage) {
        match &mut self.0 {
            Some(t) => t.set(image, TextureOptions::NEAREST),
            None => self.0 = Some(ui.ctx().load_texture("picture", image, TextureOptions::NEAREST)),
        }
    }

    pub fn draw(&self, ui: &Ui, rect: Rect) {
        let uv = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
        if let Some(t) = &self.0 {
            ui.painter().image(t.id(), rect, uv, Color32::WHITE);
        }
    }
}

/// Move the values `bins` places down. The places with no value become 0.
pub fn shift(row: &mut [f32], bins: i64) {
    let n = row.len();
    let k = (bins.unsigned_abs() as usize).min(n);
    if bins >= 0 {
        row.copy_within(k.., 0);
        row[n - k..].fill(0.0);
    } else {
        row.copy_within(..n - k, k);
        row[..k].fill(0.0);
    }
}

/// The waterfall keeps the last rows at full resolution, and one ring texture.
pub struct Waterfall {
    rows: VecDeque<Vec<f32>>,
    texture: Option<TextureHandle>,
    size: [usize; 2],
    span: (f64, f64),
    /// The ring line of the newest row.
    head: usize,
    palette: Vec<Color32>,
    /// dB at the two ends of the colours.
    pub range: (f32, f32),
}

const KEEP: usize = 1400;

impl Waterfall {
    pub fn new() -> Self {
        Self {
            rows: VecDeque::new(),
            texture: None,
            size: [0, 0],
            span: (0.0, 1.0),
            head: 0,
            palette: crate::waterfall::palette(),
            range: (-60.0, 0.0),
        }
    }

    /// The band of the rows moved up by `bins`: the old rows keep their frequencies.
    pub fn shift(&mut self, bins: i64) {
        self.rows.iter_mut().for_each(|r| shift(r, bins));
        self.texture = None;
    }

    /// The strongest bin under each pixel, or a mix of two bins when a bin is wider than a pixel.
    pub fn columns(row: &[f32], (a, b): (f64, f64), w: usize) -> Vec<f32> {
        let n = row.len() as f64;
        if row.len() < 2 {
            return vec![0.0; w];
        }
        let step = (b - a) * n / w as f64;
        (0..w)
            .map(|i| {
                let f = a * n + i as f64 * step;
                if step >= 1.0 {
                    let (s, e) = (f.max(0.0) as usize, ((f + step).ceil().max(0.0) as usize).min(row.len()));
                    row.get(s..e).map_or(0.0, |v| v.iter().copied().fold(0.0, f32::max))
                } else {
                    if f < 0.0 || f >= n {
                        return 0.0;
                    }
                    let c = (f + step / 2.0 - 0.5).clamp(0.0, n - 1.001);
                    let (k, u) = (c as usize, c.fract() as f32);
                    row[k] * (1.0 - u) + row[k + 1] * u
                }
            })
            .collect()
    }

    /// One line of pixels.
    fn line(&self, row: &[f32], w: usize) -> Vec<Color32> {
        let (lo, hi) = self.range;
        Self::columns(row, self.span, w)
            .into_iter()
            .map(|p| {
                let v = (10.0 * p.max(1e-20).log10() - lo) / (hi - lo).max(1.0);
                self.palette[(v.clamp(0.0, 1.0) * 255.0) as usize]
            })
            .collect()
    }

    fn level(&mut self, row: &[f32]) {
        // The colours follow the noise and the peaks slowly.
        let n = row.len() as f64;
        let (a, b) = ((self.span.0 * n) as usize, ((self.span.1 * n) as usize).min(row.len()));
        let Some(v) = row.get(a..b).filter(|v| v.len() > 8) else { return };
        let mut v = v.to_vec();
        let k = v.len() * 3 / 10;
        let low = *v.select_nth_unstable_by(k, |a, b| a.total_cmp(b)).1;
        let top = v.iter().copied().fold(0.0, f32::max);
        let db = |v: f32| 10.0 * v.max(1e-12).log10();
        let (lo, hi) = (db(low).max(db(top) - 80.0) - 4.0, (db(top) + 2.0).max(db(low) + 25.0));
        let g = if self.rows.len() < 10 { 0.5 } else { 0.02 };
        self.range.0 += (lo - self.range.0) * g;
        self.range.1 += (hi - self.range.1) * g;
    }

    /// `span` = the part of the spectrum on show, 0 to 1.
    pub fn show(&mut self, ui: &Ui, rect: Rect, span: (f64, f64), new: Vec<Vec<f32>>) {
        let (rect, size) = snap(ui.ctx(), rect);
        let [w, h] = size;
        let again = self.size != size || self.span != span || self.texture.is_none();
        (self.size, self.span) = (size, span);
        for row in new {
            self.level(&row);
            if !again {
                self.head = (self.head + h - 1) % h;
                let img = ColorImage::new([w, 1], self.line(&row, w));
                self.texture.as_mut().unwrap().set_partial([0, self.head], img, TextureOptions::NEAREST);
            }
            self.rows.push_front(row);
            self.rows.truncate(KEEP.max(h));
        }
        if again {
            let mut px = Vec::with_capacity(w * h);
            for y in 0..h {
                match self.rows.get(y) {
                    Some(r) => px.extend(self.line(r, w)),
                    None => px.extend(std::iter::repeat_n(self.palette[0], w)),
                }
            }
            self.head = 0;
            let img = ColorImage::new([w, h], px);
            match &mut self.texture {
                Some(t) => t.set(img, TextureOptions::NEAREST),
                None => self.texture = Some(ui.ctx().load_texture("waterfall", img, TextureOptions::NEAREST)),
            }
        }
        // Two parts of the ring: the newest line is at the top.
        let id = self.texture.as_ref().unwrap().id();
        let u = self.head as f32 / h as f32;
        let mid = rect.top() + rect.height() * (1.0 - u);
        let p = ui.painter_at(rect);
        p.image(
            id,
            Rect::from_min_max(rect.min, pos2(rect.right(), mid)),
            Rect::from_min_max(pos2(0.0, u), pos2(1.0, 1.0)),
            Color32::WHITE,
        );
        if self.head > 0 {
            p.image(
                id,
                Rect::from_min_max(pos2(rect.left(), mid), rect.max),
                Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, u)),
                Color32::WHITE,
            );
        }
    }
}
