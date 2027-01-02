//! A local SDR from end to end, without hardware: DecSIG's simulated band sends a DRM
//! signal of our transmitter at 3826 kHz, and the engine tunes to it.

use decdrm_core::channel::Rng;
use decdrm_core::fac::{ChannelParams, Fac, Interleaving, MscMode, SdcMode, ServiceParams};
use decdrm_core::params::SpectrumOccupancy;
use decdrm_core::tx::output::{OutputConfig, OutputStage};
use decdrm_core::tx::{Transmitter, TxConfig};
use decdrm_engine::radio::{Model, Options, RadioLink, RadioSpec};
use decdrm_engine::{Command, Engine, EngineConfig, InputSpec};
use decdrm_io::{AudioFormat, Container, Encoding, FileWriter};
use std::path::Path;
use std::time::{Duration, Instant};

/// Some seconds of DRM as an I/Q recording, the DC carrier at 0 Hz.
fn recording(path: &Path, frames: usize) {
    let mut tx = Transmitter::new(TxConfig::default()).unwrap();
    let mut stage = OutputStage::new(tx.layout(), OutputConfig::iq(0.0)).unwrap();
    let (mut rng, mut pcm) = (Rng::new(5), vec![]);
    let fac = Fac {
        channel: ChannelParams {
            enhancement: false,
            frame_index: 0,
            afs_valid: true,
            occupancy: SpectrumOccupancy::SO_3,
            interleaving: Interleaving::Long,
            msc_mode: MscMode::Qam64Sm,
            sdc_mode: SdcMode::Qam16,
            num_audio: 1,
            num_data: 0,
            reconfiguration_index: 0,
            toggle: false,
        },
        service: ServiceParams {
            service_id: 0x12_3456,
            short_id: 0,
            audio_ca: false,
            language: 5,
            is_data: false,
            descriptor: 3,
            data_ca: false,
        },
    };
    for _ in 0..frames {
        let msc = rng.bits(tx.msc_capacity().total_bits());
        let sdc = (tx.frame_index() == 0).then(|| rng.bytes(tx.sdc_capacity_bytes()));
        let x = tx.transmit_frame(&fac, &msc, sdc.as_deref()).unwrap();
        stage.process(&x, &mut pcm);
    }
    let mut w = FileWriter::create(path, AudioFormat::new(48_000, 2), Container::Wav, Encoding::Float32).unwrap();
    w.write(&pcm).unwrap();
    w.finalize().unwrap();
}

/// Good FAC blocks after `seconds` at most; stops at `enough`.
fn fac_blocks(engine: &Engine, from: u64, enough: u64, seconds: u64) -> u64 {
    let until = Instant::now() + Duration::from_secs(seconds);
    loop {
        let n = engine.snapshot().rx.fac_ok.saturating_sub(from);
        if n >= enough || Instant::now() > until {
            return n;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn a_new_dial_finds_the_station() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("drm.wav");
    recording(&file, 30);
    let link = RadioLink::default();
    let options = Options {
        model: Model::Test,
        hz: 3_846e3,
        rate: 2.048e6,
        address: String::new(),
        file: Some(file),
        converter: 0.0,
    };
    let engine = Engine::start(EngineConfig {
        input: InputSpec::Radio(RadioSpec { options, link: link.clone() }),
        play_audio: false,
        ..EngineConfig::default()
    });
    // The station is 20 kHz below the dial: in the IF display, and out of the search.
    assert_eq!(fac_blocks(&engine, 0, 1, 3), 0, "the receiver took a station beside the dial");
    let v = link.take();
    assert!(v.from < 3.8e6 && v.to > 3.9e6, "{} to {}", v.from, v.to);
    assert!(!v.band_rows.is_empty() && !v.if_rows.is_empty() && !v.controls.is_empty());

    engine.command(Command::Tune(3_826.0));
    let n = fac_blocks(&engine, 0, 5, 20);
    assert!(n >= 5, "{n} FAC blocks");
    assert_eq!(link.dial_hz(), 3_826e3);
    let dc = engine.snapshot().visuals.dc_hz.unwrap();
    assert!(dc.abs() < 5.0, "the DC carrier is at {dc} Hz");
}
