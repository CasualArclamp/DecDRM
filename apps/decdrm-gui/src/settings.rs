//! Persistent GUI settings: the last source, input format, audio and view choices,
//! stored as TOML in the per-user configuration directory:
//! `%APPDATA%\decdrm\gui.toml` on Windows, `$XDG_CONFIG_HOME/decdrm/gui.toml` (or
//! `~/.config/decdrm/gui.toml`) elsewhere.
//!
//! Rust notes: `#[derive(Serialize, Deserialize)]` makes serde generate the TOML
//! (de)serialisation code at compile time. `#[serde(default)]` on the struct fills
//! every field missing from the file with its `Default` value, so settings files
//! written by older versions still load after new fields are added (and unknown fields
//! from newer versions are ignored).

use decdrm_engine::{EngineConfig, InputFormat, InputSpec, RealChannel, ReceiverConfig};
use serde::{Deserialize, Serialize};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// Where the signal comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SourceKind {
    /// A WAV/FLAC recording.
    #[default]
    File,
    /// A sound-card input (e.g. a virtual audio cable fed by a web SDR).
    Device,
    /// A KiwiSDR on the internet, tuned by DecDRM (its I/Q).
    Kiwi,
    /// A local SDR receiver (USB, or an rtl_tcp / SDR++ server).
    Radio,
    /// MDI or RSCI over UDP (or a recording): a multiplex decoded elsewhere.
    Mdi,
}

impl SourceKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::File => "Recording",
            Self::Device => "Sound card",
            Self::Kiwi => "KiwiSDR",
            Self::Radio => "Local SDR",
            Self::Mdi => "MDI/RSCI",
        }
    }
}

/// The local SDR (a `[radio]` table in the file).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RadioSettings {
    /// Key of the receiver (`rtlsdr`, …); empty: the first one that is connected.
    pub receiver: String,
    /// Dial, kHz.
    pub freq_khz: f64,
    /// Sample rate, MS/s (0: the usual one).
    pub rate_msps: f64,
    /// host:port of a server.
    pub address: String,
    /// Frequency of an external up-converter, MHz (0: none).
    pub converter_mhz: f64,
    /// The RX-888 firmware image.
    pub firmware: Option<PathBuf>,
    /// The recording of the test band, for this run only.
    #[serde(skip)]
    pub test: Option<PathBuf>,
    /// The controls that the user changed: `receiver.key` and the value.
    pub controls: std::collections::BTreeMap<String, f64>,
}

impl Default for RadioSettings {
    fn default() -> Self {
        Self {
            receiver: String::new(),
            freq_khz: 6140.0,
            rate_msps: 0.0,
            address: String::new(),
            converter_mhz: 0.0,
            firmware: None,
            test: None,
            controls: Default::default(),
        }
    }
}

impl RadioSettings {
    pub fn model(&self) -> decdrm_engine::radio::Model {
        decdrm_engine::radio::Model::parse(&self.receiver).unwrap_or_default()
    }

    /// Why the receiver cannot start.
    pub fn missing(&self) -> Option<&'static str> {
        use decdrm_engine::radio::Model;
        match self.model() {
            Model::Rx888 if self.firmware.is_none() => Some("select the firmware file of the RX-888 first"),
            m if m.network() && self.address.trim().is_empty() => Some("enter the address of the server first"),
            _ => None,
        }
    }

    /// Remember a control of the receiver.
    pub fn keep(&mut self, key: &str, value: f64) {
        self.controls.insert(format!("{}.{key}", self.model().key()), value);
    }

    pub fn input(&self) -> Result<InputSpec, String> {
        use decdrm_engine::radio::{Model, Options, RadioLink, RadioSpec};
        if let Some(m) = self.missing() {
            return Err(m.into());
        }
        let model = self.model();
        let link = RadioLink::default();
        for (k, v) in &self.controls {
            if let Some(key) = k.strip_prefix(model.key()).and_then(|k| k.strip_prefix('.')) {
                link.set_control(key, *v);
            }
        }
        let options = Options {
            model,
            hz: self.freq_khz * 1e3,
            rate: self.rate_msps * 1e6,
            address: self.address.trim().into(),
            file: if model == Model::Test { self.test.clone() } else { self.firmware.clone() },
            // An RX-888 or an Airspy HF+ receives HF directly.
            converter: if matches!(model, Model::Rx888 | Model::AirspyHf | Model::SdrPp | Model::Test) { 0.0 } else { self.converter_mhz * 1e6 },
        };
        Ok(InputSpec::Radio(RadioSpec { options, link }))
    }
}

