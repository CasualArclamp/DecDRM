//! The source: recording, sound card, KiwiSDR, local SDR or MDI/RSCI with Start and Stop for
//! the top row, a second row for the sources with an address, and the input, output and
//! remote-control options.

use crate::settings::{ChannelChoice, Settings, SignalFormat, SourceKind};
use eframe::egui::{self, ComboBox, RichText, Ui};
use std::path::Path;

/// What the user asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceAction {
    Start,
    Stop,
    Restart,
    /// Open the list of public KiwiSDRs.
    FindKiwi,
    /// Retune the running KiwiSDR (or RSCI receiver) to the frequency in the bar.
    Tune,
    /// The digits of the local SDR changed.
    Digits,
}

/// File name extensions of MDI/RSCI recordings for the Open dialog (Dream writes
/// `.rsA`…`.rsZ`, the letter being the RSCI profile).
pub const MDI_EXTENSIONS: &[&str] =
    &["rsa", "rsb", "rsc", "rsd", "rsq", "rsm", "ff", "af", "pf", "pft", "mdi", "dcp", "rsci", "pcap", "pcapng"];

/// Sound-card names, enumerated on first use (WASAPI/ALSA enumeration takes a moment,
/// so it is not done every frame) and on "refresh".
#[derive(Debug, Default)]
pub struct DeviceLists {
    inputs: Option<Vec<String>>,
    outputs: Option<Vec<String>>,
    pub error: Option<String>,
}

impl DeviceLists {
    pub fn inputs(&mut self) -> &[String] {
        if self.inputs.is_none() {
            self.inputs = Some(names(decdrm_io::list_input_devices(), &mut self.error));
        }
        self.inputs.as_deref().unwrap_or_default()
    }

    pub fn outputs(&mut self) -> &[String] {
        if self.outputs.is_none() {
            self.outputs = Some(names(decdrm_io::list_output_devices(), &mut self.error));
        }
        self.outputs.as_deref().unwrap_or_default()
    }

    pub fn refresh(&mut self) {
        *self = Self::default();
    }
}

fn names(
    list: decdrm_io::Result<Vec<decdrm_io::DeviceInfo>>,
    error: &mut Option<String>,
) -> Vec<String> {
    match list {
        Ok(devices) => devices.into_iter().map(|d| d.name).collect(),
        Err(e) => {
            *error = Some(format!("sound-card enumeration failed: {e}"));
            Vec::new()
        }
    }
}

/// Run `add` greyed out and inert unless `on`. Unlike `add_enabled_ui`, which puts the
/// controls in a child area that wraps on its own, they stay in the caller's row.
/// (Rust note: a closure `FnOnce(&mut Ui) -> Response` is itself a widget, so
/// `add_enabled` can run it; `out` carries its result out.)
fn enabled<R>(ui: &mut Ui, on: bool, add: impl FnOnce(&mut Ui) -> R) -> R {
    let mut out = None;
    ui.add_enabled(on, |ui: &mut Ui| {
        out = Some(add(ui));
        ui.response()
    });
    out.expect("add_enabled runs the closure")
}

/// The source and its main control, for the top row. Controls that define the source are
/// locked while the engine runs (they take effect on the next Start), except the frequency
/// of a local SDR, which retunes it.
pub fn bar(ui: &mut Ui, settings: &mut Settings, devices: &mut DeviceLists, running: bool, stopping: bool) -> Option<SourceAction> {
    let mut action = None;
    let free = !running;
    enabled(ui, free, |ui| {
        ComboBox::from_id_salt("source").width(92.0).selected_text(settings.source.label()).show_ui(ui, |ui| {
            for (kind, help) in [
                (SourceKind::File, "A recording of the signal (WAV, FLAC), or of a multiplex (MDI/RSCI)."),
                (SourceKind::Device, "A sound-card input."),
                (SourceKind::Kiwi, "Receive from a KiwiSDR on the internet: DecDRM tunes it and takes its I/Q."),
                (SourceKind::Radio, "Receive from an SDR on this computer, or from an rtl_tcp or SDR++ server."),
                (
                    SourceKind::Mdi,
                    "A DRM multiplex decoded elsewhere, over UDP: MDI from a content server, or RSCI from a receiver \
                     (Dream, a monitoring receiver) with its status. No radio part: the services are decoded straight away.",
                ),
            ] {
                ui.selectable_value(&mut settings.source, kind, kind.label()).on_hover_text(help);
            }
        });
    });
    match settings.source {
        SourceKind::File => enabled(ui, free, |ui| file_picker(ui, settings)),
        SourceKind::Device => enabled(ui, free, |ui| device_picker(ui, settings, devices)),
        SourceKind::Radio => {
            let mut hz = settings.radio.freq_khz * 1000.0;
            if crate::freq_display::show(ui, &mut hz, 10e3, 32e6, 8, 20.0) {
                settings.radio.freq_khz = hz / 1000.0;
                action = Some(SourceAction::Digits);
            }
        }
        // Their controls are in the second row.
        SourceKind::Kiwi | SourceKind::Mdi => {}
    }
    if running {
        if ui.add_enabled(!stopping, egui::Button::new("■ Stop")).clicked() {
            action = Some(SourceAction::Stop);
        }
        if ui.button("↺").on_hover_text("Restart signal acquisition.").clicked() {
            action = Some(SourceAction::Restart);
        }
    } else if ui.button(RichText::new("▶ Start").strong()).clicked() {
        action = Some(SourceAction::Start);
    }
    action
}

