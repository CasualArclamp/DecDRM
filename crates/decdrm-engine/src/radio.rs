//! A local SDR receiver (USB, or `rtl_tcp` / SDR++ server) as a signal source.
//!
//! The drivers and the channel/band splitter come from DecSIG (`decsig-radio`,
//! `decsig_dsp::wide`, same author). One thread reads the receiver. It makes three
//! things from the wide band:
//! - the band rows for the HF bar,
//! - a 48 kHz I/Q channel with the dial at 0 Hz and its rows for the IF display,
//! - the same channel, filtered to the DRM signal once the receiver knows its width
//!   ([`RadioStream::set_passband`]), for the decoder.
//!
//! [`RadioLink`] is the part that a UI holds: it takes the rows and sets the controls
//! without the engine's snapshots, so no row is lost or copied twice.

use decdrm_core::dsp::fir::lowpass;
pub use decsig_radio::{Control, Kind, Model, Options, connected};
use decsig_dsp::wide::Wide;
use decsig_dsp::{C32, spec};
use std::collections::VecDeque;
use std::f64::consts::TAU;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Width and sample rate of the channel, Hz.
pub const SPAN_HZ: f64 = 48e3;
/// The DC carrier is searched this far from the dial, Hz. A station 10 kHz away must
/// stay out, and the upper pilots of a 10 kHz signal are inside.
pub const SEARCH_HZ: f64 = 6e3;
const BAND_ROWS_PER_S: f64 = 12.0;
pub const IF_ROWS_PER_S: f64 = 25.0;
const IF_BINS: usize = 4096;
/// Rows kept for a UI that does not take them.
const ROWS_KEPT: usize = 300;
/// Seconds of channel kept for a decoder that is late.
const FIFO_S: f64 = 3.0;
/// The decoder's filter: taps, and the distance from the signal's edge to −6 dB, Hz.
const TAPS: usize = 289;
const EDGE_HZ: f64 = 400.0;

/// A local receiver to open, and the link to it.
#[derive(Debug, Clone)]
pub struct RadioSpec {
    /// `options.hz` is the dial.
    pub options: Options,
    pub link: RadioLink,
}

/// What the receiver gives, for display.
#[derive(Debug, Clone, Default)]
pub struct RadioView {
    /// The receiver's name; empty while it opens.
    pub name: String,
    /// The edges of the band, Hz.
    pub from: f64,
    pub to: f64,
    /// The receiver always gives the same band: it has no centre to move.
    pub fixed: bool,
    /// The frequency of 0 Hz of the channel.
    pub dial_hz: f64,
    /// Power rows since the last [`RadioLink::take`]: the band, and the channel.
    pub band_rows: Vec<Vec<f32>>,
    pub if_rows: Vec<Vec<f32>>,
    /// Counts the changes of the dial: older channel rows belong to another frequency.
    pub tuned: u64,
    pub controls: Vec<Control>,
    /// Blocks that the computer did not take in time.
    pub lost: u64,
}

#[derive(Debug, Default)]
struct Shared {
    view: Mutex<RadioView>,
    orders: Mutex<Vec<(String, f64)>>,
    dial: Mutex<Option<f64>>,
    middle: Mutex<Option<f64>>,
}

/// The UI's end of a receiver. Clones are the same link (an `Arc` inside).
#[derive(Debug, Clone, Default)]
pub struct RadioLink(Arc<Shared>);

impl RadioLink {
    /// The state with the rows that are new since the last call.
    pub fn take(&self) -> RadioView {
        let mut v = lock(&self.0.view);
        let rows = (std::mem::take(&mut v.band_rows), std::mem::take(&mut v.if_rows));
        RadioView { band_rows: rows.0, if_rows: rows.1, ..v.clone() }
    }

    pub fn dial_hz(&self) -> f64 {
        lock(&self.0.view).dial_hz
    }