/// The MDI/RSCI source (an `[mdi]` table in the file).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct MdiSourceSettings {
    /// Where it comes from: a UDP port, `group:port`, `interface:group:port` or
    /// `source:interface:group:port` (Dream's syntax), or a recording.
    pub origin: String,
    /// Send RCI commands (tune, select a service) to the RSCI receiver here
    /// (`port`, `host:port`); empty: none.
    pub rci: String,
    /// Frequency to tune the RSCI receiver to by RCI, kHz (0: not set).
    pub freq_khz: f64,
}

impl MdiSourceSettings {
    /// The engine input, or what is wrong.
    pub fn input(&self, realtime: bool) -> Result<decdrm_engine::InputSpec, String> {
        use decdrm_engine::decdrm_mdi::source::MdiOrigin;
        if self.origin.trim().is_empty() {
            return Err("enter the UDP port the MDI/RSCI comes to (or group:port), or a recording".into());
        }
        let origin = MdiOrigin::parse(&self.origin).map_err(|e| format!("MDI/RSCI: {e}"))?;
        let rci = match self.rci.trim() {
            "" => None,
            r => Some(r.parse().map_err(|e| format!("RCI address: {e}"))?),
        };
        Ok(decdrm_engine::InputSpec::Mdi(decdrm_engine::MdiSpec { origin, realtime, rci }))
    }
}

/// The KiwiSDR source.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct KiwiSettings {
    /// Address as typed: host, host:port or a URL copied from the browser.
    pub address: String,
    /// Diversity reception: a second KiwiSDR on the same frequency, combined with the
    /// first (empty: one KiwiSDR).
    pub address2: String,
    /// Frequency to tune, kHz (0: not set yet).
    pub freq_khz: f64,
    /// Addresses used before, newest first.
    pub recent: Vec<String>,
    /// Name shown in the KiwiSDR's user list.
    pub name: String,
    /// Password of a KiwiSDR whose channels need one; kept for this run only.
    #[serde(skip)]
    pub password: String,
}

impl Default for KiwiSettings {
    fn default() -> Self {
        Self {
            address: String::new(),
            address2: String::new(),
            freq_khz: 0.0,
            recent: Vec::new(),
            name: "DecDRM".into(),
            password: String::new(),
        }
    }
}

impl KiwiSettings {
    /// How many addresses [`Self::recent`] keeps.
    pub const MAX_RECENT: usize = 8;

    /// Put the current addresses at the top of [`Self::recent`].
    pub fn remember(&mut self) {
        for a in [self.address2.trim().to_string(), self.address.trim().to_string()] {
            if a.is_empty() {
                continue;
            }
            self.recent.retain(|r| !r.eq_ignore_ascii_case(&a));
            self.recent.insert(0, a);
        }
        self.recent.truncate(Self::MAX_RECENT);
    }

    /// Diversity reception from two KiwiSDRs.
    pub fn diversity(&self) -> bool {
        !self.address2.trim().is_empty()
    }

    /// The input: one KiwiSDR, or two for diversity reception; or what is missing.
    pub fn input(&self) -> Result<decdrm_engine::InputSpec, String> {
        use decdrm_engine::InputSpec;
        let first = InputSpec::Kiwi(self.config()?);
        if !self.diversity() {
            return Ok(first);
        }
        let second = self.config_for(&self.address2).map_err(|e| format!("second {e}"))?;
        Ok(InputSpec::Diversity(Box::new([first, InputSpec::Kiwi(second)])))
    }

    /// The connection to make, or what is missing.
    pub fn config(&self) -> Result<decdrm_engine::decdrm_kiwi::KiwiConfig, String> {
        self.config_for(&self.address)
    }

    /// The connection to the KiwiSDR at `address`, or what is missing.
    fn config_for(&self, address: &str) -> Result<decdrm_engine::decdrm_kiwi::KiwiConfig, String> {
        use decdrm_engine::decdrm_kiwi::{AddressError, KiwiAddress, KiwiConfig};
        let address = KiwiAddress::parse(address).map_err(|e| match e {
            AddressError::Empty => "enter a KiwiSDR address (host, host:port or its URL), or use \"Find…\"".to_string(),
            e => format!("KiwiSDR address: {e}"),
        })?;
        if !self.freq_khz.is_finite() || self.freq_khz <= 0.0 {
            return Err("enter the frequency to tune the KiwiSDR to (kHz)".into());
        }
        let mut cfg = KiwiConfig::new(address, self.freq_khz);
        cfg.password = self.password.clone();
        let name = self.name.trim();
        cfg.ident = if name.is_empty() { "DecDRM".into() } else { name.to_string() };
        Ok(cfg)
    }
}

