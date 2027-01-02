# DecDRM — design

DecDRM is a Digital Radio Mondiale (DRM30) receiver **and** transmitter written in Rust.
This document records the decisions from the kickoff Q&A (2026-09-29), the architecture,
and the milestone plan. Keep the milestone checklist current.

## Decisions

| Topic | Decision |
|---|---|
| Standard scope | DRM30 robustness modes **A, B, C, D**; all spectrum occupancies (0–5, 4.5–20 kHz); 4/16/64-QAM; SM, HMsym, HMmix; short & long interleaving; all protection levels. No DRM+ (mode E), no analog AM/SSB/FM, no AMSS. |
| Purpose | Personal / hobby. |
| Relationship to Dream | Spec-first idiomatic Rust, freely translating Dream's proven algorithms (sync, Wiener channel estimation, MLC decoding). Licence therefore **GPL-2.0-or-later**. Reference: Dream `branches/dream-mjf` r1548. |
| Receiver performance | Match or beat Dream on weak/fading signals (Wiener channel estimation, soft-decision Viterbi, iterative MLC, sample-rate-offset tracking). |
| Audio decoding | Behind a Rust codec interface. AAC / HE-AAC v1/v2 and **xHE-AAC** via **FDK-AAC** (vendored, built from source, statically linked). **Opus** (Dream's extension) via libopus. CELP/HVXC: detected and reported as unsupported. **EVS** sent as data by KCBS (6140 kHz): recognised and shown, not decoded. An optional build of the 3GPP reference decoder (feature `evs`, from a user-supplied source zip) was removed on 2026-10-01 so the repository can be public; no 3GPP code goes into DecDRM. |
| Data services | Text messages, Journaline, MOT Slideshow, EPG, Broadcast Website, TPEG/unknown (raw data saved). Broadcast clock and alternative-frequency (AFS) info from the SDC. |
| Inputs | Recorded files (WAV/FLAC; real IF or I/Q; any sample rate), live sound card (including a virtual audio cable fed by any web SDR), and KiwiSDRs directly over the network (their I/Q, retunable while connected; added 2026-10-01 at the user's request). Since 2027-01-02 also local SDR receivers, at the user's request (before: no direct SDR drivers). The network clients are the KiwiSDR client and the transmitter's web stream audio input. |
| Outputs | Live audio (with clock-drift compensation) and logs/metrics (CSV/JSON). |
| Transmitter | Full transmitter: AAC/HE-AAC (FDK encoder), xHE-AAC (libxaac encoder), Opus, plus a neural codec (via candle) as a DecDRM-only extension: **DAC** since 2026-10-02 (EnCodec before; see the milestone *DAC replaces EnCodec*). Carries every data service the receiver decodes. Programme audio from a file, a sound card, a test tone or an internet radio stream (Icecast/SHOUTCAST over HTTP/HTTPS, its titles as text messages). Output to WAV/FLAC file and sound card. Includes a channel simulator (spec channel models) for loopback testing. |
| UI | Library crates + CLI + desktop GUI (**egui**). The GUI has RX/TX modes like Dream; the transmitter is also scriptable from the CLI with a TOML config. |
| Platforms | Windows x86_64 (primary), Linux x86_64. |
| Workflow | Max autonomy; commit per milestone; local git + GitHub repo `CasualArclamp/DecDRM`, private until 2026-10-01 and public since (so: no recordings, reference material, model weights, secrets or 3GPP code in it). |
| First milestone | Audio from a real recording, end to end, via the CLI. |

## Architecture

```
            ┌────────────── apps ──────────────┐
            │ decdrm (CLI)      decdrm-gui (egui)│
            └──────┬───────────────────┬───────┘
                   │    decdrm-engine   │   threads, device/file plumbing,
                   │ (runtime wiring)   │   codec + data-decoder registry
      ┌────────────┼──────────┬─────────┴───────┬────────────────┐
      │            │          │                 │                │
 decdrm-core   decdrm-codecs  decdrm-data    decdrm-io     (future) decdrm-xaac,
 PHY+FEC+mux   FDK-AAC, Opus  MOT/Journaline WAV/FLAC/cpal  decdrm-dac
 (pure Rust)   (FFI)          EPG/BWS/TPEG   resampling
      ▲            ▲
      │      decdrm-fdk-sys, decdrm-opus-sys (vendored C in third_party/)
```

* **decdrm-core** (pure Rust, no I/O, no C): mode/occupancy tables, OFDM cell map and
  pilots, receiver chain (input conditioning → frequency acquisition → time sync → OFDM
  demodulation → pilot-based sync → channel estimation → cell demapping → FAC/SDC/MSC
  decoding), FEC (energy dispersal, convolutional code, puncturing, soft Viterbi, bit and
  cell interleaving, MLC), FAC/SDC parsing, MSC demultiplexing, audio super-frame parsing,
  text messages, and the transmitter chain (the exact inverse) plus the channel simulator.
  DSP runs in `f64` (`Complex<f64>`); PCM audio is `f32`.
* **decdrm-codecs**: safe wrappers over FDK-AAC (DRM transport `TT_DRM`, configured with
  the raw SDC type-9 bytes, as Dream does; ADTS for web streams) and libopus.
* **decdrm-data**: packet-mode reassembly, MSC data groups, MOT (slideshow, broadcast
  website, EPG objects), Journaline, EPG binary→XML, TPEG/raw capture — decode and encode.
* **decdrm-io**: WAV/FLAC reading and writing, resampling to the 48 kHz working rate,
  sound-card input/output via cpal.
* **decdrm-engine**: glues the above together on threads (input → receiver → audio out),
  owns the codec/data registries, publishes status snapshots for the UIs, writes logs.
* **decdrm-station**: the transmitter application layer: a TOML station config
  (services, codecs, data applications, output) → planned multiplex → frames from
  `decdrm-core::tx` → WAV/FLAC or sound card. Audio inputs: file, sound card, test
  tone, web stream (`webstream`: its own HTTP/1.1 client with rustls, ICY metadata,
  playlists, MP3/ADTS framing and an Ogg demuxer; decoding by symphonia, FDK-AAC and
  libopus).
* **decdrm-schedule** (pure Rust, no DSP): broadcast schedules for "what is on the
  air now" — Dream's `DRMSchedule.ini` and EiBi's CSV, on-air logic, sources and
  downloads (curl/wget, on request only); used by `decdrm schedule` and the GUI's
  *Schedule* tab.

### Receiver data flow

The receiver is push-driven and single-threaded internally: `Receiver::push(&[samples])`
runs every stage for which enough input is buffered and emits `ReceiverEvent`s (status,
FAC/SDC updates, audio super-frames, data-stream frames, text messages). Stages keep their
own buffers; timing/frequency corrections flow backwards through explicit feedback fields
rather than shared global state (Dream's `CParameter` is split into typed per-stage state).

Working sample rate is **48 kHz** (Dream's `SOUNDCRD_SAMPLE_RATE`), at which the useful
symbol lengths are 1152/1024/704/448 samples for modes A/B/C/D.

## Milestones

- [x] **M0 Setup** — workspace, references, design doc, git + private GitHub.
- [x] **M1 RX spine** — file input → sync → OFDM → channel estimation → FAC/SDC/MSC →
      AAC audio (FDK) → WAV + playback, via CLI, on the mode A/B 10 kHz samples.
      *Done:* audio on every DRM recording in `samples/` (21 of 22; the 22nd is AM/AMSS).
- [x] **M2 RX completeness** — all modes A–D and occupancies 0–5, HMsym/HMmix, long
      interleaving, flipped spectrum, I/Q inputs, offsets; Wiener channel estimation,
      iterative MLC, SRO tracking; minimal modulator + channel simulator for modes/SOs we
      have no recordings of (mode D, 4.5/5/18 kHz).
      *Done:* `tests/loopback.rs` covers every layout (I/Q, real IF, offset), MSC
      bit-exact for 16/64-QAM SM, HMsym, HMmix with short/long interleaving, AWGN and
      channels 1–6, ±50 ppm / frequency offsets. Beyond Dream: sub-bin SRO estimation,
      two-window mode detection, pilot-slope SRO acquisition, seamless occupancy change.
      SRO estimation: translation of PDS snapshots (phase-slope fraction with a
      robust fallback), exact pilot-grid scaling, lag-compensated tracking;
      pilot-slope acquisition only beyond the ~1000 ppm unaided lock range and only
      when confirmed. Timing jumps (samples lost/inserted by network streams) are
      detected from the cyclic-prefix correlation and a time-pilot monitor and
      resynchronised in ~1 s without a full restart (`examples/dropout`).
      Sensitivity (`examples/bercurve.rs`, BER 1e-4 after decoding, 64-QAM R = 0.6,
      2 MLC iterations, real synchronisation and channel estimation, modes A for ch1-2
      and B for ch3-5) against ES 201 980 annex A (ideal estimation): ch1 14.8 dB
      (14.9), ch2 15.8 (16.5), ch3 23.8 (23.2), ch4 23.8 (22.3), ch5 22.0 (20.4) — at
      most 1.6 dB from the ideal-receiver figures (pooled over 3-4 seeds × 300-600 s per
      point, 0.1 dB grid for ch1-2; earlier 60 s runs had ch4 1.5 dB too optimistic).
      Soft metric (2026-09-30, same runs, paired seeds; `MetricKind`): Dream's
      |r/h − s|·|h| against the Euclidean |r/h − s|²·|h|²: Dream's is 0.1-0.35 dB
      better at BER 1e-4 on every channel; the Euclidean curve is steeper with the
      lower floor on ch1-2 (better at MSC frame error rate 1 % there, ~0.1 dB worse on
      ch3 and ch5). A Huber shape (squared up to δ, linear beyond; δ = c × the level's
      subset half-distance, so only abnormally large distances — from wrong decisions
      of other MLC levels — are clipped) recovers Dream's waterfall on AWGN but, with
      |h|² weighting, loses 0.2-0.46 dB on the fading channels: the weighting is what
      Dream gets right (|h|² over-trusts strong carriers there). With Dream's |h|
      weighting (`HuberAmplitude`), c = 0.25 is never worse than Dream at BER 1e-4
      (−0.01 to −0.07 dB) and 0.17 / 0.11 dB better at FER 1 % on ch1 / ch2 (neutral
      within ±0.05 dB on ch3-5; 16-QAM checked on ch1/ch3): now the MSC default
      (`rx::MSC_METRIC`); FAC and SDC keep Dream's metric. The recordings decode
      identically (their errors are not SNR-limited).
- [x] **M3 Codecs & text** — xHE-AAC, Opus, text messages, concealment, drift-compensated
      live playback. *Done* (xHE-AAC on FMGold, Opus in all three signalling variants).
- [x] **M4 Data services** — Journaline, MOT Slideshow, BWS, EPG, TPEG/raw; clock & AFS.
      *Done:* decoders verified on recordings (slideshow, Journaline, BWS) and with our
      transmitter (EPG, TPEG, raw applications, alternative frequencies — there are no
      recordings of those here). TPEG and uninterpreted applications are captured to
      `<data dir>/raw/` (data fields of the CRC-checked data groups; stream-mode bytes);
      the station sends them from a file (`type = "tpeg"` / `"raw"` with `app_id`).
      Clock and AFS (SDC types 3, 4, 7, 11; the station's `[afs]` section) shown in the
      CLI and the GUI (`Snapshot::afs`, `time`).
- [x] **M5 Live input & logging** — sound-card input (VAC), CSV/JSON logs & metrics.
      *Done:* sound-card input (CLI `--device`, GUI); `decdrm rx --log FILE.csv|.jsonl`
      writes metrics rows (and events in JSON Lines).
- [x] **M6 GUI** — egui: spectrum/waterfall, constellations, SNR/MER, sync status,
      service list, text, slideshow, Journaline browser, EPG, clock/AFS.
      *Done:* receiver tab (spectrum, waterfall, constellations, decoded-audio
      spectrum, channel, impulse response, SNR per carrier, history of the last five
      minutes of signal with error rates per 10 s, LEDs, Dream-style service bars (codec,
      SBR/PS, rates, bit rate, EEP/UEP, text, data applications, CA), text, slideshow,
      Journaline, broadcast website (opens the HTML start page in the system browser on
      a click), EPG, broadcast clock with local time, alternative frequencies, playback
      volume, data
      directory) and transmitter tab (TOML editor with error locations, validation,
      transmit to file/sound card, status, TX spectrum).
- [x] **M7 Transmitter** — full TX chain, FDK AAC/HE-AAC encoding, all data services,
      file/sound-card output, channel simulator, loopback BER tests; GUI TX tab + CLI.
      *Status:* `decdrm-station` + `decdrm tx station.toml` + GUI tab done
      (AAC/HE-AAC/v2 up to AAC's bit-rate limit, Opus, slideshow, website, Journaline,
      EPG, text, time; all MSC modes incl. HM/UEP), verified by loopback through our
      receiver, also live through a virtual audio cable. A sound-card input with a
      sound-card output is drift-compensated: a PI loop trims the input resampler to
      hold the capture backlog at 0.3 s (primed by the output queue at start-up); live
      85 s run: trim within ±160 ppm, 0 underruns.
- [x] **M8 TX codecs** — xHE-AAC (libxaac encoder), Opus.
      *Done:* station codecs `xhe-aac` (24/32/48 kHz by stream rate, mono/stereo,
      text) and `opus`; `XheAacFramer` writes the header reservoir level itself and
      refuses to pad mid-frame. Loopbacks mode B/A/D decode with 0 concealed frames.
      Not supported: MPS212 (4:1 stereo), 38.4 kHz stereo.
- [x] **M9 EnCodec** — experimental neural-codec extension (TX + RX).
      *Done:* `decdrm-encodec` (feature `encodec`, candle 0.9, own streaming SEANet
      identical to candle-transformers' EnCodec), signalled as SDC type 9 audio coding
      10 with an `ENC1` config (Dream-safe), 1.5–24 kbit/s tiers, per-region CRC-8,
      optional repetition of the base layers, latent interpolation for lost frames.
      At 15 dB (mode B, 64-QAM) 2.1 % of frames concealed against 26.5 % for HE-AAC.
- [x] **M10 Polish** — performance, Linux verification, docs.
      *Done:* performance measured, no hot spot worth optimising: the receiver decodes
      10 kHz signals at 100–150× real time and 20 kHz ones at ~45× on one core;
      EnCodec encodes/decodes at ~15× real time; the GUI needs 2–6 % of a core while
      decoding live (~12 frames/s, < 1 ms per frame; a frame per input event while the
      mouse moves). Linux: the manual GitHub Actions workflow builds, tests and lints
      the workspace, then smoke-tests device listing without a sound card, a CLI
      transmit → receive round trip and the GUI under Xvfb/Mesa (screenshot artifact).
      Docs: `docs/USER_GUIDE.md`; rustdoc builds without warnings. The station's
      `[simulate]` section (and `decdrm tx --channel-model/--snr`) exposes the channel
      simulator as a test-signal generator; its clock error is applied to the output
      samples, so it scales the IF like a real sound-card clock.
- [x] **KCBS EVS** (2026-10-01) — Korean Central Broadcasting on 6140 kHz signals its
      only service as data (user application 0x000) but sends 3GPP EVS audio.
      *Done:* framing reverse-engineered from recordings (`decdrm_evs::kcbs`: one
      716-byte data group per 400 ms with 20 EVS frames of 264 bits = 13.2 kbit/s,
      super-wideband ACELP, the first byte of every fourth frame moved to the front; a
      52-byte side channel with a 1.2 s counter). Confirmed with the 3GPP decoder
      against a random-payload control (voiced pitch strength 0.56 vs 0.27, spectral
      flux 7.8 vs 12 dB). `decdrm-evs` builds the TS 26.443 float decoder from the zip
      in `reference/evs/` (feature `decoder`; engine/CLI/GUI feature `evs`) behind a
      frame-by-frame shim that matches the reference program to 1 LSB. The engine
      locks a data channel as EVS after two matching data groups (all 20 frames
      signalling one bandwidth; random data ~10⁻⁸), plays it like an audio service
      (lost data groups concealed) and shows it as EVS in the service bars.
      *Then:* the decode sounded glitchy because the station's encoder departs from
      EVS in INACTIVE, TRANSITION and LR-MDCT frames (the decoder's bit-error checks
      fire on 34 %/42 % of the INACTIVE/MDCT frames, 0 % for the 3GPP encoder; TRANSITION
      frames clip; EVS 12.0–12.2 decoders do no better). `KcbsDecoder` conceals those
      types, a burst guard (one frame of delay; on a clipping or +15 dB frame a fresh
      decoder replays 0.5 s and conceals it and its predecessor) removes the rest (0
      clipped frames on the recordings, from ~47 per 32 s), and concealed pauses get
      comfort noise: spectrum and level measured from the pause frames a second decoder
      decodes normally (outliers rejected; −61 dBFS, hum-weighted), 129-tap FIR-shaped
      white noise 3 dB below it, 10 ms fades.
      *Removed* (2026-10-01, at the user's request, so the repository can be public):
      the decoder build (feature, shim, `KcbsDecoder`, burst guard, comfort noise) and
      its playback in the engine. Recognition stays: the framing, the signalling
      table, the service shown as EVS with "no decoder" and "likely encrypted", and the
      findings above, recorded in `decdrm_evs::kcbs`.
- [x] **Station schedule** (2026-10-01) — which DRM stations are on the air now, like
      Dream's Stations dialog (`StationsDlg.cpp`, `Schedule.cpp`), to know what to
      tune a web SDR to.
      *Done:* `decdrm-schedule` reads Dream's `DRMSchedule.ini` as `ReadINIFile` does
      (Sunday-first day flags, `0000000` = irregular = every day; bad records skipped
      instead of ending the file) and EiBi's seasonal CSV as `ReadCSVFile` does, with
      Dream's code tables (`TableStations.cpp`, generated into `eibi_tables.rs`) for
      languages, targets, countries and sites; columns found by header name, lenient
      days (`Mo-Fr`, `Sa,Su`, `SaSu`, `1245`, `Fr-Mo`, keywords) and validity dates
      (`ddmm`, as EiBi's `README.TXT` says and the A26 file confirms; a `[mmyy]` after
      the stop date is the month last heard, shown as a note); DRM = EiBi's mark
      `DIGITAL` after the station name (`BBC DIGITAL`; not in the README, and the A26
      file has no "DRM" at all — the first version, looking for that word, found 0 of
      its 118 DRM entries), or the word "DRM" in station, remarks or language. On
      air: the start day decides (Dream misses Friday's 2300-0100 on Saturday at
      00:30), `start == stop` is all day, a single annual validity date is taken within
      the broadcast season and two make a window that recurs every year (compared by
      month and day, so a permanent entry's `05-15`…`12-20` holds in either season's
      file), Dream's ending-soon (10 min) and
      starting-soon (15 min) states. UTC calendar from `SystemTime` (civil-from-days),
      seasons A/B from the last Sundays of March/October (`sked-a26.csv`). Sources
      (EiBi's current season file, Dream's DRMDX URL on baseportal.com) configurable
      in `sources.toml` in the per-user `schedule` folder; downloads only on request,
      via curl/wget into a `.part` file that replaces the old copy only if it parses.
      CLI `decdrm schedule` (`--update --all --at --freq --source --all-broadcasts
      --filter --sources --dir`); GUI *Schedule* tab (background load/update, rows
      cached per minute and painted with `show_rows`, the received frequency from the
      *Frequency* box or the recording's file name — KiwiSDR, HDSDR, SDR# naming —
      highlighted and named in the log at Start; a click copies the frequency).
      EiBi's README codes (`entry::Activity`, `MonthDays`): persistence code 4 = only
      in the winter (B) seasons, 5 = only in the summer (A) seasons, 8 = inactive (never
      on the air, like `alt`, an alternative frequency not usually in use), 90 + a code
      = utility station; a single date on codes 1–5 (copied into every season's file)
      is a note, not a bound; Days forms `1.Sa`/`2.Su` (the n-th weekday of the month),
      `1WeFr` (the first Wednesday and the Friday after it), `Last7`, `MF-15` (Monday to
      Friday up to the 15th), `15Sep` (that day only), `altFr` (every Friday, noted as
      alternate weeks). In the A26 file this takes the 359 winter-only entries (among
      them CNR1 DIGITAL on 15180 kHz and Scandinavian Weekend Radio's winter schedule)
      and the 80 inactive ones (SE-TA2 DIGITAL) off the air.
- [x] **Fading and delay–Doppler maps** (2026-10-01) — two displays Dream lacks.
      *Done:* `rx::scatter`: the last 6 s of channel estimates (one row per symbol,
      brought to the newest timing with each row's cumulative shift) → Hann-windowed
      inverse FFT over the carriers (delay, 2× zero padding) → Hann-windowed FFT over
      time per delay (Doppler, ≥ 4× zero padding), once a second (with every new symbol
      since the 60 Hz plots); dB below the strongest point, floor −40 dB, delays
      −Tg/4 … 1.25 Tg, Doppler ±5/8/10 Hz by mode. GUI tabs *Fading* (gain per carrier
      per snapshot, a minute, colours from the median gain; a row per symbol since) and
      *Delay–Doppler*. Checked against channel model 3 (four paths, spreads
      0.1–2 Hz, in place) and on KCBS (separate ionospheric paths). The waterfall also
      fits the DRM signal now, at the spectrum's full 2048-bin resolution.
- [x] **RF monitor** (2026-10-02) — the user asked for a button that passes the I/Q
      through to the output to hear it. *Done:* `Command::SetMonitor` /
      `EngineConfig::monitor`: `AudioOut` plays the first branch's input frames (48 kHz,
      as they come in: I left and Q right, mono on both sides) instead of the decoded
      audio, which is still recorded and analysed; file playback stays paced by the
      sound card; snapshot `audio.monitor`. GUI: *RF monitor* toggle beside *Record…*
      (amber while on; *Output: RF monitor*; disabled without audio and for MDI/RSCI),
      `decdrm-gui --start --monitor`. Tests: the recording keeps the decoded audio with
      the monitor on; through VB-Audio cable A (ignored test, inaudible) an I/Q file of
      1 kHz on I and 3 kHz on Q came back 1 kHz left and 3 kHz right at the input's
      level, paced in real time.
- [x] **App icon** (2026-10-25) — DecDRM had none. Original artwork in `assets/icon/`:
      a DRM OFDM spectrum (teal carriers, three boosted amber gain pilots), the middle
      pilot sending radio waves, on a rounded dark-blue square. `decdrm.svg` (32 px and
      up) and `decdrm-small.svg` (16/24 px, drawn on a 16-pixel grid);
      `scripts/make-icon.py` renders `png/decdrm-{16..256}.png` with resvg's CLI
      (`cargo install resvg`) and packs them into `decdrm.ico` (PNG entries). The GUI
      sets the 256 px PNG as window/taskbar icon (`ViewportBuilder::with_icon`, compiled
      in); `build.rs` in both apps embeds the .ico and version information in the
      Windows exes (`winresource`, only when the target is Windows, so Linux builds
      skip it). Checked: Explorer's icon of both exes, `WM_GETICON` of the GUI window.
- [x] **DAC joint stereo** (2026-10-25) — the user asked for joint stereo in the DAC
      codec (someone else showed "DAC joint stereo, 12 kbit/s mid + 1.5 kbit/s side,
      24 kHz" without sharing code; written here from scratch).
      *Measured first* (stereo music: an Opus test transmission decoded to WAV, 36 s,
      side 8–10 dB below mid; whole-signal DAC, 16-codebook mid): left/right
      log-spectral distance 5.2 dB with no side (mono), 2.8 with a 2-codebook side
      (1.5 kbit/s), 2.3 with 4, 1.8 with 8. Raising the side's level by 6 or 12 dB
      before coding did not help (6 dB: the same, 12 dB: worse), so no side gain.
      *Done:* `DacConfig::side` (`SideCoding`), signalled as a second parameter byte
      after the first (`\0DAC1 pp ss`, same layout; format 1 receivers ignore it and
      play the mid signal). Super frame = the mid block exactly as a mono super frame,
      then the side block with its own CRC regions and repetition
      (`framing::pack_super_frame` / `unpack_super_frame`). Planner
      `choose_stereo_config`: side = an eighth of the mid's rate, at least 1.5
      kbit/s (`default_side`), the largest mid that fits with it, spare bytes to the
      mid's framing first. `DacDrmEncoder` takes interleaved stereo and codes M/S with
      two encoder states under `rayon::join`; `DacDecoder` keeps a `Channel` (network
      state + concealment memory) per signal, decodes them side by side, outputs
      L = M + S, R = M − S. A lost mid frame drops its side frame too; a side lost
      alone is concealed (bridged, faded), which fades to mono. Station: `stereo =
      true` with DAC, `side_bandwidth_kbps`; GUI form *Joint stereo* + *Side bit
      rate*; engine shows "DAC joint stereo, 12 kbit/s mid + 1.5 kbit/s side, 24 kHz"
      and a Stereo tag. The SDC's audio mode stays 00 (rfa for coding 10).
      *CPU:* this machine is a Ryzen 7 4800H laptop (the RTFs above were a 9800X3D):
      mono 12 kbit/s decode RTF ≈ 0.6, joint stereo ≈ 0.95–1.0, encode 0.35 / 0.54.
      Stacking both signals' rows into one matrix product was no faster than
      `rayon::join` (micro-benchmark per layer shape), so no batching. The matrix
      products are about two thirds of decode time; the decoder's first transposed
      convolution (30 rows × 1536 × 12288 per super frame) is now computed as
      (Wᵀ·xᵀ)ᵀ: 23 → 6.5 ms, identical output (decode RTF 0.63 → 0.58 here).
      Tests: config/framing/plan units (round trips, a mono reader of a stereo super
      frame, side errors leave the mid alone, planner monotonic), model test
      `joint_stereo_round_trip` (tones on their sides, 18 dB separation at 12 + 3;
      a mono decoder gets exactly (L + R) / 2 from the same super frames; garbage side
      blocks → 60 side frames concealed, mono at full level), station planning and
      `dac_joint_stereo_mode_b_loopback` (mode B 64-QAM, 12 + 3 kbit/s: tones at
      ~23 dB separation, no frame concealed). With a 1.5 kbit/s side the same two
      steady tones separated by only ~6 dB: low side rates suit music better than
      test tones.
- [x] **RSS feeds as Journaline pages** (2026-10-25) — someone's DecDRM fork carries
      RSS feeds in Journaline and does not share its code; the user asked for the same
      feature, written here from a 60 s recording of its transmission only.
      *The recording* (`drm_station.wav`, mono 48 kHz real IF, DC carrier 10 kHz,
      decoded with `decdrm rx` and the new diagnostic `--example jmldump` of
      decdrm-engine, which prints every Journaline data group with its NML codes
      shown): mode B, SO3, 16-QAM, long interleaving, a DAC audio service "WWWW" and a
      data service "Data 2", id 0xD0D002 (the GUI's defaults for a new data service),
      Journaline in packet mode, packet id 0, 45-byte packets (DecDRM's default), 4.80
      kbit/s (4800 bit/s requested is exactly 5 packets per frame). Their GUI shows
      the root "News feeds" with three feeds and 34 pages, as ours does.
      Page tree, object ids given out in order: 0 = menu "News feeds", one entry per
      feed, the entry text the channel's `<title>` ("BBC News", "NBC News Top
      Stories", "TIME"); then for each feed its menu (title = channel title, one entry
      per item, the item's title in full) followed by its items' pages: BBC menu 1,
      items 2–11; NBC menu 12, items 13–22; TIME menu 23, items 24–33. Ten items per
      feed (all three feeds have more). Each item is a plain-text object (type 2):
      title = item title, body = description, two NML line breaks (0x10 0x10), the
      item's link; an item without a link has the description alone. No dates, no
      title-only pages, no list objects, no links other than menu links. Text is
      UTF-8 as in the feeds (typographic quotes, dashes, "…" kept), entities and
      CDATA resolved, no HTML left, white space trimmed; nothing was shortened (titles
      up to 103 bytes, descriptions up to 303, pages up to 527 bytes, menus up to
      882). Transport exactly as DecDRM's own `JournalineEncoder`: type-0 MSC data
      groups with CRC, no extension, segment or user access field, one object each,
      continuity counter per group, objects in id order (34 objects, a cycle of 23.3
      s), uncompressed, static flag 0, no extended header, revision 0 throughout (no
      update within the 60 s, so the refresh period is not observable). Nothing on
      the air departs from TS 102 979 or from what DecDRM already sends; the link is
      plain text in the body. One oddity: on the NBC feed each page's title belongs
      to the item before (its description and link agree with each other, the title
      not), and titles repeat — apparently their parser's doing on that feed's markup
      (probably namespaced `media:` elements); not reproduced: here title,
      description and link always come from the same item, and only plain or Atom
      elements directly inside the item count (`media:title` etc. are ignored).
      *Done:* `decdrm_station::feeds` — parser (quick-xml, the GUI's version) for
      RSS 2.0, RSS 1.0/RDF and Atom: item title, description (Atom summary; else
      `content:encoded` / Atom content), link (Atom `link` without `rel` or
      `alternate`; else a permalink `guid`); documents declared ISO-8859-1 /
      windows-1252, or not UTF-8, converted; damage after the first items keeps
      those. Text: HTML tags removed (`<br>`, block ends → line breaks in
      descriptions), XML and common HTML entities decoded, control characters
      dropped, white space collapsed. `feed_pages` builds the recording's tree; a
      title or entry is clipped at 200 bytes, a description shortened with "…" to
      keep the page within 4092 bytes, a menu that would not fit loses its last
      items. Ids are positional, as in the recording: an item keeps its page while it
      keeps its place, and a new item at the top changes the pages after it (each
      with the next revision, sent first by the carousel). `FeedWatch`: the first
      fetch in `Station::new` (none of the feeds fetched = the station's error, some
      failing = logged, tried again with the others), then a thread fetches every
      `feed_refresh` seconds (webstream's HTTP/1.1 + rustls client, at most 4 MiB a
      feed, the stop flag on drop) and the frame loop loads each finished fetch into
      the carousel with `replace_all` (the *Live Journaline updates* path); a feed
      that fails keeps its pages. `JournalineWatch` takes a page file or feeds;
      `reload_journaline()` (GUI *Update*) asks for a fetch now. Config on the
      Journaline application: `feeds = [...]` (instead of `path`), `feed_refresh`
      (default 600 s, at least 60), `feed_items` (default 10, 1–50), `feed_title`
      (default "News feeds"); at most 20 feeds. Status `JournalineStatus::feeds`
      (`FeedStatus`: URL, title, items, error), the feeds' errors as the
      application's error. GUI: the Journaline row's *Page file / RSS feeds* switch,
      the URLs one per line, *Every … min*, *… items*, the root title; the
      Transmitter tab shows "N pages from K feeds" with each feed in the tooltip. CLI
      status lines say "from K feeds". The receiver needed nothing new. Tests (all
      on 127.0.0.1): parser units (RSS with `media:title` and an `<image>` title,
      Atom with several links and XHTML content, RDF, Latin-1, damage, HTML), the
      page tree and its bytes against the recording's, size limits, `FeedWatch`
      (schedule, a failing feed keeps its items, fetch on request, nothing fetched
      fails), `JournalineWatch` with feeds (log, status, revisions), the GUI form,
      and `journaline_feeds_loopback` (an RSS and an Atom feed, mode B 16-QAM 4.8
      kbit/s like the recording, a new item while transmitting: the receiver gets
      the tree, then the changed pages with revision 1 and the new page). Checked
      by hand: `decdrm tx` with feeds from a local server, `jmldump` of its output
      shows the recording's layout.
- [x] **Corrupt xHE-AAC frames concealed; Smooth SBR** (2026-10-07) — from the overnight
      CNR survey (2026-10-06/07: 6030 and 13835 kHz on Korean, Japanese and Taiwanese
      Kiwis, decoded by FDK-AAC and an instrumented libxaac). (1) The session handed
      xHE-AAC frames whose CRC-16 failed to FDK-AAC, which does not check it, and counted
      them as good; on fading channels that gave bursts up to 37 dB above the programme
      (scored against clean captures of the same broadcast, also with white noise added).
      *Done:* such frames are concealed (§5.3.3) and counted as concealed; the price is more
      short mutes at marginal SNR, where FDK fades back in over 5 frames (its concealment
      method cannot change that: energy interpolation is refused for xHE-AAC, spectral
      muting is no better than the default). Test `xhe_frame_failing_its_crc_is_concealed`
      damages one frame's CRC with its access unit intact. (2) CNR-1 on 13790/13835 kHz
      sounds glitchy because its encoder makes the SBR band jump by more than 18 dB between
      consecutive 64 ms frames about once a second (and drops speech to digital silence for
      144–192 ms now and then); 6030 keeps its SBR band quiet and steady. The user asked for
      an option. *Done:* `decdrm_io::HighBandSmoother` — linear-phase FIR split at the SBR
      crossover (`AudioParams::sbr_crossover_hz`: the core's Nyquist frequency), high-band
      level in 16 ms blocks, a lower envelope rising and falling by at most 3 dB per block
      with 4 blocks of look-ahead, gains from each block's centre to the smaller neighbour
      at its edges, attenuation only; ≈100 ms of delay, the output as long as the input.
      On a 13835 recording: audible high-band jumps 53 → 3.5 a minute, the band ≈11 dB
      quieter, the audio below 5 kHz unchanged (−66 dB). 8 or 4 ms blocks did worse (noisier
      levels, larger steps where frames straddle blocks); centre-to-centre interpolation
      let a band switched on inside a block through (27 dB steps). `Session::set_smooth_sbr`,
      `Command::SetSmoothSbr`, `EngineConfig::smooth_sbr`, `decdrm rx --smooth-sbr`; the GUI's
      *Smooth SBR* button (Audio panel) is remembered per station by service ID
      (`smooth_sbr_services` in the settings). Tests: the smoother (steady audio only
      delayed, a 40 dB gated band smoothed and never raised, stereo and any chunking, flush),
      `sbr_crossovers`, `sbr_smoothing_delays_and_keeps_frame_lengths`.
- [x] **xHE-AAC decoder cross-check** (2026-10-06) — the user heard glitchy xHE-AAC from
      CNR-1 (Qiqihar: 13790 kHz until 10:00 UTC, then 13835 kHz; via bv3un.ddns.net) at a
      good SNR without errors. 60 s on 13835 kHz: mono, 32 kHz, 8:3 SBR with the harmonic
      transposer (eSBR), 11.6 kbit/s; 888 frames, every CRC-16 good, none missing. The
      second opinion came from libxaac's decoder (`third_party/libxaac`, its test program
      built with CMake), which knows USAC but not DRM. *Done:*
      `audio_specific_config_from_drm` (decdrm-codecs) turns an xHE-AAC Static Config back
      into a standard AudioSpecificConfig: `tw_mdct` = 0 inserted, the channel element
      first and the extension elements after it, MPS212 in MPEG syntax
      (`bsTempShapeConfigDrm` 1 → `bsTempShapeConfig` 3, `bsDecorrConfig` 0, as FDK reads
      it), the config extension copied. `examples/xhedump` (decdrm-engine) writes a
      recording's frames, FDK's output and libxaac's input (`.usac` + `.meta`). libxaac
      decodes CNR-1 like FDK (median difference per frame −48 dB after a 160-sample delay;
      FMGold, stereo 4:1 SBR with MPS212: −65 dB), so the glitches are in the broadcast.
      ffmpeg 9.0.1 has no eSBR. Tests: CNR-1's config as a fixed vector; FDK decodes
      DecDRM's own xHE-AAC frames as plain MPEG USAC with the converted config bit-exactly
      as in DRM mode (mono and stereo; no SBR, 8:3, 2:1, 4:1); the MPS212 and extension
      syntax by hand. FDK's MPEG path decodes no 19.2 kHz stream, not even libxaac's own.
- [x] **Audio shares in the Transmitter form** (2026-10-04) — the user asked to change
      how audio services split the capacity instead of 50/50. The station already
      weighted them by `share`; the form did not show it. *Done:* with two or more
      audio services (not counting one in the hierarchical layer), each gets an *Audio
      share* slider (1–99 %) and its stream rate from the last check. Moving one writes
      every audio service's `share` as percentages, the others keeping their proportions
      among themselves, rounded to 0.1 (`rebalance`). An audio service added after
      shares were set gets the others' mean share. Test `audio_shares`: 70/30, then a
      third service at 20 % gives 56/24/20, and the station's plan splits the stream
      rates in those ratios.
- [x] **Testing and releases on GitHub Actions** (2026-10-03) — the user asked to move
      the testing to GitHub Actions. The repository is public, so the runners are free;
      the old Linux workflow ran only by hand, to save a private repository's minutes.
      *Done:* `ci.yml`, on every push to main and every pull request (and by hand):
      Linux and Windows build the workspace and run its tests, the long loopback and
      diversity sweeps (ignored locally), clippy (correctness lints as errors) and
      `scripts/smoke-test.sh`: `decdrm devices` without a sound card, the example station
      transmitted and received without a concealed frame, and the GUI decoding it
      headless (Xvfb on Linux, Mesa's software OpenGL on Windows), with the logs and a
      screenshot as artifacts. A Linux job runs the DAC tests with the real weights
      (`.github/actions/dac-weights`: from the cache, else downloaded from Hugging Face
      at the fixed revision; SHA-256 checked), then the smoke test of a DAC station
      decoded from weights built in. `release.yml`, on a pushed tag v*: the portable
      Windows build of `scripts/build-portable.ps1`, then checks: versions against the
      tag, no `vcruntime140` or `api-ms-win-crt` import (static C runtime), and the
      smoke test with the built-in weights alone. Then a draft release with both exes
      and their SHA-256; a published release is never replaced. Not on CI: the
      sound-card tests, the measurement printouts and anything that needs the user's
      recordings.
- [x] **Non-standard FAC identity** (2026-10-03) — the user found a station on 1557 kHz
      (two Taiwanese KiwiSDRs in diversity; mode B, 9 kHz, 16-QAM MSC, 4-QAM SDC, one data
      service "AMDrm") whose SDC constellation kept switching between 4-QAM and 16-QAM. In
      the user's video the SDC plot refreshed every 400 ms instead of every 1.2 s, showing
      the SDC in one frame and MSC cells in the other two: every frame was taken for the
      first of its super frame, so the station's FAC identity must have been 10 ("last
      frame") in every frame. The receiver, like Dream (`FAC.cpp`, `OFDMCellMapping.cpp`),
      followed the identity: it decoded an SDC block in every frame (one in three passed:
      yellow SDC light, the label arrived) and restarted the super frame at every FAC, so no
      multiplex frame was ever completed (grey MSC light). *Done:*
      `SymbolChain::check_identity`: after three good FACs in a row whose identity
      contradicts the frame count, the identity is no longer trusted. The frames are then
      counted, and every frame's first symbols are tried as an SDC block until one passes its
      CRC; that frame starts the super frame. After three failures in a row there, the other
      frames are tried again while the MSC carries on. Six identities in a row that agree
      with the count restore the trust. No multiplex frames while the frame index is in
      doubt. `ReceiverEvent::FrameIdentity`, logged. Tests: loopback `fixed_fac_identity`
      (identities 0–3 via `Transmitter::set_fixed_fac_identity`). Identity 2 gave 9 good and
      19 bad SDC blocks and no multiplex frame in 12 s; identities 0, 1 and 3 gave no SDC at
      all. Now each gives 23/23 multiplex frames bit-exact. Diversity
      `combining_with_a_fixed_fac_identity`: 89 frames combined against 92 with a standard
      identity. The 25 recordings and the loopback sweeps decode exactly as before, and none
      triggers it. `decdrm-kiwi --example capture` records Kiwis' I/Q to WAV files. On 60 s
      of the station from bv3un.ddns.net (2026-10-03 ~12:00 UTC, SNR 6–12 dB) every FAC
      printed said frame 2. Before: SDC 33 good and 85 bad, 20 multiplex frames. Now: the
      identity is distrusted after 1.2 s; SDC 33 good and 16 bad, 124 multiplex frames. Its
      one data service has no application information in the SDC (no type 5 entity;
      the FAC's application identifier is 1), so there is nothing to decode: a test
      transmission.
      *False FACs:* the same log showed one FAC with 16-QAM SDC and three services for a
      single frame: corrupted bits that passed the 8-bit CRC, as one corrupted block in 256
      does. `Receiver::fac_confirmed`: a FAC with another channel configuration (layout,
      modes, interleaving, number of services) is passed on only once the next good FAC
      brings it too, so a real reconfiguration takes effect a frame later (test
      `single_odd_fac_not_passed_on`). Diversity: the MSC plot shows the combined cells only
      while multiplex frames are decoded (it had stayed on a stale frame), else the branch's.
- [x] **DAC replaces EnCodec** (2026-10-02) — the user asked whether SemantiCodec
      would beat EnCodec ("if so replace it"). It would not here: at most 1.40 kbit/s
      with 16 kHz output, ViSQOL 3.48 against EnCodec's 3.58 at 3 kbit/s and 4.00 at 6
      in its own paper, whole 10.24 s windows (about 20 s delay), a diffusion decoder
      (75 M-parameter UNet, 50 DDIM steps × CFG, ~200 GMAC per second of audio), 2.5 GB
      of weights. DAC (descript/dac_24khz, MIT code and weights) was proposed instead
      and the user said to go ahead.
      *Comparison* (`examples/codec_compare` at commit 71de0ac; five inputs: decoded
      Opus music and HE-AAC speech from the DRM samples, xHE-AAC music, Windows TTS
      speech; EnCodec streaming as DecDRM ran it, DAC whole-signal), mean
      multi-resolution mel distance EnCodec → DAC: 1.5 kbit/s 0.291 → 0.245, 3: 0.260 →
      0.209, 6: 0.233 → 0.170, 12: 0.211 → 0.129, 24: 0.198 → 0.093; log-spectral
      distance, mel-cepstral distortion and SI-SDR agree at every rate (the two music
      clips tie up to 6 kbit/s). DAC at 3 kbit/s ≈ EnCodec at 12; DAC at 6 beats EnCodec
      at 24. Lost 40 ms groups concealed by latent interpolation for both: at 12 kbit/s
      with 20 % lost DAC 0.203, EnCodec without losses 0.211 (DAC degrades more, from a
      better start). Listening excerpts were written to `out/codec_compare` (not in
      git). Speed (Ryzen 7 9800X3D): DAC decode RTF 0.24 on 16 threads, 0.42 on 4, 0.83
      on 1; encode 0.15 / 0.41; EnCodec 0.07 on one core.
      *Done:* crate `decdrm-encodec` renamed `decdrm-dac` (feature `dac`), keeping the
      DRM side (tiers, framing, CRCs, repetition, concealment, planning) and replacing
      the model: `model.rs` streams DAC exactly — time-major activations, each layer
      keeping the rows it still needs and emitting what its look-ahead allows (decoder
      lag 3141 samples, encoder look-ahead 2493, so a stream starts with 2560 samples
      of silence and then gives one frame per 320 samples), `flush` for the end
      padding; tested against `model/reference.rs` (candle's own convolutions over the
      whole signal): identical codes, decoded audio within 1e-4 in odd chunk sizes.
      candle's convolutions were the bottleneck (single-threaded im2col gather and
      transposes, a direct loop for padded transposed convolutions), so only the matrix
      products go through candle and the rest are parallel passes (rayon): decode RTF
      0.78 → 0.24 on 16 threads. The decoder primes its output with the look-ahead as
      silence and delays the concealment gains with the samples. New CRC policy
      `Adaptive` (default): decode every code as received unless at least 90 % of the
      super frame's regions failed (garbage), then trust enhancement + interpolation.
      With DAC, decoding a burst's few wrong codes beat concealing the frames (6 kbit/s,
      no repetition, bursts 10⁻³/bit: 1.28 dB / −29.4 against 1.72 / −27.5 for the old
      default), garbage super frames are still better concealed (30 %: 5.61 / −28.1
      against 6.86 / −27.2 ignoring the CRCs); adaptive behaves as the first under
      bursts and as the second for garbage. With the base layer sent twice (6 and 3
      kbit/s) adaptive and the old default stay within 0.03 dB LSD up to 3·10⁻³/bit,
      adaptive with the better NRR, and conceal garbage alike; only at 10⁻²/bit does
      the old default give the lower LSD (7.18 against 7.64, NRR −6.6 against −9.3).
      Signalled as audio
      coding 10 with `\0DAC1` (`AudioCodec::Dac`); the old `\0ENC1` services are
      recognised as `AudioCodec::Encodec` and shown "no longer supported"; station
      files with `codec = "encodec"` get an error naming DAC. Weights: 299 MB,
      `decdrm models download dac`; decoder half 209 MB loaded alone by receivers.
      Tests: crate units, round trip through the framing (delay 5693 samples = lead-in +
      look-ahead − 8, LSD 1.0–3.7 dB), streaming = whole signal (3600 of 3600 codes,
      decoder difference 0), tiers (LSD 8.7 → 1.4 dB from 1.5 to 24 kbit/s), bursts
      (CRCs: 43 of 43 corrupted regions caught; trusting enhancement layers LSD 1.04 vs
      1.59 dropping them), concealment fades; station loopbacks mode B 12 kbit/s and mode
      D 6 kbit/s with no frame concealed; under noise (mode B, 64-QAM, protection 1,
      12 kbit/s with codebooks 0–7 twice, against HE-AAC on the whole 20 kbit/s):
      15.5 dB 0 % concealed (HE-AAC 0.4 %), 15.0 dB 1.4 % (37 %), 14.5 dB 44 % (100 %) —
      as with EnCodec, since the framing decides it.
- [x] **MDI / RSCI / DCP** (2026-10-02) — the user's choice of next feature: both
      input roles (the receiver ← MDI/RSCI, the transmitter ← MDI as a modulator),
      full RSCI status (Dream parity), GUI and RCI control (no CLI flags), the ETSI
      specs to be cross-checked once downloaded (TS 102 820, 821, 349).
      *Done:* new crate `decdrm-mdi`: AF packets, PFT (fragmentation, addressing,
      RS(255,207) shortened, GF poly 11D, roots α⁰…α⁴⁷; byte j of fragment i is byte
      j·F + i of the RS block; Karn's errors-and-erasures decoder, lost fragments as
      erasures), TAG items, MDI frames (`*ptr dlfc fac_ sdc_ sdci robm str0-3 info`),
      RSCI status (every item Dream reads or writes, `rpil` included), RCI commands
      (`cact cfre cdmo crec cpro cser`), recordings (TS 102 821 annex B file framing,
      raw AF/PFT, pcap and pcapng with IPv4 reassembly), UDP in Dream's origin syntax
      (multicast join on an interface, source filter in software; std only), dlfc
      repeat/loss logic as Dream's. Engine: `InputSpec::Mdi`, `Session::new_mdi`/
      `push_mdi` (FAC/SDC into the ensemble, the streams to the decoders via the
      demultiplexer-free `on_logical`), RSCI items as the receiver status (MER, WMER,
      FAC WMER, Doppler, delay, sync) and plots (`rpsd` at −7.875 kHz + 0.1875 kHz per
      value relative to the DC carrier, a waterfall row per frame; `rpir` as the PDS),
      tune and service selection to the RSCI receiver by RCI, `EngineConfig::
      rci_listen` (RCI commands → engine commands), snapshot `input.mdi`, `remote`.
      Station: the modulator (`[mdi]`: input, buffer_frames; alignment by the FAC frame
      identity, fillers for lost/late/damaged frames, dlfc for late ones, transmitter
      and output stage rebuilt on a channel change at a super frame start, a reserve
      and super-frame trimming with a sound card, services from the MDI's FAC/SDC in
      the status), `capture_mdi` (a frame as MDI) and the `mdi_source` example. GUI:
      *MDI/RSCI* source (address, recording picker, RCI address, frequency → RCI),
      MDI recordings via *Open…*, status strip (link, profile, signal, frequency,
      receiver name, details), ⚙ remote control; Transmitter tab *Modulator* form card
      and status card. Tests: crate units (RS limits, PFT with losses, recordings,
      UDP), end to end a station's MDI recording through the engine, RSCI over UDP
      with PFT/FEC and a lost fragment per packet plus RCI back, RCI remote control,
      the modulator from a recording (receiver decodes it with no audio lost) and from
      UDP with a lost frame filled.
- [x] **Live Journaline updates** (2026-10-02) — GitHub issue #1: the page file
      edited while transmitting reaches the air without a restart.
      *Done:* `JournalineEncoder::replace_all` (decdrm-data) makes the carousel carry
      a new page set atomically (everything encoded first): the same content keeps its
      revision, new content gets the next one (mod 8), pages that are gone stop;
      once the carousel is on the air, new and changed pages are sent next, ahead of
      the cycle (the cycle then goes on where it was). The station keeps a second
      handle to each Journaline carousel (`Arc<Mutex<_>>`, the packet multiplexer
      owns the boxed source) and a `JournalineWatch` per page file: checked once a
      second (modification time and length), loaded once unchanged for a check, so a
      file still being saved is not read; a page file that does not validate changes
      nothing and is reported in the log (once per change).
      `Station::reload_journaline()` loads at once; `AppStatus::journaline` (pages,
      updates, the last error). GUI: the Transmitter tab's services card shows them,
      with an *Update* button; CLI status lines show the pages and updates. Tests:
      carousel units (order, revisions, removal while queued, all or nothing), the
      watch with simulated time, a loopback in which the receiver sees the changed
      menu and page (revision 1) and the new page, the GUI worker's Update path.
- [x] **Audio recording in the GUI** (2026-10-02) — GitHub issue #2 (Dream's *Save
      audio as WAV*).
      *Done:* engine `Command::StartRecording(path)` / `StopRecording`; `AudioOut`'s
      recorder keeps the decoded format (WAV or FLAC by the name, 16-bit), opens at
      once when audio is coming (else with the first audio), carries on in `name-2.wav`
      … (never an existing file) when the format changes, checkpoints every 5 s
      (`FileWriter::flush`: hound rewrites the WAV sizes, so a crash loses at most 5
      s), and ends with its error (logged once) if a write fails; its state
      (`RecordingStatus`: files, seconds, format, active, error) is in the snapshot,
      and the last one stays after it ends. GUI: *Record…* / *Stop recording* under
      the volume (dialog with `<service> <date> <time> UTC.wav` in the last folder),
      the time and file while recording, *Saved … in …* with *Show* afterwards;
      `decdrm-gui --start --record FILE` for timed recordings with `--exit-after`. The
      CLI's `--out` uses the same recorder (numbered parts instead of a time stamp).
      Tests: recorder units (format changes, existing files, errors, waiting for
      audio), the WAV checkpoint read while still being written, the commands end to
      end on a station signal received in real time (the 1 kHz tone in the file).
- [x] **Diversity reception** (2026-10-01) — one station through two KiwiSDRs far
      apart, combined before decoding (the user's choice of next feature; Dream has
      no such thing).
      *Done:* `rx::diversity`: a `DiversityReceiver` of two full receivers in branch
      mode (`ReceiverConfig::diversity_branch`: the chain hands each multiplex frame's
      equalised MSC cells out, `ReceiverEvent::MscCells`, instead of decoding them;
      `MscDecoder` extracted from the chain and shared). The combiner pairs the
      frames carrying the same transmitted frame, maximum-ratio combines them and
      decodes once. Weights: |H|²/σ² per cell, σ² per branch and frame from the
      decision-directed error times |H|² (as the WMER), in two passes, the second
      against the first combination's decisions (a weak branch's noise reads low
      against its own wrong decisions; without the second pass combining with a very
      poor branch came out 2 % worse than the good branch alone). Pairing: frames
      numbered per branch from the input time since the branch's previous frame,
      snapped to the frame's super-frame position (jitter and the Kiwis' clock drift
      do not matter; an absolute time grid flipped numbers near half-way points); the
      second branch anchored by content (hard-decision agreement 6σ above chance,
      1/points); every pair checked the same way, three mismatches or a branch falling
      more than `MAX_LAG` (8) frames behind the decoded ones (input lost: a Kiwi
      reconnection) re-anchor it. Frame n is decoded once both gave it or none can any
      more (went past it, or lags more than `MAX_LAG`); `flush()` at the end of input.
      Engine: `InputSpec::Diversity` (two sources read side by side with a short wait
      each; one ending leaves the other running), `Session::new_diversity`/
      `push_branch`/`flush` (a branch losing sync keeps the multiplex while the other
      holds; status and plots from the branch with the better SNR, the MSC
      constellation from the combined cells), snapshot `diversity` and `input.kiwi2`.
      CLI `--kiwi2`; GUI *2nd KiwiSDR* field, *Find…* context menu, status strip
      (both Kiwis, *Diversity*). Tests: combiner units (pairing by content then time,
      SNR weights, a lone branch, a branch that stops, a stream that skips, another
      station's frames, clock phase and drift), `tests/diversity.rs` (two independently
      fading channels, branch B 0.9 s late on its own clock: channel 3 at 13 dB 92
      frames vs 61 / 32 alone of 100; the ignored sweep over channels 1–4 and 8–20 dB:
      never below the better branch, e.g. AWGN 8 dB 124 vs 0 / 0, channel 4 10 dB 97 vs
      6 / 1, channel 3 12 dB 137 vs 26 / 28 of 150), and two stand-in Kiwis end to end
      through the engine. Live: CNR1 6030 kHz via Mishima and Osaka, 133 frames
      combined, 140 of 145 multiplex frames correct, no audio concealed (Mishima alone a
      minute before: 110 of 132, 20 concealed).
      *Diversity tab* (2026-10-02, the user's request: show how the signals are mixed):
      the combiner records every frame decoded or lost (`MixRecord`: branches, each
      one's SNR = mean |H|²/σ² with the re-estimated noise, the combined SNR, the
      weight share; the last `RECENT_MIX` = 256 in the snapshot, the GUI keeps 10 min)
      and the last combined frame's weights per carrier (`CarrierMix`, from the cell
      map's carrier of each MSC cell, which the chain now hands out with the cells);
      `Receiver::msc_cells` gives each branch's constellation cheaply. GUI tab
      *Diversity* (shown while diversity reception runs): weight-share bar, SNRs and
      gain, counts, pairing; per carrier the SNRs and the share (stacked areas); frame
      by frame the SNRs and share with marks for single-branch and lost frames; the
      constellations of both branches and the combination. Live check on CNR1 via
      Mishima and Osaka: 9.2 + 10.4 dB → 12.9 dB combined, fades of the two Kiwis on
      different carriers (one at −11 dB where the other held 10 dB).
- [x] **Plots at 60 Hz** (2026-10-01) — the plots follow the signal as fast as it
      changes, at the user's request (they updated at 10 Hz).
      *Done:* `EngineConfig::publish_interval` (100 ms by default, so the CLI is
      unchanged; the GUI asks for 1/60 s and reads live input in pieces that short);
      `Engine::snapshot_if_newer` (the GUI polls every frame and copies new snapshots
      only; any change to the shared snapshot bumps `seq`). The chain keeps the last
      frame's FAC/MSC cells and super frame's SDC cells as sliding windows, and the
      channel power per symbol (`chan_rows` with a running `chan_seq`); the input
      spectrum keeps a lightly averaged row per FFT (`waterfall_rows`, `spectrum_seq`).
      Snapshots carry the latest few rows and the GUI appends those it has not seen, so
      none is lost although publishes come in bursts (taking the latest row per
      snapshot got only half of the FFTs). The delay–Doppler map is made when visuals
      are taken and new symbols came (`ChannelHistory::map`), not per symbol (it costs
      ~4 ms). Waterfall and fading map show a fixed 600 rows, so they scroll as fast as
      they update (2.3× and 3.75× the old speed), from ring textures: a new row is one
      partial upload, the image is drawn with its texture coordinates shifted (vertical
      repeat), and rows keep the colours they arrived with. Repaints run at 60 Hz:
      egui starts a requested repaint a predicted frame time early, so that time is
      added back; requesting 1/60 s plainly ran at the display's 165 Hz (90–100 % of a
      core). Measured: 7–9 % of a core for the whole process at 60 Hz, against 3 % at
      10 Hz.
- [x] **KiwiSDR client** (2026-10-01) — DecDRM tunes a KiwiSDR itself and decodes its
      I/Q, instead of a browser tab and a virtual audio cable.
      *Done:* `decdrm-kiwi`. The protocol follows the reference client kiwiclient
      (jks-prv): `SET auth`, `SET AR OK` on `audio_rate`, the receiver set up on
      `sample_rate` (squelch and generator off, `ident_user`, `mod=iq` ±5 kHz at the DRM
      frequency, AGC, compression off), `SET keepalive` once a second; `SND` blocks
      (flags, sequence, S-meter, 10-byte GPS stamp, big-endian I/Q; the first block,
      left over from the channel's previous user, dropped); `load_cfg` gives the name and
      location. Live findings (firmware 1.902, six public Kiwis): kiwiclient's
      `/<ts>/SND` is upgraded but then ignored, so the client opens the web client's
      sound-only type `/no_wf/<ts>/SND` (a channel without a waterfall when free), with
      `/<ts>/SND` as the fallback after 5 s of silence; the kiwisdr.com proxy redirects
      with `HTTP/1.0 307` to `<id>.proxy2.kiwisdr.com` (port 80), which tungstenite's
      handshake rejects, so the upgrade handshake is our own (accept key checked) and
      tungstenite only frames; owners can cap the channels of "apps" (clients that
      never loaded the web page): such a Kiwi admits DecDRM and sends `too_busy=N` a few
      seconds later. Policy: nothing that refuses (busy, password, app cap, down, an
      offline proxied Kiwi) or closes the session cleanly (time limits) is retried, nor
      a Kiwi that never streamed; a connection lost after streaming is retried with
      backoff (2 s doubling to 30 s, 10 in a row); HTTP and Kiwi redirections followed;
      no pretending to be a browser. `KiwiStream` runs the connection on its own thread
      with a 30 s FIFO; stopping shuts the socket down from the caller, so a slow Kiwi
      never holds up the engine or the GUI. Engine `InputSpec::Kiwi` (I/Q forced, the
      resampler from the reported rate, Kiwi log and status in the snapshot), CLI
      `decdrm rx --kiwi`, GUI *KiwiSDR* source (address with recent ones, frequency,
      name, password kept for the run), status strip (state, S-meter, name), *Find a
      KiwiSDR* (the public list from rx.linkfanel.net, downloaded on request; filtered
      to Kiwis that allow apps, have a free channel and receive the frequency), and a
      double-click in the *Schedule* tab. Tests: protocol and address units, the client
      against `mock::MockKiwi` (bit-exact I/Q, set-up commands, keepalive rate,
      refusals, reconnection, clean close, HTTP/1.0 and Kiwi redirections, path
      fallback, stop within 1 s), and a station's I/Q decoded end to end through the
      stand-in (205 audio frames, none concealed). Live: KCBS on 6140 kHz locked through
      Kiwis in Japan (25.8 dB SNR, every 16-QAM MSC frame correct, at a Kiwi that then
      applied its app cap) and streamed 60 s without interruption elsewhere.
      *Retuning* (2026-10-01): `KiwiStream::tune` sends `SET mod=iq … freq=` on the
      open connection (as the Kiwi's web page and kiwirecorder's scanning do), and a
      reconnection sets up the new frequency. Unread samples are discarded, and blocks
      are dropped until `RETUNE_SETTLE` (1 s) after the command. On the Mishima Kiwi the
      S-meter followed 0.3–0.5 s after it, so 0.5 s was too tight. Engine
      `Command::Tune` restarts the receiver as a new station (the selection and the
      frame counts go too). In the GUI the frequency box stays live while a Kiwi runs:
      the other source controls are locked one by one, so the row wraps as before. A
      typed value is applied on Enter and a drag on release, and a *Schedule*
      double-click retunes the running Kiwi. Tests: the retune on the open connection
      (no samples before the settling time), a reconnection keeping the new frequency,
      and end to end (the station found and decoded again on the same connection).
      Live: KCBS 6140 → CNR1 6030 kHz on one connection; CNR1 found 1.9 s after the
      retune, xHE-AAC audio from 4.3 s.
- [x] **Web stream input** (2026-10-01) — the transmitter relays an internet radio
      stream: `[service.audio.input] url = "…"`, with `stream_titles` (default on).
      *Done:* `decdrm_station::webstream`. HTTP/1.1 client of our own (SHOUTCAST's
      `ICY 200 OK`, chunked coding, redirects, reads that poll a stop flag and give up
      after a stall; rustls with the ring provider and the system's roots); M3U/M3U8/PLS
      resolve to their first entry (relative entries, dot segments), HLS refused. ICY
      metadata stripped, `StreamTitle` parsed (apostrophes, Latin-1). Format by sniffing
      (two agreeing frame headers), then `Content-Type`: MP3/MP2 (own framer, symphonia
      decoder), AAC/HE-AAC/HE-AAC v2 in ADTS (`decdrm_codecs::FdkAdtsDecoder`; PS known
      by FDK's flag, as FDK delivers mono HE-AAC as stereo), Ogg Vorbis (symphonia), Ogg
      Opus (libopus; pre-skip, output gain), FLAC native (CRC-16 framing; a synthetic
      STREAMINFO when joined mid-way) and in Ogg. Our Ogg demuxer follows Icecast's
      chained streams and takes titles from their comments (symphonia's stops at a
      chain). A worker thread decodes, mixes/resamples to the encoder and fills a FIFO,
      waiting when it is full. Sound-card output: the sound-card input's drift loop,
      shared as `ClockFollower`, with a network tuning (1.5 s backlog, 250 ms → 1000 ppm,
      20 s filter: ±0.2 s of jitter → < 200 ppm ripple, simulated); the first read lets
      the server's connection burst arrive and drops it beyond the start-up backlog
      (real time: 1.51 ± 0.02 s); re-buffering after an underrun, skipping beyond 2 s
      over the target; a response with a length (a file) is neither trimmed nor
      skipped. File output: the stream paces the station. Losses → silence and
      reconnection with backoff 1–30 s; the first connection's failure is the station's
      error. Titles are queued with their FIFO position and go on air with their audio,
      first in the text message cycle (`TextMessageEncoder::set_messages`: segment
      boundary, toggle bit inverted). Status `WebStreamStatus` (state, codec, bit rate,
      rate, channels, station name, genre, title, buffer, reconnects, underruns,
      errors), log via `Station::take_log` (printed by `decdrm tx`). Tests against
      servers on 127.0.0.1 with streams made from tones (FDK ADTS encoder, minimal MP3
      and Vorbis writers coding one MDCT line, libopus + Ogg muxer, flacenc), TLS with a
      test CA, playlists, redirects, dropped connections, errors, pacing, and a station
      loopback through the receiver; live through the virtual cable: 80 s, 0 underruns,
      titles received. Not verified: real Icecast/SHOUTCAST servers and real encoders'
      streams (no internet in development).

- [x] **EPG logos, MDI recording and MDI output** (2026-12-24; GitHub issues 14, 15, 17).
      *Logos, transmitter:* `logo` of an EPG application and of a programme
      (`station::logo`): `multimedia` elements (TS 102 818) in a service information
      object and in the programme; the image must be in a website application of the
      station; type, size and MIME type come from the file. The ensemble has the logos
      too if there is only one audio service. *Logos, receiver:* `DataServices::station`
      (the service's entry, else the ensemble's) and `picture` (the website's file, else
      an object of the EPG carousel); drawn in the service bar and above the guide
      (`panels::logo`, scaled to physical pixels). *MDI recording:* `engine::mdi_out`
      makes one MDI frame of each decoded multiplex frame. The FAC and the SDC are joined
      by the position in the super frame (`MscFrame::index`), so each frame is complete.
      With the long interleaver the streams are 4 frames older than the FAC beside them,
      which is harmless: a new transmission interleaves again. `dlfc` skips by the
      movement of the position after a gap, so a modulator stays in step. A frame with
      bit errors is kept. *MDI output:* `station::mdi_output` (AF packets, or PFT with
      one repairable fragment), paced at 400 ms without a sound card. Tests: station →
      receiver → `.af` → modulator → receiver with both interleavers, UDP with and
      without PFT, a logo through the transmitter and receiver. *Not verified:* a live
      signal with logos (no local recording of CNR-1 has its EPG), and MDI to a
      commercial modulator or Dream.
- [x] **Local SDR** (2027-01-02): the user selected layout 1 of five mockups (HF bar over
      the full width, IF display at the left, receiver panel at the right).
      *Drivers:* `decsig-radio` and `decsig-dsp` of DecSIG, as Git dependencies at a
      fixed commit, so there is one copy of the drivers. They are GPL-3.0-or-later and
      need Rust 1.95. *Engine:* `engine::radio` runs the receiver on its own thread. One
      FFT (`decsig_dsp::wide`) makes the band rows and the 48 kHz I/Q channel.
      `RadioLink` carries the rows, the controls and the band centre between the GUI and
      this thread. Tuning is `Command::Tune`, as for a KiwiSDR.
      *Filter:* the receiver has no channel filter, and a local SDR gives strong
      neighbours in the 48 kHz. A linear-phase FIR (289 taps) follows the edges of the
      signal. Its delay does not change, so the timing stays. *Search:*
      `ReceiverConfig::search_hz` limits the DC search to ±6 kHz round the dial, and the
      spectrum inversion search is off. *GUI:* `panels::radio` and `strip` (from DecSIG),
      1:1 with the physical pixels.
      *Verified:* two I/Q recordings in the simulated band at 2.048 and 64 MS/s lock as
      in a direct decode, with no bad FAC block. A test of the engine tunes from a
      frequency 20 kHz away. Tests of the mouse. An RTL-SDR Blog V4 received
      CNR-1 on 17700 kHz (mode A, 10 kHz, 18 dB SNR): 597 audio frames, none bad in 80 s.
      *Not verified:* each other receiver.
      *Empty data streams:* that station announces a slideshow and sends only zeros.
      `PacketStats::packets_empty` counts such packets apart from the CRC errors, so the
      MSC light stays green.
      *Progressive slides:* `DataEvent::SlideShowPartial` gives the body up to the first
      gap. The GUI (`partial_image.rs`) decodes a baseline JPEG with two different ends;
      the rows that agree are real. PNG files decode row by row.
- [x] **Window of V1.0** (layout 1 of five drawings) — one top row, then the HF bar, the IF
      display and the tabs at the left, and the signal card at the top of the right column.
      *Signal card* (`panels/signal_card.rs`, the style of DecSAT): lock strip, margin bar
      and the stages of the decoder. It replaces the two rows of the status strip.
      *Margin* (`margin.rs`): the SNR of the receiver against a table per modulation and
      protection level of part B. The ignored test `msc_snr_needed` in `loopback.rs`
      measures the table: AWGN, mode B, 10 kHz, long interleaving, 19 of 20 multiplex
      frames without error. 64-QAM at level 1 needs 15.4 dB; ES 201 980 table A.1 gives
      14.9 dB for an ideal receiver. *Overview:* MSC constellation, SNR per carrier,
      impulse response and SNR history. *Limit:* the table is for a steady channel, so
      lost frames also change the colour.

## Conventions

* Cite the spec in doc comments: `ES 201 980 §7.3.2`. When an algorithm is borrowed from
  Dream, name the Dream file/class it came from.
* No `unsafe` outside the `*-sys` crates and the thin FFI wrappers in `decdrm-codecs`.
* Tests: unit tests per module; integration tests decode files from `samples/` and are
  skipped (not failed) when the samples are absent; loopback tests use our transmitter.
* `samples/` (user-provided recordings) and `reference/` (Dream source, specs) are not
  committed.

## Reference material

* Dream source r1548 (`branches/dream-mjf`) — `reference/dream-mjf/` (fetched over SVN HTTP
  from `https://svn.code.sf.net/p/drm/code/branches/dream-mjf/`).
* ETSI specifications (free; store them in `reference/etsi/`):
  * [ES 201 980 V4.2.1](https://www.etsi.org/deliver/etsi_es/201900_201999/201980/04.02.01_60/es_201980v040201p.pdf) — DRM system specification
    (`reference/etsi/es_201980v040201p.pdf`, plus a `.txt` extraction for grepping)
  * TS 101 968 — DRM data applications directory
  * TS 102 979 — Journaline
  * EN 301 234 — MOT protocol; TS 101 499 — MOT SlideShow; TS 101 498 — Broadcast Website
  * TS 102 818 / TS 102 371 — EPG (XML and binary encoding)