    /// Show a new dial before the receiver has it (the engine's `Tune` follows).
    pub fn expect_dial(&self, hz: f64) {
        lock(&self.0.view).dial_hz = hz;
    }

    pub fn set_control(&self, key: &str, value: f64) {
        lock(&self.0.orders).push((key.into(), value));
    }

    /// Move the centre of the band. The dial stays while it is inside the band.
    pub fn set_middle(&self, hz: f64) {
        *lock(&self.0.middle) = Some(hz);
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Default)]
struct Queue {
    /// Interleaved I/Q for the decoder.
    fifo: VecDeque<f32>,
    rate: f64,
    passband: Option<(f64, f64)>,
    /// The dial moved with the band: the decoder must start afresh.
    moved: Option<f64>,
    log: Vec<String>,
    ended: Option<String>,
}

#[derive(Default)]
struct Inner {
    queue: Mutex<Queue>,
    news: Condvar,
    stop: AtomicBool,
}

/// An open receiver and its thread.
pub struct RadioStream {
    inner: Arc<Inner>,
    link: RadioLink,
    thread: Option<JoinHandle<()>>,
}

impl RadioStream {
    /// Opens the receiver in the background.
    pub fn start(spec: &RadioSpec) -> Self {
        let inner = Arc::new(Inner::default());
        let (i, s) = (inner.clone(), spec.clone());
        *lock(&s.link.0.view) = RadioView { dial_hz: s.options.hz, ..RadioView::default() };
        let thread = std::thread::Builder::new()
            .name("decdrm-radio".into())
            .spawn(move || {
                let end = run(&i, &s).err().unwrap_or_default();
                lock(&i.queue).ended = Some(end);
                i.news.notify_all();
            })
            .expect("spawn radio thread");
        Self { inner, link: spec.link.clone(), thread: Some(thread) }
    }

    /// The channel's sample rate, once the receiver is open.
    pub fn rate(&self) -> Option<f64> {
        Some(lock(&self.inner.queue).rate).filter(|r| *r > 0.0)
    }

    /// Up to `frames` I/Q frames; waits up to `wait` for the first one.
    pub fn read(&self, frames: usize, wait: Duration) -> Result<Vec<f32>, String> {
        let mut q = lock(&self.inner.queue);
        let end = Instant::now() + wait;
        while q.fifo.len() < 2 {
            if let Some(e) = &q.ended {
                return Err(e.clone());
            }
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(vec![]);
            }
            q = self.inner.news.wait_timeout(q, left).unwrap_or_else(|e| e.into_inner()).0;
        }
        let n = (2 * frames).min(q.fifo.len() / 2 * 2);
        Ok(q.fifo.drain(..n).collect())
    }

    pub fn tune(&self, hz: f64) {
        *lock(&self.link.0.dial) = Some(hz);
        self.link.expect_dial(hz);
        let mut q = lock(&self.inner.queue);
        q.fifo.clear();
        q.passband = None;
    }

    /// Filter the decoder's channel to these edges (Hz from the dial), or not at all.
    pub fn set_passband(&self, edges: Option<(f64, f64)>) {
        lock(&self.inner.queue).passband = edges;
    }

    /// The new dial (Hz), when a move of the band took it along.
    pub fn take_moved(&self) -> Option<f64> {
        lock(&self.inner.queue).moved.take()
    }

    pub fn take_log(&self) -> Vec<String> {
        std::mem::take(&mut lock(&self.inner.queue).log)
    }
}

impl Drop for RadioStream {
    fn drop(&mut self) {
        self.inner.stop.store(true, Ordering::Relaxed);
        // The receiver gives a block each few ms, so its thread ends soon and closes the
        // receiver. A server that does not answer is not waited for.
        let end = Instant::now() + Duration::from_secs(1);
        if let Some(t) = self.thread.take() {
            while !t.is_finished() && Instant::now() < end {
                std::thread::sleep(Duration::from_millis(5));
            }
            if t.is_finished() {
                let _ = t.join();
            }
        }
    }
}

