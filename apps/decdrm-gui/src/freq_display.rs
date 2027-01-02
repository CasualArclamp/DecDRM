//! The frequency display of DecSAT and DecLAB, in the style of SDR++.
//!
//! - Turn the wheel on a digit to change it.
//! - Click the top half of a digit to add one. Click the bottom half to subtract one.
//! - Right click a digit to set it and all digits on its right to zero.

use eframe::egui::{self, Align2, Color32, CornerRadius, FontId, PointerButton, Sense, Ui, pos2, vec2};

/// Draw `digits` digits for `hz` and apply a change. True = the value is new.
pub fn show(ui: &mut Ui, hz: &mut f64, min: f64, max: f64, digits: usize, height: f32) -> bool {
    let count = digits;
    let font = FontId::monospace(height * 0.82);
    let digit_w = ui.painter().layout_no_wrap("0".into(), font.clone(), Color32::WHITE).size().x + 2.0;
    let sep_w = digit_w * 0.45;

    let value = hz.round().clamp(0.0, 10f64.powi(count as i32) - 1.0) as u64;
    let digits: Vec<u8> = (0..count).map(|i| ((value / 10u64.pow((count - 1 - i) as u32)) % 10) as u8).collect();
    let first_significant = digits.iter().position(|&d| d != 0).unwrap_or(count - 1);

    let text = ui.visuals().strong_text_color();
    let dim = ui.visuals().weak_text_color().gamma_multiply(0.5);
    let hover_bg = ui.visuals().widgets.hovered.weak_bg_fill;

    let mut delta: i64 = 0;
    let mut zero_from: Option<u32> = None;

    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        for (i, &d) in digits.iter().enumerate() {
            let place = (count - 1 - i) as u32;
            let step = 10i64.pow(place);
            let (rect, resp) = ui.allocate_exact_size(vec2(digit_w, height), Sense::click());

            if resp.hovered() {
                ui.painter().rect_filled(rect, CornerRadius::same(3), hover_bg);
                // One step for each wheel event. The raw events have no smoothing.
                let notches: i64 = ui.input(|inp| {
                    inp.raw
                        .events
                        .iter()
                        .map(|e| match e {
                            egui::Event::MouseWheel { delta, .. } if delta.y > 0.0 => 1,
                            egui::Event::MouseWheel { delta, .. } if delta.y < 0.0 => -1,
                            _ => 0,
                        })
                        .sum()
                });
                delta += notches * step;
            }
            if resp.clicked()
                && let Some(p) = resp.interact_pointer_pos()
            {
                delta += if p.y < rect.center().y { step } else { -step };
            }
            if resp.clicked_by(PointerButton::Secondary) {
                zero_from = Some(place);
            }

            let color = if i < first_significant { dim } else { text };
            ui.painter().text(rect.center(), Align2::CENTER_CENTER, d.to_string(), font.clone(), color);

            // A dot after each group of three, but not at the end.
            if place.is_multiple_of(3) && place != 0 {
                let (r, _) = ui.allocate_exact_size(vec2(sep_w, height), Sense::hover());
                let c = if i < first_significant { dim } else { text };
                ui.painter().circle_filled(pos2(r.center().x, r.bottom() - height * 0.22), height * 0.05, c);
            }
        }
    });

    let mut new = value as i64 + delta;
    if let Some(place) = zero_from {
        new = zeroed_from(new, place);
    }
    let new = (new as f64).clamp(min, max);
    if (new - *hz).abs() >= 0.5 {
        *hz = new;
        true
    } else {
        false
    }
}

/// `value` with the digit at `place` (0 = units) and all below it set to 0.
fn zeroed_from(value: i64, place: u32) -> i64 {
    let unit = 10i64.pow(place + 1);
    value / unit * unit
}

#[cfg(test)]
mod tests {
    use eframe::egui::{self, Event, Modifiers, MouseWheelUnit, PointerButton, Pos2, TouchPhase, pos2, vec2};

    /// Run the display and give it the events of each frame.
    fn run(hz: f64, frames: Vec<Vec<Event>>) -> f64 {
        let ctx = egui::Context::default();
        let mut hz = hz;
        for events in [vec![vec![]], frames, vec![vec![]]].concat() {
            let input = egui::RawInput {
                events,
                screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, vec2(400.0, 60.0))),
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                super::show(ui, &mut hz, 10_000.0, 32e6, 8, 26.0);
            });
            // Nothing draws the pictures of this test.
            out.textures_delta.clear();
        }
        hz
    }

    /// The middle of the digit for `step` in "08.453.000", found with the wheel.
    fn place(step: f64) -> Pos2 {
        (0..200).map(|x| pos2(x as f32, 14.0)).find(|&p| run(8_453_000.0, wheel(p, 1.0)) == 8_453_000.0 + step).unwrap() + vec2(4.0, 0.0)
    }

    fn wheel(p: Pos2, y: f32) -> Vec<Vec<Event>> {
        let turn =
            Event::MouseWheel { unit: MouseWheelUnit::Line, delta: vec2(0.0, y), phase: TouchPhase::Move, modifiers: Modifiers::NONE };
        vec![vec![Event::PointerMoved(p)], vec![turn]]
    }

    fn click(pos: Pos2, button: PointerButton) -> Vec<Vec<Event>> {
        let b = |pressed| vec![Event::PointerButton { pos, button, pressed, modifiers: Modifiers::NONE }];
        vec![vec![Event::PointerMoved(pos)], b(true), b(false)]
    }

    #[test]
    fn the_mouse_changes_one_digit() {
        let p = place(1e6);
        assert_eq!(run(8_453_000.0, wheel(p, -1.0)), 7_453_000.0);
        assert_eq!(run(8_453_000.0, click(p - vec2(0.0, 6.0), PointerButton::Primary)), 9_453_000.0);
        assert_eq!(run(8_453_000.0, click(p + vec2(0.0, 6.0), PointerButton::Primary)), 7_453_000.0);
        assert_eq!(run(8_453_000.0, click(place(1e5), PointerButton::Secondary)), 8_000_000.0);
        // The end of the band.
        assert_eq!(run(31_953_000.0, wheel(p, 1.0)), 32e6);
    }

    #[test]
    fn right_click_zeroes_the_digit_and_everything_below() {
        // 12.345.678: the 100 kHz digit is the 3, place 5.
        assert_eq!(super::zeroed_from(12_345_678, 5), 12_000_000);
        // The last digit: only that one.
        assert_eq!(super::zeroed_from(12_345_678, 0), 12_345_670);
        // The first digit: all of them.
        assert_eq!(super::zeroed_from(12_345_678, 7), 0);
    }

    #[test]
    fn digit_extraction_matches_the_value() {
        let v: u64 = 8_453_000;
        let d: Vec<u8> = (0..8usize).map(|i| ((v / 10u64.pow((8usize - 1 - i) as u32)) % 10) as u8).collect();
        assert_eq!(d, vec![0, 8, 4, 5, 3, 0, 0, 0]);
    }
}
