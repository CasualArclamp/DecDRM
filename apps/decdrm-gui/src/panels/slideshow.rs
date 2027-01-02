//! MOT Slideshow viewer: the current slide scaled to fit, with history browsing.

use super::placeholder;
use crate::data::{DataServices, choose_service};
use decdrm_data::mot::MotPartial;
use eframe::egui::{self, ColorImage, RichText, TextureHandle, TextureOptions, Ui};
use std::io::Cursor;

/// Largest image side accepted from the air (TS 101 499 slides are 320×240; this
/// only guards against absurd sizes).
pub const MAX_DECODE_SIDE: u32 = 4096;
/// Largest texture side uploaded (bigger images are scaled down first).
pub const MAX_TEXTURE_SIDE: u32 = 2048;

/// Decode a JPEG/PNG slide into an egui image. The decoder is given size and memory
/// limits because the bytes come off the air.
pub fn decode_image(bytes: &[u8]) -> Result<ColorImage, String> {
    let rgba = decode_rgba(bytes)?;
    let size = [rgba.width() as usize, rgba.height() as usize];
    Ok(ColorImage::from_rgba_unmultiplied(size, rgba.as_raw()))
}

/// The same as an `image` picture.
pub fn decode_rgba(bytes: &[u8]) -> Result<image::RgbaImage, String> {
    let mut reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| e.to_string())?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_DECODE_SIDE);
    limits.max_image_height = Some(MAX_DECODE_SIDE);
    limits.max_alloc = Some(128 << 20);
    reader.limits(limits);
    let mut img = reader.decode().map_err(|e| e.to_string())?;
    if img.width() > MAX_TEXTURE_SIDE || img.height() > MAX_TEXTURE_SIDE {
        img = img.thumbnail(MAX_TEXTURE_SIDE, MAX_TEXTURE_SIDE);
    }
    Ok(img.to_rgba8())
}

/// Identifies the displayed slide, so it is decoded and uploaded only once.
#[derive(Debug, Clone, PartialEq, Eq)]
struct SlideKey {
    service: u8,
    index: usize,
    transport_id: u16,
    name: String,
    len: usize,
}

/// Viewer state: which service is shown and the texture of the current slide.
#[derive(Default)]
pub struct SlideshowView {
    service: Option<u8>,
    /// Rust note: `TextureHandle` frees the GPU texture when dropped, so replacing it
    /// here is all the cleanup needed.
    texture: Option<(SlideKey, Result<TextureHandle, String>)>,
    /// The slide on its way: service, transport id, bytes, and what can be drawn of it.
    partial: Option<((u8, u16, usize), Option<TextureHandle>)>,
    /// Keep the last complete slide on the screen while the next one arrives.
    hold: bool,
}

impl SlideshowView {
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// Prefer service `short_id` (shown if it has slides).
    pub fn focus(&mut self, short_id: u8) {
        self.service = Some(short_id);
    }

    pub fn show(&mut self, ui: &mut Ui, data: &mut DataServices) {
        let ids = data.slideshow_ids();
        self.service = choose_service(self.service, &ids);
        let Some(id) = self.service else {
            self.texture = None;
            placeholder(ui, "No slideshow received yet.");
            return;
        };
        if ids.len() > 1 {
            ui.horizontal(|ui| {
                ui.label("Service");
                for &other in &ids {
                    ui.selectable_value(&mut self.service, Some(other), other.to_string());
                }
            });
        }
        let Some(service) = data.get_mut(id) else {
            return;
        };
        let show = &mut service.slideshow;

        // The slide on its way takes the place of the last one while the view is live.
        // A repeat of a slide that is here already does not.
        let arriving = show.arriving().cloned();
        let repeat = show.arriving_is_repeat();
        if let Some(p) = arriving.as_ref().filter(|_| !repeat) {
            let key = (id, p.transport_id, p.start.len());
            if self.partial.as_ref().is_none_or(|(k, _)| *k != key) {
                let texture = crate::partial_image::decode(&p.start).map(|img| {
                    ui.ctx()
                        .load_texture(format!("slide-part-{id}"), img, TextureOptions::LINEAR)
                });
                self.partial = Some((key, texture));
            }
        } else {
            self.partial = None;
        }

        // Navigation row.
        if !show.is_empty() {
            ui.horizontal(|ui| {
                let index = show.current_index().unwrap_or(0);
                if ui
                    .add_enabled(index > 0, egui::Button::new("◀"))
                    .on_hover_text("Older slide")
                    .clicked()
                {
                    show.step_back();
                }
                ui.label(RichText::new(format!("{} / {}", index + 1, show.len())).monospace());
                if ui
                    .add_enabled(index + 1 < show.len(), egui::Button::new("▶"))
                    .on_hover_text("Newer slide")
                    .clicked()
                {
                    show.step_forward();
                }
                if !show.is_live()
                    && ui
                        .button("Live")
                        .on_hover_text("Follow new slides again")
                        .clicked()
                {
                    show.live();
                }
                if self.partial.is_some() && show.is_live() {
                    ui.toggle_value(&mut self.hold, "Last slide")
                        .on_hover_text("Show the last complete slide while the next one arrives.");
                }
                if !show.pending().is_empty() {
                    ui.label(RichText::new(format!("{} waiting", show.pending().len())).weak())
                        .on_hover_text("Slides whose trigger time has not come yet.");
                }
            });
        }
        if let Some(p) = &arriving {
            progress(ui, p, repeat);
        }
        if let Some((_, Some(texture))) = self.partial.as_ref().filter(|_| show.is_live() && !(self.hold && !show.is_empty())) {
            picture(ui, texture);
            return;
        }

        let Some(slide) = show.current() else {
            placeholder(
                ui,
                if arriving.is_some() {
                    "The picture starts when its first rows arrive…"
                } else {
                    "Waiting for the first slide…"
                },
            );
            return;
        };
        let key = SlideKey {
            service: id,
            index: show.current_index().unwrap_or(0),
            transport_id: slide.transport_id,
            name: slide.name.clone(),
            len: slide.data.len(),
        };
        if self.texture.as_ref().is_none_or(|(k, _)| *k != key) {
            let texture = decode_image(&slide.data).map(|img| {
                ui.ctx()
                    .load_texture(format!("slide-{id}"), img, TextureOptions::LINEAR)
            });
            self.texture = Some((key, texture));
        }
        let caption = if slide.name.is_empty() {
            slide.mime.clone()
        } else {
            slide.name.clone()
        };
        let link = slide.click_through_url();
        match &self.texture {
            Some((_, Ok(texture))) => {
                picture(ui, texture);
            }
            Some((_, Err(e))) => {
                ui.colored_label(
                    ui.visuals().warn_fg_color,
                    format!("Cannot show {caption}: {e}"),
                );
            }
            None => {}
        }
        ui.horizontal(|ui| {
            ui.label(RichText::new(caption).weak());
            if let Some(url) = link {
                ui.label(RichText::new(url).weak().italics());
            }
        });
    }
}