/// The band centre for a channel at `hz`: the channel is not in the middle, because many
/// receivers have an error there.
fn place(hz: f64, rate: f64, span: f64, range: (f64, f64)) -> f64 {
    let most = (0.4 * rate - span / 2.0).max(0.0);
    (hz - (0.15 * rate).max(0.75 * span).min(most)).clamp(range.0, range.1.max(range.0))
}

/// The channel after a move of the band centre: the same place, or the nearest one inside.
fn keep_in(hz: f64, centre: f64, rate: f64, half: f64) -> f64 {
    let most = (0.45 * rate - half).max(0.0);
    hz.clamp(centre - most, centre + most)
}

fn run(s: &Inner, spec: &RadioSpec) -> Result<(), String> {
    // A new source waits until the old one closed the receiver.
    static ONE: Mutex<()> = Mutex::new(());
    let _one = lock(&ONE);
    let stopped = || s.stop.load(Ordering::Relaxed);
    if stopped() {
        return Ok(());
    }
    let (o, link) = (&spec.options, &spec.link.0);
    let mut r = decsig_radio::open(o)?;
    let (rate, real) = (r.rate(), r.real());
    let mut w = Wide::new(rate, real, SPAN_HZ, BAND_ROWS_PER_S);
    let (out, half) = (w.out_rate(), w.out_rate() / 2.0);
    let limit = |hz: f64| if real { hz.clamp(0.0, rate / 2.0) } else { hz.max(0.0) };
    let edges = |c: f64| if real { (0.0, rate / 2.0) } else { (c - rate / 2.0, c + rate / 2.0) };
    // A `Tune` can come while the receiver opens.
    let mut hz = limit(lock(&link.dial).take().unwrap_or(o.hz));
    if !real {
        r.tune(place(hz, rate, out, r.range()))?;
    }
    // The values that the user gave before.
    obey(r.as_mut(), s, spec);
    {
        let mut v = lock(&link.view);
        (v.name, v.fixed, v.controls, v.dial_hz) = (r.name(), real, r.controls(), hz);
        (v.from, v.to) = edges(r.centre());
        let mut q = lock(&s.queue);
        q.rate = out;
        q.log.push(format!("{}: {:.3} MS/s, band {:.3} to {:.3} MHz", r.name(), rate / 1e6, v.from.max(0.0) / 1e6, v.to / 1e6));
    }
    let mut painter = Painter::new(out);
    let mut filter = Filter::default();
    let (mut x, mut y, mut mean) = (vec![], vec![], C32::ZERO);
    while !stopped() {
        let dial = lock(&link.dial).take().map(limit).filter(|f| *f != hz);
        let middle = lock(&link.middle).take().filter(|_| !real);
        let mut changed = false;
        if let Some(new) = dial {
            (hz, changed) = (new, true);
            if !real && (hz - r.centre()).abs() + half > 0.45 * rate {
                r.tune(place(hz, rate, out, r.range()))?;
                w.reset();
            }
        }
        if let Some(c) = middle {
            let (low, high) = r.range();
            r.tune(c.clamp(low, high.max(low)))?;
            w.reset();
            let new = keep_in(hz, r.centre(), rate, half);
            if new != hz {
                (hz, changed) = (limit((new / 1000.0).round() * 1000.0), true);
                lock(&s.queue).moved = Some(hz);
            }
        }
        if changed {
            painter.clear();
            filter.clear();
            lock(&s.queue).fifo.clear();
            let mut v = lock(&link.view);
            v.dial_hz = hz;
            v.tuned += 1;
            v.if_rows.clear();
        }
        let news = obey(r.as_mut(), s, spec);
        let centre = r.centre();
        w.set_centre(hz - centre);
        x.clear();
        r.read(&mut x)?;
        if !real && !x.is_empty() {
            // The DC error of the receiver. It changes slowly.
            let m = x.iter().sum::<C32>() / x.len() as f32;
            mean += (m - mean) * 0.05;
            x.iter_mut().for_each(|v| *v -= mean);
        }
        y.clear();
        w.push(&x, &mut y);
        painter.push(&y);
        {
            let mut v = lock(&link.view);
            if (v.from, v.to) != edges(centre) {
                (v.from, v.to) = edges(centre);
                v.band_rows.clear();
            }
            if news || v.lost != r.lost() {
                (v.controls, v.name, v.lost) = (r.controls(), r.name(), r.lost());
            }
            v.band_rows.append(&mut w.rows);
            v.if_rows.append(&mut painter.rows);
            let v = &mut *v;
            for rows in [&mut v.band_rows, &mut v.if_rows] {
                let old = rows.len().saturating_sub(ROWS_KEPT);
                rows.drain(..old);
            }
        }
        if y.is_empty() {
            continue;
        }
        let passband = lock(&s.queue).passband;
        filter.set(passband, out);
        filter.process(&mut y);
        let mut q = lock(&s.queue);
        q.fifo.extend(y.iter().flat_map(|v| [v.re, v.im]));
        let old = q.fifo.len().saturating_sub(2 * (FIFO_S * out) as usize);
        if old > 0 {
            q.fifo.drain(..old / 2 * 2);
            q.log.push("the decoder is late: samples dropped".into());
        }
        drop(q);
        s.news.notify_all();
    }
    Ok(())
}