/// The second row, for the sources with an address (`tunable`: the receiver runs and can
/// be retuned).
pub fn address_row(ui: &mut Ui, settings: &mut Settings, running: bool, tunable: bool) -> Option<SourceAction> {
    ui.horizontal_wrapped(|ui| match settings.source {
        SourceKind::Kiwi => kiwi_picker(ui, settings, !running, tunable),
        SourceKind::Mdi => mdi_picker(ui, settings, !running, tunable),
        _ => None,
    })
    .inner
}

/// The input options for the ⚙ menu: those that the source has.
pub fn input_options(ui: &mut Ui, settings: &mut Settings, running: bool) {
    use decdrm_engine::decdrm_mdi::file::has_recording_extension;
    let multiplex = match settings.source {
        SourceKind::File => settings.file.as_deref().is_some_and(has_recording_extension),
        SourceKind::Mdi => true,
        _ => false,
    };
    let sound = matches!(settings.source, SourceKind::File | SourceKind::Device) && !multiplex;
    let paced = settings.source == SourceKind::File
        || (settings.source == SourceKind::Mdi && has_recording_extension(Path::new(settings.mdi.origin.trim())));
    super::section(ui, "INPUT");
    ui.add_enabled_ui(!running, |ui| {
        if sound {
            ui.horizontal(|ui| {
                for f in SignalFormat::ALL {
                    ui.selectable_value(&mut settings.format, f, f.label());
                }
            })
            .response
            .on_hover_text("How the samples represent the signal: a real IF / audio signal, or complex I/Q.");
            if settings.format == SignalFormat::Real {
                ui.horizontal(|ui| {
                    ui.label("Channel");
                    for c in ChannelChoice::ALL {
                        ui.selectable_value(&mut settings.real_channel, c, c.label());
                    }
                })
                .response
                .on_hover_text("Channel carrying the signal (stereo sources).");
            }
        } else {
            ui.label(RichText::new(if multiplex { "A decoded multiplex: no signal format" } else { "I/Q from the receiver" }).weak());
        }
        if sound || settings.source == SourceKind::Kiwi {
            ui.checkbox(&mut settings.flip, "Flip the spectrum").on_hover_text("Mirror the spectrum (e.g. LSB reception).");
            ui.checkbox(&mut settings.auto_flip, "Flip automatically")
                .on_hover_text("Also accept spectrally inverted signals during acquisition.");
        }
        if paced {
            ui.checkbox(&mut settings.realtime, "Real time")
                .on_hover_text("Pace the recording to real time instead of decoding it as fast as possible.");
        }
    });
    if running {
        ui.label(RichText::new("Stop the receiver to change these.").weak().small());
    }
}

/// The sound output, for the AUDIO section: play or not, and the device.
pub fn output_row(ui: &mut Ui, play: &mut bool, output: &mut Option<String>, devices: &mut DeviceLists, running: bool) {
    ui.add_enabled_ui(!running, |ui| {
        ui.horizontal(|ui| {
            ui.checkbox(play, "Play").on_hover_text("Play the decoded audio.");
            if *play {
                output_picker(ui, output, devices);
            }
        });
    })
    .response
    .on_disabled_hover_text("Stop the receiver to change the output.");
}