/// How the input samples represent the signal (maps to [`InputFormat`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SignalFormat {
    /// Real IF / audio signal on one channel (or a mix of two).
    #[default]
    Real,
    /// I/Q, I on the left channel.
    Iq,
    /// I/Q, I on the right channel (mirrors the spectrum).
    IqSwapped,
}

impl SignalFormat {
    pub const ALL: [SignalFormat; 3] = [Self::Real, Self::Iq, Self::IqSwapped];

    pub fn label(self) -> &'static str {
        match self {
            Self::Real => "Real (IF)",
            Self::Iq => "I/Q",
            Self::IqSwapped => "I/Q swapped",
        }
    }

    pub fn is_iq(self) -> bool {
        !matches!(self, Self::Real)
    }
}

/// Which channel of a real input carries the signal (maps to [`RealChannel`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ChannelChoice {
    Left,
    Right,
    /// (L + R) / 2 — also right for mono sources.
    #[default]
    Mix,
    /// (L − R) / 2.
    Diff,
}

impl ChannelChoice {
    pub const ALL: [ChannelChoice; 4] = [Self::Left, Self::Right, Self::Mix, Self::Diff];

    pub fn label(self) -> &'static str {
        match self {
            Self::Left => "Left",
            Self::Right => "Right",
            Self::Mix => "L+R",
            Self::Diff => "L−R",
        }
    }

    pub fn real_channel(self) -> RealChannel {
        match self {
            Self::Left => RealChannel::Left,
            Self::Right => RealChannel::Right,
            Self::Mix => RealChannel::Mix,
            Self::Diff => RealChannel::Diff,
        }
    }
}

/// Colour theme.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ThemeChoice {
    /// Follow the operating system.
    #[default]
    System,
    Dark,
    Light,
}

impl ThemeChoice {
    pub const ALL: [ThemeChoice; 3] = [Self::System, Self::Dark, Self::Light];

    pub fn label(self) -> &'static str {
        match self {
            Self::System => "System theme",
            Self::Dark => "Dark",
            Self::Light => "Light",
        }
    }

    pub fn preference(self) -> eframe::egui::ThemePreference {
        use eframe::egui::ThemePreference;
        match self {
            Self::System => ThemePreference::System,
            Self::Dark => ThemePreference::Dark,
            Self::Light => ThemePreference::Light,
        }
    }
}

/// Tab of the plot area.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PlotTab {
    #[default]
    Overview,
    Spectrum,
    Waterfall,
    Constellations,
    /// Spectrum of the decoded audio.
    Audio,
    Channel,
    /// The channel's gain per carrier over time.
    Fading,
    Impulse,
    /// The channel's scattering function: propagation paths by delay and Doppler.
    DelayDoppler,
    Snr,
    /// Diversity reception: how the two KiwiSDRs' signals are combined (shown while
    /// diversity reception runs).
    Diversity,
    /// Reception figures and error rates of the last minutes.
    History,
    /// Broadcast schedule: the DRM stations on the air (not a plot; see
    /// `panels::schedule`).
    Schedule,
}

impl PlotTab {
    pub const ALL: [PlotTab; 13] = [
        Self::Overview,
        Self::Spectrum,
        Self::Waterfall,
        Self::Constellations,
        Self::Audio,
        Self::Channel,
        Self::Fading,
        Self::Impulse,
        Self::DelayDoppler,
        Self::Snr,
        Self::Diversity,
        Self::History,
        Self::Schedule,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Overview => "Overview",
            Self::Spectrum => "Spectrum",
            Self::Waterfall => "Waterfall",
            Self::Constellations => "Constellations",
            Self::Audio => "Audio",
            Self::Channel => "Channel",
            Self::Fading => "Fading",
            Self::Impulse => "Impulse response",
            Self::DelayDoppler => "Delay–Doppler",
            Self::Snr => "SNR per carrier",
            Self::Diversity => "Diversity",
            Self::History => "History",
            Self::Schedule => "Schedule",
        }
    }
}

/// Tab of the data-service area.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DataTab {
    #[default]
    Slideshow,
    Journaline,
    /// MOT Broadcast Website files.
    Website,
    Epg,
    Info,
}

impl DataTab {
    pub const ALL: [DataTab; 5] = [
        Self::Slideshow,
        Self::Journaline,
        Self::Website,
        Self::Epg,
        Self::Info,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Slideshow => "Slideshow",
            Self::Journaline => "Journaline",
            Self::Website => "Website",
            Self::Epg => "EPG",
            Self::Info => "Data info",
        }
    }
}

/// Top-level page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Page {
    #[default]
    Receiver,
    Transmitter,
}

/// Where the transmitter's signal goes, overriding the station file's `[output]`
/// without editing it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TxOutput {
    /// As the station file says.
    #[default]
    Config,
    /// Only to [`Settings::tx_output_file`].
    File,
    /// Only to the sound card [`Settings::tx_output_device`].
    Device,
}

