//! The signal card: lock strip, margin bar and the stages of the decoder, in the style of
//! DecSAT. It is at the top of the side panel, whatever the source is.

use super::{Palette, led, led_color, section, value};
use crate::indicators::{Led, fmt_db, fmt_interleaving, fmt_msc_mode, fmt_sdc_mode, fmt_time, msc_help};
use crate::margin;
use crate::receiver::RxSession;
use decdrm_core::rx::RxState;
use decdrm_engine::decdrm_kiwi::{KiwiState, KiwiStatus};
use eframe::egui::{self, Align2, Color32, FontId, Rect, RichText, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use std::fmt::Write as _;

/// The card, for the top of the side panel. `khz` is the frequency received, if known.
pub fn show(ui: &mut Ui, rx: &RxSession, khz: Option<f64>) {
    let pal = Palette::for_ui(ui);
    let snap = &rx.snap;
    section(ui, "DECODER SIGNAL");
    lock_strip(ui, rx, khz, &pal);
    ui.add_space(2.0);
    margin_block(ui, rx, &pal);
    ui.add_space(2.0);
    stages(ui, rx);
    ui.horizontal_wrapped(|ui| input(ui, snap));
    if let Some(err) = &snap.error {
        ui.colored_label(pal.error, format!("Engine error: {err}"));
    }
}

/// What the receiver does, in one word, and its colour.
fn state(rx: &RxSession) -> (&'static str, Led) {
    if !rx.is_running() {
        let over = rx.snap.stopped || rx.snap.error.is_some();
        return (if over { "STOPPED" } else { "IDLE" }, Led::Off);
    }
    if rx.is_stopping() {
        return ("STOPPING", Led::Off);
    }
    match rx.snap.rx.state {
        RxState::Acquisition => ("SEARCHING", Led::Red),
        RxState::Tracking => ("TRACKING", Led::Yellow),
        RxState::Locked => ("LOCKED", Led::Green),
    }
}

fn state_color(led: Led, ui: &Ui, pal: &Palette) -> Color32 {
    match led {
        Led::Green => pal.good,
        Led::Yellow => pal.weak,
        Led::Red => pal.bad,
        Led::Off => ui.visuals().weak_text_color(),
    }
}

/// The strip with the mode, the frequency and the bandwidth, in the colour of the state.
fn lock_strip(ui: &mut Ui, rx: &RxSession, khz: Option<f64>, pal: &Palette) {
    let r = &rx.snap.rx;
    let (word, led) = state(rx);
    let color = state_color(led, ui, pal);
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 42.0), Sense::hover());
    let p = ui.painter_at(rect);
    p.rect(rect, 1.0, color.gamma_multiply(0.18), Stroke::new(1.0, color), StrokeKind::Inside);
    let text = ui.visuals().strong_text_color();
    let weak = ui.visuals().text_color();
    let (left, right) = (rect.left() + 8.0, rect.right() - 8.0);
    let (y1, y2) = (rect.top() + 12.0, rect.bottom() - 12.0);
    let inverted = if r.inverted { " · inverted" } else { "" };
    let title = r.mode.map_or_else(|| "DRM30".to_string(), |m| format!("DRM30 · mode {m}{inverted}"));
    p.text(pos2(left, y1), Align2::LEFT_CENTER, title, FontId::proportional(13.0), text);
    p.text(pos2(right, y1), Align2::RIGHT_CENTER, word, FontId::proportional(12.0), color);
    let mut x = left;
    let mut figure = |v: String, unit: &str| {
        let a = p.text(pos2(x, y2), Align2::LEFT_CENTER, v, FontId::monospace(16.0), text);
        let b = p.text(pos2(a.right() + 4.0, y2 + 1.0), Align2::LEFT_CENTER, unit, FontId::proportional(11.0), weak);
        x = b.right() + 14.0;
    };
    if let Some(f) = khz {
        figure(format!("{:.3}", f).trim_end_matches('0').trim_end_matches('.').to_string(), "kHz");
    }
    if let Some(o) = r.occupancy {
        figure(format!("{}", o.bandwidth_khz()), "kHz wide");
    }
    let pos = rx.snap.input.position_s;
    if rx.is_running() || pos > 0.0 {
        p.text(pos2(right, y2), Align2::RIGHT_CENTER, fmt_time(pos), FontId::monospace(12.0), weak);
    }
    let occupancy = r.occupancy.map_or_else(String::new, |o| format!("Spectrum occupancy {}. ", o.value()));
    let flip = if r.inverted { "The spectrum is mirrored (found by auto-flip). " } else { "" };
    response.on_hover_text(format!("{occupancy}{flip}At the right: the time of the signal received."));
}

