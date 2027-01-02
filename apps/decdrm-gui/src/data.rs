//! GUI-side models of the data services, fed with [`EngineEvent::Data`] events:
//! one [`SlideShow`], [`JournalineBrowser`], [`Website`] and set of programme guides
//! per data service (keyed by the service's short id), plus counters for everything
//! else.
//!
//! [`EngineEvent::Data`]: decdrm_engine::EngineEvent::Data

use crate::epg::{self, Programme, Schedule, Station};
use decdrm_data::journaline::{JournalineBrowser, ListItem};
use decdrm_data::mot::content_type;
use decdrm_data::slideshow::SlideShow;
use decdrm_data::website::Website;
use decdrm_data::{DataEvent, DataStats};
use std::collections::BTreeMap;

/// Pictures kept from EPG carousels, per service (a station sends a few logos).
const MAX_EPG_PICTURES: usize = 64;

/// Decoded content of one data service.
#[derive(Debug, Clone, Default)]
pub struct DataService {
    pub slideshow: SlideShow,
    pub journaline: JournalineBrowser,
    pub website: Website,
    /// EPG objects by name, parsed (a newer version replaces the older one).
    pub epg: BTreeMap<String, Result<Schedule, String>>,
    /// Pictures sent as objects of the EPG itself, by name (most stations send them
    /// with a broadcast website).
    pub epg_pictures: BTreeMap<String, Vec<u8>>,
    /// Other MOT objects (including those pictures).
    pub mot_objects: u64,
    /// Data units of applications that are not interpreted (TPEG, unknown).
    pub raw_units: u64,
    /// Bytes of a synchronous stream-mode service.
    pub stream_bytes: u64,
    /// Latest decoder statistics.
    pub stats: Option<DataStats>,
}

/// All data services seen since the engine started.
#[derive(Debug, Clone, Default)]
pub struct DataServices {
    services: BTreeMap<u8, DataService>,
}

impl DataServices {
    /// Feed one decoder event of service `short_id`. `now_unix` is the UTC time for
    /// slideshow trigger times; pass `None` for recordings, where "now" is meaningless
    /// and every slide should be shown as it arrives.
    pub fn apply(&mut self, short_id: u8, event: &DataEvent, now_unix: Option<i64>) {
        let s = self.services.entry(short_id).or_default();
        match event {
            DataEvent::SlideShowImage { .. } | DataEvent::SlideShowPartial(_) => {
                s.slideshow.apply(event, now_unix);
            }
            DataEvent::WebsiteFile { .. } | DataEvent::WebsiteIndex { .. } => {
                s.website.apply(event);
            }
            DataEvent::Journaline(update) => {
                s.journaline.apply(update);
            }
            DataEvent::Epg { name, xml } => {
                s.epg.insert(name.clone(), epg::parse_schedule(xml));
            }
            DataEvent::MotObject { header, body, .. } => {
                s.mot_objects += 1;
                if header.content_type == content_type::IMAGE
                    && let Some(name) = header.content_name()
                    && (s.epg_pictures.len() < MAX_EPG_PICTURES || s.epg_pictures.contains_key(&name))
                {
                    s.epg_pictures.insert(name, body.clone());
                }
            }
            DataEvent::Raw { .. } => s.raw_units += 1,
            DataEvent::StreamData { data, .. } => s.stream_bytes += data.len() as u64,
            DataEvent::Stats(stats) => s.stats = Some(stats.clone()),
        }
    }

    /// Advance slideshow trigger times (live reception only).
    pub fn tick(&mut self, now_unix: i64) {
        for s in self.services.values_mut() {
            s.slideshow.tick(now_unix);
        }
    }

    pub fn clear(&mut self) {
        self.services.clear();
    }

    pub fn is_empty(&self) -> bool {
        self.services.is_empty()
    }

    pub fn get(&self, short_id: u8) -> Option<&DataService> {
        self.services.get(&short_id)
    }