/// Set the controls that the UI changed; true if there were any.
fn obey(r: &mut dyn decsig_radio::Radio, s: &Inner, spec: &RadioSpec) -> bool {
    let orders = std::mem::take(&mut *lock(&spec.link.0.orders));
    let news = !orders.is_empty();
    for (k, value) in orders {
        if let Err(e) = r.set(&k, value) {
            lock(&s.queue).log.push(format!("{}: {k}: {e}", r.name()));
        }
    }
    news
}

/// The spectrum rows of the channel.
struct Painter {
    held: Vec<C32>,
    hop: usize,
    window: Vec<f32>,
    rows: Vec<Vec<f32>>,
}

impl Painter {
    fn new(rate: f64) -> Self {
        let window = (0..IF_BINS).map(|i| 0.5 - 0.5 * (TAU * i as f64 / IF_BINS as f64).cos() as f32).collect();
        Self { held: vec![], hop: (rate / IF_ROWS_PER_S) as usize, window, rows: vec![] }
    }

    fn clear(&mut self) {
        self.held.clear();
        self.rows.clear();
    }

    fn push(&mut self, y: &[C32]) {
        self.held.extend_from_slice(y);
        while self.held.len() >= IF_BINS {
            let mut b: Vec<C32> = self.held.iter().zip(&self.window).map(|(v, w)| v * *w).collect();
            spec::fft(&mut b);
            let scale = 1.0 / (IF_BINS as f32 * 0.375);
            self.rows.push((0..IF_BINS).map(|i| b[(i + IF_BINS / 2) % IF_BINS].norm_sqr() * scale).collect());
            self.held.drain(..self.hop.min(IF_BINS));
        }
    }
}

/// The decoder's channel filter. All settings have the same delay, so a change does not
/// move the symbols in time.
#[derive(Default)]
struct Filter {
    edges: Option<(f64, f64)>,
    taps: Vec<C32>,
    held: Vec<C32>,
}

impl Filter {
    fn clear(&mut self) {
        self.held.clear();
    }