/// The coding, the margin, and a bar of the SNR with a mark at what the coding needs.
fn margin_block(ui: &mut Ui, rx: &RxSession, pal: &Palette) {
    /// SNR at the right end of the bar, dB.
    const FULL_DB: f64 = 30.0;
    let snap = &rx.snap;
    let on = rx.is_running() && snap.rx.state != RxState::Acquisition;
    let snr = snap.rx.snr_db.filter(|s| on && s.is_finite());
    let coding = snap.msc_config.filter(|_| on);
    let needed = coding.as_ref().and_then(margin::needed_db);
    let over = snr.zip(needed).map(|(s, n)| s - n);
    let color = state_color(margin::light(over, rx.indicators.leds.msc), ui, pal);
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 50.0), Sense::hover());
    let p = ui.painter_at(rect);
    let weak = ui.visuals().weak_text_color();
    let head = match (&coding, &snap.channel) {
        (Some(c), _) => format!("{} · {}", fmt_msc_mode(c.mode), margin::protection_text(c)),
        (None, Some(c)) if on => fmt_msc_mode(c.msc_mode).to_string(),
        _ => "–".into(),
    };
    p.text(rect.left_top() + vec2(0.0, 10.0), Align2::LEFT_CENTER, head, FontId::proportional(19.0), color);
    let text = over.map_or_else(|| "–".into(), |m| format!("{m:+.1} dB"));
    p.text(rect.right_top() + vec2(0.0, 10.0), Align2::RIGHT_CENTER, text, FontId::monospace(16.0), color);
    let bar = Rect::from_min_size(rect.left_top() + vec2(0.0, 24.0), vec2(rect.width(), 8.0));
    p.rect_filled(bar, 2.0, pal.track);
    let at = |db: f64| bar.left() + bar.width() * (db / FULL_DB).clamp(0.0, 1.0) as f32;
    if let Some(s) = snr {
        // Without the coding there is no margin yet, but the SNR is known.
        let fill = if over.is_some() { color } else { ui.visuals().selection.bg_fill };
        p.rect_filled(Rect::from_min_max(bar.min, pos2(at(s), bar.bottom())), 2.0, fill);
    }
    if let Some(n) = needed {
        let tick = Rect::from_center_size(pos2(at(n), bar.center().y), vec2(2.0, 14.0));
        p.rect_filled(tick, 0.0, ui.visuals().strong_text_color());
    }
    let small = FontId::proportional(12.0);
    p.text(rect.left_bottom() + vec2(0.0, -6.0), Align2::LEFT_CENTER, format!("SNR {}", fmt_db(snr)), small.clone(), weak);
    if let Some(n) = needed {
        p.text(rect.right_bottom() + vec2(0.0, -6.0), Align2::RIGHT_CENTER, format!("needs {n:.1} dB"), small, weak);
    }
    response.on_hover_text(
        "The margin: the SNR of the signal above the SNR that its coding needs on a steady channel (the white mark). \
         Amber: less than 3 dB, or some frames are lost. Red: too little, or all frames are lost. A signal with strong \
         fading needs more than the mark shows.",
    );
}

