//! The received multiplex as MDI (TS 102 820): [`MdiCapture`] makes a frame of every
//! multiplex frame the receiver decodes, [`MdiRecorder`] writes the frames to a file.
//! Such a recording is much smaller than one of the signal, and it plays and transmits
//! again: it holds what was decoded, not how it was received.

use crate::snapshot::MdiRecordingStatus;
use anyhow::{Context, Result};
use decdrm_core::fac::{ChannelParams, Fac};
use decdrm_core::mux::msc::LogicalFrame;
use decdrm_core::mux::sdc::MultiplexDescription;
use decdrm_core::params::RobustnessMode;
use decdrm_core::rx::SdcBlock;
use decdrm_mdi::file::{DcpFileWriter, FileKind};
use decdrm_mdi::mdi::MdiSdc;
use decdrm_mdi::{MdiFrame, Protocol, Sdci};
use std::path::{Path, PathBuf};

/// Frames between two flushes of the file: a crash loses at most 4 s.
const FLUSH_FRAMES: u64 = 10;
/// Duration of a frame, seconds.
const FRAME_S: f64 = 0.4;

/// Collects the FAC and SDC the receiver decodes and joins them to the multiplex
/// frames. Only frames that a modulator can transmit come out: with a FAC, the stream
/// lengths and the content of the MSC.
///
/// A FAC block that failed is replaced by the last one at its position in the super
/// frame (the channel is the same; the service described may differ). An SDC block
/// that failed is left out. After a gap the frame count goes on by as many frames as
/// the position in the super frame moved, which is all a modulator needs to stay in
/// step.
#[derive(Default)]
pub(crate) struct MdiCapture {
    /// The last FAC at each position in the super frame.
    facs: [Option<Fac>; 3],
    /// The SDC block for the next first frame of a super frame.
    sdc: Option<MdiSdc>,
    /// Frame count and position of the last frame.
    last: Option<(u32, usize)>,
}

impl MdiCapture {
    /// The receiver starts afresh, maybe on another station.
    pub fn reset(&mut self) {
        self.facs = Default::default();
        self.sdc = None;
    }

    pub fn fac(&mut self, fac: &Fac) {
        // What a reconfiguration changes; the other positions' blocks are then old.
        let key = |c: &ChannelParams| (c.occupancy, c.interleaving, c.msc_mode, c.sdc_mode, c.num_audio, c.num_data);
        if self.facs.iter().flatten().any(|f| key(&f.channel) != key(&fac.channel)) {
            self.facs = Default::default();
        }
        if let Some(slot) = self.facs.get_mut(usize::from(fac.channel.frame_index)) {
            *slot = Some(*fac);
        }
    }

    pub fn sdc(&mut self, b: &SdcBlock) {
        if b.crc_ok {
            self.sdc = Some(MdiSdc::new(b.afs_index, b.data.clone()));
        }
    }

    /// The multiplex frame at position `index` of its super frame, with the content of
    /// its streams (indexed by stream id).
    pub fn frame(
        &mut self,
        index: usize,
        mode: RobustnessMode,
        mux: &MultiplexDescription,
        logical: &[Option<LogicalFrame>],
    ) -> Option<MdiFrame> {
        // A transmitter that sends one identity in every frame leaves the other
        // positions empty: any block serves, with the position corrected.
        let mut fac = self.facs[index].or_else(|| self.facs.iter().flatten().next().copied())?;
        fac.channel.frame_index = index as u8;
        let dlfc = match self.last {
            Some((count, before)) => count.wrapping_add(((index + 2 - before) % 3 + 1) as u32),
            None => 0,
        };
        self.last = Some((dlfc, index));
        let mut fac_bytes = [0u8; 9];
        fac_bytes.copy_from_slice(&decdrm_core::bits::pack(&fac.to_bits()));
        let mut out = MdiFrame {
            protocol: Some(Protocol::MDI),
            dlfc: Some(dlfc),
            robustness: Some(mode.index() as u8),
            fac: Some(fac_bytes),
            sdc: if index == 0 { self.sdc.take() } else { None },
            sdci: Some(Sdci {
                protection_a: mux.protection_a,
                protection_b: mux.protection_b,
                streams: mux.streams.iter().map(|s| (s.len_a, s.len_b)).collect(),
            }),
            ..MdiFrame::default()
        };
        for (slot, lf) in out.streams.iter_mut().zip(logical) {
            *slot = lf.as_ref().map(|l| l.data.clone());
        }
        Some(out)
    }
}

