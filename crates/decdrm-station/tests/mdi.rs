//! MDI and RSCI input end to end: a station's frames as MDI (what a content server
//! sends, `Station::capture_mdi`) go to the engine — from a recording, and over UDP
//! with PFT fragmentation, Reed–Solomon protection, a lost fragment per packet and an
//! RSCI receiver's status items — and the engine decodes the audio, the text and the
//! services without any radio part; RCI commands go back to the "receiver".

use decdrm_engine::decdrm_mdi::file::{DcpFileWriter, FileKind};
use decdrm_engine::decdrm_mdi::net::{UdpOrigin, UdpSender};
use decdrm_engine::decdrm_mdi::pft::{PftConfig, fragment};
use decdrm_engine::decdrm_mdi::rci::{RciCommand, RciListener};
use decdrm_engine::decdrm_mdi::rsci::{ImpulseResponse, RxFlags};
use decdrm_engine::decdrm_mdi::source::MdiOrigin;
use decdrm_engine::decdrm_mdi::{MdiFrame, Protocol, RsciStatus};
use decdrm_engine::{Command, Engine, EngineConfig, EngineEvent, InputSpec, MdiSpec, Snapshot};
use decdrm_station::{Station, StationConfig};
use std::net::Ipv4Addr;
use std::time::{Duration, Instant};

/// `frames` frames of a mode B, 10 kHz station (AAC tone, a text message) as MDI.
fn station_mdi(frames: u64) -> Vec<MdiFrame> {
    let dir = tempfile::tempdir().unwrap();
    let toml = r#"
        [channel]
        mode = "B"
        occupancy = 3
        msc_mode = "64-QAM"
        interleaving = "short"
        [output]
        file = "rf.wav"
        [[service]]
        label = "MDI Test"
        id = 0xD0D0C9
        [service.audio]
        codec = "aac"
        core_rate = 24000
        text = ["Hello MDI"]
        input = { tone_hz = 1000.0 }
    "#;
    let mut cfg = StationConfig::from_toml_str(toml).unwrap();
    cfg.base_dir = Some(dir.path().to_path_buf());
    let mut station = Station::new(cfg).unwrap_or_else(|e| panic!("{e}"));
    station.capture_mdi(true);
    (0..frames)
        .map(|_| {
            station.transmit_frame().unwrap();
            station.last_mdi().cloned().unwrap()
        })
        .collect()
}

/// Collect the engine's log until `done` holds for a snapshot or `limit` passes.
fn run_until(engine: &Engine, log: &mut Vec<String>, limit: Duration, done: impl Fn(&Snapshot) -> bool) -> bool {
    let deadline = Instant::now() + limit;
    while Instant::now() < deadline {
        if let Some(EngineEvent::Log(l)) = engine.recv_event(Duration::from_millis(20)) {
            log.push(l);
        }
        if done(&engine.snapshot()) {
            return true;
        }
    }
    false
}

/// An MDI recording (file framing, as Dream writes `.rsA`): decoded to the end.
#[test]
fn mdi_recording_through_the_engine() {
    let frames = station_mdi(25);
    assert_eq!(frames[0].fac.map(|f| f.len()), Some(9));
    assert!(frames[0].sdc.is_some() && frames[1].sdc.is_none(), "SDC in the first frame of a super frame");
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("station.rsM");
    let mut w = DcpFileWriter::create(&path, FileKind::FileIo, 0).unwrap();
    for (i, f) in frames.iter().enumerate() {
        w.write_packet(&f.to_af(i as u16).to_bytes(), None).unwrap();
    }
    w.finish().unwrap();

    let origin = MdiOrigin::parse(path.to_str().unwrap()).unwrap();
    let input = InputSpec::Mdi(MdiSpec { origin, realtime: false, rci: None });
    let engine = Engine::start(EngineConfig { input, ..EngineConfig::default() });
    let mut log = Vec::new();
    assert!(run_until(&engine, &mut log, Duration::from_secs(60), |s| s.stopped), "{log:#?}");
    let snap = engine.snapshot();
    drop(engine);
    for l in &log {
        println!("{l}");
    }
    assert_eq!(snap.error, None, "{log:#?}");
    let mdi = snap.input.mdi.as_ref().expect("MDI status");
    assert_eq!(mdi.protocol.as_deref(), Some("DMDI 0.0"));
    assert_eq!((mdi.stats.frames, mdi.stats.lost), (25, 0));
    assert!(snap.services.iter().any(|s| s.label == "MDI Test"), "{:?}", snap.services);
    assert!(snap.audio.frames_ok >= 150, "{} audio frames ok", snap.audio.frames_ok);
    assert_eq!(snap.audio.frames_bad, 0);
    assert_eq!(snap.text.as_deref(), Some("Hello MDI"));
    assert_eq!(snap.rx.mode, Some(decdrm_core::params::RobustnessMode::B));
    assert!((snap.input.position_s - 10.0).abs() < 1e-9);
    assert!(snap.rx.fac_ok >= 24 && snap.rx.sdc_ok >= 8, "FAC {} SDC {}", snap.rx.fac_ok, snap.rx.sdc_ok);
}