/// One row: light, name, figures. The help shows on hover, with the figures in full.
fn stage(ui: &mut Ui, led: Led, name: &str, text: String, help: &str) {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 17.0), Sense::hover());
    let y = rect.center().y;
    let p = ui.painter_at(rect);
    p.circle_filled(pos2(rect.left() + 5.0, y), 4.0, led_color(led, ui.visuals().dark_mode));
    let font = FontId::proportional(13.0);
    p.text(pos2(rect.left() + 16.0, y), Align2::LEFT_CENTER, name, font.clone(), ui.visuals().text_color());
    let mut job = egui::text::LayoutJob::simple_singleline(text.clone(), font, ui.visuals().weak_text_color());
    job.wrap = egui::text::TextWrapping::truncate_at_width(rect.width() - 64.0);
    let galley = p.layout_job(job);
    p.galley(pos2(rect.left() + 64.0, y - galley.size().y / 2.0), galley, ui.visuals().weak_text_color());
    response.on_hover_text(format!("{name}: {}. {text}\n{help}", led.word()));
}

/// Good and bad blocks: `99.8 % good · 2 failed`.
fn share(ok: u64, bad: u64) -> String {
    if ok + bad == 0 {
        return "–".into();
    }
    // Rounded down: 100 % means that no block failed.
    let percent = (1000.0 * ok as f64 / (ok + bad) as f64).floor() / 10.0;
    format!("{percent:.1} % good · {bad} failed")
}

/// The stages of the decoder, in the order of the signal.
fn stages(ui: &mut Ui, rx: &RxSession) {
    let snap = &rx.snap;
    let r = &snap.rx;
    let leds = rx.indicators.leds;
    ui.spacing_mut().item_spacing.y = 1.0;
    if snap.input.mdi.is_none() {
        let level = snap.input.level_dbfs.filter(|_| rx.is_running()).map_or_else(|| "–".to_string(), |l| format!("{l:.1} dBFS"));
        let dc = r.dc_frequency_hz.map_or_else(String::new, |f| format!(" · DC {f:+.1} Hz"));
        let help = "The RMS level of the input (not silent, not clipped), and the DRM DC carrier in the input spectrum.";
        stage(ui, leds.input, "Signal", level + &dc, help);
    }
    // One light for the two synchronisations: the worse of them.
    let sync = match (leds.time_sync, leds.frame_sync) {
        (Led::Green, f) => f,
        (t, _) => t,
    };
    let figures = if r.mode.is_some() {
        format!("Doppler {:.2} Hz · delay {:.2} ms · SRO {:+.2} Hz", r.doppler_hz, r.delay_ms, r.sro_hz)
    } else {
        "–".into()
    };
    let help = format!(
        "Symbol timing: {}. Frame synchronisation from the time-reference pilots: {}. SRO is the sample-rate offset that \
         the receiver corrects, at 48 kHz.",
        leds.time_sync.word(),
        leds.frame_sync.word()
    );
    stage(ui, sync, "Sync", figures, &help);
    stage(ui, leds.fac, "FAC", share(r.fac_ok, r.fac_bad), "The fast access channel, from its CRC. The light shows the last 1.3 s.");
    let mut sdc = share(r.sdc_ok, r.sdc_bad);
    let mut msc = share(snap.msc.ok, snap.msc.bad);
    if let Some(c) = &snap.channel {
        let (word, _) = fmt_interleaving(c.interleaving);
        let _ = write!(sdc, " · {}", fmt_sdc_mode(c.sdc_mode));
        let _ = write!(msc, " · {word} interleaving");
    }
    stage(ui, leds.sdc, "SDC", sdc, "The service description channel, from its CRC. The light shows the last 2.5 s.");
    let help = msc_help(&snap.msc) + snap.channel.as_ref().map_or("", |c| fmt_interleaving(c.interleaving).1);
    stage(ui, leds.msc, "MSC", msc, &help);
    let mer = format!("{} · weighted {}", fmt_db(r.mer_db), fmt_db(r.wmer_db));
    let light = if r.mer_db.is_some() { leds.msc } else { Led::Off };
    stage(ui, light, "MER", mer, "Modulation error ratio of the MSC cells. The weighted value counts the faded carriers less.");
    let a = &snap.audio;
    stage(ui, leds.audio, "Audio", share(a.frames_ok, a.frames_bad), "The audio frames of the selected service, from their CRC.");
}