/// Writes MDI frames to a file: AF packets one after the other (`.af`, and any name
/// not listed here), Dream's file framing (`.rsA`…`.rsZ`, `.rsci`, `.ff`) or a network
/// capture (`.pcap`).
pub(crate) struct MdiRecorder {
    path: PathBuf,
    writer: Option<DcpFileWriter>,
    frames: u64,
    bytes: u64,
    error: Option<String>,
}

/// UDP port in the headers of a `.pcap` file.
const PCAP_PORT: u16 = 8000;

fn kind_of(path: &Path) -> FileKind {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase();
    match ext.as_str() {
        "pcap" | "cap" => FileKind::Pcap,
        "ff" | "rsci" => FileKind::FileIo,
        e if e.len() == 3 && e.starts_with("rs") => FileKind::FileIo,
        _ => FileKind::RawAf,
    }
}

impl MdiRecorder {
    pub fn create(path: PathBuf) -> Self {
        let opened = DcpFileWriter::create(&path, kind_of(&path), PCAP_PORT);
        let (writer, error) = match opened {
            Ok(w) => (Some(w), None),
            Err(e) => (None, Some(format!("cannot record to {}: {e}", path.display()))),
        };
        Self { path, writer, frames: 0, bytes: 0, error }
    }

    pub fn active(&self) -> bool {
        self.writer.is_some()
    }

    /// Append a frame. An error ends the recording; it is returned once.
    pub fn write(&mut self, f: &MdiFrame) -> Result<()> {
        let Some(w) = self.writer.as_mut() else { return Ok(()) };
        let packet = f.to_af(self.frames as u16).to_bytes();
        let time = self.frames as f64 * FRAME_S;
        let mut done = w.write_packet(&packet, Some(time));
        if done.is_ok() && (self.frames + 1).is_multiple_of(FLUSH_FRAMES) {
            done = w.flush();
        }
        if let Err(e) = done {
            self.writer = None;
            self.error = Some(format!("writing {}: {e}", self.path.display()));
            return Err(e).with_context(|| format!("the MDI recording stopped: writing {}", self.path.display()));
        }
        self.frames += 1;
        self.bytes += packet.len() as u64;
        Ok(())
    }

    /// Complete the file.
    pub fn stop(&mut self) {
        if let Some(w) = self.writer.take()
            && let Err(e) = w.finish()
        {
            self.error = Some(format!("completing {}: {e}", self.path.display()));
        }
    }

    pub fn status(&self) -> MdiRecordingStatus {
        MdiRecordingStatus {
            path: self.path.clone(),
            frames: self.frames,
            seconds: self.frames as f64 * FRAME_S,
            bytes: self.bytes,
            active: self.active(),
            error: self.error.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_by_name() {
        let kind = |n: &str| kind_of(Path::new(n));
        assert_eq!(kind("a.af"), FileKind::RawAf);
        assert_eq!(kind("a.mdi"), FileKind::RawAf);
        assert_eq!(kind("a"), FileKind::RawAf);
        assert_eq!(kind("a.rsM"), FileKind::FileIo);
        assert_eq!(kind("a.PCAP"), FileKind::Pcap);
    }

    #[test]
    fn a_file_that_cannot_be_written_is_reported() {
        let dir = tempfile::tempdir().unwrap();
        let mut r = MdiRecorder::create(dir.path().join("none").join("x.af"));
        assert!(!r.active());
        assert!(r.status().error.is_some_and(|e| e.contains("cannot record to")));
        assert!(r.write(&MdiFrame::default()).is_ok(), "nothing to do");
        r.stop();
    }
}