    pub fn get_mut(&mut self, short_id: u8) -> Option<&mut DataService> {
        self.services.get_mut(&short_id)
    }

    /// All services with their content, by short id.
    pub fn iter(&self) -> impl Iterator<Item = (u8, &DataService)> {
        self.services.iter().map(|(&id, s)| (id, s))
    }

    /// Short ids of the services that have shown at least one slide (or have one
    /// pending or on its way).
    pub fn slideshow_ids(&self) -> Vec<u8> {
        self.ids_where(|s| !s.slideshow.is_empty() || !s.slideshow.pending().is_empty() || s.slideshow.arriving().is_some())
    }

    /// Short ids of the services that delivered Journaline pages.
    pub fn journaline_ids(&self) -> Vec<u8> {
        self.ids_where(|s| !s.journaline.is_empty())
    }

    /// Short ids of the services that delivered broadcast website files.
    pub fn website_ids(&self) -> Vec<u8> {
        self.ids_where(|s| !s.website.is_empty())
    }

    fn ids_where(&self, pred: impl Fn(&DataService) -> bool) -> Vec<u8> {
        self.services
            .iter()
            .filter(|(_, s)| pred(s))
            .map(|(&id, _)| id)
            .collect()
    }
}

/// Which service a programme guide describes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum GuideKey {
    /// A service id (from the guide's `serviceScope` or the object's name).
    Service(u32),
    /// Unknown: the guide came with data service `short id` and says no more.
    Carrier(u8),
}

impl DataServices {
    /// Every programme of every guide, grouped by the service it describes, sorted by
    /// start and without duplicates (a programme may come in several objects).
    pub fn guides(&self) -> BTreeMap<GuideKey, Vec<Programme>> {
        let mut out: BTreeMap<GuideKey, Vec<Programme>> = BTreeMap::new();
        for (&short_id, s) in &self.services {
            for (name, schedule) in &s.epg {
                let Ok(schedule) = schedule else { continue };
                if schedule.programmes.is_empty() {
                    continue; // e.g. service information
                }
                let from_scope = schedule
                    .service_scope
                    .as_deref()
                    .and_then(|id| u32::from_str_radix(id.trim(), 16).ok());
                let key = from_scope
                    .or_else(|| epg::scope_id_from_name(name))
                    .map_or(GuideKey::Carrier(short_id), |id| {
                        GuideKey::Service(id & 0xFF_FFFF)
                    });
                out.entry(key)
                    .or_default()
                    .extend(schedule.programmes.iter().cloned());
            }
        }
        for list in out.values_mut() {
            list.sort_by(|a, b| a.start.cmp(&b.start).then_with(|| a.title.cmp(&b.title)));
            list.dedup();
        }
        out
    }

    /// What the service information objects say about the service `id` (24 bits), and
    /// the data service that carried it: its own entry; else the ensemble's, which is
    /// for every service; else the only entry there is, if its id is not a number.
    pub fn station(&self, id: Option<u32>) -> Option<(u8, &Station)> {
        let objects = || {
            self.services
                .iter()
                .flat_map(|(&carrier, s)| s.epg.values().filter_map(move |o| Some((carrier, o.as_ref().ok()?))))
        };
        let useful = |s: &&Station| !s.logos.is_empty();
        let own = || {
            objects().find_map(|(c, o)| {
                let same = |s: &&Station| s.service_id.is_some() && s.service_id.map(|i| i & 0xFF_FFFF) == id;
                Some((c, o.services.iter().filter(useful).find(same)?))
            })
        };
        let ensemble = || objects().find_map(|(c, o)| Some((c, o.ensemble.as_ref().filter(useful)?)));
        let only = || {
            objects().find_map(|(c, o)| match o.services.as_slice() {
                [s] if s.service_id.is_none() && useful(&s) => Some((c, s)),
                _ => None,
            })
        };
        own().or_else(ensemble).or_else(only)
    }

