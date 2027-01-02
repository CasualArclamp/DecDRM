//! The eframe application: page layout, settings persistence and the repaint policy.
//!
//! eframe calls [`eframe::App::logic`] and then [`eframe::App::ui`] for every frame.
//! egui is an *immediate-mode* GUI: there are no widget objects to update; each frame
//! the whole window is described again from the application state, and a widget's
//! return value (e.g. `button(..).clicked()`) reports the interaction. Frames are only
//! produced when something happens (input, or a repaint request), so while the
//! receiver or the transmitter runs we ask for one every 100 ms and otherwise let the
//! GUI idle. Receiver and transmitter are independent and may run at the same time.

use crate::Args;
use crate::panels::epg::EpgView;
use crate::panels::logo::LogoCache;
use crate::kiwi_list::KiwiList;
use crate::panels::journaline::JournalineView;
use crate::panels::kiwi_list::KiwiPick;
use crate::panels::plots::PlotTextures;
use crate::panels::radio::{RadioPanel, Signal};
use crate::panels::slideshow::SlideshowView;
use crate::panels::source::{DeviceLists, SourceAction};
use crate::panels::tx_page::TxPage;
use crate::panels::website::WebsiteView;
use crate::panels::{self, heading};
use crate::receiver::RxSession;
use crate::schedule::ScheduleView;
use crate::settings::{DataTab, Page, PlotTab, Settings, SettingsStore, SignalFormat, SourceKind, ThemeChoice};
use crate::transmitter::TxSession;
use crate::tx_config;
use decdrm_engine::decdrm_kiwi::KiwiAddress;
use eframe::egui::{self, RichText, Ui};
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// Unattended runs (`--exit-after`, `--screenshot`): used for documentation
/// screenshots and smoke tests.
#[derive(Debug, Default)]
struct Automation {
    quit_at: Option<Instant>,
    screenshot: Option<PathBuf>,
    /// When the screenshot was requested (give up waiting after a while).
    requested_at: Option<Instant>,
}

impl Automation {
    fn active(&self) -> bool {
        self.quit_at.is_some()
    }

    fn tick(&mut self, ctx: &egui::Context, now: Instant, log: &mut crate::receiver::LogBuffer) {
        let Some(quit_at) = self.quit_at else { return };
        if now < quit_at {
            return;
        }
        match (&self.screenshot, self.requested_at) {
            (Some(_), None) => {
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::default()));
                self.requested_at = Some(now);
            }
            (Some(_), Some(t)) if now.duration_since(t) < Duration::from_secs(3) => {}
            (Some(_), Some(_)) => {
                log.push("screenshot not delivered; quitting");
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            (None, _) => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
        }
    }

    /// Save a delivered screenshot and quit.
    fn handle_screenshot(&mut self, ctx: &egui::Context) {
        let Some(path) = self.screenshot.clone() else {
            return;
        };
        let image = ctx.input(|i| {
            i.raw.events.iter().find_map(|e| match e {
                egui::Event::Screenshot { image, .. } => Some(image.clone()),
                _ => None,
            })
        });
        let Some(image) = image else { return };
        let rgba: Vec<u8> = image.pixels.iter().flat_map(|c| c.to_array()).collect();
        let (w, h) = (image.size[0] as u32, image.size[1] as u32);
        match image::save_buffer(&path, &rgba, w, h, image::ColorType::Rgba8) {
            Ok(()) => eprintln!("screenshot saved to {}", path.display()),
            Err(e) => eprintln!("cannot save screenshot {}: {e}", path.display()),
        }
        self.screenshot = None;
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }
}

pub struct DecDrmApp {
    settings: Settings,
    store: SettingsStore,
    rx: RxSession,
    tx: TxSession,
    tx_page: TxPage,
    devices: DeviceLists,
    slideshow: SlideshowView,
    journaline: JournalineView,
    website: WebsiteView,
    epg: EpgView,
    /// Station and programme logos from the EPG.
    logos: LogoCache,
    /// Images of the waterfall, fading and delay–Doppler tabs on the GPU.
    textures: PlotTextures,
    /// The Schedule tab (its files are read and downloaded on a background thread).
    schedule: ScheduleView,
    /// The "Find a KiwiSDR" window and its list.
    kiwi_list: KiwiList,
    /// The HF bar, IF display and receiver panel of the local SDR.
    radio: RadioPanel,
    automation: Automation,
    /// No sound-card output in this run (`--no-audio`): no audio playback and no
    /// transmitting to a sound card, whatever the saved settings say.
    mute: bool,
    applied_theme: Option<ThemeChoice>,
    /// Volume (percent) last sent to the receiver.
    applied_volume: Option<f32>,
    /// Fonts for the scripts egui's built-in fonts lack, loaded on demand.
    fonts: crate::fonts::FontFallbacks,
    last_save: Instant,
    /// Transient message under the source bar (e.g. why Start did nothing).
    notice: Option<String>,
    /// The About window is open.
    about: bool,
    /// The user changed the dial of the local SDR in this frame.
    digits_changed: bool,
}