impl TxOutput {
    pub const ALL: [TxOutput; 3] = [Self::Config, Self::File, Self::Device];

    pub fn label(self) -> &'static str {
        match self {
            Self::Config => "As configured",
            Self::File => "File",
            Self::Device => "Sound card",
        }
    }
}

/// Everything the GUI remembers between runs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub source: SourceKind,
    /// Last recording.
    pub file: Option<PathBuf>,
    /// Sound-card input by name (`None` = system default).
    pub input_device: Option<String>,
    pub format: SignalFormat,
    pub real_channel: ChannelChoice,
    /// Mirror the spectrum.
    pub flip: bool,
    /// Also accept spectrally inverted signals during acquisition.
    pub auto_flip: bool,
    /// Pace recordings to real time (otherwise decode as fast as possible).
    pub realtime: bool,
    pub play_audio: bool,
    /// Sound-card output by name (`None` = system default).
    pub output_device: Option<String>,
    /// Playback volume, percent (0–100; see [`volume_gain`]).
    pub volume: f32,
    /// Folder of the last audio recording (the *Record…* dialog opens there).
    pub record_dir: Option<PathBuf>,
    /// Stations whose SBR band is smoothed (the Audio panel's *Smooth SBR*), by DRM
    /// service ID.
    pub smooth_sbr_services: Vec<u32>,
    /// Save received data objects (slides, website files, programme guides) below this
    /// directory (the engine's `data_dir`); `None` saves nothing but the website files
    /// the browser needs (see `website`).
    pub data_dir: Option<PathBuf>,
    pub theme: ThemeChoice,
    pub plot_tab: PlotTab,
    pub data_tab: DataTab,
    pub show_log: bool,
    /// The waterfall's frequency axis fits the DRM signal (once one is found).
    pub waterfall_fit: bool,
    pub page: Page,
    /// Last station configuration file of the Transmitter tab (`None`: the example).
    pub station_config: Option<PathBuf>,
    pub tx_output: TxOutput,
    /// Output file for [`TxOutput::File`].
    pub tx_output_file: Option<PathBuf>,
    /// Sound card for [`TxOutput::Device`] (`None` = system default).
    pub tx_output_device: Option<String>,
    /// Stop transmitting after [`Settings::tx_duration_s`] seconds of signal.
    pub tx_duration_enabled: bool,
    pub tx_duration_s: f64,
    /// The Schedule tab's options (a `[schedule]` table in the file).
    pub schedule: crate::schedule::ScheduleSettings,
    /// The KiwiSDR source (a `[kiwi]` table in the file).
    pub kiwi: KiwiSettings,
    /// The local SDR.
    pub radio: RadioSettings,
    /// The MDI/RSCI source.
    pub mdi: MdiSourceSettings,
    /// Remote control: listen for RCI commands here (a UDP port, or `address:port`);
    /// empty: off.
    pub rci_listen: String,
}

pub use decdrm_engine::volume_gain;

impl Default for Settings {
    fn default() -> Self {
        Self {
            source: SourceKind::File,
            file: None,
            input_device: None,
            format: SignalFormat::Real,
            real_channel: ChannelChoice::Mix,
            flip: false,
            auto_flip: true,
            realtime: true,
            play_audio: true,
            output_device: None,
            volume: 100.0,
            record_dir: None,
            smooth_sbr_services: Vec::new(),
            data_dir: None,
            theme: ThemeChoice::System,
            plot_tab: PlotTab::Overview,
            data_tab: DataTab::Slideshow,
            show_log: true,
            waterfall_fit: true,
            page: Page::Receiver,
            station_config: None,
            tx_output: TxOutput::Config,
            tx_output_file: None,
            tx_output_device: None,
            tx_duration_enabled: true,
            tx_duration_s: 60.0,
            schedule: crate::schedule::ScheduleSettings::default(),
            kiwi: KiwiSettings::default(),
            radio: RadioSettings::default(),
            mdi: MdiSourceSettings::default(),
            rci_listen: String::new(),
        }
    }
}

impl Settings {
    /// The receiver's input format.
    pub fn input_format(&self) -> InputFormat {
        match self.format {
            SignalFormat::Real => InputFormat::Real(self.real_channel.real_channel()),
            SignalFormat::Iq => InputFormat::Iq { swap: false },
            SignalFormat::IqSwapped => InputFormat::Iq { swap: true },
        }
    }

