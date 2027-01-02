//! The part of a slide that has arrived: a JPEG or PNG file that stops in the middle. The
//! pixels that are not there yet are transparent.

use crate::panels::slideshow::{MAX_TEXTURE_SIDE, decode_rgba};
use eframe::egui::ColorImage;
use std::io::Cursor;

/// The picture so far, or `None` while nothing of it can be drawn.
pub fn decode(bytes: &[u8]) -> Option<ColorImage> {
    let img = if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        png(bytes)?
    } else {
        jpeg(bytes)?
    };
    let size = [img.width() as usize, img.height() as usize];
    Some(ColorImage::from_rgba_unmultiplied(size, img.as_raw()))
}

/// True if the scans of a JPEG file make the picture sharper step by step (SOF2), and
/// not from the top down.
fn progressive(b: &[u8]) -> Option<bool> {
    let mut i = 2;
    loop {
        match *b.get(i + 1)? {
            0xFF => i += 1,
            0xC2 => return Some(true),
            // The other frame headers; C4, C8 and CC are tables and reserved.
            0xC0..=0xCF if !matches!(b[i + 1], 0xC4 | 0xC8 | 0xCC) => return Some(false),
            _ => i += 2 + usize::from(u16::from_be_bytes([*b.get(i + 2)?, *b.get(i + 3)?])),
        }
    }
}

/// The JPEG decoder fills what is missing with something, and does not tell where that
/// starts. So decode with two different ends: the rows that agree are real.
fn jpeg(bytes: &[u8]) -> Option<image::RgbaImage> {
    let progressive = progressive(bytes)?;
    let end = |fill: [u8; 2]| {
        let mut b = bytes.to_vec();
        // A half marker at the end must not become one with the fill.
        while b.last() == Some(&0xFF) {
            b.pop();
        }
        b.extend(std::iter::repeat_n(fill, 2048).flatten());
        b.extend([0xFF, 0xD9]);
        decode_rgba(&b).ok()
    };
    if progressive {
        return decode_rgba(bytes).ok();
    }
    let (mut a, b) = (end([0x5A, 0x33])?, end([0xA6, 0xC9])?);
    let row = 4 * a.width() as usize;
    let same = a
        .as_raw()
        .chunks(row)
        .zip(b.as_raw().chunks(row))
        .take_while(|(x, y)| x == y)
        .count();
    if same == 0 {
        return None;
    }
    a.as_flat_samples_mut().samples[same * row..].fill(0);
    Some(a)
}

fn png(bytes: &[u8]) -> Option<image::RgbaImage> {
    let mut d = png::Decoder::new(Cursor::new(bytes));
    d.set_transformations(
        png::Transformations::normalize_to_color8() | png::Transformations::ALPHA,
    );
    let mut r = d.read_info().ok()?;
    let (w, h) = r.info().size();
    if w.max(h) > MAX_TEXTURE_SIDE {
        return None;
    }
    let (color, _) = r.output_color_type();
    let n = color.samples();
    let mut img = vec![0u8; n * w as usize * h as usize];
    let (stride, mut y) = (n * w as usize, 0);
    // An error shows the end of what has arrived.
    while let Ok(Some(row)) = r.next_interlaced_row() {
        match row.interlace() {
            png::InterlaceInfo::Null(_) => {
                img.get_mut(y * stride..(y + 1) * stride)?
                    .copy_from_slice(row.data());
                y += 1;
            }
            png::InterlaceInfo::Adam7(pass) => {
                y += 1;
                png::splat_interlaced_row(&mut img, stride, row.data(), pass, 8 * n as u8);
            }
        }
    }
    if y == 0 {
        return None;
    }
    let rgba = match n {
        4 => img,
        2 => img
            .as_chunks::<2>()
            .0
            .iter()
            .flat_map(|p| [p[0], p[0], p[0], p[1]])
            .collect(),
        _ => return None,
    };
    image::RgbaImage::from_raw(w, h, rgba)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageFormat, RgbImage};

    fn file(format: ImageFormat) -> Vec<u8> {
        let img = RgbImage::from_fn(160, 120, |x, y| {
            image::Rgb([
                (x * 255 / 160) as u8,
                (y * 2) as u8,
                ((x / 8 + y / 8) % 2 * 200) as u8,
            ])
        });
        let mut out = vec![];
        img.write_to(&mut Cursor::new(&mut out), format).unwrap();
        out
    }

    /// Rows that are drawn.
    fn rows(img: &ColorImage) -> usize {
        img.pixels
            .chunks(img.size[0])
            .filter(|r| r.iter().all(|p| p.a() == 255))
            .count()
    }

    #[test]
    fn a_picture_grows_from_the_top_down() {
        for format in [ImageFormat::Jpeg, ImageFormat::Png] {
            let b = file(format);
            let full = decode(&b).unwrap();
            assert_eq!(rows(&full), 120, "{format:?}: complete");
            let mut before = 0;
            for part in 1..8 {
                let Some(img) = decode(&b[..b.len() * part / 8]) else {
                    continue;
                };
                let n = rows(&img);
                assert!(
                    n >= before && n < 120,
                    "{format:?} {part}/8: {n} rows after {before}"
                );
                // What is drawn is correct.
                assert_eq!(
                    img.pixels[..n * 160],
                    full.pixels[..n * 160],
                    "{format:?} {part}/8"
                );
                before = n;
            }
            assert!(before > 60, "{format:?}: {before} rows at 7/8");
        }
    }

    #[test]
    fn any_start_of_a_file_is_safe() {
        for format in [ImageFormat::Jpeg, ImageFormat::Png] {
            let b = file(format);
            for n in (0..b.len()).step_by(37) {
                decode(&b[..n]);
            }
        }
        assert!(decode(b"something else").is_none());
    }
}
