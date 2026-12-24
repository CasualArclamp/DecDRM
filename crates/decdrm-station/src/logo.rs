//! Station and programme logos of an EPG: the `multimedia` elements (TS 102 818) that
//! name image files, and the service information object that carries the station's own.
//!
//! The guide holds only the file name. The image itself is a file of a Broadcast
//! Website application of the same multiplex, and the receiver looks the name up there
//! (CNR1 on 6030 kHz does it this way). So every logo must be a file in the directory
//! of one of the station's `website` applications; its size, MIME type and logo type
//! are read from that file unless the configuration gives them.

use crate::config::{AppKind, AppSettings, EpgLogo, ServiceSettings, StationConfig};
use decdrm_data::epg::{self, EpgElement, EpgValue};
use decdrm_data::mot::{MotHeader, content_type};
use decdrm_data::website::safe_relative_path;
use std::path::PathBuf;

/// The `type` values of `multimedia` for logos.
const LOGO_TYPES: [&str; 5] =
    ["logo_unrestricted", "logo_mono_square", "logo_colour_square", "logo_mono_rectangle", "logo_colour_rectangle"];

/// A logo with everything the guide says about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Logo {
    url: String,
    mime: Option<String>,
    kind: String,
    size: Option<(u16, u16)>,
}

impl Logo {
    /// The logo as an EPG `multimedia` element.
    fn element(&self) -> EpgElement {
        let mut e = EpgElement::new("multimedia");
        if let Some(mime) = &self.mime {
            e = e.attr("mimeValue", EpgValue::Text(mime.clone()));
        }
        e = e.attr("url", EpgValue::Text(self.url.clone())).attr("type", EpgValue::Enum(self.kind.clone()));
        if let Some((w, h)) = self.size {
            e = e.attr("width", EpgValue::U16(w)).attr("height", EpgValue::U16(h));
        }
        e
    }
}

/// `parent` with one `mediaDescription/multimedia` for each logo.
pub(crate) fn add_logos(parent: EpgElement, logos: &[Logo]) -> EpgElement {
    logos.iter().fold(parent, |p, l| p.child(EpgElement::new("mediaDescription").child(l.element())))
}

/// Complete the configured logos from their image files.
pub(crate) fn resolve_logos(cfg: &StationConfig, logos: &[EpgLogo]) -> Result<Vec<Logo>, String> {
    logos.iter().map(|l| resolve_logo(cfg, l)).collect()
}

fn resolve_logo(cfg: &StationConfig, logo: &EpgLogo) -> Result<Logo, String> {
    let url = logo.url.trim();
    if url.is_empty() {
        return Err("an EPG logo has an empty url".into());
    }
    let mut size = logo.width.zip(logo.height);
    if logo.width.is_some() != logo.height.is_some() {
        return Err(format!("EPG logo {url}: give both width and height, or neither"));
    }
    if !url.contains("://") {
        // Not on the Internet, so it has to come with a website application.
        let file = website_file(cfg, url)?;
        let bytes = std::fs::read(&file).map_err(|e| format!("EPG logo {}: {e}", file.display()))?;
        let found = image_size(&bytes).ok_or_else(|| format!("EPG logo {} is not a PNG or JPEG image", file.display()))?;
        size = size.or(Some(found));
    }
    let kind = match &logo.kind {
        Some(k) => logo_type(k).ok_or_else(|| format!("EPG logo {url}: type \"{k}\" is not one of {}", LOGO_TYPES.join(", ")))?,
        // Square or rectangle by the picture's shape, as CNR1 signals its logos.
        None => match size {
            Some((w, h)) if w == h => "logo_colour_square",
            Some(_) => "logo_colour_rectangle",
            None => "logo_unrestricted",
        },
    };
    let mime = logo.mime.clone().or_else(|| {
        let ext = url.rsplit('.').next().unwrap_or_default().to_ascii_lowercase();
        match ext.as_str() {
            "png" => Some("image/png".into()),
            "jpg" | "jpeg" => Some("image/jpeg".into()),
            _ => None,
        }
    });
    Ok(Logo { url: url.into(), mime, kind: kind.into(), size })
}

/// A logo type by name: with or without `logo_`, "color" too, any case, `-` or space.
fn logo_type(name: &str) -> Option<&'static str> {
    let norm = name.trim().to_ascii_lowercase().replace(['-', ' '], "_").replace("color", "colour");
    LOGO_TYPES.into_iter().find(|t| *t == norm || t.strip_prefix("logo_") == Some(&norm))
}

/// The file that the station's website applications send under the name `url`.
fn website_file(cfg: &StationConfig, url: &str) -> Result<PathBuf, String> {
    let relative = safe_relative_path(url).ok_or_else(|| format!("EPG logo {url}: not a file name inside a website"))?;
    let dirs: Vec<PathBuf> = cfg
        .services
        .iter()
        .flat_map(ServiceSettings::applications)
        .filter(|a| a.kind == AppKind::Website)
        .filter_map(|a| a.path.as_ref())
        .map(|p| cfg.resolve(p))
        .collect();
    if dirs.is_empty() {
        return Err(format!("EPG logo {url}: the image needs a type = \"website\" application to send it"));
    }
    dirs.iter()
        .map(|d| d.join(&relative))
        .find(|f| f.is_file())
        .ok_or_else(|| format!("EPG logo {url}: no website application has this file"))
}