fn file_picker(ui: &mut Ui, settings: &mut Settings) {
    let name = settings
        .file
        .as_deref()
        .and_then(Path::file_name)
        .map_or_else(
            || "no recording selected".to_string(),
            |n| n.to_string_lossy().into_owned(),
        );
    // Room stays for the buttons and for the right end of the row.
    let width = (ui.available_width() - 400.0).clamp(80.0, 340.0);
    let label = ui.scope(|ui| {
        ui.set_max_width(width);
        ui.add(egui::Label::new(RichText::new(name).monospace()).truncate())
    });
    let label = label.inner;
    if let Some(path) = &settings.file {
        label.on_hover_text(path.display().to_string());
    }
    if ui.button("Open…").clicked() {
        let mut dialog = rfd::FileDialog::new()
            .set_title("Open a DRM recording")
            .add_filter("Recordings (WAV, FLAC)", &["flac", "wav"])
            .add_filter("Multiplex recordings (MDI/RSCI, pcap)", MDI_EXTENSIONS)
            .add_filter("All files", &["*"]);
        if let Some(dir) = settings
            .file
            .as_deref()
            .and_then(Path::parent)
            .filter(|d| d.is_dir())
        {
            dialog = dialog.set_directory(dir);
        }
        // Rust note: `pick_file` blocks this (UI) thread while the native dialog is
        // open; the engine keeps running on its own thread meanwhile.
        if let Some(path) = dialog.pick_file() {
            settings.open_file(path);
        }
    }
}

/// Address (and those used before), frequency, name and password. While a KiwiSDR
/// runs (`tunable`) only the frequency can be changed, and a new one retunes it once
/// typed (Enter) or dragged to. `free`: nothing runs. Returns "Find…" or a retune.
fn kiwi_picker(ui: &mut Ui, settings: &mut Settings, free: bool, tunable: bool) -> Option<SourceAction> {
    use decdrm_engine::decdrm_kiwi::frequency_from_url;
    let mut action = None;
    let k = &mut settings.kiwi;
    enabled(ui, free, |ui| {
        let edit = ui
            .add(egui::TextEdit::singleline(&mut k.address).desired_width(200.0).hint_text("KiwiSDR address"))
            .on_hover_text("host, host:port (port 8073 if left out), or a URL copied from the browser, whose f= also sets the frequency");
        if edit.changed()
            && let Some(f) = frequency_from_url(&k.address)
        {
            k.freq_khz = f;
        }
        if !k.recent.is_empty() {
            // An empty combo box: just its arrow, opening the list.
            ComboBox::from_id_salt("kiwi_recent")
                .width(16.0)
                .selected_text("")
                .show_ui(ui, |ui| {
                    for r in k.recent.clone() {
                        if ui.selectable_label(r.eq_ignore_ascii_case(k.address.trim()), &r).clicked() {
                            k.address = r;
                        }
                    }
                })
                .response
                .on_hover_text("KiwiSDRs used before");
        }
        ui.add(egui::TextEdit::singleline(&mut k.address2).desired_width(150.0).hint_text("2nd KiwiSDR (diversity)"))
            .on_hover_text(
                "Diversity reception: a second KiwiSDR far from the first, on the same frequency. Their signals fade \
                 independently, and the two are combined before decoding: fewer dropouts. Leave empty for one KiwiSDR.",
            );
    });
    // A retune waits for the end of an edit: typing sets the value on Enter (or when the
    // box loses focus), dragging when the mouse is released; the arrow keys step it.
    let freq = ui
        .add_enabled(
            free || tunable,
            egui::DragValue::new(&mut k.freq_khz)
                .range(0.0..=32_000.0)
                .speed(1.0)
                .max_decimals(1)
                .suffix(" kHz")
                .update_while_editing(!tunable),
        )
        .on_hover_text(if tunable {
            "Frequency the KiwiSDR is tuned to: type a new one and press Enter, or drag, to retune it"
        } else {
            "Frequency to tune the KiwiSDR to: the DRM frequency"
        });
    if tunable && ((freq.changed() && !freq.dragged()) || freq.drag_stopped()) {
        action = Some(SourceAction::Tune);
    }
    enabled(ui, free, |ui| kiwi_options(ui, settings, &mut action));
    action
}

/// The ⚙ menu (name, password) and "Find…".
fn kiwi_options(ui: &mut Ui, settings: &mut Settings, action: &mut Option<SourceAction>) {
    let k = &mut settings.kiwi;
    ui.menu_button("⚙", |ui| {
        egui::Grid::new("kiwi_options").num_columns(2).show(ui, |ui| {
            ui.label("Your name");
            ui.add(egui::TextEdit::singleline(&mut k.name).desired_width(160.0).char_limit(32));
            ui.end_row();
            ui.label("");
            ui.label(RichText::new("shown in the KiwiSDR's list of users").weak().small());
            ui.end_row();
            ui.label("Password");
            ui.add(egui::TextEdit::singleline(&mut k.password).password(true).desired_width(160.0));
            ui.end_row();
            ui.label("");
            ui.label(RichText::new("only for KiwiSDRs that need one; not saved").weak().small());
            ui.end_row();
        });
    })
    .response
    .on_hover_text("Your name on the KiwiSDR, and a password");
    if ui.button("Find…").on_hover_text("Choose from the public KiwiSDRs whose owners allow apps").clicked() {
        *action = Some(SourceAction::FindKiwi);
    }
}

