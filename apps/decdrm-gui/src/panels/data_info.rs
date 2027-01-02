//! Overview of every data service: what was received and the packet statistics, and
//! where received objects are saved.

use super::placeholder;
use crate::data::DataServices;
use crate::settings::Settings;
use eframe::egui::{self, RichText, Ui};

/// Human-readable byte count.
pub fn fmt_bytes(n: u64) -> String {
    match n {
        0..1_000 => format!("{n} B"),
        1_000..1_000_000 => format!("{:.1} kB", n as f64 / 1e3),
        _ => format!("{:.2} MB", n as f64 / 1e6),
    }
}

/// The data-directory choice: where the receiver saves slides, website files and
/// programme guides (takes effect at the next Start, like the source settings).
fn save_folder(ui: &mut Ui, settings: &mut Settings, running: bool) {
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new("Save received objects").weak());
        match &settings.data_dir {
            Some(dir) => {
                ui.add(egui::Label::new(RichText::new(dir.display().to_string()).monospace()).truncate());
            }
            None => {
                ui.label("off");
            }
        }
        ui.add_enabled_ui(!running, |ui| {
            if ui
                .button("Folder…")
                .on_hover_text("Save slides, website files and programme guides below a folder (from the next Start).")
                .clicked()
            {
                let mut dialog = rfd::FileDialog::new().set_title("Folder for received data objects");
                if let Some(dir) = settings.data_dir.as_deref().filter(|d| d.is_dir()) {
                    dialog = dialog.set_directory(dir);
                }
                if let Some(dir) = dialog.pick_folder() {
                    settings.data_dir = Some(dir);
                }
            }
            if settings.data_dir.is_some() && ui.button("Off").clicked() {
                settings.data_dir = None;
            }
        });
    });
}

pub fn show(ui: &mut Ui, data: &DataServices, settings: &mut Settings, running: bool) {
    save_folder(ui, settings, running);
    ui.separator();
    if data.is_empty() {
        placeholder(ui, "No data service output yet.");
        return;
    }
    egui::ScrollArea::vertical()
        .id_salt("data_info")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for (id, s) in data.iter() {
                ui.label(RichText::new(format!("Service {id}")).strong());
                egui::Grid::new(("data_info", id))
                    .num_columns(2)
                    .spacing([12.0, 2.0])
                    .show(ui, |ui| {
                        let mut row = |name: &str, value: String| {
                            ui.label(RichText::new(name).weak());
                            ui.label(RichText::new(value).monospace());
                            ui.end_row();
                        };
                        if !s.slideshow.is_empty() {
                            row("Slides", s.slideshow.len().to_string());
                        }
                        if !s.journaline.is_empty() {
                            row("Journaline pages", s.journaline.len().to_string());
                        }
                        if !s.website.is_empty() {
                            let start = s
                                .website
                                .start_page()
                                .map_or("–", |(path, _)| path)
                                .to_string();
                            row(
                                "Website",
                                format!(
                                    "{} files, {} (start: {start})",
                                    s.website.len(),
                                    fmt_bytes(s.website.total_bytes() as u64)
                                ),
                            );
                        }
                        if !s.epg.is_empty() {
                            row("EPG objects", s.epg.len().to_string());
                        }
                        if s.mot_objects > 0 {
                            row("Other MOT objects", s.mot_objects.to_string());
                        }
                        if s.raw_units > 0 {
                            row("Raw data units", s.raw_units.to_string());
                        }
                        if s.stream_bytes > 0 {
                            row("Stream data", fmt_bytes(s.stream_bytes));
                        }
                        if let Some(st) = &s.stats {
                            row(
                                "Packets",
                                format!(
                                    "{} ok / {} CRC errors",
                                    st.packets_ok, st.packets_crc_error
                                ),
                            );
                            if st.packets_empty > 0 {
                                row("Empty packets", format!("{} (the station sends only zeros)", st.packets_empty));
                            }
                            row(
                                "Data units",
                                format!("{} ok / {} lost", st.data_units, st.data_units_dropped),
                            );
                            row("Objects", st.objects.to_string());
                        }
                    });
                ui.add_space(6.0);
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn byte_counts() {
        assert_eq!(fmt_bytes(999), "999 B");
        assert_eq!(fmt_bytes(1_500), "1.5 kB");
        assert_eq!(fmt_bytes(2_345_678), "2.35 MB");
    }
}
