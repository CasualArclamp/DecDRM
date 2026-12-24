//! Station and programme logos: picks the picture that suits the space, scales it to
//! the screen's pixels and keeps the textures.

use super::slideshow::decode_image;
use crate::data::DataServices;
use crate::epg::Logo;
use decdrm_engine::ServiceView;
use eframe::egui::{self, ColorImage, TextureHandle, TextureOptions, Vec2};
use std::collections::BTreeMap;
use std::hash::{DefaultHasher, Hash, Hasher};

/// Height of a logo in a service bar, and of the one above the guide (points).
pub const BAR_HEIGHT: f32 = 32.0;
pub const HEADER_HEIGHT: f32 = 48.0;
/// A wide logo (112 × 32) may be this many times as wide as it is high.
const MAX_ASPECT: f32 = 3.5;
/// Textures kept before all are dropped and made again (a station has a handful).
const MAX_TEXTURES: usize = 64;

/// Logo textures by picture and size on the screen; `None` for a broken picture.
#[derive(Default)]
pub struct LogoCache {
    textures: BTreeMap<(u64, u32), Option<TextureHandle>>,
}

impl LogoCache {
    /// The logo out of `logos` to draw `height` points high, if its picture has
    /// arrived. `carrier` is the data service whose files are searched first.
    pub fn get(
        &mut self,
        ctx: &egui::Context,
        data: &DataServices,
        logos: &[Logo],
        carrier: u8,
        height: f32,
    ) -> Option<TextureHandle> {
        let pixels = (height * ctx.pixels_per_point()).round().max(1.0) as u32;
        by_preference(logos, pixels).into_iter().find_map(|logo| {
            let bytes = data.picture(carrier, &logo.url)?;
            let mut hash = DefaultHasher::new();
            bytes.hash(&mut hash);
            let key = (hash.finish(), pixels);
            if !self.textures.contains_key(&key) && self.textures.len() >= MAX_TEXTURES {
                self.textures.clear();
            }
            // Rust note: `or_insert_with` decodes the picture only the first time.
            self.textures
                .entry(key)
                .or_insert_with(|| {
                    let image = scaled(bytes, pixels).ok()?;
                    Some(ctx.load_texture("logo", image, TextureOptions::LINEAR))
                })
                .clone()
        })
    }

    /// The logos of the services in the multiplex, by Short Id, for their bars.
    pub fn for_services(
        &mut self,
        ctx: &egui::Context,
        data: &DataServices,
        services: &[ServiceView],
    ) -> BTreeMap<u8, TextureHandle> {
        services
            .iter()
            .filter_map(|s| {
                let (carrier, station) = data.station(Some(s.service_id & 0xFF_FFFF))?;
                Some((s.short_id, self.get(ctx, data, &station.logos, carrier, BAR_HEIGHT)?))
            })
            .collect()
    }
}

/// Draw a logo pixel for pixel (it was scaled for the screen already).
pub fn draw(ui: &mut egui::Ui, texture: &TextureHandle) -> egui::Response {
    let size: Vec2 = texture.size_vec2() / ui.ctx().pixels_per_point();
    ui.add(egui::Image::new((texture.id(), size)))
}

/// The logos in the order to try them for a height of `pixels`: the smallest that is
/// high enough first, then the larger ones, then the smaller ones from the largest
/// down (a logo without a stated size counts as such).
fn by_preference(logos: &[Logo], pixels: u32) -> Vec<&Logo> {
    let mut list: Vec<&Logo> = logos.iter().collect();
    list.sort_by_key(|l| {
        let (w, h) = (l.width.unwrap_or(0), l.height.unwrap_or(0));
        if h >= pixels { (0, h, w) } else { (1, u32::MAX - h, w) }
    });
    list
}

/// Decode a picture and scale it down to `height` pixels (never up), averaging the
/// pixels that fall together.
fn scaled(bytes: &[u8], height: u32) -> Result<ColorImage, String> {
    let full = decode_image(bytes)?;
    let [w, h] = full.size.map(|n| n as u32);
    if w == 0 || h == 0 {
        return Err("empty picture".into());
    }
    let max_width = height as f32 * MAX_ASPECT;
    let scale = (height as f32 / h as f32).min(max_width / w as f32);
    if scale >= 1.0 {
        return Ok(full);
    }
    // egui's pixels have the alpha multiplied in, so a transparent edge does not bleed
    // its hidden colour into the average.
    let raw: Vec<u8> = full.pixels.iter().flat_map(|p| p.to_array()).collect();
    let image = image::RgbaImage::from_raw(w, h, raw).ok_or("picture size")?;
    let side = |n: u32| ((n as f32 * scale).round() as u32).max(1);
    let small = image::imageops::resize(&image, side(w), side(h), image::imageops::FilterType::Triangle);
    let size = [small.width() as usize, small.height() as usize];
    Ok(ColorImage::from_rgba_premultiplied(size, small.as_raw()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn logo(url: &str, w: u32, h: u32) -> Logo {
        Logo { url: url.into(), width: Some(w), height: Some(h) }
    }

    #[test]
    fn the_best_size_comes_first() {
        let cnr = [logo("a", 32, 32), logo("b", 112, 32), logo("c", 128, 128), logo("d", 320, 240)];
        let order = |px| by_preference(&cnr, px).iter().map(|l| l.url.as_str()).collect::<String>();
        assert_eq!(order(32), "abcd");
        assert_eq!(order(48), "cdab");
        assert_eq!(order(200), "dcab");
        assert_eq!(order(500), "dcab", "none is high enough: the largest");
    }

    #[test]
    fn pictures_shrink_but_do_not_grow() {
        let png = |w, h| {
            let mut out = std::io::Cursor::new(Vec::new());
            image::RgbaImage::from_pixel(w, h, image::Rgba([200, 30, 30, 255]))
                .write_to(&mut out, image::ImageFormat::Png)
                .unwrap();
            out.into_inner()
        };
        let small = scaled(&png(320, 240), 48).unwrap();
        assert_eq!(small.size, [64, 48]);
        assert_eq!(small.pixels[100].to_array(), [200, 30, 30, 255]);
        assert_eq!(scaled(&png(32, 32), 48).unwrap().size, [32, 32]);
        assert_eq!(scaled(&png(1000, 100), 40).unwrap().size, [140, 14], "very wide: limited by its width");
        assert!(scaled(b"no picture", 48).is_err());
    }
}