/// Width and height of a PNG or JPEG image, from its header.
fn image_size(b: &[u8]) -> Option<(u16, u16)> {
    let u16_at = |i: usize| Some(u16::from_be_bytes([*b.get(i)?, *b.get(i + 1)?]));
    if b.starts_with(b"\x89PNG\r\n\x1a\n") {
        // IHDR comes first: length, type, then width and height, 32 bits each.
        return (u16_at(16)? == 0 && u16_at(20)? == 0).then_some((u16_at(18)?, u16_at(22)?));
    }
    if !b.starts_with(&[0xFF, 0xD8]) {
        return None;
    }
    let mut i = 2;
    loop {
        // Each marker: 0xFF (repeated as fill), code, then a length that counts itself.
        if *b.get(i)? != 0xFF {
            return None;
        }
        match *b.get(i + 1)? {
            0xFF => i += 1,
            // Start of frame (C4, C8 and CC are tables, not frames).
            0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF => return Some((u16_at(i + 7)?, u16_at(i + 5)?)),
            _ => i += 2 + usize::from(u16_at(i + 2)?).max(2),
        }
    }
}

/// The service information object with the station's logos (`app.logos`) for `service`;
/// `None` without logos. The ensemble gets them too, as CNR-1 does, unless the station
/// has other audio services: receivers show an ensemble's logo for all of them.
pub(crate) fn service_information(
    cfg: &StationConfig,
    app: &AppSettings,
    service: &ServiceSettings,
) -> Result<Option<(MotHeader, Vec<u8>)>, String> {
    if app.logos.is_empty() {
        return Ok(None);
    }
    let logos = resolve_logos(cfg, &app.logos)?;
    let id = service.id & 0xFF_FFFF;
    let label = service.label.trim();
    let name = if label.is_empty() { format!("{id:06X}") } else { label.to_string() };
    // The names come before the media descriptions (TS 102 818); shortName has 8
    // characters at most, mediumName 16.
    let named = |e: EpgElement| {
        e.child(EpgElement::new("shortName").text(name.chars().take(8).collect::<String>()))
            .child(EpgElement::new("mediumName").text(name.chars().take(16).collect::<String>()))
    };
    let one_programme = cfg.services.iter().filter(|s| s.audio.is_some()).count() <= 1;
    let ensemble = named(EpgElement::new("ensemble").attr("id", EpgValue::Text(format!("{id:06x}"))));
    let ensemble = if one_programme { add_logos(ensemble, &logos) } else { ensemble };
    let service_id = EpgElement::new("serviceID").attr("id", EpgValue::Text(format!("{id:06x}")));
    let service = add_logos(named(EpgElement::new("service").attr("version", EpgValue::U16(1)).child(service_id)), &logos);
    let root = EpgElement::new("serviceInformation")
        .attr("version", EpgValue::U16(1))
        .attr("originator", EpgValue::Text(name.clone()))
        .attr("serviceProvider", EpgValue::Text(name.clone()))
        .attr("system", EpgValue::Enum("DRM".into()))
        .child(ensemble.child(service));
    let body = epg::encode(&root).map_err(|e| format!("EPG service information: {e}"))?;
    Ok(Some((epg::mot_header(content_type::EPG_SERVICE_INFORMATION, "", None, None, Some(id)), body)))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::config::{AudioInputSettings, AudioSettings, Codec};

    /// A PNG or JPEG image of `w` × `h` pixels.
    pub(crate) fn picture(w: u32, h: u32, format: image::ImageFormat) -> Vec<u8> {
        let mut out = std::io::Cursor::new(Vec::new());
        image::RgbImage::from_pixel(w, h, image::Rgb([200, 30, 30])).write_to(&mut out, format).unwrap();
        out.into_inner()
    }

    fn station(dir: &std::path::Path) -> StationConfig {
        std::fs::create_dir_all(dir.join("site/img")).unwrap();
        std::fs::write(dir.join("site/logo.png"), picture(128, 128, image::ImageFormat::Png)).unwrap();
        std::fs::write(dir.join("site/img/wide.jpg"), picture(320, 240, image::ImageFormat::Jpeg)).unwrap();
        std::fs::write(dir.join("site/index.html"), "<html>").unwrap();
        let mut cfg = StationConfig::from_toml_str(
            r#"
            [[service]]
            label = "中国之声"
            id = 0x3E9
            [service.data]
            type = "website"
            path = "site"
            [[service.app]]
            type = "epg"
            logo = ["logo.png", { url = "img/wide.jpg", type = "unrestricted" }]
            [[service.app.programme]]
            title = "News"
            start = "2026-12-24T18:00:00Z"
            duration_min = 30
            logo = "logo.png"
            "#,
        )
        .unwrap();
        cfg.base_dir = Some(dir.to_path_buf());
        cfg
    }

    #[test]
    fn logos_are_completed_from_the_files() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = station(dir.path());
        let app = &cfg.services[0].apps[0];
        assert_eq!(app.programmes[0].logos, [EpgLogo::new("logo.png")]);
        let logos = resolve_logos(&cfg, &app.logos).unwrap();
        assert_eq!(logos[0].mime.as_deref(), Some("image/png"));
        assert_eq!((logos[0].kind.as_str(), logos[0].size), ("logo_colour_square", Some((128, 128))));
        assert_eq!((logos[1].kind.as_str(), logos[1].size), ("logo_unrestricted", Some((320, 240))));

        let fails = |logo: EpgLogo, what: &str| {
            let e = resolve_logos(&cfg, &[logo]).unwrap_err();
            assert!(e.contains(what), "{e}");
        };
        fails(EpgLogo::new("missing.png"), "no website application has this file");
        fails(EpgLogo::new("index.html"), "not a PNG or JPEG");
        fails(EpgLogo { kind: Some("round".into()), ..EpgLogo::new("logo.png") }, "logo_colour_square");
        fails(EpgLogo { width: Some(3), ..EpgLogo::new("logo.png") }, "both width and height");
        // A picture on the Internet needs no website application.
        assert!(resolve_logos(&cfg, &[EpgLogo::new("https://radio.example/a.png")]).is_ok());
        let mut alone = cfg.clone();
        alone.services[0].data = None;
        assert!(resolve_logos(&alone, &app.logos).unwrap_err().contains("type = \"website\""));
    }

    #[test]
    fn service_information_decodes() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = station(dir.path());
        let app = &cfg.services[0].apps[0];
        let (header, body) = service_information(&cfg, app, &cfg.services[0]).unwrap().unwrap();
        assert_eq!(epg::object_name(&header), "0000000003e9S.EHB");
        let xml = epg::decode_to_xml(&body).unwrap();
        assert!(xml.contains("<shortName>中国之声</shortName>"), "{xml}");
        let logo = r#"<multimedia mimeValue="image/png" url="logo.png" type="logo_colour_square" width="128" height="128"/>"#;
        assert_eq!(xml.matches(logo).count(), 2, "for the ensemble and the service: {xml}");
        assert!(xml.contains(r#"<serviceID id="0003e9"/>"#), "{xml}");
        // With a second programme the logo is of its own service only.
        let mut two = cfg.clone();
        two.services[0].audio = Some(AudioSettings::new(Codec::Aac, AudioInputSettings::default()));
        two.services.push(two.services[0].clone());
        let (_, body) = service_information(&two, app, &cfg.services[0]).unwrap().unwrap();
        assert_eq!(epg::decode_to_xml(&body).unwrap().matches(logo).count(), 1);
        let none = AppSettings::new(AppKind::Epg);
        assert!(service_information(&cfg, &none, &cfg.services[0]).unwrap().is_none());
    }

    /// The configuration survives being written and read again (the GUI saves it).
    #[test]
    fn logo_settings_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = station(dir.path());
        let again = StationConfig::from_toml_str(&cfg.to_toml_string().unwrap()).unwrap();
        assert_eq!(again.services, cfg.services);
    }

    #[test]
    fn image_sizes() {
        assert_eq!(image_size(&picture(112, 32, image::ImageFormat::Png)), Some((112, 32)));
        assert_eq!(image_size(&picture(320, 240, image::ImageFormat::Jpeg)), Some((320, 240)));
        assert_eq!(image_size(b"\x89PNG\r\n\x1a\n"), None);
        assert_eq!(image_size(&[0xFF, 0xD8, 0xFF, 0xE0]), None);
        assert_eq!(image_size(b"GIF89a"), None);
    }

    /// Every form of `logo` in the file.
    #[test]
    fn logo_forms() {
        let read = |logo: &str| {
            let toml = format!("[[programme]]\ntitle = \"T\"\nstart = \"2026-12-24T00:00:00Z\"\nduration_min = 5\nlogo = {logo}");
            toml::from_str::<crate::config::EpgFile>(&toml).map(|f| f.programmes[0].logos.clone())
        };
        let (a, b) = (EpgLogo::new("a.png"), EpgLogo::new("b.png"));
        assert_eq!(read(r#""a.png""#).unwrap(), std::slice::from_ref(&a));
        assert_eq!(read(r#"["a.png"]"#).unwrap(), std::slice::from_ref(&a));
        assert_eq!(read(r#"["a.png", "b.png"]"#).unwrap(), [a.clone(), b.clone()]);
        assert_eq!(read(r#"[{ url = "a.png" }, "b.png"]"#).unwrap(), [a.clone(), b]);
        assert_eq!(read(r#"{ url = "a.png" }"#).unwrap(), [a]);
        assert!(read("5").is_err());
    }
}