fn if_height(ui: &Ui) -> f32 {
    (ui.available_height() * 0.36).clamp(165.0, 280.0)
}

impl DecDrmApp {
    pub fn new(cc: &eframe::CreationContext<'_>, args: Args) -> Self {
        let (store, mut settings, warning) = SettingsStore::load(args.config.clone());
        let mut rx = RxSession::default();
        rx.sites_dir = crate::website::default_sites_dir(store.path());
        if let Some(w) = warning {
            rx.log.push(w);
        }
        if let Some(path) = store.path() {
            rx.log.push(format!("settings: {}", path.display()));
        }
        // Command-line overrides.
        if let Some(file) = args.file.clone() {
            settings.open_file(file);
        }
        if let Some(key) = args.radio.clone() {
            settings.source = SourceKind::Radio;
            settings.radio.receiver = key;
            settings.radio.rate_msps = args.radio_rate.unwrap_or(0.0);
            settings.radio.test = args.radio_file.clone();
            settings.radio.freq_khz = args.khz.unwrap_or(settings.radio.freq_khz);
        }
        if let Some(dir) = args.data_dir.clone() {
            settings.data_dir = Some(dir);
        }
        if args.iq {
            settings.format = SignalFormat::Iq;
        }
        if args.iq_swapped {
            settings.format = SignalFormat::IqSwapped;
        }
        let mut tx_page = TxPage::new(&mut settings, tx_config::example_dir(store.path()));
        if let Some(station) = &args.station {
            tx_page.open_file(&mut settings, station);
        }
        // Show the Transmitter tab for a station given on the command line, unless the
        // receiver is started as well (then the saved page is kept).
        if (args.station.is_some() || args.transmit) && !args.start {
            settings.page = Page::Transmitter;
        }
        let kiwi_list = KiwiList::new(crate::kiwi_list::default_dir(store.path()));
        // Starts reading the local schedule in the background (never downloads).
        let schedule = ScheduleView::new(
            crate::schedule::default_dir(store.path()),
            &settings.schedule.source,
        );
        cc.egui_ctx.set_theme(settings.theme.preference());
        let applied_theme = Some(settings.theme);
        let now = Instant::now();
        let exit_after = args.exit_after.or(args.screenshot.as_ref().map(|_| 10.0));
        let mut app = Self {
            settings,
            store,
            rx,
            tx: TxSession::default(),
            tx_page,
            devices: DeviceLists::default(),
            slideshow: SlideshowView::default(),
            journaline: JournalineView::default(),
            website: WebsiteView::default(),
            epg: EpgView::default(),
            logos: LogoCache::default(),
            textures: PlotTextures::default(),
            schedule,
            kiwi_list,
            radio: RadioPanel::default(),
            automation: Automation {
                // Up to a day: long enough for a timed recording (`--record`).
                quit_at: exit_after.map(|s| now + Duration::from_secs_f64(s.clamp(0.0, 86_400.0))),
                screenshot: args.screenshot.clone(),
                requested_at: None,
            },
            mute: args.no_audio,
            applied_theme,
            applied_volume: None,
            fonts: crate::fonts::FontFallbacks::default(),
            last_save: now,
            notice: None,
            about: args.about,
            digits_changed: false,
        };
        if args.find_kiwi {
            app.kiwi_list.open_window();
        }
        if args.start {
            app.start();
            if let Some(path) = &args.record {
                // The engine opens the file with the first audio.
                app.rx.start_recording(std::path::absolute(path).unwrap_or_else(|_| path.clone()));
            }
            if let Some(path) = &args.record_mdi {
                app.rx.start_mdi_recording(std::path::absolute(path).unwrap_or_else(|_| path.clone()));
            }
            if args.monitor {
                app.rx.set_monitor(true);
            }
        }
        if args.transmit {
            app.tx_page.transmit(&app.settings, &mut app.tx, !app.mute);
        }
        app
    }