/// What an RSCI receiver adds to each frame.
fn rsci_status() -> RsciStatus {
    RsciStatus {
        profile: Some('A'),
        signal_dbuv: Some(38.5),
        flags: Some(RxFlags::default()),
        wmer_fac_db: Some(21.0),
        wmer_msc_db: Some(18.5),
        mer_db: Some(19.5),
        doppler_hz: Some(0.75),
        delay: vec![(95, 1.5), (99, 2.25)],
        psd_db: Some((0..85).map(|i| if (11..74).contains(&i) { -40.0 } else { -80.0 }).collect()),
        impulse_response: Some(ImpulseResponse { start_ms: -2.0, end_ms: 8.0, db: (0..41).map(|i| if i == 8 { 0.0 } else { -40.0 }).collect() }),
        frequency_hz: Some(6_030_000),
        receiver_info: Some("Test receiver".into()),
        ..RsciStatus::default()
    }
}

/// RSCI over UDP in PFT fragments with Reed–Solomon, one fragment lost per packet: the
/// frames are rebuilt and decoded, the receiver's status shows, and RCI commands go
/// back to it.
#[test]
fn rsci_over_udp_with_losses_and_rci() {
    let mut frames = station_mdi(30);
    for f in &mut frames {
        f.protocol = Some(Protocol::RSCI);
        f.rsci = rsci_status();
    }
    let rci_origin = UdpOrigin { port: 0, group: Some(Ipv4Addr::LOCALHOST), interface: None, source: None };
    let mut rci = RciListener::bind(&rci_origin).unwrap();
    let rci_port = rci.local_addr().unwrap().port();
    let origin = MdiOrigin::Udp(UdpOrigin { port: 0, group: Some(Ipv4Addr::LOCALHOST), interface: None, source: None });
    let input = InputSpec::Mdi(MdiSpec { origin, realtime: false, rci: Some(format!("127.0.0.1:{rci_port}").parse().unwrap()) });
    let engine = Engine::start(EngineConfig { input, ..EngineConfig::default() });
    let mut log = Vec::new();
    let listening = |s: &Snapshot| s.input.mdi.as_ref().is_some_and(|m| m.local.is_some());
    assert!(run_until(&engine, &mut log, Duration::from_secs(10), listening), "{log:#?}");
    let local = engine.snapshot().input.mdi.unwrap().local.unwrap();
    let port: u16 = local.rsplit(':').next().unwrap().parse().unwrap();

    // The "receiver": every frame in fragments with FEC; the second fragment is lost.
    let sender = std::thread::spawn(move || {
        let tx = UdpSender::new(&format!("127.0.0.1:{port}").parse().unwrap()).unwrap();
        let cfg = PftConfig { max_payload: 600, fec: Some(2), ..PftConfig::default() };
        for (n, f) in frames.iter().enumerate() {
            for (i, frag) in fragment(&f.to_af(n as u16).to_bytes(), n as u16, &cfg).iter().enumerate() {
                if i != 1 {
                    tx.send(&frag.to_bytes()).unwrap();
                }
            }
            std::thread::sleep(Duration::from_millis(30));
        }
    });
    let decoded = |s: &Snapshot| s.audio.frames_ok >= 100 && s.text.is_some();
    assert!(run_until(&engine, &mut log, Duration::from_secs(60), decoded), "{log:#?}");
    sender.join().unwrap();

    let snap = engine.snapshot();
    let mdi = snap.input.mdi.clone().unwrap();
    assert_eq!(mdi.protocol.as_deref(), Some("RSCI 3.0"));
    assert!(mdi.stats.pft.recovered >= 20, "{:?}", mdi.stats);
    assert_eq!(mdi.rsci.profile, Some('A'));
    assert_eq!(mdi.rsci.receiver_info.as_deref(), Some("Test receiver"));
    assert_eq!((snap.rx.wmer_db, snap.rx.mer_db, snap.rx.fac_mer_db), (Some(18.5), Some(19.5), Some(21.0)));
    assert_eq!((snap.rx.doppler_hz, snap.rx.delay_ms), (0.75, 1.5));
    assert_eq!(snap.rx.state, decdrm_core::rx::RxState::Locked);
    assert_eq!(snap.visuals.spectrum_db.len(), 85);
    assert_eq!(snap.visuals.dc_hz, Some(0.0));
    assert!((snap.visuals.spectrum_centre_hz - (-7875.0 + 85.0 * 187.5 / 2.0)).abs() < 1e-9);
    assert_eq!(snap.visuals.chain.pds.len(), 41);
    assert!((snap.visuals.chain.pds_axis.unwrap().step_ms - 0.25).abs() < 1e-12);
    assert_eq!(snap.text.as_deref(), Some("Hello MDI"));

    // RCI: retune and select a service.
    engine.command(Command::Tune(7325.0));
    engine.command(Command::SelectService(0));
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut got = Vec::new();
    while got.len() < 2 && Instant::now() < deadline {
        got.extend(rci.poll(Duration::from_millis(100)).unwrap().into_iter().map(|(c, _)| c));
    }
    drop(engine);
    assert_eq!(got, [RciCommand::Frequency(7_325_000), RciCommand::Service(0)]);
}