    /// The received picture that an EPG names as `url`: a file of a broadcast website
    /// or an object of the EPG, first of data service `carrier`, then of the others. A
    /// complete web address is matched by its path, then by its file name.
    pub fn picture(&self, carrier: u8, url: &str) -> Option<&[u8]> {
        let path = url.split_once("://").map_or(url, |(_, rest)| rest.split_once('/').map_or("", |(_, p)| p));
        let path = path.split(['?', '#']).next().unwrap_or_default();
        let name = path.rsplit(['/', '\\']).next().unwrap_or_default();
        if name.is_empty() {
            return None;
        }
        let services = || self.services.get(&carrier).into_iter().chain(self.services.values());
        [path, name].into_iter().find_map(|p| {
            services().find_map(|s| {
                let object = || s.epg_pictures.get(p).map(Vec::as_slice);
                s.website.get(p).map(|f| f.data.as_slice()).or_else(object)
            })
        })
    }

    /// Number of EPG objects that could not be read, and the first error.
    pub fn epg_errors(&self) -> (usize, Option<&str>) {
        let mut errors = self
            .services
            .values()
            .flat_map(|s| s.epg.values())
            .filter_map(|r| r.as_ref().err());
        let first = errors.next().map(String::as_str);
        (first.map_or(0, |_| 1) + errors.count(), first)
    }
}

/// Pick which service a data view shows: keep the user's choice while it still has
/// content, otherwise the first candidate.
pub fn choose_service(current: Option<u8>, candidates: &[u8]) -> Option<u8> {
    match current {
        Some(id) if candidates.contains(&id) => Some(id),
        _ => candidates.first().copied(),
    }
}