    fn start(&mut self) {
        match self.settings.engine_config() {
            Ok(mut cfg) => {
                if self.mute {
                    cfg.play_audio = false;
                }
                if self.settings.source == SourceKind::Kiwi {
                    self.settings.kiwi.remember();
                }
                self.slideshow.clear();
                self.notice = None;
                self.rx.start(cfg, self.settings.source_label());
                self.radio.start(self.rx.radio().cloned());
                // Log what the schedule has on the frequency being received (typed in
                // the Schedule tab, or in the recording's file name).
                if let Some(r) = crate::schedule::reception(&self.settings) {
                    let all = self.settings.schedule.all_broadcasts;
                    self.schedule.note_reception(r, all);
                }
            }
            Err(e) => {
                self.rx.log.push(format!("cannot start: {e}"));
                self.notice = Some(e);
            }
        }
    }

    fn handle(&mut self, action: SourceAction) {
        match action {
            SourceAction::Start => self.start(),
            SourceAction::Stop => self.rx.stop(),
            SourceAction::Restart => self.rx.restart(),
            SourceAction::FindKiwi => self.kiwi_list.open_window(),
            SourceAction::Tune => self.retune(),
            // `logic` tunes when the digits rest.
            SourceAction::Digits => self.digits_changed = true,
        }
    }

    /// Retune the running receiver to the frequency in the source bar (another station:
    /// the views start afresh, the connection stays).
    fn retune(&mut self) {
        let khz = match self.settings.source {
            SourceKind::Mdi => self.settings.mdi.freq_khz,
            SourceKind::Radio => self.settings.radio.freq_khz,
            _ => self.settings.kiwi.freq_khz,
        };
        if !khz.is_finite() || khz <= 0.0 || self.rx.tuned_freq_khz().is_some_and(|f| (f - khz).abs() < 1e-6) {
            return;
        }
        self.slideshow.clear();
        self.notice = None;
        self.rx.tune(khz, self.settings.source_label());
        if let Some(r) = crate::schedule::reception(&self.settings) {
            let all = self.settings.schedule.all_broadcasts;
            self.schedule.note_reception(r, all);
        }
    }

    /// Receive `khz` on the KiwiSDR (from the Schedule tab): retune the KiwiSDR already
    /// running, start at once if one is set, otherwise open the list to choose one first.
    fn listen_on_kiwi(&mut self, khz: f64) {
        self.settings.source = SourceKind::Kiwi;
        self.settings.kiwi.freq_khz = khz;
        let address = KiwiAddress::parse(&self.settings.kiwi.address).ok();
        if self.settings.kiwi.address.trim().is_empty() {
            self.kiwi_list.open_window();
            self.notice = Some("Choose a KiwiSDR (double-click one to start receiving).".into());
        } else if address.is_some() && self.rx.kiwi() == address.as_ref() {
            self.retune();
        } else {
            self.start();
        }
    }

    /// Receive `khz` (from the Schedule tab) on the local SDR when it is the source, else
    /// on the KiwiSDR.
    fn listen(&mut self, khz: f64) {
        if self.settings.source != SourceKind::Radio {
            return self.listen_on_kiwi(khz);
        }
        self.settings.radio.freq_khz = khz;
        if self.rx.radio().is_some() { self.retune() } else { self.start() }
    }

    /// Take the news of the local SDR; the dial in the window and in the receiver agree.
    fn follow_radio(&mut self, time: f64) {
        if std::mem::take(&mut self.digits_changed) {
            self.radio.typed(time);
        }
        let dial = self.radio.poll();
        if self.settings.source != SourceKind::Radio || self.rx.radio().is_none() {
            return;
        }
        if self.radio.settled(time) {
            self.retune();
        } else if let Some(khz) = dial.map(|d| d / 1000.0).filter(|d| (d - self.settings.radio.freq_khz).abs() > 1e-6) {
            // The band took the dial along, or a remote control tuned.
            self.settings.radio.freq_khz = khz;
            self.slideshow.clear();
            self.rx.radio_moved(self.settings.source_label());
        }
    }

    /// The HF bar over the full width.
    fn hf_bar(&mut self, ui: &mut Ui) {
        let rect = ui.available_rect_before_wrap();
        ui.allocate_rect(rect, egui::Sense::hover());
        if let Some(hz) = self.radio.hf_bar(ui, rect, self.settings.radio.freq_khz * 1000.0) {
            self.dial(hz);
        }
    }