/// Decode a recording with the receiver session: (audio frames ok, texts, labels).
fn decode(path: &std::path::Path) -> (u64, u64, Vec<String>, Vec<String>) {
    use decdrm_engine::{InputFormat, RealChannel, ReceiverConfig, Session, SessionEvent};
    let mut reader = decdrm_io::FileReader::open(path).unwrap();
    let channels = reader.format().channels;
    let mut session = Session::new(ReceiverConfig { input: InputFormat::Real(RealChannel::Mix), channels, ..Default::default() });
    let mut texts = Vec::new();
    while let Some(block) = reader.read(4800).unwrap() {
        for ev in session.push(&block) {
            if let SessionEvent::Text(Some(t)) = ev {
                texts.push(t);
            }
        }
    }
    let labels = session.ensemble().services().filter_map(|s| s.label.clone()).collect();
    (session.audio_stats.frames_ok, session.audio_stats.frames_concealed, texts, labels)
}

/// The modulator: a station with `[mdi]` transmits an MDI recording; the receiver
/// decodes the signal as if the content server's own station had sent it.
#[test]
fn modulator_transmits_an_mdi_recording() {
    let frames = station_mdi(30);
    let dir = tempfile::tempdir().unwrap();
    let rec = dir.path().join("studio.rsM");
    let mut w = DcpFileWriter::create(&rec, FileKind::FileIo, 0).unwrap();
    // Start mid-super frame: the modulator waits for the first frame of one.
    for (i, f) in frames.iter().enumerate().skip(1) {
        w.write_packet(&f.to_af(i as u16).to_bytes(), None).unwrap();
    }
    w.finish().unwrap();
    let toml = r#"
        [mdi]
        input = "studio.rsM"
        [output]
        file = "modulated.wav"
    "#;
    let mut cfg = StationConfig::from_toml_str(toml).unwrap();
    cfg.base_dir = Some(dir.path().to_path_buf());
    let plan = cfg.validate().unwrap_or_else(|e| panic!("{e}"));
    assert!(plan.describe(&cfg).starts_with("modulator: MDI from studio.rsM"), "{}", plan.describe(&cfg));
    assert!(cfg.inputs_finite());
    let mut station = Station::with_plan(cfg, plan).unwrap();
    let mut log = Vec::new();
    let t0 = Instant::now();
    while !station.inputs_finished() && t0.elapsed() < Duration::from_secs(60) {
        station.transmit_frame().unwrap();
        log.extend(station.take_log());
    }
    let status = station.finish().unwrap();
    for l in &log {
        println!("{l}");
    }
    let m = status.mdi.clone().expect("modulator status");
    // Frames 1 and 2 belong to a super frame begun before the recording: skipped.
    assert_eq!((m.frames, m.fillers), (27, 0), "{m:?}");
    assert_eq!(m.channel.as_deref(), Some("mode B, 10 kHz, 64-QAM, short interleaving"));
    assert_eq!(status.frames, 27);
    assert!(status.services.iter().any(|s| s.label == "MDI Test" && s.audio.is_some()), "{:?}", status.services);

    let (ok, concealed, texts, labels) = decode(&dir.path().join("modulated.wav"));
    assert!(ok >= 100, "{ok} audio frames ok");
    assert_eq!(concealed, 0);
    assert!(texts.iter().any(|t| t == "Hello MDI"), "{texts:?}");
    assert_eq!(labels, ["MDI Test"]);
}