/// Group a Journaline list page into table rows: an item with `new_row` starts a row,
/// the following items without it are further cells of that row.
pub fn list_rows(items: &[ListItem]) -> Vec<Vec<&str>> {
    let mut rows: Vec<Vec<&str>> = Vec::new();
    for item in items {
        match rows.last_mut() {
            Some(row) if !item.new_row => row.push(&item.text),
            _ => rows.push(vec![&item.text]),
        }
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use decdrm_data::JournalineUpdate;
    use decdrm_data::journaline::{NmlObject, ObjectStatus};
    use decdrm_data::mot::{MotHeader, content_type};

    fn slide_event(name: &str) -> DataEvent {
        let mut header = MotHeader::new(content_type::IMAGE, content_type::IMAGE_PNG, 3);
        header.set_content_name(name);
        DataEvent::SlideShowImage {
            transport_id: 7,
            name: name.into(),
            mime: "image/png".into(),
            data: vec![1, 2, 3],
            header,
        }
    }

    #[test]
    fn events_reach_the_right_models() {
        let mut d = DataServices::default();
        assert!(d.is_empty());
        d.apply(1, &slide_event("a.png"), None);
        d.apply(
            2,
            &DataEvent::Journaline(JournalineUpdate {
                object: NmlObject::title_only(0, "News"),
                status: ObjectStatus::New,
            }),
            None,
        );
        d.apply(
            2,
            &DataEvent::Raw {
                user_app_id: 4,
                data_group: vec![0; 5],
            },
            None,
        );
        d.apply(
            3,
            &DataEvent::StreamData {
                user_app_id: 9,
                data: vec![0; 10],
            },
            None,
        );
        d.apply(
            3,
            &DataEvent::StreamData {
                user_app_id: 9,
                data: vec![0; 6],
            },
            None,
        );

        d.apply(
            3,
            &DataEvent::WebsiteFile {
                path: "index.html".into(),
                mime: "text/html".into(),
                data: b"<html>".to_vec(),
            },
            None,
        );

        assert_eq!(d.slideshow_ids(), vec![1]);
        assert_eq!(d.journaline_ids(), vec![2]);
        assert_eq!(d.website_ids(), vec![3]);
        assert_eq!(
            d.get(3).unwrap().website.start_page().map(|(p, _)| p),
            Some("index.html")
        );
        assert_eq!(
            d.get_mut(1).unwrap().slideshow.current().unwrap().name,
            "a.png"
        );
        assert_eq!(
            d.get_mut(2).unwrap().journaline.root().unwrap().title,
            "News"
        );
        assert_eq!(d.get_mut(2).unwrap().raw_units, 1);
        assert_eq!(d.get_mut(3).unwrap().stream_bytes, 16);
        assert_eq!(d.iter().map(|(id, _)| id).collect::<Vec<_>>(), [1, 2, 3]);
        d.clear();
        assert!(d.slideshow_ids().is_empty());
    }

    #[test]
    fn latest_stats_are_kept_per_service() {
        let mut d = DataServices::default();
        let stats = |ok, bad| {
            DataEvent::Stats(DataStats {
                packets_ok: ok,
                packets_crc_error: bad,
                ..Default::default()
            })
        };
        d.apply(1, &stats(10, 1), None);
        d.apply(2, &stats(5, 0), None);
        d.apply(1, &stats(12, 2), None); // cumulative: replaces the earlier value
        let packets = |d: &mut DataServices, id| {
            let st = d.get_mut(id).unwrap().stats.clone().unwrap();
            (st.packets_ok, st.packets_crc_error)
        };
        assert_eq!(packets(&mut d, 1), (12, 2));
        assert_eq!(packets(&mut d, 2), (5, 0));
        assert!(d.slideshow_ids().is_empty(), "statistics are not content");
    }

    #[test]
    fn guides_group_by_service() {
        let xml = |title: &str, start: &str, scope: Option<&str>| {
            let scope = scope
                .map(|s| format!(r#"<scope><serviceScope id="{s}"/></scope>"#))
                .unwrap_or_default();
            format!(
                r#"<epg><schedule>{scope}<programme><mediumName>{title}</mediumName><location><time time="{start}" duration="PT1H"/></location></programme></schedule></epg>"#
            )
        };
        let epg = |name: &str, xml: String| DataEvent::Epg {
            name: name.into(),
            xml,
        };
        let mut d = DataServices::default();
        // Named after the scope id (the receiver's naming): service D0D001. The second
        // object of the same name replaces the first.
        d.apply(
            2,
            &epg(
                "20260929d0d001P.EHB",
                xml("B", "2026-09-29T09:00:00Z", None),
            ),
            None,
        );
        d.apply(
            2,
            &epg(
                "20260929d0d001P.EHB",
                xml("A", "2026-09-29T06:00:00Z", None),
            ),
            None,
        );
        // Another object for the same service, identified by its serviceScope.
        d.apply(
            3,
            &epg("day2", xml("C", "2026-09-30T06:00:00Z", Some("d0d001"))),
            None,
        );
        d.apply(
            3,
            &epg(
                "day2-again",
                xml("C", "2026-09-30T06:00:00Z", Some("d0d001")),
            ),
            None,
        );
        // No way to tell: grouped under the carrying data service.
        d.apply(
            3,
            &epg("other", xml("D", "2026-09-30T07:00:00Z", None)),
            None,
        );
        d.apply(3, &epg("broken", "<epg><schedule></epg>".into()), None);
        let g = d.guides();
        let titles = |k: GuideKey| g[&k].iter().map(|p| p.title.clone()).collect::<Vec<_>>();
        assert_eq!(
            titles(GuideKey::Service(0xD0D001)),
            ["A", "C"],
            "sorted, duplicates removed"
        );
        assert_eq!(titles(GuideKey::Carrier(3)), ["D"]);
        assert_eq!(g.len(), 2);
        let (errors, first) = d.epg_errors();
        assert_eq!(errors, 1);
        assert!(first.is_some_and(|e| e.contains("EPG XML")), "{first:?}");
    }

    #[test]
    fn logos_find_their_station_and_picture() {
        let mut d = DataServices::default();
        let info = |ensemble: &str, id: &str| {
            let logo = |url: &str| {
                format!(r#"<mediaDescription><multimedia url="{url}" type="logo_unrestricted"/></mediaDescription>"#)
            };
            let ensemble = if ensemble.is_empty() { String::new() } else { logo(ensemble) };
            format!(
                r#"<serviceInformation><ensemble id="1">{ensemble}<service><serviceID id="{id}"/><shortName>S</shortName>{}</service></ensemble></serviceInformation>"#,
                logo("img/own.png")
            )
        };
        let epg = |xml: String| DataEvent::Epg { name: "00000000d0d001S.EHB".into(), xml };
        d.apply(1, &epg(info("all.png", "d0d001")), None);
        assert!(d.guides().is_empty(), "service information is not a programme guide");
        let url = |d: &DataServices, id| d.station(id).map(|(c, s)| (c, s.logos[0].url.clone()));
        assert_eq!(url(&d, Some(0xD0D001)), Some((1, "img/own.png".into())));
        assert_eq!(url(&d, Some(0x123)), Some((1, "all.png".into())), "the ensemble's");
        d.apply(1, &epg(info("", "d0d001")), None);
        assert_eq!(url(&d, Some(0x123)), None, "another service's logo is not used");
        d.apply(1, &epg(info("", "a name")), None);
        assert_eq!(url(&d, Some(0x123)), Some((1, "img/own.png".into())));

        let file = |path: &str, data: &[u8]| DataEvent::WebsiteFile {
            path: path.into(),
            mime: "image/png".into(),
            data: data.to_vec(),
        };
        assert_eq!(d.picture(1, "img/own.png"), None, "not received yet");
        d.apply(2, &file("img/own.png", b"two"), None);
        assert_eq!(d.picture(1, "/img/own.png"), Some(&b"two"[..]), "of another service");
        d.apply(1, &file("own.png", b"one"), None);
        assert_eq!(d.picture(1, "own.png"), Some(&b"one"[..]));
        assert_eq!(d.picture(1, "http://cnr.example/img/own.png?v=1"), Some(&b"two"[..]));
        assert_eq!(d.picture(1, "https://cnr.example/other/own.png"), Some(&b"one"[..]));
        assert_eq!(d.picture(1, "https://cnr.example"), None);
        // A picture in the EPG's own carousel.
        let mut header = MotHeader::new(content_type::IMAGE, content_type::IMAGE_PNG, 3);
        header.set_content_name("epg.png");
        d.apply(1, &DataEvent::MotObject { transport_id: 9, header, body: vec![5; 3] }, None);
        assert_eq!(d.picture(3, "epg.png"), Some(&[5u8; 3][..]));
        assert_eq!(d.get(1).unwrap().mot_objects, 1);
    }

    #[test]
    fn service_choice() {
        assert_eq!(choose_service(None, &[]), None);
        assert_eq!(choose_service(None, &[2, 3]), Some(2));
        assert_eq!(choose_service(Some(3), &[2, 3]), Some(3));
        assert_eq!(
            choose_service(Some(1), &[2, 3]),
            Some(2),
            "a vanished choice falls back"
        );
    }

    #[test]
    fn list_pages_become_rows() {
        let items = vec![
            ListItem::row("a"),
            ListItem::cell("b"),
            ListItem::row("c"),
            ListItem::cell("d"),
        ];
        assert_eq!(list_rows(&items), vec![vec!["a", "b"], vec!["c", "d"]]);
        // A leading continuation cell still opens a row.
        assert_eq!(
            list_rows(&[ListItem::cell("x"), ListItem::cell("y")]),
            vec![vec!["x", "y"]]
        );
        assert!(list_rows(&[]).is_empty());
    }
}