    fn if_display(&mut self, ui: &mut Ui) {
        let height = if_height(ui);
        let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), height), egui::Sense::hover());
        let v = &self.rx.snap.visuals;
        let signal = Signal { band: v.signal_band_hz, dc: v.dc_hz };
        if let Some(hz) = self.radio.if_display(ui, rect, signal) {
            self.dial(hz);
        }
    }

    /// A click in the HF bar or the IF display.
    fn dial(&mut self, hz: f64) {
        self.settings.radio.freq_khz = hz / 1000.0;
        self.retune();
    }

    /// One row: the name, the pages, the source with Start and Stop; at the right the log,
    /// the options and the About window.
    fn top_bar(&mut self, ui: &mut Ui) {
        let mut action = None;
        ui.horizontal(|ui| {
            let name = panels::Palette::for_ui(ui).name;
            ui.label(RichText::new("DecDRM").strong().size(16.0).color(name))
                .on_hover_text(concat!("DecDRM v", env!("CARGO_PKG_VERSION")));
            // A marker for a page whose engine is running (both may run at once). "▶" is
            // in egui's default fonts; "●" is not.
            let running = |on: bool| if on { " ▶" } else { "" };
            let rx_label = format!("Receiver{}", running(self.rx.is_running()));
            let tx_label = format!("Transmitter{}", running(self.tx.is_running()));
            ui.selectable_value(&mut self.settings.page, Page::Receiver, rx_label);
            ui.selectable_value(&mut self.settings.page, Page::Transmitter, tx_label);
            let receiver = self.settings.page == Page::Receiver;
            if receiver {
                ui.separator();
                let (running, stopping) = (self.rx.is_running(), self.rx.is_stopping());
                action = panels::source::bar(ui, &mut self.settings, &mut self.devices, running, stopping);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.toggle_value(&mut self.about, "About");
                self.options_menu(ui);
                if receiver {
                    ui.toggle_value(&mut self.settings.show_log, "Log");
                }
            });
        });
        if let Some(a) = action {
            self.handle(a);
        }
    }

    /// The ⚙ menu: input options and remote control of the receiver, and the theme.
    fn options_menu(&mut self, ui: &mut Ui) {
        let config = egui::containers::menu::MenuConfig::new().close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
        let remote = self.settings.page == Page::Receiver && !self.settings.rci_listen.trim().is_empty();
        let label = if remote { "⚙ RCI" } else { "⚙" };
        let (button, _) = egui::containers::menu::MenuButton::new(label).config(config).ui(ui, |ui| self.options(ui));
        button.on_hover_text("Options: input format, remote control, theme");
    }

    fn options(&mut self, ui: &mut Ui) {
        ui.set_max_width(330.0);
        if self.settings.page == Page::Receiver {
            let running = self.rx.is_running();
            panels::source::input_options(ui, &mut self.settings, running);
            ui.separator();
            panels::source::remote_options(ui, &mut self.settings, running);
            ui.separator();
        }
        panels::section(ui, "THEME");
        ui.horizontal(|ui| {
            for t in ThemeChoice::ALL {
                ui.selectable_value(&mut self.settings.theme, t, t.label());
            }
        });
    }

    fn receiver_page(&mut self, ui: &mut Ui) {
        let addressed = matches!(self.settings.source, SourceKind::Kiwi | SourceKind::Mdi);
        if addressed || self.notice.is_some() || self.devices.error.is_some() {
            egui::Panel::top("source_row").show(ui, |ui| {
                let (running, tunable) = (self.rx.is_running(), self.rx.tunable());
                let action = if addressed { panels::source::address_row(ui, &mut self.settings, running, tunable) } else { None };
                for n in self.notice.iter().chain(&self.devices.error) {
                    ui.colored_label(ui.visuals().warn_fg_color, n);
                }
                if let Some(a) = action {
                    self.handle(a);
                }
            });
        }
        if self.kiwi_list.open {
            let pick = panels::kiwi_list::show(ui.ctx(), &mut self.kiwi_list, self.settings.kiwi.freq_khz, &self.settings.kiwi.address);
            match pick {
                Some(KiwiPick::Select(address)) => {
                    self.settings.kiwi.address = address;
                    self.settings.source = SourceKind::Kiwi;
                }
                Some(KiwiPick::Listen(address)) => {
                    self.settings.kiwi.address = address;
                    self.settings.source = SourceKind::Kiwi;
                    self.start();
                }
                Some(KiwiPick::Second(address)) => {
                    self.settings.kiwi.address2 = address;
                    self.settings.source = SourceKind::Kiwi;
                }
                None => {}
            }
        }
        if self.settings.show_log {
            egui::Panel::bottom("log")
                .resizable(true)
                .default_size(150.0)
                .min_size(60.0)
                .show(ui, |ui| panels::log::show(ui, &mut self.rx.log));
        }
        let radio = self.settings.source == SourceKind::Radio;
        if radio {
            let frame = egui::Frame::side_top_panel(ui.style()).inner_margin(egui::Margin::symmetric(0, 2));
            egui::Panel::top("hf_bar").resizable(true).default_size(150.0).size_range(90.0..=400.0).frame(frame).show(ui, |ui| self.hf_bar(ui));
        }
        egui::Panel::right("side")
            .resizable(true)
            .default_size(420.0)
            .min_size(300.0)
            .show(ui, |ui| {
                ui.add_space(2.0);
                let khz = match self.settings.source {
                    SourceKind::Radio => Some(self.settings.radio.freq_khz),
                    _ => self.rx.tuned_freq_khz(),
                };
                panels::signal_card::show(ui, &self.rx, khz);
                ui.separator();
                if radio {
                    self.radio_panel(ui);
                }
                // Less space is left for the services: they scroll.
                egui::ScrollArea::vertical().id_salt("side_scroll").auto_shrink(false).show(ui, |ui| {
                    let size = egui::vec2(ui.available_width(), ui.clip_rect().height().max(520.0));
                    ui.allocate_ui(size, |ui| self.side_panel(ui));
                });
            });
        egui::CentralPanel::default().show(ui, |ui| {
            if radio {
                self.if_display(ui);
            }
            panels::plots::show(
                ui,
                &mut self.settings.plot_tab,
                &self.rx.plots,
                &self.rx.waterfall,
                &self.rx.fading,
                &mut self.textures,
                &mut self.settings.waterfall_fit,
                &self.rx.history,
                self.rx.snap.diversity.as_ref().map(|d| (d, &self.rx.diversity)),
                radio,
                self.rx.snap.msc_config.as_ref().and_then(crate::margin::needed_db),
            );
            // The Schedule tab shares the plot area's tab bar.
            if self.settings.plot_tab == PlotTab::Schedule {
                let reception = crate::schedule::reception(&self.settings);
                let target = match self.settings.kiwi.address.trim() {
                    _ if self.settings.source == SourceKind::Radio => "the local SDR".to_string(),
                    "" => "a KiwiSDR…".to_string(),
                    a => format!("the KiwiSDR {a}"),
                };
                let listen = panels::schedule::show(
                    ui,
                    &mut self.schedule,
                    &mut self.settings.schedule,
                    reception,
                    &target,
                );
                if let Some(khz) = listen {
                    self.listen(khz);
                }
            }
        });
    }

    /// The receiver panel, over the services.
    fn radio_panel(&mut self, ui: &mut Ui) {
        // Enough for the controls of most receivers; the panel scrolls for the others.
        let height = (ui.available_height() * 0.3).clamp(110.0, 172.0);
        let running = self.rx.radio().is_some();
        let error = self.rx.snap.error.clone().filter(|_| !running);
        let mut start = false;
        ui.allocate_ui(egui::vec2(ui.available_width(), height), |ui| {
            ui.set_min_height(height);
            start = self.radio.panel(ui, &mut self.settings.radio, running, error.as_deref());
        });
        ui.separator();
        if start {
            self.start();
        }
    }

    /// Services, text, audio, then the data-service views filling the rest.
    fn side_panel(&mut self, ui: &mut Ui) {
        panels::broadcast::clock(ui, self.rx.snap.time.as_ref());
        panels::broadcast::alternative_frequencies(ui, &self.rx.snap.afs);
        let logos = self.logos.for_services(ui.ctx(), &self.rx.data, &self.rx.snap.services);
        let running = self.rx.is_running();
        let clicked = panels::services::show(
            ui,
            &self.rx,
            &logos,
            &mut self.settings.volume,
            &mut self.settings.record_dir,
            &mut self.settings.smooth_sbr_services,
            |ui| panels::source::output_row(ui, &mut self.settings.play_audio, &mut self.settings.output_device, &mut self.devices, running),
        );
        // A moved volume slider goes to the running receiver at once.
        if self.applied_volume != Some(self.settings.volume) {
            self.rx.set_volume(crate::settings::volume_gain(self.settings.volume));
            self.applied_volume = Some(self.settings.volume);
        }
        if let Some(id) = clicked {
            // An audio service is decoded (and its text shown); a data service's
            // content is brought up in the data views.
            self.rx.select_service(id);
            self.slideshow.focus(id);
            self.journaline.focus(id);
            self.website.focus(id);
        }
        ui.separator();
        ui.horizontal(|ui| {
            heading(ui, "Data");
            for t in DataTab::ALL {
                ui.selectable_value(&mut self.settings.data_tab, t, t.label());
            }
        });
        match self.settings.data_tab {
            DataTab::Slideshow => self.slideshow.show(ui, &mut self.rx.data),
            DataTab::Journaline => self.journaline.show(ui, &mut self.rx.data),
            DataTab::Website => {
                self.website
                    .show(ui, &self.rx.data, &self.rx.sites, &self.rx.snap.services)
            }
            DataTab::Epg => {
                // "Now" for the programme on air: the broadcast clock, else this computer's.
                let broadcast = self.rx.snap.time.map(|t| t.unix_s);
                let now = broadcast.unwrap_or_else(|| {
                    std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map_or(0, |d| d.as_secs() as i64)
                });
                self.epg.show(
                    ui,
                    &self.rx.data,
                    &self.rx.snap.services,
                    now,
                    broadcast.is_some(),
                    &mut self.logos,
                );
            }
            DataTab::Info => {
                panels::data_info::show(ui, &self.rx.data, &mut self.settings, self.rx.is_running())
            }
        }
    }
}