    /// Engine configuration for the selected source, or why none can be built.
    pub fn engine_config(&self) -> Result<EngineConfig, String> {
        let input = match self.source {
            SourceKind::File => {
                let path = self
                    .file
                    .clone()
                    .ok_or("no recording selected — use \"Open…\" first")?;
                // A recording of MDI/RSCI packets rather than of a signal.
                if decdrm_engine::decdrm_mdi::file::has_recording_extension(&path) {
                    let origin = decdrm_engine::decdrm_mdi::source::MdiOrigin::File { path, port: None };
                    InputSpec::Mdi(decdrm_engine::MdiSpec { origin, realtime: self.realtime, rci: None })
                } else {
                    InputSpec::File {
                        path,
                        realtime: self.realtime,
                    }
                }
            }
            SourceKind::Device => InputSpec::Device {
                name: self.input_device.clone(),
                // I/Q needs both channels; a real signal uses the device default.
                channels: self.format.is_iq().then_some(2),
            },
            // Always I/Q: the engine sets the receiver's format itself.
            SourceKind::Kiwi => self.kiwi.input()?,
            SourceKind::Radio => self.radio.input()?,
            SourceKind::Mdi => self.mdi.input(self.realtime)?,
        };
        let rci_listen = match self.rci_listen.trim() {
            "" => None,
            r => Some(r.parse().map_err(|e| format!("remote control (RCI) address: {e}"))?),
        };
        // `..EngineConfig::default()` ("struct update syntax") takes every field not
        // named here from the engine's defaults, so this keeps compiling when the
        // engine gains new options.
        Ok(EngineConfig {
            input,
            receiver: ReceiverConfig {
                input: self.input_format(),
                flip: self.flip,
                auto_flip: self.auto_flip,
                ..ReceiverConfig::default()
            },
            play_audio: self.play_audio,
            output_device: self.output_device.clone(),
            volume: volume_gain(self.volume),
            data_dir: self.data_dir.clone(),
            publish_interval: crate::receiver::PUBLISH_INTERVAL,
            rci_listen,
            ..EngineConfig::default()
        })
    }

    /// One-line description of the selected source for the log.
    pub fn source_label(&self) -> String {
        let fmt = match self.format {
            SignalFormat::Real => format!("real, {}", self.real_channel.label()),
            f => f.label().to_string(),
        };
        match self.source {
            SourceKind::File => {
                let name = self
                    .file
                    .as_deref()
                    .and_then(Path::file_name)
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "(no file)".into());
                format!(
                    "{name} ({fmt}{})",
                    if self.realtime { ", real time" } else { "" }
                )
            }
            SourceKind::Device => {
                format!(
                    "{} ({fmt})",
                    self.input_device.as_deref().unwrap_or("default input")
                )
            }
            SourceKind::Kiwi if self.kiwi.diversity() => format!(
                "KiwiSDR {} + {} at {:.1} kHz (I/Q, diversity)",
                self.kiwi.address.trim(),
                self.kiwi.address2.trim(),
                self.kiwi.freq_khz
            ),
            SourceKind::Kiwi => format!("KiwiSDR {} at {:.1} kHz (I/Q)", self.kiwi.address.trim(), self.kiwi.freq_khz),
            SourceKind::Radio => format!("{} at {:.1} kHz (I/Q)", self.radio.model().name(), self.radio.freq_khz),
            SourceKind::Mdi => {
                let rci = if self.mdi.rci.trim().is_empty() { String::new() } else { format!(", RCI to {}", self.mdi.rci.trim()) };
                format!("MDI/RSCI {}{rci}", self.mdi.origin.trim())
            }
        }
    }

    /// Select a newly opened recording and guess its signal format from the name
    /// (DecDRM/Dream recordings of I/Q signals carry an `IQ` token, e.g.
    /// `Test_Mode_B_10kHz_IQ_Pos_26dB_SNR.flac`). Returns the guessed format.
    pub fn open_file(&mut self, path: PathBuf) -> SignalFormat {
        let iq = path
            .file_stem()
            .is_some_and(|s| name_has_iq_token(&s.to_string_lossy()));
        self.format = match (iq, self.format) {
            (true, SignalFormat::Real) => SignalFormat::Iq,
            (true, f) => f,
            (false, _) => SignalFormat::Real,
        };
        self.file = Some(path);
        self.source = SourceKind::File;
        self.format
    }
}

/// `true` if `name` contains `IQ` as a separate token (split at anything that is not a
/// letter or digit), case-insensitively.
pub fn name_has_iq_token(name: &str) -> bool {
    name.split(|c: char| !c.is_ascii_alphanumeric())
        .any(|t| t.eq_ignore_ascii_case("iq"))
}

/// Default settings-file location (see the module docs).
pub fn default_config_path() -> Option<PathBuf> {
    config_path_for(cfg!(windows), |key| std::env::var_os(key))
}