/// A slide, scaled to the free space (slides are only 320×240), at most 2×.
fn picture(ui: &mut Ui, texture: &TextureHandle) {
    let avail = (ui.available_size() - egui::vec2(0.0, 22.0)).max(egui::vec2(32.0, 32.0));
    ui.add(
        egui::Image::new(texture)
            .fit_to_exact_size(avail)
            .max_size(texture.size_vec2() * 2.0)
            .maintain_aspect_ratio(true)
            .bg_fill(ui.visuals().extreme_bg_color),
    );
}

/// How much of the slide on its way is here: a bar with its segments in their places.
fn progress(ui: &mut Ui, p: &MotPartial, repeat: bool) {
    let size = p
        .header
        .as_ref()
        .map(|h| h.body_size as usize)
        .filter(|&n| n > 0);
    let name = p
        .header
        .as_ref()
        .and_then(|h| h.content_name())
        .unwrap_or_default();
    let kb = |n: usize| format!("{:.1}", n as f64 / 1e3);
    let amount = match size {
        Some(n) => format!(
            "{} of {} kB, {:.0} %",
            kb(p.received),
            kb(n),
            (100.0 * p.received as f64 / n as f64).min(100.0)
        ),
        None => format!("{} kB", kb(p.received)),
    };
    let what = if repeat { "Repeat" } else { "Receiving" };
    ui.add(egui::Label::new(RichText::new(format!("{what}: {name}  {amount}")).weak()).truncate());
    let (rect, hover) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 6.0), egui::Sense::hover());
    hover.on_hover_text(
        "The parts of the slide that have arrived. The picture stops at the first missing part.",
    );
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 0.0, ui.visuals().extreme_bg_color);
    let here = p.segments.iter().take_while(|s| **s).count();
    let each = rect.width() / p.segments.len().max(1) as f32;
    let good = egui::Color32::from_rgb(70, 170, 70);
    for (i, _) in p.segments.iter().enumerate().filter(|(_, s)| **s) {
        // Parts after a gap are here, but not in the picture yet.
        let color = if i < here {
            good
        } else {
            good.gamma_multiply(0.45)
        };
        let x = rect.left() + i as f32 * each;
        painter.rect_filled(
            egui::Rect::from_x_y_ranges(x..=x + each, rect.y_range()),
            0.0,
            color,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(w: u32, h: u32) -> Vec<u8> {
        let img = image::RgbaImage::from_fn(w, h, |x, y| image::Rgba([x as u8, y as u8, 7, 255]));
        let mut out = Vec::new();
        img.write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png)
            .unwrap();
        out
    }

    #[test]
    fn decodes_png() {
        let img = decode_image(&png(4, 3)).unwrap();
        assert_eq!(img.size, [4, 3]);
        assert_eq!(img.pixels[4 + 2].to_array(), [2, 1, 7, 255]);
    }

    #[test]
    fn rejects_garbage() {
        assert!(decode_image(b"definitely not an image").is_err());
        assert!(decode_image(&[]).is_err());
    }

    #[test]
    fn large_images_are_scaled_down() {
        let img = decode_image(&png(MAX_TEXTURE_SIDE + 100, 10)).unwrap();
        assert!(img.size[0] <= MAX_TEXTURE_SIDE as usize);
    }
}
