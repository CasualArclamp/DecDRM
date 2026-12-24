//! MDI output: the station as a content server. Every frame's content goes out as MDI
//! (TS 102 820) in AF packets over UDP, for a modulator elsewhere (`[output] mdi`).

use crate::config::OutputSettings;
use crate::error::{Result, StationError};
use crate::plan::FRAME_SECONDS;
use decdrm_mdi::MdiFrame;
use decdrm_mdi::net::{UdpDestination, UdpSender};
use decdrm_mdi::pft::{PftConfig, fragment};
use std::time::{Duration, Instant};

/// The state of the MDI output, for user interfaces.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MdiOutputStatus {
    /// Where the MDI goes, e.g. `192.168.1.20:8000`.
    pub destination: String,
    /// Frames sent.
    pub frames: u64,
    /// Frames that could not be sent, and the last reason.
    pub failed: u64,
    pub error: Option<String>,
}

/// Longest AF payload of one fragment: with the headers it fits an Ethernet frame.
const FRAGMENT: usize = 1400;
/// The clock starts afresh when the station is this late (it was stopped or starved).
const MAX_LATE: Duration = Duration::from_secs(2);

pub(crate) struct MdiOutput {
    sender: UdpSender,
    pft: bool,
    seq: u16,
    /// Without a sound card: when the first frame since `paced` was 0 went out.
    clock: Option<(Instant, u32)>,
    pub status: MdiOutputStatus,
}

/// The destination of `[output] mdi`.
pub(crate) fn destination(text: &str) -> std::result::Result<UdpDestination, String> {
    text.trim().parse().map_err(|e| format!("output: mdi: {e}"))
}

impl MdiOutput {
    pub fn open(cfg: &OutputSettings) -> Result<Option<Self>> {
        let Some(text) = &cfg.mdi else { return Ok(None) };
        let dest = destination(text).map_err(StationError::Mdi)?;
        let sender = UdpSender::new(&dest).map_err(|e| StationError::Mdi(format!("MDI output to {}: {e}", dest.addr)))?;
        let status = MdiOutputStatus { destination: dest.addr.to_string(), ..MdiOutputStatus::default() };
        Ok(Some(Self { sender, pft: cfg.mdi_pft, seq: 0, clock: None, status }))
    }

    /// Send one frame. A network error does not stop the station; the log line for the
    /// first of a row of errors, and for the recovery, is returned.
    pub fn send(&mut self, frame: &MdiFrame) -> Option<String> {
        let af = frame.to_af(self.seq).to_bytes();
        let result = if self.pft {
            // One lost fragment per frame can be rebuilt.
            let cfg = PftConfig { max_payload: FRAGMENT, fec: Some(1), ..PftConfig::default() };
            fragment(&af, self.seq, &cfg).iter().try_for_each(|f| self.sender.send(&f.to_bytes()))
        } else {
            self.sender.send(&af)
        };
        self.seq = self.seq.wrapping_add(1);
        match result {
            Ok(()) => {
                self.status.frames += 1;
                self.status.error.take().map(|_| format!("MDI output to {} works again", self.status.destination))
            }
            Err(e) => {
                self.status.failed += 1;
                let first = self.status.error.is_none();
                self.status.error = Some(e.to_string());
                first.then(|| format!("MDI output to {}: {e}", self.status.destination))
            }
        }
    }

    /// How long to wait before the next frame when nothing else (a sound card) sets
    /// the pace: a frame every 400 ms.
    pub fn wait(&mut self) -> Duration {
        let now = Instant::now();
        let (start, n) = self.clock.unwrap_or((now, 0));
        let due = start + Duration::from_secs_f64(f64::from(n + 1) * FRAME_SECONDS);
        if now > due + MAX_LATE {
            self.clock = Some((now, 0));
            return Duration::ZERO;
        }
        self.clock = Some((start, n + 1));
        due.saturating_duration_since(now)
    }
}