impl eframe::App for DecDrmApp {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let now = Instant::now();
        self.rx.poll(now);
        self.follow_radio(ctx.input(|i| i.time));
        self.rx.sync_smooth_sbr(&self.settings.smooth_sbr_services);
        self.tx.poll(now);
        if self.schedule.poll() {
            ctx.request_repaint();
        }
        if self.kiwi_list.poll() {
            ctx.request_repaint();
        }
        for line in self.schedule.take_log() {
            self.rx.log.push(line);
        }

        // Fonts for non-Latin scripts in what was received or is being edited.
        self.fonts.note(&std::mem::take(&mut self.rx.text_seen));
        if self.settings.page == Page::Transmitter {
            self.fonts.note(self.tx_page.text());
        }
        let fonts_changed = self.fonts.apply(ctx);
        for m in self.fonts.messages.drain(..) {
            self.rx.log.push(m);
        }
        if fonts_changed {
            ctx.request_repaint();
        }

        if self.applied_theme != Some(self.settings.theme) {
            ctx.set_theme(self.settings.theme.preference());
            self.applied_theme = Some(self.settings.theme);
        }
        // Save changed settings at most once per second.
        if now.duration_since(self.last_save) >= Duration::from_secs(1)
            && self.store.is_dirty(&self.settings)
        {
            if let Err(e) = self.store.save_if_changed(&self.settings) {
                self.rx.log.push(format!("cannot save settings: {e}"));
            }
            self.last_save = now;
        }
        self.automation.tick(ctx, now, &mut self.rx.log);