    fn set(&mut self, edges: Option<(f64, f64)>, rate: f64) {
        // Tracking moves the edges a little: a new filter only for a real change.
        let near = match (self.edges, edges) {
            (Some(a), Some(b)) => (a.0 - b.0).abs() < 50.0 && (a.1 - b.1).abs() < 50.0,
            (a, b) => a == b,
        };
        if near && !self.taps.is_empty() {
            return;
        }
        self.edges = edges;
        let mid = (TAPS / 2) as f64;
        self.taps = match edges {
            None => (0..TAPS).map(|i| C32::new(if i == TAPS / 2 { 1.0 } else { 0.0 }, 0.0)).collect(),
            Some((lo, hi)) => {
                let (c, half) = ((lo + hi) / 2.0, (hi - lo) / 2.0 + EDGE_HZ);
                let h = lowpass(TAPS, (half / rate).min(0.49), 60.0);
                let turn = |i: usize| (TAU * c / rate * (i as f64 - mid)).sin_cos();
                h.iter().enumerate().map(|(i, h)| C32::new((h * turn(i).1) as f32, (h * turn(i).0) as f32)).collect()
            }
        };
        // `process` goes forward through the samples: the newest tap first.
        self.taps.reverse();
    }

    fn process(&mut self, y: &mut [C32]) {
        if self.held.is_empty() {
            self.held.resize(TAPS - 1, C32::ZERO);
        }
        self.held.extend_from_slice(y);
        for (i, v) in y.iter_mut().enumerate() {
            *v = if self.edges.is_none() {
                self.held[i + TAPS / 2]
            } else {
                self.held[i..i + TAPS].iter().zip(&self.taps).map(|(a, b)| a * b).sum()
            };
        }
        self.held.drain(..y.len());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(hz: f64, n: usize) -> Vec<C32> {
        (0..n).map(|i| C32::from_polar(1.0, (TAU * (hz * i as f64 / 48e3).fract()) as f32)).collect()
    }

    fn level_db(hz: f64, edges: Option<(f64, f64)>) -> f64 {
        let mut f = Filter::default();
        f.set(edges, 48e3);
        let mut y = tone(hz, 4000);
        y.chunks_mut(777).for_each(|c| f.process(c));
        let p = y[1000..].iter().map(|v| f64::from(v.norm_sqr())).sum::<f64>() / 3000.0;
        10.0 * p.max(1e-20).log10()
    }

    #[test]
    fn the_filter_keeps_the_signal_and_stops_the_neighbours() {
        // A 20 kHz signal with its DC carrier at the dial is not symmetrical.
        let e = Some((-4_600.0, 14_200.0));
        for hz in [-4_600.0, 0.0, 9_000.0, 14_200.0] {
            assert!(level_db(hz, e).abs() < 0.1, "{hz}: {}", level_db(hz, e));
        }
        for hz in [-5_600.0, -20_000.0, 15_200.0, 23_000.0] {
            assert!(level_db(hz, e) < -50.0, "{hz}: {}", level_db(hz, e));
        }
        assert!(level_db(15_000.0, None).abs() < 1e-3);
    }

    #[test]
    fn a_new_filter_has_the_same_delay() {
        let (x, mut f) = (tone(1_234.0, 3000), Filter::default());
        let mut y = x.clone();
        f.set(None, 48e3);
        f.process(&mut y[..1500]);
        f.set(Some((-5_000.0, 5_000.0)), 48e3);
        f.process(&mut y[1500..]);
        for i in 300..3000 {
            assert!((y[i] - x[i - TAPS / 2]).norm() < 0.01, "{i}");
        }
    }

    #[test]
    fn the_band_follows_the_dial() {
        // The channel is beside the middle, and inside the band.
        let c = place(13_835e3, 2.048e6, SPAN_HZ, (0.0, 30e6));
        assert!((13_835e3 - c).abs() > SPAN_HZ / 2.0 && (13_835e3 - c).abs() < 0.45 * 2.048e6);
        assert_eq!(keep_in(13_835e3, 13_900e3, 2.048e6, 24e3), 13_835e3);
        assert!(keep_in(13_835e3, 16_000e3, 2.048e6, 24e3) > 15_000e3);
    }
}
