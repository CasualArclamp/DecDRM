//! The local SDR: the HF bar over the full window, the IF display (48 kHz round the
//! dial) and the receiver panel. The layout and the mouse are those of DecSIG: a click
//! tunes, the wheel zooms, the right button moves the band.

use crate::bands;
use crate::settings::RadioSettings;
use crate::strip::{BAD, DIM, GOOD, HEAD, Strip, WELL, font, title};
use decdrm_engine::radio::{Control, Kind, Model, RadioLink, RadioView, SPAN_HZ, connected};
use eframe::egui::{self, Align2, Color32, CursorIcon, PointerButton, Rect, Response, RichText, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use std::sync::mpsc::{Receiver, channel};

/// Receivers for which an up-converter is usual.
const WITH_CONVERTER: [Model; 5] = [Model::RtlSdr, Model::Airspy, Model::HackRf, Model::SdrPlay, Model::RtlTcp];
/// Width of the names in the panel.
const LABEL: f32 = 84.0;
/// Seconds between two moves of the band.
const PAUSE: f64 = 0.25;
/// Seconds without a change before a new value of the digits goes to the receiver.
const SETTLE: f64 = 0.3;

/// A move of the band with the right button.
struct Pull {
    /// The frequency under the pointer at the start, Hz.
    at: f64,
    /// The band centre that the pointer asks for, Hz.
    centre: f64,
    /// The last centre that the receiver got, and the time.
    sent: (f64, f64),
    held: bool,
}

/// The DRM signal in the channel, Hz from the dial.
#[derive(Debug, Clone, Copy, Default)]
pub struct Signal {
    pub band: Option<(f64, f64)>,
    pub dc: Option<f64>,
}

pub struct RadioPanel {
    link: Option<RadioLink>,
    /// The latest state (its rows are in the strips).
    view: RadioView,
    band: Strip,
    channel: Strip,
    /// The parts on show, 0 to 1.
    part: (f64, f64),
    if_part: (f64, f64),
    pull: Option<Pull>,
    /// The digits changed at this time and the receiver does not have the value yet.
    typed: Option<f64>,
    controls: Vec<Control>,
    found: Vec<Model>,
    looking: Option<Receiver<Vec<Model>>>,
    looked: f64,
}

impl Default for RadioPanel {
    fn default() -> Self {
        Self {
            link: None,
            view: RadioView::default(),
            band: Strip::new(),
            channel: Strip::new(),
            part: (0.0, 1.0),
            if_part: (0.0, 1.0),
            pull: None,
            typed: None,
            controls: vec![],
            found: vec![],
            looking: None,
            looked: f64::NEG_INFINITY,
        }
    }
}

fn rate_text(r: f64) -> String {
    let m = r / 1e6;
    if (m - m.round()).abs() < 1e-6 { format!("{m:.0} MS/s") } else { format!("{m:.3} MS/s") }
}

/// The step of a scale that has fewer than `most` steps in `wide`, Hz.
fn step_for(wide: f64, most: f64) -> f64 {
    [1e3, 2e3, 5e3, 1e4, 2e4, 5e4, 1e5, 2e5, 5e5, 1e6, 2e6, 5e6].into_iter().find(|s| wide / s < most).unwrap_or(1e7)
}

/// The wheel zooms `part` round the pointer; `least` is the smallest part.
fn zoom(ui: &Ui, rect: Rect, x: f32, part: &mut (f64, f64), least: f64) {
    let wheel = ui.input(|i| i.smooth_scroll_delta().y);
    if wheel != 0.0 {
        let (a, b) = *part;
        let at = a + (b - a) * f64::from((x - rect.left()) / rect.width());
        let w = ((b - a) * (-f64::from(wheel) / 200.0).exp()).clamp(least, 1.0);
        let s = (at - (at - a) / (b - a) * w).clamp(0.0, 1.0 - w);
        *part = (s, s + w);
    }
}

impl RadioPanel {
    /// A new receiver, or none: forget the old band.
    pub fn start(&mut self, link: Option<RadioLink>) {
        let (found, looked) = (std::mem::take(&mut self.found), self.looked);
        *self = Self { link, found, looked, ..Self::default() };
    }

    /// The digits changed: the value goes to the receiver when they rest.
    pub fn typed(&mut self, time: f64) {
        self.typed = Some(time);
    }

    /// True once, when a typed value is ready to go to the receiver.
    pub fn settled(&mut self, time: f64) -> bool {
        self.typed.take_if(|t| time - *t > SETTLE).is_some()
    }

    /// Take the news of the receiver. Returns its dial in Hz, when it has one.
    pub fn poll(&mut self) -> Option<f64> {
        let mut v = self.link.as_ref()?.take();
        let (old, wide) = ((self.view.from, self.view.to), v.to - v.from);
        if old != (v.from, v.to) && wide > 0.0 {
            // The same width at a different place: the common part stays on show.
            let same = ((old.1 - old.0) / wide - 1.0).abs() < 1e-6;
            self.band.moved(if same { (v.from - old.0) / wide } else { 1.0 });
        }
        if self.view.tuned != v.tuned {
            self.channel.moved((v.dial_hz - self.shown_dial()) / SPAN_HZ);
        }
        self.band.push(&mut v.band_rows);
        self.channel.push(&mut v.if_rows);
        if self.view.controls != v.controls {
            self.controls.clone_from(&v.controls);
        }
        if self.view.tuned == v.tuned && !self.view.name.is_empty() {
            // The dial of the rows, also while a new one is on its way.
            v.dial_hz = self.view.dial_hz;
        }
        self.view = v;
        (!self.view.name.is_empty() && self.typed.is_none()).then(|| self.link.as_ref().map_or(0.0, RadioLink::dial_hz))
    }

    /// The dial that the channel rows belong to.
    fn shown_dial(&self) -> f64 {
        self.view.dial_hz
    }

    /// The HF bar. Returns a new dial, Hz.
    pub fn hf_bar(&mut self, ui: &mut Ui, rect: Rect, dial: f64) -> Option<f64> {
        // The band names and the scale are below the picture.
        let (names, scale) = (13.0, 14.0);
        let pic = Rect::from_min_max(rect.min, pos2(rect.right(), rect.bottom() - names - scale));
        let row = Rect::from_x_y_ranges(rect.x_range(), pic.bottom()..=pic.bottom() + names);
        let p = ui.painter_at(rect);
        let (from, to) = (self.view.from, self.view.to);
        if to <= from {
            p.rect_filled(pic, 0.0, WELL);
            let t = if self.link.is_some() { "Opening the receiver" } else { "Select the receiver and the frequency, then Start" };
            p.text(pic.center(), Align2::CENTER_CENTER, t, font(12.0), DIM);
            title(&p, pic, "HF");
            return None;
        }
        // The picture follows the pointer at once. The receiver comes a moment later.
        let late = self.pull.as_ref().map_or(0.0, |p| (p.centre - (from + to) / 2.0) / (to - from));
        let (a, b) = (self.part.0 + late, self.part.1 + late);
        self.band.draw(ui, pic, (a, b), 0.25);
        let wide = (b - a) * (to - from);
        let hz = |x: f32| from + (to - from) * a + wide * f64::from((x - pic.left()) / pic.width());
        let x_of = |f: f64| pic.left() + ((f - hz(pic.left())) / wide) as f32 * pic.width();
        let p = ui.painter_at(rect);
        // The scale, in MHz.
        let weak = ui.visuals().weak_text_color();
        let step = step_for(wide, 18.0);
        let mut f = (hz(pic.left()) / step).ceil() * step;
        while f <= hz(pic.right()) {
            let x = x_of(f);
            p.line_segment([pos2(x, row.bottom()), pos2(x, row.bottom() + 3.0)], Stroke::new(1.0, weak));
            let digits = if step >= 1e6 { 0 } else if step >= 1e4 { 2 } else { 3 };
            let t = format!("{:.digits$}", f / 1e6);
            let half = t.len() as f32 * 3.0;
            p.text(pos2(x.clamp(rect.left() + half, rect.right() - half), rect.bottom()), Align2::CENTER_BOTTOM, t, font(9.0), weak);
            f += step;
        }
        for b in &bands::BANDS {
            let r = Rect::from_x_y_ranges(x_of(b.from * 1e3)..=x_of(b.to * 1e3), row.top() + 1.0..=row.bottom()).intersect(rect);
            if r.width() < 1.0 {
                continue;
            }
            p.rect_filled(r, 0.0, b.kind.colour());
            // The longest name that has space.
            let fit = b.names().into_iter().map(|n| p.layout_no_wrap(n, font(9.0), Color32::WHITE)).find(|g| g.size().x + 2.0 <= r.width());
            if let Some(g) = fit {
                p.galley(r.center() - g.size() / 2.0, g, Color32::WHITE);
            }
        }
        // The channel of the decoder.
        let channel = |f: f64, c: Color32| {
            let (x, half) = (x_of(f), ((SPAN_HZ / wide) as f32 * pic.width() / 2.0).max(4.0));
            let r = Rect::from_x_y_ranges(x - half..=x + half, pic.top() + 0.5..=pic.bottom() - 0.5);
            p.rect_stroke(r, 0.0, Stroke::new(1.0, c), StrokeKind::Inside);
            p.rect_filled(Rect::from_x_y_ranges(r.x_range(), pic.top()..=pic.top() + 3.0), 0.0, c);
        };
        channel(dial, GOOD);
        title(&p, pic, &format!("HF  {:.3} to {:.3} MHz", hz(pic.left()).max(0.0) / 1e6, hz(pic.right()) / 1e6));
        let hit = ui.interact(pic.union(row), ui.id().with("hf_bar"), Sense::click_and_drag()).on_hover_cursor(CursorIcon::Crosshair);
        if let Some(q) = hit.hover_pos() {
            let khz = hz(q.x) / 1000.0;
            let name = bands::at(khz).map_or(String::new(), |b| b.names()[0].clone() + "  ");
            p.line_segment([pos2(q.x, pic.top()), pos2(q.x, pic.bottom())], Stroke::new(1.0, Color32::from_white_alpha(70)));
            p.text(pic.right_top() + vec2(-5.0, 2.0), Align2::RIGHT_TOP, format!("{name}{khz:.0} kHz"), font(11.0), Color32::WHITE);
            zoom(ui, pic, q.x, &mut self.part, 400.0 / self.band.bins().max(400) as f64);
        }
        self.pull(ui, &hit, &hz);
        // A new station starts the decoder afresh, so a drag tunes at its end.
        let q = hit.interact_pointer_pos()?;
        let f = (hz(q.x.clamp(pic.left(), pic.right())) / 1000.0).round().max(1.0) * 1000.0;
        if hit.dragged_by(PointerButton::Primary) {
            channel(f, HEAD);
        }
        (hit.clicked() || hit.drag_stopped_by(PointerButton::Primary)).then_some(f)
    }

    /// The right button takes the band and moves it. `hz` gives the frequency at a place.
    fn pull(&mut self, ui: &Ui, hit: &Response, hz: &dyn Fn(f32) -> f64) {
        let (from, to, fixed) = (self.view.from, self.view.to, self.view.fixed);
        let (now, middle) = (ui.input(|i| i.time), (from + to) / 2.0);
        if hit.drag_started_by(PointerButton::Secondary)
            && let Some(q) = ui.input(|i| i.pointer.press_origin())
        {
            let centre = self.pull.as_ref().map_or(middle, |p| p.centre);
            self.pull = Some(Pull { at: hz(q.x), centre, sent: (middle, f64::NEG_INFINITY), held: true });
        }
        let Some(p) = self.pull.as_mut() else { return };
        ui.ctx().request_repaint();
        p.held = hit.dragged_by(PointerButton::Secondary);
        if let Some(q) = hit.interact_pointer_pos().filter(|_| p.held) {
            ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
            let step = p.at - hz(q.x);
            if fixed {
                // This receiver has no centre to move: only the zoomed part moves.
                let (a, b) = self.part;
                let s = (a + step / (to - from)).clamp(0.0, 1.0 - (b - a));
                self.part = (s, s + b - a);
                return;
            }
            p.centre = (p.centre + step).max(0.0);
        }
        let news = !fixed && (p.centre - p.sent.0).abs() > 500.0;
        if news && now - p.sent.1 > PAUSE {
            p.sent = (p.centre, now);
            if let Some(l) = &self.link {
                l.set_middle(p.centre);
            }
        } else if !p.held && !news && ((p.centre - middle).abs() < 1000.0 || now - p.sent.1 > 1.0) {
            // The receiver is there, or it cannot go there.
            self.pull = None;
        }
    }

    /// The IF display. Returns a new dial, Hz.
    pub fn if_display(&mut self, ui: &mut Ui, rect: Rect, signal: Signal) -> Option<f64> {
        let pic = Rect::from_min_max(rect.min, pos2(rect.right(), rect.bottom() - 14.0));
        if self.channel.bins() == 0 && self.view.name.is_empty() {
            let p = ui.painter_at(rect);
            p.rect_filled(pic, 0.0, WELL);
            title(&p, pic, "IF");
            return None;
        }
        let part = self.if_part;
        self.channel.draw(ui, pic, part, 0.08);
        let (dial, wide) = (self.shown_dial(), (part.1 - part.0) * SPAN_HZ);
        let first = (part.0 - 0.5) * SPAN_HZ;
        // Hz from the dial.
        let hz = |x: f32| first + wide * f64::from((x - pic.left()) / pic.width());
        let x_of = |f: f64| pic.left() + ((f - first) / wide) as f32 * pic.width();
        let p = ui.painter_at(rect);
        let weak = ui.visuals().weak_text_color();
        let step = step_for(wide, f64::from(pic.width() / 60.0).max(3.0));
        let mut f = ((dial + first) / step).ceil() * step;
        while f <= dial + hz(pic.right()) {
            let x = x_of(f - dial);
            p.line_segment([pos2(x, pic.bottom()), pos2(x, pic.bottom() + 3.0)], Stroke::new(1.0, weak));
            let t = format!("{:.0}", f / 1000.0);
            let half = t.len() as f32 * 3.0;
            p.text(pos2(x.clamp(rect.left() + half, rect.right() - half), rect.bottom()), Align2::CENTER_BOTTOM, t, font(9.0), weak);
            f += step;
        }
        if let Some((lo, hi)) = signal.band {
            let r = Rect::from_x_y_ranges(x_of(lo)..=x_of(hi), pic.y_range());
            p.rect_filled(r.with_max_y(pic.top() + 3.0), 0.0, GOOD);
            for x in [r.left(), r.right()] {
                p.line_segment([pos2(x, pic.top()), pos2(x, pic.bottom())], Stroke::new(1.0, GOOD.gamma_multiply(0.7)));
            }
            let g = p.layout_no_wrap(format!("DRM {:.1} kHz", (hi - lo) / 1e3), font(10.0), GOOD);
            let at = pos2(r.right() + 5.0, pic.top() + 3.0);
            p.rect_filled(Rect::from_min_size(at, g.size()), 0.0, WELL);
            p.galley(at, g, GOOD);
        }
        // The dial, and the DC carrier of the signal.
        p.extend(egui::Shape::dashed_line(&[pos2(x_of(0.0), pic.top()), pos2(x_of(0.0), pic.bottom())], Stroke::new(1.0, Color32::from_white_alpha(110)), 4.0, 4.0));
        if let Some(dc) = signal.dc {
            p.extend(egui::Shape::dashed_line(&[pos2(x_of(dc), pic.top()), pos2(x_of(dc), pic.bottom())], Stroke::new(1.0, HEAD), 4.0, 3.0));
        }
        title(&p, pic, &format!("IF  {:.0} kHz", wide / 1e3));
        let hit = ui.interact(pic, ui.id().with("if_display"), Sense::click()).on_hover_cursor(CursorIcon::Crosshair);
        let q = hit.hover_pos()?;
        let khz = ((dial + hz(q.x)) / 1000.0).round().max(1.0);
        p.line_segment([pos2(q.x, pic.top()), pos2(q.x, pic.bottom())], Stroke::new(1.0, Color32::from_white_alpha(70)));
        p.text(pic.right_top() + vec2(-5.0, 2.0), Align2::RIGHT_TOP, format!("{khz:.0} kHz"), font(11.0), Color32::WHITE);
        zoom(ui, pic, q.x, &mut self.if_part, 0.1);
        hit.clicked().then_some(khz * 1000.0)
    }

    /// Find the connected receivers on a thread, each 3 s.
    fn look(&mut self, time: f64, settings: &mut RadioSettings) {
        if let Some(l) = self.looking.as_ref().and_then(|l| l.try_recv().ok()) {
            self.looking = None;
            if let (true, Some(m)) = (settings.receiver.is_empty(), l.first()) {
                settings.receiver = m.key().into();
            }
            self.found = l;
        }
        if self.looking.is_none() && time - self.looked > 3.0 {
            self.looked = time;
            let (tell, l) = channel();
            std::thread::spawn(move || {
                let _ = tell.send(connected());
            });
            self.looking = Some(l);
        }
    }

    /// The receiver panel. True: start the receiver, also again with new values.
    pub fn panel(&mut self, ui: &mut Ui, settings: &mut RadioSettings, running: bool, error: Option<&str>) -> bool {
        self.look(ui.input(|i| i.time), settings);
        let before = (settings.model(), settings.rate_msps);
        let mut start = false;
        ui.horizontal(|ui| {
            ui.label(RichText::new("RADIO").color(HEAD).strong());
            let b = ui.add_enabled(settings.missing().is_none(), egui::Button::new(if running { "Start again" } else { "Start" }));
            start = b.on_disabled_hover_text(settings.missing().unwrap_or_default()).clicked();
            if running && !self.view.name.is_empty() {
                let t = format!("{}, {} blocks lost", self.view.name, self.view.lost);
                let t = RichText::new(t).small().weak();
                ui.add(egui::Label::new(if self.view.lost > 0 { t.color(HEAD) } else { t }).truncate());
            }
        });
        egui::ScrollArea::vertical().id_salt("radio_panel").auto_shrink(false).show(ui, |ui| {
            if let Some(e) = error {
                ui.colored_label(BAD, e);
            }
            row(ui, "Receiver", |ui| {
                let now = settings.model();
                egui::ComboBox::from_id_salt("radio_model").width(ui.available_width() - 8.0).selected_text(now.name()).show_ui(ui, |ui| {
                    for m in Model::ALL {
                        let is = self.found.contains(&m);
                        let t = if is { format!("{} (connected)", m.name()) } else { m.name().into() };
                        let t = if is { RichText::new(t).color(GOOD) } else { RichText::new(t) };
                        if ui.selectable_label(m == now, t).clicked() {
                            settings.receiver = m.key().into();
                        }
                    }
                });
            });
            let model = settings.model();
            if model != before.0 {
                settings.rate_msps = 0.0;
            }
            if model == Model::Rx888 {
                row(ui, "Firmware", |ui| {
                    if ui.button("Select").on_hover_text("The RX-888 needs its firmware image (an FX3 .img file).").clicked()
                        && let Some(p) = rfd::FileDialog::new().add_filter("FX3 image", &["img"]).pick_file()
                    {
                        settings.firmware = Some(p);
                    }
                    let n = settings.firmware.as_ref().and_then(|p| p.file_name()).map_or("no file".into(), |n| n.to_string_lossy().into_owned());
                    ui.add(egui::Label::new(RichText::new(n).weak()).truncate());
                });
            }
            if model.network() {
                let hint = if model == Model::RtlTcp { "host:1234" } else { "host:5259" };
                row(ui, "Address", |ui| {
                    ui.add(egui::TextEdit::singleline(&mut settings.address).hint_text(hint).desired_width(ui.available_width() - 8.0));
                });
            }
            let converter = WITH_CONVERTER.contains(&model);
            if converter || !model.rates().is_empty() {
                row(ui, if model.rates().is_empty() { "Up-converter" } else { "Rate" }, |ui| {
                    if let Some(first) = model.rates().first() {
                        let now = if settings.rate_msps > 0.0 { settings.rate_msps * 1e6 } else { *first };
                        egui::ComboBox::from_id_salt("radio_rate").width(96.0).selected_text(rate_text(now)).show_ui(ui, |ui| {
                            for r in model.rates() {
                                ui.selectable_value(&mut settings.rate_msps, *r / 1e6, rate_text(*r));
                            }
                        });
                    }
                    if converter {
                        ui.add(egui::DragValue::new(&mut settings.converter_mhz).range(0.0..=1000.0).speed(0.0).max_decimals(4).suffix(" MHz")
                            .custom_formatter(|v, _| if v == 0.0 { "no converter, 0".into() } else { format!("{v}") }))
                            .on_hover_text("The frequency of an external up-converter, for example 120 or 125 (0: none). Then select Start.");
                    }
                });
            }
            if running {
                self.controls(ui, settings);
            }
        });
        // A new rate needs a new start. A new receiver waits for the button.
        start || (running && before.0 == settings.model() && before.1 != settings.rate_msps)
    }

    fn controls(&mut self, ui: &mut Ui, settings: &mut RadioSettings) {
        for c in &mut self.controls {
            let mut changed = false;
            row(ui, c.name, |ui| match &c.kind {
                Kind::Slider { min, max, step, unit } => {
                    ui.spacing_mut().slider_width = (ui.available_width() - 82.0).clamp(60.0, 240.0);
                    let digits = usize::from(*step < 1.0);
                    let s = egui::Slider::new(&mut c.value, *min..=*max).step_by(*step).fixed_decimals(digits).suffix(format!(" {unit}"));
                    changed = ui.add(s).changed();
                }
                Kind::Switch => {
                    let on = c.value > 0.5;
                    if ui.selectable_label(on, if on { "On" } else { "Off" }).clicked() {
                        (c.value, changed) = (f64::from(u8::from(!on)), true);
                    }
                }
                Kind::Choice(of) => {
                    let mut k = (c.value as usize).min(of.len().saturating_sub(1));
                    let old = k;
                    egui::ComboBox::from_id_salt(c.key).width(130.0).selected_text(of.get(k).map_or("", String::as_str)).show_ui(ui, |ui| {
                        for (i, t) in of.iter().enumerate() {
                            ui.selectable_value(&mut k, i, t);
                        }
                    });
                    (c.value, changed) = (k as f64, k != old);
                }
            });
            if changed {
                if let Some(l) = &self.link {
                    l.set_control(c.key, c.value);
                }
                settings.keep(c.key, c.value);
            }
        }
    }
}

fn row(ui: &mut Ui, name: &str, f: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(vec2(LABEL, 18.0), Sense::hover());
        ui.painter().text(r.left_center(), Align2::LEFT_CENTER, name, egui::TextStyle::Body.resolve(ui.style()), ui.visuals().weak_text_color());
        f(ui);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Event, Modifiers, Pos2};

    const DIAL: f64 = 13_835_000.0;

    fn panel() -> RadioPanel {
        let view = RadioView { name: "Test".into(), from: 13e6, to: 15e6, dial_hz: DIAL, ..RadioView::default() };
        let mut r = RadioPanel { view, ..RadioPanel::default() };
        r.band.push(&mut vec![vec![1.0; 8192]]);
        r.channel.push(&mut vec![vec![1.0; 4096]]);
        r
    }

    /// Give the displays the events of each frame: the HF bar at y 0 to 127 and the IF
    /// display at y 130 to 244, both 1000 wide. Returns the new dials.
    fn run(r: &mut RadioPanel, frames: Vec<Vec<Event>>) -> Vec<f64> {
        let ctx = egui::Context::default();
        let mut dials = vec![];
        for events in [vec![vec![]; 2], frames, vec![vec![]]].concat() {
            let input = egui::RawInput {
                events,
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 400.0))),
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                dials.extend(r.hf_bar(ui, Rect::from_min_max(pos2(0.0, 0.0), pos2(1000.0, 127.0)), DIAL));
                dials.extend(r.if_display(ui, Rect::from_min_max(pos2(0.0, 130.0), pos2(1000.0, 244.0)), Signal::default()));
            });
            out.textures_delta.clear();
        }
        dials
    }

    fn button(pos: Pos2, button: PointerButton, pressed: bool) -> Vec<Event> {
        vec![Event::PointerMoved(pos), Event::PointerButton { pos, button, pressed, modifiers: Modifiers::NONE }]
    }

    fn click(pos: Pos2) -> Vec<Vec<Event>> {
        vec![vec![Event::PointerMoved(pos)], button(pos, PointerButton::Primary, true), button(pos, PointerButton::Primary, false)]
    }

    #[test]
    fn a_click_tunes_to_the_frequency_under_the_pointer() {
        assert_eq!(run(&mut panel(), click(pos2(250.0, 50.0))), [13_500_000.0]);
        // 48 kHz over 1000 points: 250 points right of the dial are 12 kHz.
        assert_eq!(run(&mut panel(), click(pos2(750.0, 170.0))), [DIAL + 12_000.0]);
    }

    #[test]
    fn a_drag_tunes_one_time_at_its_end() {
        let (a, b) = (pos2(250.0, 50.0), pos2(500.0, 50.0));
        let left = PointerButton::Primary;
        let frames = vec![button(a, left, true), vec![Event::PointerMoved(pos2(300.0, 50.0))], vec![Event::PointerMoved(b)], button(b, left, false)];
        assert_eq!(run(&mut panel(), frames), [14_000_000.0]);
    }

    #[test]
    fn the_right_button_moves_the_band_and_not_the_dial() {
        let (a, b) = (pos2(500.0, 50.0), pos2(600.0, 50.0));
        let right = PointerButton::Secondary;
        let mut r = panel();
        let dials = run(&mut r, vec![button(a, right, true), vec![Event::PointerMoved(pos2(550.0, 50.0))], vec![Event::PointerMoved(b)], vec![]]);
        assert!(dials.is_empty());
        // 100 of 1000 points to the right: the centre goes 200 kHz down.
        let centre = r.pull.as_ref().unwrap().centre;
        assert!((centre - 13.8e6).abs() < 2_000.0, "{centre}");
    }

    #[test]
    fn the_digits_wait_until_they_rest() {
        let mut r = panel();
        r.typed(10.0);
        assert!(!r.settled(10.1) && r.settled(10.4) && !r.settled(11.0));
    }
}