        // Repaint policy: 60 Hz while the receiver runs, so the plots take each snapshot
        // (egui starts a requested repaint a predicted frame time early, so that is added
        // back; a repaint for "now" would run at the display's rate, 165 Hz on some
        // monitors); ~10 Hz while the transmitter runs, a schedule job works (to collect
        // its result) or an unattended run waits; otherwise only on user input (the
        // Schedule tab adds a repaint on each minute, for its clock).
        if self.rx.is_running() {
            let frame = Duration::try_from_secs_f32(ctx.input(|i| i.predicted_dt)).unwrap_or_default();
            ctx.request_repaint_after(crate::receiver::PUBLISH_INTERVAL + frame);
        } else if self.tx.is_running() || self.schedule.busy() || self.kiwi_list.busy() || self.automation.active() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.automation.handle_screenshot(ui.ctx());
        egui::Panel::top("top_bar").show(ui, |ui| self.top_bar(ui));
        panels::about::window(ui.ctx(), &mut self.about);
        match self.settings.page {
            Page::Receiver => self.receiver_page(ui),
            Page::Transmitter => self.tx_page.show(
                ui,
                &mut self.settings,
                &mut self.devices,
                &mut self.tx,
                !self.mute,
            ),
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        if let Err(e) = self.store.save_if_changed(&self.settings) {
            eprintln!("cannot save settings: {e}");
        }
        self.rx.shutdown();
        self.tx.shutdown();
    }
}