/// The input: progress of a recording, or the link to a KiwiSDR or an MDI/RSCI source.
fn input(ui: &mut Ui, snap: &decdrm_engine::Snapshot) {
    if let Some(m) = &snap.input.mdi {
        return mdi_status(ui, m);
    }
    if let Some(k) = &snap.input.kiwi {
        match &snap.input.kiwi2 {
            Some(k2) => {
                kiwi_status(ui, "KiwiSDR 1", k);
                kiwi_status(ui, "KiwiSDR 2", k2);
            }
            None => kiwi_status(ui, "KiwiSDR", k),
        }
        if let Some(d) = &snap.diversity {
            diversity_status(ui, d);
        }
        return;
    }
    let info = &snap.input.info;
    if info.name.is_empty() {
        return;
    }
    let text = format!("{} ({} Hz, {} ch)", info.name, info.sample_rate, info.channels);
    match info.duration_s.filter(|d| *d > 0.0) {
        Some(total) => {
            let pos = snap.input.position_s;
            let bar = egui::ProgressBar::new((pos / total).clamp(0.0, 1.0) as f32)
                .desired_width(ui.available_width())
                .text(format!("{} / {}", fmt_time(pos), fmt_time(total)));
            ui.add(bar).on_hover_text(text);
        }
        None => {
            ui.add(egui::Label::new(RichText::new(&text).weak().small()).truncate()).on_hover_text(text);
        }
    }
}

/// A KiwiSDR input (`label`: "KiwiSDR", or "KiwiSDR 1"/"2" in diversity reception):
/// connection state, S-meter and the receiver's name (details on hover).
fn kiwi_status(ui: &mut Ui, label: &str, k: &KiwiStatus) {
    let light = match k.state {
        KiwiState::Streaming => Led::Green,
        KiwiState::Connecting | KiwiState::Reconnecting => Led::Yellow,
        KiwiState::Failed => Led::Red,
        KiwiState::Stopped => Led::Off,
    };
    led(ui, light, &format!("{label} {}", k.state), "State of the connection to the KiwiSDR");
    value(ui, "S-meter", k.rssi_dbm.map_or_else(|| "–".to_string(), |r| format!("{r:.0} dBm")))
        .on_hover_text("Signal level in the KiwiSDR's passband");
    let mut details = vec![format!("{} at {:.3} kHz", k.address, k.freq_khz)];
    details.extend(k.location.clone());
    if let Some(v) = &k.version {
        details.push(format!("firmware {v}"));
    }
    if let Some(r) = k.sample_rate {
        details.push(format!("{r:.3} Hz I/Q"));
    }
    if k.adc_overflows > 0 {
        details.push(format!("ADC overloads in {} blocks", k.adc_overflows));
    }
    if k.reconnects > 0 {
        details.push(format!("reconnected {} times", k.reconnects));
    }
    if let Some(e) = &k.error {
        details.push(e.clone());
    }
    let name = k.name.clone().unwrap_or_else(|| k.address.clone());
    ui.add(egui::Label::new(RichText::new(name).weak()).truncate()).on_hover_text(details.join("\n"));
}