/// The MDI/RSCI source: where it comes from (or a recording), where RCI commands go,
/// and the frequency to tune an RSCI receiver to (typed while it runs: retune).
fn mdi_picker(ui: &mut Ui, settings: &mut Settings, free: bool, tunable: bool) -> Option<SourceAction> {
    let mut action = None;
    let m = &mut settings.mdi;
    enabled(ui, free, |ui| {
        ui.add(egui::TextEdit::singleline(&mut m.origin).desired_width(170.0).hint_text("UDP port or group:port"))
            .on_hover_text(
                "Where the MDI/RSCI comes to: a UDP port (8000), a multicast group (239.1.2.3:8000), an interface \
                 and group (192.168.1.5:239.1.2.3:8000), a sender too (10.0.0.9:192.168.1.5:239.1.2.3:8000) — or a \
                 recording (.rsA, .pcap, …)",
            );
        if ui.small_button("…").on_hover_text("Choose an MDI/RSCI recording").clicked() {
            let mut dialog = rfd::FileDialog::new()
                .set_title("Open an MDI/RSCI recording")
                .add_filter("Multiplex recordings (MDI/RSCI, pcap)", MDI_EXTENSIONS)
                .add_filter("All files", &["*"]);
            if let Some(dir) = Path::new(m.origin.trim()).parent().filter(|d| d.is_dir()) {
                dialog = dialog.set_directory(dir);
            }
            if let Some(path) = dialog.pick_file() {
                m.origin = path.display().to_string();
            }
        }
        ui.add(egui::TextEdit::singleline(&mut m.rci).desired_width(130.0).hint_text("RCI to (optional)")).on_hover_text(
            "Remote control of the RSCI receiver: its RCI address (port, or host:port). The frequency below \
             retunes it, and choosing a service selects it there too.",
        );
    });
    let can_tune = !m.rci.trim().is_empty();
    let freq = ui
        .add_enabled(
            (free && can_tune) || tunable,
            egui::DragValue::new(&mut m.freq_khz)
                .range(0.0..=32_000.0)
                .speed(1.0)
                .max_decimals(1)
                .suffix(" kHz")
                .update_while_editing(!tunable),
        )
        .on_hover_text("Frequency to tune the RSCI receiver to (by RCI): type and press Enter while it runs")
        .on_disabled_hover_text("Tuning needs the RSCI receiver's RCI address");
    if tunable && ((freq.changed() && !freq.dragged()) || freq.drag_stopped()) {
        action = Some(SourceAction::Tune);
    }
    action
}

/// The remote control (RCI) of this receiver, for the ⚙ menu.
pub fn remote_options(ui: &mut Ui, settings: &mut Settings, running: bool) {
    super::section(ui, "REMOTE CONTROL (RCI)");
    ui.add_enabled_ui(!running, |ui| {
        ui.horizontal(|ui| {
            ui.label("Listen on");
            ui.add(egui::TextEdit::singleline(&mut settings.rci_listen).desired_width(120.0).hint_text("UDP port"));
        });
    });
    ui.label(
        RichText::new(
            "RCI commands (TS 102 349, as Dream sends them) to this port tune a KiwiSDR or an RSCI receiver \
             and select services. Empty: off. Takes effect at the next Start.",
        )
        .weak()
        .small(),
    );
}

fn device_picker(ui: &mut Ui, settings: &mut Settings, devices: &mut DeviceLists) {
    let current = settings
        .input_device
        .clone()
        .unwrap_or_else(|| "System default".into());
    ComboBox::from_id_salt("input_device")
        .width(260.0)
        .selected_text(current)
        .show_ui(ui, |ui| {
            ui.selectable_value(&mut settings.input_device, None, "System default");
            for name in devices.inputs().to_vec() {
                ui.selectable_value(&mut settings.input_device, Some(name.clone()), name);
            }
        });
    if ui
        .small_button("⟳")
        .on_hover_text("Refresh the device list")
        .clicked()
    {
        devices.refresh();
    }
}

fn output_picker(ui: &mut Ui, output: &mut Option<String>, devices: &mut DeviceLists) {
    let current = output.clone().unwrap_or_else(|| "Default output".into());
    ComboBox::from_id_salt("output_device")
        .width(ui.available_width() - 8.0)
        .truncate()
        .selected_text(current)
        .show_ui(ui, |ui| {
            ui.selectable_value(output, None, "Default output");
            for name in devices.outputs().to_vec() {
                ui.selectable_value(output, Some(name.clone()), name);
            }
        });
}