/// Settings-file location for a platform, with the environment passed in as a lookup
/// function so tests do not depend on the real environment. (`impl Fn(&str) -> …` is a
/// generic parameter: any closure taking a `&str` works.)
fn config_path_for(windows: bool, env: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    let non_empty = |key: &str| env(key).filter(|v| !v.is_empty()).map(PathBuf::from);
    let base = if windows {
        non_empty("APPDATA")?
    } else {
        non_empty("XDG_CONFIG_HOME").or_else(|| non_empty("HOME").map(|h| h.join(".config")))?
    };
    Some(base.join("decdrm").join("gui.toml"))
}

/// Parse a settings file's text.
pub fn parse(text: &str) -> Result<Settings, String> {
    toml::from_str(text).map_err(|e| e.to_string())
}

/// Serialise settings to TOML text.
pub fn to_toml(settings: &Settings) -> Result<String, String> {
    toml::to_string_pretty(settings).map_err(|e| e.to_string())
}

/// Loads and saves [`Settings`], writing only when they changed.
pub struct SettingsStore {
    path: Option<PathBuf>,
    saved: Option<Settings>,
}

impl SettingsStore {
    /// Load from `path` (or the default location). A missing file gives the defaults;
    /// an unreadable one gives the defaults plus a warning for the log.
    pub fn load(path: Option<PathBuf>) -> (Self, Settings, Option<String>) {
        let path = path.or_else(default_config_path);
        let Some(p) = path.clone() else {
            return (
                Self { path, saved: None },
                Settings::default(),
                Some("no settings directory found".into()),
            );
        };
        match std::fs::read_to_string(&p) {
            Ok(text) => match parse(&text) {
                Ok(s) => (
                    Self {
                        path,
                        saved: Some(s.clone()),
                    },
                    s,
                    None,
                ),
                Err(e) => {
                    let warn = format!("ignoring unreadable settings file {}: {e}", p.display());
                    (Self { path, saved: None }, Settings::default(), Some(warn))
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                (Self { path, saved: None }, Settings::default(), None)
            }
            Err(e) => {
                let warn = format!("cannot read settings file {}: {e}", p.display());
                (Self { path, saved: None }, Settings::default(), Some(warn))
            }
        }
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// `true` if `settings` differ from what was last loaded or saved.
    pub fn is_dirty(&self, settings: &Settings) -> bool {
        self.saved.as_ref() != Some(settings)
    }

    /// Write `settings` if they changed. The file is written to a temporary name and
    /// then renamed over the old one, so a crash cannot leave a truncated file.
    pub fn save_if_changed(&mut self, settings: &Settings) -> Result<(), String> {
        if !self.is_dirty(settings) {
            return Ok(());
        }
        let Some(path) = self.path.clone() else {
            return Ok(());
        };
        // Remember the attempt even if it fails, so a read-only directory does not
        // cause a retry (and an error message) on every frame.
        self.saved = Some(settings.clone());
        let text = to_toml(settings)?;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("creating {}: {e}", dir.display()))?;
        }
        let tmp = path.with_extension("toml.tmp");
        std::fs::write(&tmp, text).map_err(|e| format!("writing {}: {e}", tmp.display()))?;
        std::fs::rename(&tmp, &path).map_err(|e| format!("replacing {}: {e}", path.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toml_round_trip() {
        let s = Settings {
            source: SourceKind::Device,
            file: Some(PathBuf::from("samples/DW_ModeB_10kHz.flac")),
            input_device: Some("CABLE-A Output".into()),
            format: SignalFormat::IqSwapped,
            real_channel: ChannelChoice::Diff,
            flip: true,
            auto_flip: false,
            realtime: false,
            play_audio: false,
            output_device: Some("Speakers".into()),
            volume: 35.0,
            record_dir: Some(PathBuf::from("recordings")),
            smooth_sbr_services: vec![1, 0xD0D003],
            data_dir: Some(PathBuf::from("received")),
            theme: ThemeChoice::Light,
            plot_tab: PlotTab::History,
            data_tab: DataTab::Website,
            show_log: false,
            waterfall_fit: false,
            page: Page::Transmitter,
            station_config: Some(PathBuf::from("stations/test.toml")),
            tx_output: TxOutput::Device,
            tx_output_file: Some(PathBuf::from("out.wav")),
            tx_output_device: Some("CABLE-A Input".into()),
            tx_duration_enabled: false,
            tx_duration_s: 12.5,
            schedule: crate::schedule::ScheduleSettings {
                source: "dream".into(),
                show_all: true,
                all_broadcasts: true,
                filter: "korean".into(),
                freq: "6140".into(),
            },
            kiwi: KiwiSettings {
                address: "kiwi.example:8074".into(),
                address2: "second.example".into(),
                freq_khz: 6140.0,
                recent: vec!["kiwi.example:8074".into(), "other.example".into()],
                name: "Listener".into(),
                // Not saved.
                password: String::new(),
            },
            radio: RadioSettings { receiver: "hackrf".into(), rate_msps: 8.0, ..RadioSettings::default() },
            mdi: MdiSourceSettings { origin: "239.1.2.3:8000".into(), rci: "192.168.1.9:8001".into(), freq_khz: 6030.0 },
            rci_listen: "8002".into(),
        };
        let text = to_toml(&s).unwrap();
        assert!(text.contains("format = \"iq-swapped\""), "{text}");
        assert!(text.contains("tx_output = \"device\""), "{text}");
        assert!(text.contains("plot_tab = \"history\""), "{text}");
        assert!(text.contains("volume = 35.0"), "{text}");
        assert!(text.contains("smooth_sbr_services = ["), "{text}");
        assert!(text.contains("[schedule]"), "{text}");
        assert_eq!(parse(&text).unwrap(), s);
        let partial = parse("[schedule]\nfreq = \"6140\"\n").unwrap();
        assert_eq!(
            partial.schedule.source, "eibi",
            "missing schedule options take their defaults"
        );
    }

    #[test]
    fn missing_and_unknown_fields_are_tolerated() {
        let s = parse("flip = true\nsome_future_option = 3\n").unwrap();
        assert!(s.flip);
        assert_eq!(s.format, SignalFormat::Real);
        assert!(s.auto_flip, "defaults fill missing fields");
        assert!(parse("flip = \"yes\"").is_err());
    }

    #[test]
    fn engine_config_mapping() {
        let mut s = Settings {
            file: Some("a.flac".into()),
            ..Settings::default()
        };
        let cfg = s.engine_config().unwrap();
        assert!(matches!(cfg.input, InputSpec::File { realtime: true, .. }));
        assert_eq!(cfg.receiver.input, InputFormat::Real(RealChannel::Mix));
        assert!(cfg.receiver.auto_flip && !cfg.receiver.flip);
        assert_eq!(cfg.data_dir, None);
        s.data_dir = Some("received".into());
        assert_eq!(
            s.engine_config().unwrap().data_dir,
            Some(PathBuf::from("received"))
        );

        s.source = SourceKind::Device;
        s.format = SignalFormat::IqSwapped;
        s.flip = true;
        s.input_device = Some("CABLE-B Output".into());
        let cfg = s.engine_config().unwrap();
        match cfg.input {
            InputSpec::Device { name, channels } => {
                assert_eq!(name.as_deref(), Some("CABLE-B Output"));
                assert_eq!(channels, Some(2));
            }
            other => panic!("unexpected input {other:?}"),
        }
        assert_eq!(cfg.receiver.input, InputFormat::Iq { swap: true });
        assert!(cfg.receiver.flip);

        s.format = SignalFormat::Real;
        assert!(matches!(
            s.engine_config().unwrap().input,
            InputSpec::Device { channels: None, .. }
        ));

        let no_file = Settings::default();
        assert!(no_file.engine_config().is_err());
    }

    #[test]
    fn kiwi_source() {
        let mut s = Settings { source: SourceKind::Kiwi, ..Settings::default() };
        assert!(s.engine_config().unwrap_err().contains("KiwiSDR address"));
        s.kiwi.address = "http://kiwi.example:8074/?f=6140iqz10".into();
        assert!(s.engine_config().unwrap_err().contains("frequency"));
        s.kiwi.freq_khz = 6140.0;
        s.kiwi.password = "secret".into();
        s.kiwi.name = "  ".into();
        let cfg = s.engine_config().unwrap();
        let InputSpec::Kiwi(k) = cfg.input else { panic!("not a Kiwi input") };
        assert_eq!((k.address.host.as_str(), k.address.port, k.freq_khz), ("kiwi.example", 8074, 6140.0));
        assert_eq!((k.password.as_str(), k.ident.as_str()), ("secret", "DecDRM"));
        assert!(s.source_label().starts_with("KiwiSDR http://kiwi.example:8074"));
        // A second Kiwi: diversity reception from both, on the same frequency.
        s.kiwi.address2 = "bad address".into();
        assert!(s.engine_config().unwrap_err().starts_with("second KiwiSDR address"));
        s.kiwi.address2 = "far.example".into();
        let cfg = s.engine_config().unwrap();
        let InputSpec::Diversity(b) = cfg.input else { panic!("not a diversity input") };
        let [InputSpec::Kiwi(k1), InputSpec::Kiwi(k2)] = *b else { panic!("not two Kiwis") };
        assert_eq!((k1.address.host.as_str(), k2.address.host.as_str(), k2.address.port), ("kiwi.example", "far.example", 8073));
        assert_eq!((k2.freq_khz, k2.password.as_str()), (6140.0, "secret"));
        assert!(s.source_label().contains("+ far.example") && s.source_label().contains("diversity"));
        s.kiwi.remember();
        assert_eq!(&s.kiwi.recent[..2], ["http://kiwi.example:8074/?f=6140iqz10", "far.example"]);
        s.kiwi.address2.clear();
        // Recent addresses: newest first, no duplicates, at most MAX_RECENT.
        for i in 0..10 {
            s.kiwi.address = format!("k{i}.example");
            s.kiwi.remember();
        }
        s.kiwi.address = "K5.example".into();
        s.kiwi.remember();
        assert_eq!(s.kiwi.recent.len(), KiwiSettings::MAX_RECENT);
        assert_eq!(s.kiwi.recent[0], "K5.example");
        assert_eq!(s.kiwi.recent.iter().filter(|r| r.eq_ignore_ascii_case("k5.example")).count(), 1);
        // The password is never written to the settings file.
        let text = toml::to_string(&s).unwrap();
        assert!(!text.contains("secret"), "{text}");
    }

    #[test]
    fn iq_guess_from_file_name() {
        assert!(name_has_iq_token("Test_Mode_B_10kHz_IQ_Pos_26dB_SNR"));
        assert!(name_has_iq_token("rec-iq"));
        assert!(!name_has_iq_token("DW_ModeB_10kHz"));
        assert!(!name_has_iq_token("LIQUID_ModeA")); // only whole tokens count

        let mut s = Settings::default();
        assert_eq!(
            s.open_file("x/Test_Mode_B_10kHz_IQ_Pos.flac".into()),
            SignalFormat::Iq
        );
        s.format = SignalFormat::IqSwapped;
        assert_eq!(
            s.open_file("y/Other_IQ.flac".into()),
            SignalFormat::IqSwapped,
            "keeps the I/Q flavour"
        );
        assert_eq!(
            s.open_file("z/DW_ModeB_10kHz.flac".into()),
            SignalFormat::Real
        );
        assert_eq!(s.source, SourceKind::File);
    }

    #[test]
    fn config_paths() {
        let env = |pairs: &'static [(&'static str, &'static str)]| {
            move |k: &str| {
                pairs
                    .iter()
                    .find(|(key, _)| *key == k)
                    .map(|(_, v)| OsString::from(*v))
            }
        };
        assert_eq!(
            config_path_for(true, env(&[("APPDATA", r"C:\Users\me\AppData\Roaming")])),
            Some(
                PathBuf::from(r"C:\Users\me\AppData\Roaming")
                    .join("decdrm")
                    .join("gui.toml")
            )
        );
        assert_eq!(config_path_for(true, env(&[])), None);
        assert_eq!(
            config_path_for(
                false,
                env(&[("XDG_CONFIG_HOME", "/cfg"), ("HOME", "/home/me")])
            ),
            Some(PathBuf::from("/cfg/decdrm/gui.toml"))
        );
        assert_eq!(
            config_path_for(false, env(&[("XDG_CONFIG_HOME", ""), ("HOME", "/home/me")])),
            Some(PathBuf::from("/home/me/.config/decdrm/gui.toml"))
        );
    }

    #[test]
    fn store_saves_only_changes() {
        let dir = std::env::temp_dir().join(format!("decdrm-gui-test-{}", std::process::id()));
        let path = dir.join("gui.toml");
        let _ = std::fs::remove_file(&path);
        let (mut store, mut s, warn) = SettingsStore::load(Some(path.clone()));
        assert!(warn.is_none());
        assert!(store.is_dirty(&s), "nothing saved yet");
        s.flip = true;
        store.save_if_changed(&s).unwrap();
        assert!(!store.is_dirty(&s));
        let (_, loaded, _) = SettingsStore::load(Some(path.clone()));
        assert_eq!(loaded, s);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_local_sdr_keeps_its_controls() {
        let mut s = Settings { source: SourceKind::Radio, ..Settings::default() };
        s.radio.receiver = "hackrf".into();
        s.radio.keep("lna", 24.0);
        let back: Settings = toml::from_str(&toml::to_string(&s).unwrap()).unwrap();
        assert_eq!(back, s);
        assert_eq!(back.radio.controls.get("hackrf.lna"), Some(&24.0));
        let Ok(InputSpec::Radio(r)) = back.radio.input() else { panic!("a radio") };
        assert_eq!((r.options.hz, r.options.model.key()), (6_140_000.0, "hackrf"));
        s.radio.receiver = "sdrpp".into();
        assert!(s.engine_config().is_err(), "a server needs an address");
    }
}