/// An MDI/RSCI input: the link (frames, losses), the protocol and the RSCI receiver's
/// level, frequency and name; the details on hover.
fn mdi_status(ui: &mut Ui, m: &decdrm_engine::MdiStatus) {
    let s = &m.stats;
    let r = &m.rsci;
    let light = if s.frames == 0 { Led::Yellow } else { Led::Green };
    let name = m.protocol.as_deref().unwrap_or("MDI/RSCI");
    led(ui, light, name, "MDI/RSCI frames arriving (yellow: none yet)");
    let lost = if s.lost > 0 { format!(" ({} lost)", s.lost) } else { String::new() };
    value(ui, "Frames", format!("{}{lost}", s.frames)).on_hover_text("Multiplex frames received (and missing, by their frame count)");
    if let Some(dbuv) = r.signal_dbuv {
        value(ui, "Signal", format!("{dbuv:.1} dBµV")).on_hover_text("Signal strength at the RSCI receiver");
    }
    if let Some(f) = r.frequency_hz {
        value(ui, "Freq", format!("{:.1} kHz", f64::from(f) / 1000.0)).on_hover_text("Frequency the RSCI receiver is tuned to");
    }
    let mut details = vec![format!("From {}", m.origin)];
    if let Some(l) = &m.local {
        details.push(format!("Listening on {l}"));
    }
    if let Some(sender) = &m.sender {
        details.push(format!("Sender {sender}"));
    }
    if let Some(p) = r.profile {
        details.push(format!("RSCI profile {p}"));
    }
    if let Some(d) = &r.demodulation {
        details.push(format!("Demodulation {}", d.trim_end_matches('_')));
    }
    if let Some(b) = r.bandwidth_khz {
        details.push(format!("Filter {b:.1} kHz"));
    }
    if let Some(sv) = r.service {
        details.push(format!("Service {sv} selected at the receiver"));
    }
    if let Some(e) = &r.audio_frame_errors {
        details.push(format!("Audio frames at the receiver: {} of {} bad", e.iter().filter(|b| **b).count(), e.len()));
    }
    if let Some(g) = &r.gps
        && let (Some(lat), Some(lon)) = (g.latitude, g.longitude)
    {
        details.push(format!("GPS {lat:.4}°, {lon:.4}°{}", g.satellites.map(|n| format!(", {n} satellites")).unwrap_or_default()));
    }
    details.push(format!(
        "Packets {}, AF errors {}, repeats dropped {}, foreign {}",
        s.packets, s.af_errors, s.repeats, s.foreign
    ));
    if s.pft.fragments > 0 {
        details.push(format!(
            "PFT: {} fragments, {} packets rebuilt by Reed–Solomon, {} lost",
            s.pft.fragments, s.pft.recovered, s.pft.lost
        ));
    }
    if let Some(rci) = &m.rci {
        details.push(format!("RCI commands go to {rci}"));
    }
    if let Some(p) = m.progress {
        details.push(format!("{:.0} % of the recording read", 100.0 * p));
    }
    let label = r.receiver_info.clone().unwrap_or_else(|| m.origin.clone());
    ui.add(egui::Label::new(RichText::new(label).weak()).truncate()).on_hover_text(details.join("
"));
}

/// Diversity reception: the share of frames combined from both KiwiSDRs (counts, SNRs,
/// weights and which one is ahead on hover).
fn diversity_status(ui: &mut Ui, d: &decdrm_engine::DiversityView) {
    let s = &d.stats;
    let total = s.combined + s.single[0] + s.single[1] + s.lost;
    let text = if total == 0 { "–".to_string() } else { format!("{:.0} % combined", 100.0 * s.combined as f64 / total as f64) };
    let snr = |b: usize| d.branches[b].snr_db.map_or_else(|| "–".into(), |x| format!("{x:.1} dB"));
    let mut details = vec![
        format!("Multiplex frames: {} combined from both KiwiSDRs, {} from KiwiSDR 1 alone, {} from KiwiSDR 2 alone, {} lost", s.combined, s.single[0], s.single[1], s.lost),
        format!("SNR: KiwiSDR 1 {}, KiwiSDR 2 {}", snr(0), snr(1)),
    ];
    if let Some(w) = s.share {
        details.push(format!("Weights in the last combined frame: {:.0} % / {:.0} %", 100.0 * w, 100.0 * (1.0 - w)));
    }
    details.push(match s.lead_frames {
        Some(l) if l > 0 => format!("KiwiSDR 1 is {:.1} s ahead", l as f64 * 0.4),
        Some(l) if l < 0 => format!("KiwiSDR 2 is {:.1} s ahead", -l as f64 * 0.4),
        Some(_) => "Both KiwiSDRs in step".into(),
        None => "Not paired yet (each frame is matched by its content first)".into(),
    });
    value(ui, "Diversity", text).on_hover_text(details.join("\n"));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shares() {
        assert_eq!(share(0, 0), "–");
        assert_eq!(share(7, 0), "100.0 % good · 0 failed");
        assert_eq!(share(99_999, 1), "99.9 % good · 1 failed");
    }
}