/// Live MDI over UDP with a frame lost: the modulator sends a filler in its place and
/// carries on.
#[test]
fn modulator_fills_lost_frames() {
    let frames = station_mdi(30);
    let dir = tempfile::tempdir().unwrap();
    let port = std::net::UdpSocket::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let toml = format!(
        r#"
        [mdi]
        input = "127.0.0.1:{port}"
        [output]
        file = "live.wav"
    "#
    );
    let mut cfg = StationConfig::from_toml_str(&toml).unwrap();
    cfg.base_dir = Some(dir.path().to_path_buf());
    assert!(!cfg.inputs_finite());
    let mut station = Station::new(cfg).unwrap_or_else(|e| panic!("{e}"));
    let sender = std::thread::spawn(move || {
        let tx = UdpSender::new(&format!("127.0.0.1:{port}").parse().unwrap()).unwrap();
        std::thread::sleep(Duration::from_millis(200));
        for (n, f) in frames.iter().enumerate() {
            if n != 10 {
                tx.send(&f.to_af(n as u16).to_bytes()).unwrap();
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    });
    let t0 = Instant::now();
    while station.status().frames < 30 && t0.elapsed() < Duration::from_secs(60) {
        station.transmit_frame().unwrap();
    }
    sender.join().unwrap();
    let log = station.take_log();
    let status = station.finish().unwrap();
    let m = status.mdi.clone().unwrap();
    assert_eq!((m.frames, m.fillers), (29, 1), "{m:?} {log:#?}");
    assert_eq!(m.link.lost, 1);
    let (ok, _, texts, _) = decode(&dir.path().join("live.wav"));
    assert!(ok >= 100, "{ok} audio frames ok");
    assert!(texts.iter().any(|t| t == "Hello MDI"), "{texts:?}");
}

/// Remote control: RCI commands sent to the engine select a service and ask for a
/// retune (which an MDI recording cannot follow: the log says so).
#[test]
fn remote_control_by_rci() {
    use decdrm_engine::decdrm_mdi::rci::RciSender;
    let frames = station_mdi(25);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("station.rsM");
    let mut w = DcpFileWriter::create(&path, FileKind::FileIo, 0).unwrap();
    for (i, f) in frames.iter().enumerate() {
        w.write_packet(&f.to_af(i as u16).to_bytes(), None).unwrap();
    }
    w.finish().unwrap();
    let origin = MdiOrigin::parse(path.to_str().unwrap()).unwrap();
    let input = InputSpec::Mdi(MdiSpec { origin, realtime: true, rci: None });
    let rci_listen = Some(UdpOrigin { port: 0, group: Some(Ipv4Addr::LOCALHOST), interface: None, source: None });
    let engine = Engine::start(EngineConfig { input, rci_listen, ..EngineConfig::default() });
    let mut log = Vec::new();
    assert!(run_until(&engine, &mut log, Duration::from_secs(10), |s| s.remote.is_some()), "{log:#?}");
    let listen = engine.snapshot().remote.unwrap().listen;
    let port: u16 = listen.rsplit(':').next().unwrap().parse().unwrap();
    let mut rci = RciSender::new(&format!("127.0.0.1:{port}").parse().unwrap()).unwrap();
    rci.send(&[RciCommand::Service(0), RciCommand::Frequency(9_710_000), RciCommand::Recording { kind: *b"iq", profile: b'A', on: true }]).unwrap();
    assert!(run_until(&engine, &mut log, Duration::from_secs(10), |s| s.remote.as_ref().is_some_and(|r| r.commands >= 2)), "{log:#?}");
    let remote = engine.snapshot().remote.unwrap();
    drop(engine);
    assert_eq!(remote.last.as_deref(), Some("tune to 9710.000 kHz"));
    let has = |text: &str| log.iter().any(|l| l.contains(text));
    assert!(has("select service 0"), "{log:#?}");
    assert!(has("can be retuned"), "{log:#?}");
    assert!(has("start iq recording (profile A): not supported"), "{log:#?}");
}

/// Read a DCP recording back: its MDI frames.
fn read_frames(path: &std::path::Path) -> Vec<MdiFrame> {
    use decdrm_engine::decdrm_mdi::source::{MdiInput, MdiRead};
    let mut input = MdiInput::open(MdiOrigin::parse(path.to_str().unwrap()).unwrap(), false).unwrap();
    let mut frames = Vec::new();
    while let MdiRead::Frame(f) = input.read(Duration::ZERO).unwrap() {
        frames.push(*f);
    }
    frames
}

/// 20 s of noise in `dir/noise.wav`: unlike a tone's, no two encoded frames are equal.
fn write_noise(dir: &std::path::Path) {
    use decdrm_io::{AudioFormat, Container, Encoding, FileWriter};
    let format = AudioFormat { sample_rate: 24_000, channels: 1 };
    let mut w = FileWriter::create(dir.join("noise.wav"), format, Container::Wav, Encoding::Int16).unwrap();
    let mut x = 1u32;
    let samples: Vec<f32> = (0..480_000)
        .map(|_| {
            x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (x >> 16) as f32 / 65_536.0 * 0.4 - 0.2
        })
        .collect();
    w.write(&samples).unwrap();
    w.finalize().unwrap();
}

/// Where in `sent` the frame with these streams is; it must be there once only.
fn find(sent: &[MdiFrame], f: &MdiFrame) -> usize {
    let mut at = sent.iter().enumerate().filter(|(_, s)| s.streams == f.streams).map(|(i, _)| i);
    let first = at.next().expect("the first frame was sent");
    assert_eq!(at.next(), None, "the frames are not unique");
    first
}

/// A receiver records what it decodes from a signal as MDI (`.af`); the recording has
/// the frames the station made, it plays again, and a modulator transmits it again.
#[test]
fn received_multiplex_recorded_as_mdi() {
    for interleaving in ["short", "long"] {
        record_and_transmit_again(interleaving);
    }
}

fn record_and_transmit_again(interleaving: &str) {
    let dir = tempfile::tempdir().unwrap();
    write_noise(dir.path());
    let toml = format!(
        r#"
        [channel]
        mode = "B"
        occupancy = 3
        msc_mode = "64-QAM"
        interleaving = "{interleaving}"
        [output]
        file = "rf.wav"
        [[service]]
        label = "MDI Test"
        id = 0xD0D0C9
        [service.audio]
        codec = "aac"
        core_rate = 24000
        text = ["Hello MDI"]
        input = {{ file = "noise.wav" }}
        [[service]]
        label = "News"
        id = 0xD0D0CA
        [service.audio]
        codec = "aac"
        core_rate = 12000
        input = {{ tone_hz = 700.0 }}
    "#
    );
    let mut cfg = StationConfig::from_toml_str(&toml).unwrap();
    cfg.base_dir = Some(dir.path().to_path_buf());
    let mut station = Station::new(cfg).unwrap_or_else(|e| panic!("{e}"));
    station.capture_mdi(true);
    let sent: Vec<MdiFrame> = (0..45)
        .map(|_| {
            station.transmit_frame().unwrap();
            station.last_mdi().cloned().unwrap()
        })
        .collect();
    station.finish().unwrap();

    // Receive the signal and record the multiplex.
    let af = dir.path().join("rx.af");
    let input = InputSpec::File { path: dir.path().join("rf.wav"), realtime: false };
    let engine = Engine::start(EngineConfig { input, record_mdi: Some(af.clone()), ..EngineConfig::default() });
    let mut log = Vec::new();
    assert!(run_until(&engine, &mut log, Duration::from_secs(120), |s| s.stopped), "{log:#?}");
    let snap = engine.snapshot();
    drop(engine);
    let rec = snap.mdi_recording.clone().expect("recording status");
    assert_eq!((rec.active, rec.error.as_deref()), (false, None), "{log:#?}");
    assert!(rec.frames >= 30, "{interleaving}: {rec:?}");
    assert_eq!(rec.bytes, std::fs::metadata(&af).unwrap().len());

    // Each frame's streams are those of one frame the station sent, in order. The
    // position in the super frame may differ (the long interleaver delays the MSC).
    let got = read_frames(&af);
    assert_eq!(got.len() as u64, rec.frames);
    let first = find(&sent, &got[0]);
    for (i, f) in got.iter().enumerate() {
        assert!(f.streams == sent[first + i].streams, "{interleaving}: frame {i}");
        assert_eq!(f.sdci, sent[0].sdci);
        assert_eq!(f.robustness, sent[0].robustness);
        assert_eq!(f.dlfc, Some(i as u32), "no frame lost");
        let position = decdrm_core::fac::Fac::parse(&decdrm_core::bits::unpack(&f.fac.unwrap())).unwrap().channel.frame_index;
        assert_eq!(position == 0, f.sdc.is_some(), "{interleaving}: SDC in the first frame of a super frame ({i})");
    }

    // The modulator transmits the recording; a receiver decodes that signal.
    let toml = "[mdi]\ninput = \"rx.af\"\n[output]\nfile = \"again.wav\"\n";
    let mut cfg = StationConfig::from_toml_str(toml).unwrap();
    cfg.base_dir = Some(dir.path().to_path_buf());
    let mut station = Station::new(cfg).unwrap_or_else(|e| panic!("{e}"));
    let t0 = Instant::now();
    while !station.inputs_finished() && t0.elapsed() < Duration::from_secs(60) {
        station.transmit_frame().unwrap();
    }
    let m = station.finish().unwrap().mdi.unwrap();
    assert_eq!((m.fillers, m.dropped), (0, 0), "{m:?}");
    assert!(m.frames + 3 > rec.frames, "{m:?}");
    let (ok, concealed, texts, labels) = decode(&dir.path().join("again.wav"));
    assert!(ok >= 100, "{interleaving}: {ok} audio frames ok");
    assert_eq!(concealed, 0);
    assert!(texts.iter().any(|t| t == "Hello MDI"), "{texts:?}");
    assert_eq!(labels, ["MDI Test", "News"]);
}

/// The station sends MDI over UDP in real time as its only output; a modulator (here
/// the engine's MDI input) receives every frame, plain and in PFT fragments.
#[test]
fn station_sends_mdi_over_udp() {
    for pft in [false, true] {
        let udp = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        let port = udp.local_addr().unwrap().port();
        drop(udp);
        let origin = MdiOrigin::Udp(UdpOrigin { port, group: Some(Ipv4Addr::LOCALHOST), interface: None, source: None });
        let mut input = decdrm_engine::decdrm_mdi::source::MdiInput::open(origin, false).unwrap();
        let toml = format!(
            r#"
            [output]
            mdi = "127.0.0.1:{port}"
            mdi_pft = {pft}
            [[service]]
            label = "MDI Test"
            id = 0xD0D0C9
            [service.audio]
            codec = "aac"
            core_rate = 24000
            input = {{ tone_hz = 1000.0 }}
        "#
        );
        let cfg = StationConfig::from_toml_str(&toml).unwrap();
        let mut station = Station::new(cfg).unwrap_or_else(|e| panic!("{e}"));
        station.capture_mdi(true);
        let t0 = Instant::now();
        for i in 0..6 {
            station.transmit_frame().unwrap();
            let decdrm_engine::decdrm_mdi::source::MdiRead::Frame(f) = input.read(Duration::from_secs(2)).unwrap() else {
                panic!("frame {i} did not arrive (pft {pft})");
            };
            let sent = station.last_mdi().unwrap();
            assert_eq!((&f.streams, &f.fac, &f.sdc, f.dlfc), (&sent.streams, &sent.fac, &sent.sdc, sent.dlfc));
        }
        assert!(t0.elapsed() >= Duration::from_millis(2300), "400 ms per frame: {:?}", t0.elapsed());
        let status = station.finish().unwrap();
        let out = status.mdi_output.unwrap();
        assert_eq!((out.frames, out.failed), (6, 0));
        assert_eq!(out.destination, format!("127.0.0.1:{port}"));
    }
}

/// Wrong MDI output settings are named before the start.
#[test]
fn mdi_output_checks() {
    let bad = |toml: &str| StationConfig::from_toml_str(toml).unwrap().validate().unwrap_err().to_string();
    let service = "[[service]]\nlabel = \"T\"\nid = 1\n[service.audio]\ncodec = \"aac\"\ninput = { tone_hz = 1000.0 }\n";
    let e = bad(&format!("[output]\nmdi = \"nowhere\"\n{service}"));
    assert!(e.contains("output: mdi"), "{e}");
    let e = bad("[mdi]\ninput = \"8000\"\n[output]\nmdi = \"127.0.0.1:8001\"\n");
    assert!(e.contains("not for a modulator"), "{e}");
}

/// MDI from diversity reception: the combiner's frames, with the FAC and SDC of either
/// receiver; one of them is 1.3 s late and loses the signal for a time.
#[test]
fn diversity_reception_as_mdi() {
    use decdrm_engine::{ReceiverConfig, Session, SessionEvent};
    let dir = tempfile::tempdir().unwrap();
    write_noise(dir.path());
    let toml = r#"
        [channel]
        interleaving = "short"
        [output]
        file = "rf.wav"
        [[service]]
        label = "MDI Test"
        id = 0xD0D0C9
        [service.audio]
        codec = "aac"
        core_rate = 24000
        input = { file = "noise.wav" }
    "#;
    let mut cfg = StationConfig::from_toml_str(toml).unwrap();
    cfg.base_dir = Some(dir.path().to_path_buf());
    let mut station = Station::new(cfg).unwrap_or_else(|e| panic!("{e}"));
    station.capture_mdi(true);
    let (mut signal, mut sent) = (Vec::new(), Vec::new());
    for _ in 0..50 {
        signal.extend_from_slice(station.transmit_frame().unwrap());
        sent.push(station.last_mdi().cloned().unwrap());
    }
    let mut late = vec![0.0f32; 62_400];
    late.extend_from_slice(&signal);
    late[480_000..576_000].fill(0.0);

    let mut session = Session::new_diversity([ReceiverConfig::default(), ReceiverConfig::default()]);
    session.capture_mdi(true);
    let mut events = Vec::new();
    for (a, b) in signal.chunks(4800).zip(late.chunks(4800)) {
        events.extend(session.push_branch(0, a));
        events.extend(session.push_branch(1, b));
    }
    events.extend(session.flush());
    let got: Vec<MdiFrame> = events.into_iter().filter_map(|e| if let SessionEvent::Mdi(f) = e { Some(*f) } else { None }).collect();
    assert!(got.len() >= 40, "{} frames", got.len());
    let first = find(&sent, &got[0]);
    for (i, f) in got.iter().enumerate() {
        let s = &sent[first + i];
        assert!(f.streams == s.streams, "streams of frame {i}");
        assert_eq!((&f.fac, f.dlfc), (&s.fac, Some(i as u32)), "frame {i}");
        assert!(f.sdc.is_none() || s.sdc.is_some(), "SDC only in the first frame of a super frame ({i})");
    }
    // When the late receiver loses the signal, the frames held for it come out at once
    // and one super frame has no new SDC block: a modulator repeats the one before.
    let blocks = |frames: &[MdiFrame]| frames.iter().filter(|f| f.sdc.is_some()).count();
    assert!(blocks(&got) + 2 >= blocks(&sent[first..first + got.len()]), "{} SDC blocks", blocks(&got));
}
