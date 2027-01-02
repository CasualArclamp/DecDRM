# DecDRM user guide

DecDRM receives and transmits Digital Radio Mondiale (DRM30, robustness modes A–D, 4.5–20
kHz). It has a command-line tool, `decdrm`, and a desktop program, `decdrm-gui`. This
guide covers building it, receiving from recordings and from web SDRs, reading the
displays, saving data, and running a transmitter. [DESIGN.md](DESIGN.md) describes the
internals.

- [Building](#building)
- [Receiving](#receiving)
- [Reading the displays](#reading-the-displays)
- [Services, data and logs](#services-data-and-logs)
- [Transmitting](#transmitting)
- [DAC (neural codec)](#dac-neural-codec)
- [Troubleshooting](#troubleshooting)
- [Files and folders](#files-and-folders)

## Building

You need Rust 1.95 or newer, a C/C++ compiler and CMake for the
bundled codecs (FDK-AAC, libopus, libxaac). On Windows that means the MSVC Build Tools.
On Linux you need gcc plus the ALSA development package (`libasound2-dev` on
Debian/Ubuntu, `alsa-lib-devel` on Fedora).

```bash
git clone --recursive https://github.com/CasualArclamp/DecDRM.git
cd DecDRM
cargo build --release
```

The programs are `target/release/decdrm` and `target/release/decdrm-gui` (`.exe` on
Windows). If you cloned without `--recursive`, run `git submodule update --init
--recursive` first.

## Receiving

In the GUI, the top row has the source, *Start* and *Stop*. The ⚙ menu has the input format,
the spectrum flip, *Real time*, the remote control and the theme. The sound output is in
the *AUDIO* section.

### From a recording

```bash
decdrm rx recording.flac                       # real IF or audio, any sample rate
decdrm rx iq.wav --format iq                   # I/Q, I on the left channel
decdrm rx rec.flac --out audio.wav --data-dir received --log reception.csv
decdrm-gui recording.flac                      # the same in the GUI (then press Start)
```

- **Input:** WAV or FLAC at any sample rate. Mono files are taken as a real signal;
  stereo files as real (`--channel mix`, the default; or `left`, `right`, `diff`) or
  as I/Q (`--format iq`, or `iq-swapped` when I is on the right channel). The GUI opens
  files with `IQ` in their name as I/Q; the format box next to the file name changes it.
- **Frequency:** the receiver finds the DRM signal anywhere in the spectrum. It also
  detects an inverted spectrum, as with lower-sideband reception, automatically; turn
  that off with `--no-auto-flip`, or force it with `--flip`.
- **Speed:** a file is decoded as fast as possible (about 100× real time).
  `--realtime` paces it to real time, and `--play` plays the audio, which implies real
  time. *Real time* in the GUI's ⚙ menu does the same.

### From a KiwiSDR, directly

DecDRM connects to a KiwiSDR itself: it tunes the Kiwi to the DRM frequency in IQ mode
(±5 kHz around it) and decodes the Kiwi's I/Q. No browser or virtual cable is needed.

```bash
decdrm rx --kiwi kiwisdr.example.org --freq 6140 --play
decdrm rx --kiwi "http://kiwi.example:8073/?f=6140iqz10" --duration 600 --out kcbs.wav
```

- **GUI:** choose *KiwiSDR*, enter the Kiwi's address and the frequency in kHz, and
  press *Start*. The address can be `host`, `host:port` (port 8073 if left out) or a
  URL copied from the browser, whose `f=` also sets the frequency; the arrow next to it
  lists the Kiwis used before. The signal card shows the connection, the Kiwi's
  S-meter and its name (location, firmware and more on hover); the log shows the
  connection's events.
- **Changing the frequency while connected:** the frequency box stays live while the
  Kiwi runs. Type a new frequency and press Enter, or drag the box and let go, and
  DecDRM retunes the Kiwi on the same connection: the receiver starts afresh on the new
  station after about a second (samples from before the retune are dropped).
  Double-clicking a broadcast in the *Schedule* tab retunes the running Kiwi the same
  way.
- **Diversity reception (two KiwiSDRs):** enter a second Kiwi in the *2nd KiwiSDR*
  field (or right-click one in *Find…* → *Use it as the 2nd KiwiSDR*), and DecDRM
  receives the station through both and combines them before decoding. Two Kiwis far
  apart (a hundred kilometres is plenty) fade independently, so when one fades the
  other usually does not: far fewer audio dropouts on weak, fading stations. Each Kiwi
  is weighted by its signal-to-noise ratio, so a poor one does no harm; a frame only
  one Kiwi got is decoded from it alone. The Kiwis' different network delays do not
  matter: frames are matched by their content. The signal card shows both Kiwis and
  *Diversity* (the share of frames combined; counts, SNRs, weights and which Kiwi is
  ahead on hover), and the MSC constellation shows the combined cells. Command line:
  `decdrm rx --kiwi A --kiwi2 B --freq KHZ`. Retuning tunes both.

  The **Diversity** tab (among the plots, while two Kiwis are combined) shows how the
  two signals are mixed. Every MSC cell arrives through both Kiwis; each copy is
  weighted by its SNR in that Kiwi (|H|²/σ²) and the two are added (maximum-ratio
  combining), so the SNRs add up. The tab has:
  - a bar with each Kiwi's share of the weight in the last combined frame, each Kiwi's
    SNR, the combined SNR and its gain over the better Kiwi;
  - the frame counts (combined, from one Kiwi alone, lost, late) and how far apart the
    Kiwis' signals arrive;
  - **per carrier**, each Kiwi's SNR and their sum, and each Kiwi's share of the
    weight: the fades of a Kiwi sit on different carriers than the other's, and there
    the other one carries the cell;
  - **frame by frame** over the last two minutes, the SNRs and the share of the weight,
    with marks for frames decoded from one Kiwi alone or lost;
  - the MSC constellations of both Kiwis and of the combination.

  On the simulated DRM channels (`cargo test --release -p decdrm-core --test diversity
  -- --ignored --nocapture`, frames decoded of 150): AWGN at 8 dB 124 against 0 for
  either Kiwi alone; channel 4 (CCIR poor) at 10 dB 97 against 6 and 1; channel 3 (US
  Consortium) at 12 dB 137 against 26 and 28. On air (CNR1 on 6030 kHz through Kiwis
  in Mishima and Osaka) 140 of 145 multiplex frames decoded, no audio concealed.
- **Finding a Kiwi:** *Find…* lists the public KiwiSDRs (from kiwisdr.com/public, as
  published by rx.linkfanel.net; downloaded only when you press *Update list*). By
  default it shows the Kiwis whose owners allow apps, that have a free channel and that
  receive the frequency; search by place, name or antenna. Click a Kiwi to use it,
  double-click to use it and start.
- **From the schedule:** in the *Schedule* tab, double-click a broadcast (or right-click
  it) to receive it on the KiwiSDR. Without a Kiwi chosen yet, the list opens first.
- **Courtesy and limits.** A Kiwi has only a few channels (often 4–8), shared by
  everyone:
  - DecDRM appears as "DecDRM" in the Kiwi's list of users (change the name in the ⚙
    menu). It takes a channel without a waterfall when one is free, leaving those to
    the Kiwi's web page.
  - It does not try again when a Kiwi refuses it: all channels busy, a password needed
    (enter it in the ⚙ menu; it is not saved), or the owner's limit for apps other than
    the Kiwi's web page. Many owners allow none or one; such a Kiwi lets DecDRM in and
    drops it after a few seconds, and DecDRM says why. The *Find…* list shows how many
    channels each owner gives apps.
  - It does not reconnect when the Kiwi ends the session (time limits). A connection
    lost on the way is retried, with growing pauses.
- **Bandwidth:** a Kiwi's I/Q runs at about 12 kHz, enough for DRM channels up to
  10 kHz. 18 and 20 kHz channels need a wider receiver.

### From a local SDR

DecDRM receives from an SDR on your computer, or from an SDR server on the network. It
tunes the receiver and decodes its I/Q. A virtual audio cable is not necessary.

![The Local SDR source: the HF bar, the IF display with the DRM signal, the signal card and the receiver panel](images/local-sdr.png)

*A DRM recording in the simulated test band of 2.048 MS/s.*

| Receiver | `--radio` | Tested |
|---|---|---|
| RTL-SDR | `rtlsdr` | Blog V4: live audio from CNR-1 |
| RX-888 | `rx888` | no |
| Airspy HF+ | `airspyhf` | no |
| Airspy R2, Mini | `airspy` | no |
| HackRF | `hackrf` | no |
| SDRplay (needs the SDRplay API) | `sdrplay` | no |
| `rtl_tcp` server | `rtltcp` | no |
| SDR++ server | `sdrpp` | no |

The drivers are those of [DecSIG](https://github.com/CasualArclamp/DecSIG).

**To receive in the GUI:**

1. Close each other program that uses the receiver.
2. Select *Local SDR* in the source list of the top row.
3. Set the frequency with the large digits. Turn the wheel on a digit to change it.
4. Select the receiver in the *RADIO* panel. A connected receiver is green.
5. For an RX-888, select its firmware file (`.img`). For a server, enter its address.
6. Select *Start*.
7. Set the gain in the *RADIO* panel. DecDRM saves the value for each receiver.

**The HF bar** shows all of the band that the receiver gives. An RTL-SDR at 2.048 MS/s
shows approximately 2 MHz. An RX-888 at 64 MS/s shows all of HF. The green box is the
48 kHz channel of the decoder.

| Mouse in the HF bar | Result |
|---|---|
| Click | Tunes to the frequency |
| Drag with the left button | Tunes when you release the button |
| Wheel | Zooms |
| Drag with the right button | Moves the band; the dial stays while it is in the band |

**The IF display** shows the 48 kHz channel. The green lines show the edges of the DRM
signal. The dashed orange line is its DC carrier, and the dashed white line is the dial.
Click to tune to a frequency, in steps of 1 kHz. Turn the wheel to zoom.

- **Tuning:** the dial is the DRM frequency, as in the schedules. The decoder looks for
  the DC carrier in the 6 kHz on each side of the dial.
- **Filter:** when DecDRM knows the bandwidth of the signal, it removes the stations
  beside it.
- **Schedule tab:** double-click a broadcast to receive it on the local SDR.
- **Up-converter:** enter its frequency in MHz in the *RADIO* panel, and select
  *Start again*. Keep the DRM frequency on the dial.
- **Windows:** an RTL-SDR, an Airspy or a HackRF needs the WinUSB driver. Install it
  with [Zadig](https://zadig.akeo.ie).
- **Linux:** your user needs the permission to open the USB device (a udev rule).

**On the command line:**

```bash
decdrm rx --radio rtlsdr --freq 6140 --play
decdrm rx --radio rtlsdr --freq 6140 --radio-set gain=30 --play
decdrm rx --radio airspyhf --freq 13835 --duration 600 --out station.wav
decdrm rx --radio rtltcp --radio-address 192.168.1.20:1234 --freq 6140 --play
```

`decdrm` prints the controls of the receiver and their values at the start. Use
`--radio-set KEY=VALUE` to change one. `--radio-rate` sets the sample rate in MS/s, and
`--converter` sets the frequency of an up-converter in MHz.

`--radio test` is a simulated band. With `--radio-file`, it sends an I/Q recording at
3826 kHz. Use it to try the displays without a receiver.

### From a web SDR through a virtual audio cable

For other web SDRs, or a KiwiSDR whose owner admits only its web page, take the SDR's
audio from a *virtual audio cable*: the browser plays the SDR's audio into the cable, and
DecDRM records the other end.

1. **Install a virtual cable.**
   - **Windows:** for example VB-Audio Virtual Cable. Its playback end is called "CABLE
     Input" and its recording end "CABLE Output".
   - **Linux (PipeWire or PulseAudio):**
     `pactl load-module module-null-sink sink_name=drm`. Then pick "Monitor of drm" as
     DecDRM's input in `pavucontrol` (*Recording* tab) while DecDRM runs; DecDRM uses
     ALSA's `default` device.
2. **Send the browser's audio to the cable.**
   - **Windows:** *Settings → System → Sound → Volume mixer*.
   - **Linux:** `pavucontrol`, *Playback* tab.
3. **Tune the SDR to the DRM station.**
   - Use **IQ mode**, centred on the station, with the passband covering the whole
     signal (usually 10 kHz). A KiwiSDR's audio runs at 12 kHz, so only its IQ mode
     carries a full 10 kHz DRM signal.
   - On an SDR with wider audio, USB or AM with a passband covering the signal also
     works. The signal may sit anywhere in the audio band.
   - Leave the SDR's noise reduction and audio filters off.
4. **Start DecDRM on the cable:**

   ```bash
   decdrm devices                                   # list the sound cards
   decdrm rx --device "CABLE Output" --format iq --play --volume 70
   ```

   In the GUI, choose *Sound card*, pick the cable, set the format (*I/Q* for IQ mode),
   and press *Start*.
5. **Adjust the level** with the SDR's volume so that the *Level* meter sits well below
   full scale (−30 … −10 dBFS). Clipping ruins the OFDM signal, and very low levels
   waste the sound card's resolution.

The receiver corrects the SDR's sample-rate error, up to about ±1250 ppm. It also
survives the gaps and jumps of a network stream: a timing jump is resynchronised in
about a second. Playback is clock-drift compensated, so it neither underruns nor
drifts out of sync over hours.

### From MDI or RSCI: a multiplex decoded elsewhere

DRM's distribution interfaces carry the multiplex itself over IP: **MDI** (ETSI TS
102 820) from a content server to a transmitter, **RSCI** (TS 102 349) from a
receiver, with its status, to a monitoring station. Both travel in DCP packets (TS
102 821), optionally split into fragments and protected by Reed–Solomon. DecDRM
decodes them directly: no radio part, the services are decoded straight away.

- **Over the network:** in the GUI choose *MDI/RSCI* and enter where the packets come
  to, in Dream's syntax:
  - `8000`, a UDP port;
  - `239.1.2.3:8000`, a multicast group (or, with a unicast address, a local
    interface to listen on);
  - `192.168.1.5:239.1.2.3:8000`, the group joined on the interface with that address;
  - `10.0.0.9:192.168.1.5:239.1.2.3:8000`, as before, from that sender only (fields
    may be left empty: `10.0.0.9::239.1.2.3:8000`).
- **Recordings:** *Open…* takes them like a signal recording. Supported formats:
  - Dream's `.rsA` … `.rsZ` and `.ff` files (DCP file framing);
  - raw AF packets or PFT fragments;
  - pcap and pcapng captures from Wireshark or tcpdump; in the *MDI/RSCI* field,
    `capture.pcap#8000` picks the packets to one port.

  *Real time* paces a recording at one frame per 400 ms.
- **PFT** fragments are put back together. With Reed–Solomon protection, packets with
  lost fragments are rebuilt (the hover text of the status counts them).
- **What shows:** with plain MDI, the services, audio, text and data. With RSCI, also
  the receiver's status: in the signal card the MER and WMER, Doppler, delay, signal
  strength (dBµV), frequency and the receiver's name, with its profile, GPS fix and
  link counters on hover. Its spectrum shows on the spectrum and waterfall plots (the
  axis is relative to the DRM signal), its impulse response on the impulse response
  plot. There are no constellations: MDI carries the decoded bits.

### Record the multiplex as MDI

*Record MDI…* saves the received multiplex to a small `.af` file. The file contains all
services with their audio, text and data, as decoded. Eighty seconds of a 20 kHz signal
take 0.45 MB; the WAV file of the same signal takes 7.7 MB.

- To play the file, open it as a recording.
- To transmit it again, give it to the modulator: `[mdi] input = "recording.af"` (see
  [Modulator](#modulator-mdi-from-a-content-server)).
- On the command line, use `decdrm rx … --record-mdi FILE.af`. `decdrm rx FILE.af` plays
  the file.
- The extension `.rsA` selects the file framing of Dream, and `.pcap` a network capture.
- The recording has the services as received. Frames with errors stay in the file.
- The recording starts when the service information and the interleaver are complete: 1
  to 3 seconds after the receiver locks.
- **Controlling an RSCI receiver:** enter its RCI address in *RCI to* (a port, or
  `host:port`). The frequency box then retunes it, and choosing a service selects it
  there too (RCI commands `cfre` and `cser`).

### Remote control (RCI)

The ⚙ menu in the top row sets a UDP port on which DecDRM accepts RCI
commands (TS 102 349, as Dream sends them):
- `cfre` retunes a KiwiSDR or a local SDR (or an RSCI receiver, by RCI);
- `cser` selects a service;
- other commands are logged as not supported.

The log shows what arrived. The setting takes effect
at the next *Start*.

### Station schedule: what is on the air

To know what to tune the SDR to, DecDRM lists the DRM broadcasts scheduled right now,
like Dream's *Stations* dialog. It reads two kinds of schedule:
- **EiBi** (eibispace.de): every shortwave broadcast, one file per season —
  `sked-a26.csv` from the last Sunday of March, `sked-b26.csv` from the last Sunday of
  October. DecDRM shows the DRM ones, which EiBi marks with DIGITAL after the station
  name (*BBC DIGITAL*, *KCBS DIGITAL*), or every broadcast on request. EiBi's codes are
  spelled out: languages, target areas, countries and transmitter sites. Its day codes
  count too (*1st Sa* is the first Saturday of the month, *15 Sep* that day only), and
  entries EiBi marks winter-only, summer-only or inactive are on the air only when that
  applies; the note says so (*winter only*, *inactive*, *last logged 2026-02*).
- **Dream (DRMDX)**: the DRM-only `DRMSchedule.ini` that Dream's *Stations* dialog
  downloads.

Nothing is downloaded until you ask for it:

```bash
decdrm schedule --update                 # download EiBi's current file, then list what is on
decdrm schedule                          # DRM broadcasts on the air now (or within 15 min)
decdrm schedule --all                    # the whole DRM schedule, on-air entries marked *
decdrm schedule --freq 6140              # what is scheduled within ±5 kHz of 6140 kHz
decdrm schedule --at 2026-10-03T18:00Z   # at another time (UTC)
decdrm schedule --source dream --update  # Dream's DRMDX list instead
decdrm schedule --sources                # the sources, their URLs and local files
```

`--all-broadcasts` adds EiBi's analogue broadcasts, `--filter TEXT` keeps entries whose
station, language, target, country or site contains the text, and `--dir DIR` uses
another folder.

In the GUI, the **Schedule** tab next to *History* shows the same:
- the UTC clock, the source, *On air now* or *All*, and a filter;
- *Update schedule*, which downloads in the background;
- a coloured dot per entry: green on the air, orange ending within 10 minutes, yellow
  starting within 15 minutes, grey off.

The frequency you receive is highlighted. It comes from the *Frequency* box, or from a
recording's file name: KiwiSDR names recordings like
`…_2026-09-30T12_46_51Z_6140.00_iq.wav`, HDSDR and SDR# like `…_6140kHz_…`. The line
above the table names the station on the air at the recording's time, and the log names
it when you press *Start*. Clicking a row copies its frequency to the clipboard (to
paste into the SDR) and highlights it.

The files live in the `schedule` folder next to the GUI settings (*Folder* opens it).
Downloads use `curl`, which comes with Windows 10/11, or `wget`; if neither works,
download the file in a browser and save it there under the name shown. A file for an
earlier season stays in use, with a warning, until you update. More sources go into
`sources.toml` in that folder:

```toml
[[source]]
name = "mylist"                                # decdrm schedule --source mylist
title = "My DRM list"
format = "eibi"                                # or "dream"
url = "https://example.org/drm-{season}.csv"   # {season} becomes a26, b26, …
```

A `[[source]]` named `eibi` or `dream` changes that built-in source, for example its URL.

## Reading the displays

### The signal card

*DECODER SIGNAL* is at the top of the right column. It shows the signal from the input to
the audio.

- **Lock strip:** the robustness mode, the frequency and the bandwidth. Its colour and its
  word show the state: *SEARCHING*, *TRACKING* (the first FAC is decoded) or *LOCKED*.
- **Coding:** the modulation of the MSC and its protection. *EEP 1* is equal protection at
  level 1. *UEP 0+1* has a better protected part at level 0.
- **Margin:** the SNR of the signal above the SNR that the coding needs.
- **Bar:** the full bar is 30 dB. Its length is the SNR, and the white mark is the SNR that
  the coding needs.

| Colour of the margin | Meaning |
|---|---|
| Green | 3 dB or more |
| Amber | less than 3 dB, or some frames are lost |
| Red | less than 0 dB, or all frames are lost |

The needed SNR is for a steady channel. A signal with strong fading needs several dB more.
The values are measurements with the receiver of DecDRM, at 95 % good multiplex frames:

| Modulation | Level 0 | Level 1 | Level 2 | Level 3 |
|---|---|---|---|---|
| 16-QAM | 9.2 dB | 11.6 dB | – | – |
| 64-QAM | 13.9 dB | 15.4 dB | 17.4 dB | 18.9 dB |
| 64-QAM HMsym | 14.7 dB | 16.0 dB | 18.2 dB | 19.2 dB |
| 64-QAM HMmix | 14.8 dB | 15.5 dB | 18.2 dB | 18.9 dB |

Each stage of the decoder has a light: green is good, yellow is partly good, red is bad.
Put the mouse on a row to see its help.

| Stage | Green light | Figures |
|---|---|---|
| Signal | the input is not silent and not too strong (above −10 dBFS RMS the peaks start to clip) | the level, and the frequency of the DC carrier |
| Sync | the symbol timing and the frame synchronisation are found | Doppler (fading rate), delay (delay spread) and SRO |
| FAC | the blocks of the last 1.3 s passed their CRC | good and failed blocks |
| SDC | the blocks of the last 2.5 s passed their CRC | the same, and the modulation |
| MSC | the multiplex frames passed their checks | the same, and the interleaving |
| MER | as the MSC | the modulation error ratio, plain and weighted by the channel quality |
| Audio | the audio frames passed their CRC | good and failed frames |

SRO is the sample-rate offset that the receiver corrects, in Hz at 48 kHz. 1 Hz is
approximately 21 ppm.

### The plot tabs

GUI plot tabs (while receiving they update up to 60 times a second: the channel plots
with every OFDM symbol, 37.5–60 a second by mode, the spectrum with every FFT, ~23 a
second):

| Tab | Shows |
|---|---|
| Overview | the MSC constellation, the SNR per carrier, the impulse response and the SNR of the last minutes. The dashed orange line is the SNR that the coding needs. Without a local SDR, the input spectrum is above them |
| Spectrum, Waterfall | the input spectrum, and its history: a row per FFT, the last 600 (~26 s), so it scrolls as fast as the spectrum updates (the waterfall fits the DRM signal once one is found; *Fit to the DRM signal* below it switches back to the whole band) |
| Constellations | FAC, SDC and MSC cells against the ideal points: the latest frame's worth (a super frame's for the SDC), moving symbol by symbol |
| Audio | spectrum of the decoded audio |
| Channel | the channel's magnitude and group delay per carrier |
| Fading | the channel's gain per carrier, a row per OFDM symbol, the last 600 (16 s in mode B): frequency-selective fades as dark notches, 1/delay apart for two paths of different delay, moving when their Doppler shifts differ |
| Impulse response | power-delay profile, with the guard interval and delay spread |
| Delay–Doppler | the propagation paths of the last 6 s, made anew with every new symbol: each spot is a path at its delay (from the receiver's timing) and Doppler shift (from the frequency the receiver tracks); spread along the Doppler axis is how fast that path fades. Separate ionospheric modes show as separate spots; the lines mark the guard interval |
| SNR per carrier | where in the band the noise or interference sits |
| History | SNR/MER/WMER, Doppler, delay, SRO over the last five minutes of signal, and FAC/SDC/MSC/audio error rates per 10 s |
| Schedule | the DRM broadcasts on the air now, from EiBi's or Dream's schedule (see [Station schedule](#station-schedule-what-is-on-the-air)) |

The side panel shows the broadcast clock (with the station's local time when it sends
one), alternative frequencies, the services, the text message, audio details and the
data services. *Log* at the top shows the receiver's log.

Each service has a bar with its Short Id, as in Dream. Each bar shows:
- the label and the bit rate of its audio stream (for a data service, of its data
  streams);
- tags for:
  - the codec (HE-AAC, HE-AAC v2, AAC, xHE-AAC, Opus, DAC), SBR, PS / Stereo /
    Mono, and the core/output rate;
  - MPEG Surround with the channel set-up the station signals (5.1, 7.1, "other mode"
    given in the surround data, or a reserved code). DecDRM plays the mono or stereo
    core, never surround;
  - EEP, or UEP with part A's share;
  - text messages;
  - attached data applications with their stream's bit rate;
  - conditional access, or a missing decoder;
- language, programme type and country.

Click a bar to decode that service; hover for the details (service ID, streams, packet
ids).

Labels, text messages and data in other scripts use the system's fonts; DecDRM loads
each one the first time such text appears, and the log names it:
- Korean, Chinese and Japanese;
- Arabic and Hebrew;
- Indic scripts, Thai and Ethiopic.

On Windows the fonts that ship with the system cover all of these. On Linux, install
e.g. Noto Sans CJK and Noto Sans for these scripts; DecDRM asks fontconfig for them.
Right-to-left text (Arabic, Hebrew) shows its letters, but in stored order and without
Arabic letter joining: the GUI toolkit (egui) has no bidirectional text support.

The *Audio* section under the text message shows the decoder and playback figures
and the **volume** slider. The slider acts at once, even on audio already queued, and
leaves recordings and the audio spectrum unchanged. It uses a squared law, so 50 % is
about −12 dB; in the CLI, use `--volume PERCENT` with `--play`.

**Recording the audio.** *Record…* under the volume slider saves what you hear until
*Stop recording*:
- a WAV file, or FLAC (smaller, also lossless) if you pick that type or a `.flac` name;
- the audio as decoded: the station's sample rate and channels (48 kHz mono for a
  typical HE-AAC service), 16-bit, whatever the volume;
- the dialog offers the service's name with the date and time (UTC), in the folder
  you used last.

While it records, the time and the file show beside the button; afterwards *Saved … in
…*, and *Show* opens the folder. A recording also ends with the input, with *Stop* and
when you quit. If the audio format changes (another service, a reconfigured station),
it carries on in a new file, `name-2.wav`, as a WAV file has one format. Signal losses
are not filled with silence. The file is completed every 5 seconds, so a crash or a
power cut loses at most the last few seconds.

Timed recordings from the command line: `decdrm-gui --start --record show.wav
--exit-after 3600` (with the saved source, e.g. a KiwiSDR), or the CLI's `decdrm rx …
--out audio.wav --duration 3600`.

**RF monitor.** The *RF monitor* button beside *Record…* lets you hear the radio signal
itself: while it is on (amber, and *Output* reads *RF monitor*), the sound card plays
the receiver's input as it comes in instead of the decoded audio.
- I/Q plays with I on the left and Q on the right; a mono signal on both sides.
- In diversity reception it plays the first KiwiSDR.
- The DRM signal sounds like a steady hiss; fading, interference and a neighbouring
  station are easy to hear.
- Decoding goes on underneath, and a recording keeps the decoded audio.
- It needs *Audio* on, and does nothing for MDI/RSCI input, which carries no radio
  signal.

Click again for the decoded audio; the audio already queued (about half a second)
plays out first. `decdrm-gui --start --monitor` starts with it on.

**Smooth SBR.** Some stations' encoders switch the SBR band — the treble above the core
coder's bandwidth, e.g. above 6 kHz on CNR-1's 13835 kHz — on and off from one frame to
the next, which sounds glitchy even though every frame arrives intact (every decoder
reproduces it). *Smooth SBR*, beside *RF monitor*, lets that band's level change by at
most 3 dB per 16 ms: the switching goes, the treble stays, about 10 dB quieter.
- It is remembered per station (by the DRM service ID) and switched on again whenever
  that station is decoded.
- Only for audio with SBR (HE-AAC, xHE-AAC with SBR); otherwise the button is greyed out.
- It adds about 0.1 s of delay; switching it on or off skips or repeats that much once.
- Recordings get what you hear. In the CLI: `decdrm rx … --smooth-sbr`.

## Services, data and logs

### Services and audio

A multiplex carries up to four services. The first audio service is decoded unless you
choose another: click it in the GUI, or use `--service N` in the CLI (N = the Short Id,
0–3).

Supported audio:

| Codec | Notes |
|---|---|
| AAC, HE-AAC, HE-AAC v2 (parametric stereo), xHE-AAC | FDK-AAC |
| Opus | Dream's extension, all three signalling variants |
| DAC | DecDRM's own extension, see below |

Old CELP/HVXC streams are reported as unsupported. Text messages appear under the
services; lost audio frames are concealed.

**EVS from Korean Central Broadcasting (6140 kHz).** KCBS signals its service as data
(application 0x000), which is why Dream shows it as a data service, but it sends 3GPP
EVS speech audio (13.2 kbit/s, 14 kHz audio bandwidth). DecDRM recognises it within
a second and shows it as an **EVS 13.2** audio service, marked "no decoder" and
"likely encrypted":
- DecDRM has no EVS decoder. The only one available, the 3GPP reference code, is
  copyrighted, and EVS is a patent-licensed codec.
- The station's frames depart from EVS in a way that points to selective encryption:
  a standard decoder's error checks fire on many of them, and the speech comes out
  garbled.

Its data groups are saved like any unknown data (`--data-dir`).

### Data services

| Application | GUI | Saved with `--data-dir DIR` (GUI: *Data info → Folder…*) |
|---|---|---|
| MOT Slideshow | *Slideshow* tab | `DIR/slides/` |
| Broadcast Website | *Website* tab; *Open in browser* opens the HTML start page | `DIR/website/service<N>/` |
| Journaline | *Journaline* tab (news pages, links) | — |
| EPG (programme guide) | *EPG* tab (the programmes per service, the one on air highlighted, with its logo) | `DIR/epg/*.xml` (TS 102 818 XML) |
| TPEG | counted in *Data info* | `DIR/raw/service<N>_tpeg.bin` |
| Other applications | counted in *Data info* | `DIR/raw/service<N>_app<XXX>.bin` |

**Slides that are on their way.** The *Slideshow* tab draws a slide from the top down
while it arrives. The line above the picture gives the file name and the received size.

* A bright green part of the bar is in the picture.
* A dark green part is here, but a part before it is missing. The picture stops at the
  first missing part, until the station sends the slide again.
* *Repeat* shows that the station sends a slide that you have. The complete picture
  then stays on the screen.

Some JPEG files start with several kilobytes of other data. Their picture starts late.
Select *Last slide* to see the last complete slide while the next one arrives. Use ◀ to
see an older slide.

- **Station logos** come from the EPG. The EPG names the image, and the broadcast website
  of the station carries the file. DecDRM shows the logo in the service bar and above the
  programme guide when both are complete. This can take some minutes at a low bit rate.
- **Raw captures** hold the data fields of the MSC data groups received with a valid
  CRC, one after the other; for TPEG that is the stream of TPEG transport frames.
- **Synchronous stream mode** services go to `DIR/raw/service<N>_stream_app<XXX>.bin`.
- Each run starts its capture files afresh.

Without a data folder the GUI still writes Broadcast Website files, because a browser
needs files. They go below `websites/<service id>/` next to its settings file (see
[Files and folders](#files-and-folders)).

### Clock and alternative frequencies

The broadcast time comes from the SDC and is shown as UTC and, when signalled, the
station's local time. It updates once a minute.

Alternative frequencies are listed one per line:
- this multiplex on other frequencies;
- the services on DRM, AM, FM or DAB, with their ids;
- their schedules and regions.

A list whose schedule applies at the broadcast time is marked *active*.

### Reception logs

`decdrm rx … --log reception.csv` writes one row per second of signal (`--log-interval`
sets the spacing). The columns are:

`utc, signal_s, state, mode, bandwidth_khz, dc_hz, sro_hz, snr_db, mer_db, wmer_db,
fac_mer_db, doppler_hz, delay_ms, input_dbfs, fac_ok, fac_bad, sdc_ok, sdc_bad,
msc_frames, msc_ok, msc_bad, audio_ok, audio_concealed, service_id, label, codec`

The counters are cumulative. A `.jsonl` file name gives JSON Lines instead: the same
rows as `"type": "metrics"` objects, plus events such as text messages, data objects and
log lines.

## Transmitting

> **Keep DRM signals off the air unless you hold a licence.** Feed the signal into a
> virtual cable, a dummy load, a receiver's IF input or your own SDR loopback.

A *station file* (TOML) describes the whole transmission:
- the channel;
- where the signal goes;
- the clock;
- up to four services with their audio and data;
- alternative frequencies.

[`crates/decdrm-station/examples/station.toml`](../crates/decdrm-station/examples/station.toml)
is a complete, commented example. Copy it and edit it.

```bash
decdrm tx station.toml --check                      # validate, show the multiplex, exit
decdrm tx station.toml --duration 60 --output drm.wav
decdrm tx station.toml                              # the configured outputs, e.g. a sound card
```

`--check` reports every problem at once, with its location. It then prints the
multiplex: streams, bit rates, codec settings and what goes where.

### The station file in brief

- **`[channel]`:**
  - `mode` (A–D) and `occupancy` (0–5 = 4.5, 5, 9, 10, 18, 20 kHz);
  - `msc_mode` (16-QAM, 64-QAM, HMsym, HMmix) and `sdc_mode`;
  - `interleaving` (short/long) and the protection levels: `protection_b` for every
    stream, and `protection_a` for streams with `part = "A"` (unequal error
    protection; it must be more robust, i.e. lower, than `protection_b`).
- **`[output]`:**
  - `file` (WAV/FLAC) and/or `device` (sound card);
  - `format`: `real` IF with the DC carrier at `if_hz`, or `iq`. By default a real
    signal is centred at 12 kHz: the DC carrier sits at 12 kHz for 9/10 kHz, at about
    9.7 kHz for 4.5/5 kHz (their carriers all lie above it) and at about 7 kHz for
    18/20 kHz. Set `if_hz` to place it elsewhere, e.g. lower for a transmitter with
    a narrow audio input;
  - `level_dbfs` (RMS level; OFDM peaks are about 10 dB higher) and `band_limit`.
- **`[time]`:** sends the SDC clock from the system time or a fixed `start`, with an
  optional local time offset.
- **`[[service]]`:** `label`, 24-bit `id`, FAC language and programme type, and
  optional ISO language and country. Each service is either:
  - an **audio service** with `[service.audio]`:
    - `codec` = `aac`, `he-aac`, `he-aac-v2`, `xhe-aac`, `opus` or `dac`;
    - `core_rate`, `stereo` (with `dac`: joint stereo);
    - `dac` only: `bandwidth_kbps`, and with `stereo` `side_bandwidth_kbps` (see
      [DAC](#dac-neural-codec));
    - `share`, the service's part of the audio capacity when there are several audio
      services: a weight, so 70 and 30 split it 70/30 (default 1, equal parts);
    - `text = [...]`, text messages sent in turn;
    - `[service.audio.input]`, exactly one of `file` (any WAV/FLAC, `loop`), `device`
      (a sound card), `url` (an internet radio stream, see
      [below](#relaying-an-internet-radio-stream)) or `tone_hz` (a test tone);
  - a **data service** with `[service.data]`.
- **Data applications** go in `[service.data]` or `[[service.app]]`, which rides along
  with an audio service:

  | `type` | Content |
  |---|---|
  | `slideshow` | a folder of JPEG/PNG images |
  | `website` | a directory tree with a start page |
  | `journaline` | a TOML/JSON page file, or RSS/Atom `feeds` (see [below](#news-from-rss-feeds-journaline)) |
  | `epg` | inline `[[…programme]]` entries and/or a file; the guide describes the station's audio service; station and programme logos (see [below](#station-logos-in-the-epg)) |
  | `tpeg` | a file, sent as TPEG |
  | `raw` | a file, sent as application `app_id` |

  Each application requests a `bitrate`, rounded up to whole packets. Applications can
  share one packet stream (`stream = "name"`); `part = "A"` and `hierarchical = true`
  place streams in the better-protected part or the hierarchical layer.
- **Journaline pages can change on the air.** While the station transmits, DecDRM
  checks the page file every second. It loads a change once the file has stayed the
  same for a second, so an edit goes out one to two seconds after you save it:
  - new and changed pages go out first, with the next revision index, so receivers
    show them at once;
  - pages you delete stop;
  - a page file with a mistake (a syntax error, a link to a missing page) changes
    nothing on the air: the log says what is wrong, and the next save is tried.

  The other settings (bit rates, services, the slideshow folder…) take effect at the
  next start.
- **The audio streams** get whatever capacity the data leaves, and the encoders' bit
  rates follow from that. Several audio services split it by their `share`. In the
  *Station* form each audio service has an *Audio share* slider in percent, with the
  stream's bit rate from the last check beside it. Moving one keeps the other audio
  services' proportions among themselves.
- **`[afs]`:** alternative frequencies:
  - `[[afs.multiplex]]`: this multiplex elsewhere, in `khz`;
  - `[[afs.other]]`: a service on `drm`, `am`, `fm` (`mhz`) or `dab` (`channels`);
  - `[[afs.schedule]]` and `[[afs.region]]`, which the lists refer to.

### Station logos in the EPG

The EPG carries only the name of a logo. A `website` application of the same service
carries the image file. Put the two applications in one packet stream:

```toml
[[service.app]]
type = "epg"
bitrate = 1000
stream = "data"
logo = ["logo-128x128.png", "logo-320x240.png"]   # files in the site folder

[[service.app.programme]]
title = "Morning Show"
start = "2026-12-24T06:00:00Z"
duration_min = 180
logo = "morning.png"                              # optional: a logo of the programme

[[service.app]]
type = "website"
path = "site"                                     # has index.html and the logo files
bitrate = 2000
stream = "data"
```

- `logo` is a file name, a table, or a list of them. A table sets `url`, `type`, `mime`,
  `width` and `height`: `{ url = "logo.png", type = "colour-square" }`.
- DecDRM reads the size, the type and the MIME type from the image if you omit them. The
  image must be a PNG or JPEG file.
- *Validate* and `--check` report an error if no website application carries the file.
- An `https://` address is also possible. Only receivers with an Internet connection
  can show that logo.
- Use small files. An image of 10 kB takes 40 seconds at 2000 bit/s.
- In the *Station* form, the EPG application has a *Station logos* field.

### Test signals: the channel simulator

`[simulate]` passes the signal through a DRM channel model before the outputs:
- channel models 1–6 of ES 201 980 annex B (multipath with Rayleigh fading);
- white noise at a given SNR;
- a frequency offset;
- a receiver clock error.

Use it to test receivers, DecDRM or others, against a known channel:

```bash
decdrm tx station.toml --duration 60 --output ch3_18dB.wav --channel-model 3 --snr 18
decdrm rx ch3_18dB.wav                  # the SNR shown should be close to 18 dB
```

The SNR is measured in the nominal channel bandwidth (10 kHz for a 10 kHz signal), as
the receiver reports it. Roughly, 64-QAM needs 15 dB on channel 1 and 22–25 dB on the
fading channels 3–5; 16-QAM needs about 6 dB less.

### The GUI's Transmitter tab

The GUI's *Transmitter* page edits the station file:
- *New*, *Open…*, *Save*, *Save as…*;
- *Validate* marks problems at their line;
- starts and stops the transmission, optionally with *Stop after* a duration;
- shows the multiplex, per-service bit rates, levels and the transmitted spectrum;
- shows each Journaline application's pages and updates, with *Update* to load the
  page file or fetch the feeds at once (both happen by themselves anyway, see above);
- the *Station* view is a form for the file (the *TOML* view shows the text). *Part A*
  on an audio service or data application moves that stream into the more strongly
  protected part (*Protection, part A*), outlined in the multiplex bar. The part A row
  is greyed out while no stream uses it.

### Modulator: MDI from a content server

With an `[mdi]` section the station transmits the multiplex a content server sends
(MDI, ETSI TS 102 820), instead of its own services. Content servers include Dream
`--mdiout`, commercial ones, or a recording:

```toml
[mdi]
input = "8000"            # a UDP port, group:port, interface:group:port, or a recording
# buffer_frames = 3       # with a sound card: frames held against network jitter

[output]
device = "CABLE-A Input"  # or file = "modulated.wav"
```

How it works:
- The channel comes from the MDI: the robustness mode, bandwidth, modulations,
  interleaving and protection. The `[channel]`, services, `[time]` and `[afs]`
  sections are not used.
- The transmission starts with the first frame of a super frame.
- Each frame's FAC goes out as sent, the SDC in the first frame of every super frame,
  and the streams are multiplexed by the stream lengths the MDI gives.
- A change of channel rebuilds the transmitter at the next super frame.
- A lost, late or damaged frame is replaced by a filler: the previous FAC, an empty
  MSC (receivers conceal the audio), the previous SDC. The signal never stops.
- With a sound card:
  - silence is sent while waiting for the MDI;
  - `buffer_frames` frames are held as a reserve;
  - whole super frames are dropped when the content server's clock runs ahead of
    the sound card's.

The GUI's Transmitter tab has a *Modulator* card in the form and a status card:
- waiting or transmitting, and the channel;
- frames sent, fillers, drops, the queue;
- the link counters.

`decdrm tx` prints the same in its status lines.

### MDI output: DecDRM as the content server

The station can send its multiplex as MDI over UDP. A modulator at a different location
then transmits it. The modulator can be DecDRM (see above), Dream or a commercial one.

```toml
[output]
mdi = "192.168.1.20:8000"   # port, host:port or interface:host:port
# mdi_pft = true            # PFT fragments with Reed-Solomon protection
```

- MDI can be the only output, or it can go out beside `file` or `device`.
- The station sends one frame each 400 ms. The sound card sets the rate if `device` is
  set.
- `mdi_pft` splits each frame into fragments that fit an Ethernet packet. The modulator
  can restore one lost fragment in each frame. Use it on a network that loses packets.
- A network error does not stop the station. The log and the *Output* card show it.
- MDI has no encryption and no authentication. Send it only through a network that you
  trust.

The command line option is `decdrm tx station.toml --mdi-output 192.168.1.20:8000`.

To try the receiver's MDI/RSCI input or the modulator without a content server, the
example program `mdi_source` turns a station file into MDI. It writes a recording,
or sends over UDP in real time, optionally in PFT fragments and with made-up RSCI
status:

```bash
cargo run --release -p decdrm-station --example mdi_source -- station.toml test.rsA 60 rsci
cargo run --release -p decdrm-station --example mdi_source -- station.toml udp:127.0.0.1:8000 600 pft
```

### Live transmission through a sound card

With `[output] device = "…"` the station plays in real time, paced by the sound card.
`device_buffer_ms` (default 400) is how much signal is queued ahead.

A programme taken from another sound card (`[service.audio.input] device = "…"`) runs
on that card's clock. A drift loop trims the input's resampling so that the two cards'
clock difference, typically 50–200 ppm, neither overflows nor starves the capture
buffer. The CLI's status lines show this as *clock trim*.

To hear your own station, point `decdrm rx --device …` (or the GUI) at the other end of
the cable.

### Relaying an internet radio stream

`[service.audio.input] url = "…"` takes the programme from an internet radio stream.
Rebroadcasting someone else's programme needs their permission.

```toml
[service.audio]
codec = "he-aac"
text = ["Relayed by DecDRM"]       # optional; the stream's titles go first

[service.audio.input]
url = "https://radio.example/live.mp3"
# stream_titles = true             # the stream's "now playing" as text messages (default)
```

- **Streams:** Icecast and SHOUTCAST over HTTP or HTTPS (checked against the system's
  trusted certificates), following redirects. A playlist (`.m3u`, `.m3u8`, `.pls`)
  stands for its first stream. HLS (segmented `.m3u8`), DASH, MP4 and WMA streams are
  not supported.
- **Codecs:** MP3 (and MP2), AAC, HE-AAC and HE-AAC v2 in ADTS, Ogg Vorbis, Ogg Opus
  (mono or stereo), FLAC (native or in Ogg). The format is recognised from the data,
  from the server's `Content-Type` only when the data does not tell. The audio is mixed
  or duplicated to the encoder's channels and resampled; `gain_db` applies.
- **Titles:** with `stream_titles` (the default) the title of what is playing — the
  ICY `StreamTitle`, or an Ogg stream's comments — goes out as a text message, first in
  the cycle, followed by the `text` messages. A new title replaces the old one at once
  (receivers see a new message), and it changes when its audio goes out, not when it
  arrives.
- **Timing:** the stream runs on the broadcaster's clock.
  - With a sound-card output the station keeps 1.5 s of the stream in hand and follows
    its clock like a sound-card input (*clock trim* in the CLI's status lines). It
    starts once that much has arrived, sends silence and re-buffers when the stream
    stalls, and skips ahead when it falls more than 2 s behind (after a reconnection).
    A URL that serves a file (the server states its length) is neither trimmed nor
    skipped.
  - With a file output the stream paces the station: the signal is written as fast as
    the stream delivers, which after the server's first burst is real time. A web
    stream does not end: give `--duration` (or use the GUI's *Stop after*).
- **Interruptions:** when the connection drops, the stream ends or cannot be decoded,
  the station sends silence and reconnects after 1, 2, 4, 8 and 15 s, then every 30 s
  (back to 1 s after a connection that lasted a minute). Only the first connection must
  succeed: a wrong URL, an HTTP error, an unsupported format or no audio within 20 s
  stop the station with a message that says so.
- **Status:** the CLI prints connections, playlists, redirects, titles and
  reconnections as they happen and adds the stream's state (connecting, buffering,
  playing, reconnecting), buffer and title to its status lines. The station's status
  also carries the stream's coding, bit rate, sampling rate and station name.

### News from RSS feeds (Journaline)

A Journaline application can take its pages from RSS or Atom feeds instead of a page
file. The station fetches them when it starts, then again on a schedule, and changes go
on the air at once. Rebroadcasting someone else's news needs their permission.

```toml
[[service]]
label = "News"
id = 0xD0D002
[service.data]
type = "journaline"
feeds = ["https://news.example/rss.xml", "https://other.example/atom.xml"]
bitrate = 4800
# feed_refresh = 600         # seconds between fetches (default 600, at least 60)
# feed_items = 10            # items per feed, the first ones (default 10, up to 50)
# feed_title = "News feeds"  # title of the root menu
```

- **Pages:** the root menu (*News feeds*) lists the feeds by their titles. Each feed is
  a menu of its items, and each item is a page: its title, its description, an empty
  line and its link. An item with neither description nor link is a headline only. Ids
  go in order: 0 the root, 1 the first feed's menu, 2… its items, then the next feed.
- **Text:** HTML in titles and descriptions is reduced to plain text (paragraphs and
  `<br>` become line breaks), and entities are decoded. A page is kept within
  Journaline's 4092 bytes by shortening the description ("…").
- **Updates:** every `feed_refresh` seconds, or at once with *Update* in the GUI's
  Transmitter tab, the feeds are fetched again. New and changed pages go out first,
  with the next revision, so receivers show them at once. A new item at the top of a
  feed moves the items after it down one page, so those pages change too. A feed that
  cannot be fetched keeps the pages it had; the log and the Transmitter tab say why.
- **Starting:** if none of the feeds can be fetched at the start, the station stops with
  a message that says so. If only some fail, it starts with the others and tries the
  failed ones again at the next fetch.
- **Feeds:** RSS 2.0, RSS 1.0 (RDF) and Atom, over HTTP or HTTPS, up to 4 MiB each and
  20 feeds per application. A page file (`path`) and `feeds` cannot be combined.
- **In the GUI:** in the *Station* form, switch the Journaline application from *Page
  file* to *RSS feeds* and enter the URLs one per line, with how often to fetch them,
  how many items to take and the root menu's title. The Transmitter tab shows "N pages
  from K feeds"; hover over it for each feed's title, items and last problem.
- **Receiving:** any Journaline receiver shows the pages: in DecDRM, the *Journaline*
  tab.

## DAC (neural codec)

DAC, the Descript Audio Codec, is a neural audio codec, which DecDRM carries as its own
audio coding (SDC audio coding 10 with a `DAC1` configuration). Other receivers,
including Dream, ignore such services. It runs at 1.5–24 kbit/s (24 kHz, mono or joint stereo) with
CRC-protected layers, and conceals lost frames well: at 15 dB SNR it lost 1.4 % of
frames where HE-AAC lost 37 %.

```bash
cargo build --release -p decdrm-cli -p decdrm-gui --features decdrm-cli/dac,decdrm-gui/dac
decdrm models download dac            # ~299 MB, checked by SHA-256
decdrm models list                    # where the weights are looked for
```

In the station file set `codec = "dac"`, optionally with `bandwidth_kbps` (1.5, 3, 6,
12 or 24; by default the highest that fits, with spare bytes sending the most important
codes twice). Weights are looked for in `DECDRM_MODELS`, then in `models/` next to the
program and in its parent directories.

**Joint stereo.** `stereo = true` codes the mid signal (L + R) / 2 at `bandwidth_kbps`
and the side signal (L − R) / 2 at `side_bandwidth_kbps` (by default an eighth of the
mid's rate, at least 1.5: 12 kbit/s mid + 1.5 side, 24 + 3). In the GUI's Transmitter
form: *Joint stereo* and *Side bit rate*. The receiver shows e.g. "DAC joint stereo,
12 kbit/s mid + 1.5 kbit/s side, 24 kHz". If the side signal is lost for a moment the
sound fades to mono, not to silence. DecDRM 0.5.4 and earlier play such a service in
mono (its mid signal). Joint stereo adds one byte to the SDC's audio entry, which the
smallest SDCs (mode D, 4-QAM SDC) cannot hold; the station says so.

Things to know:
- **Quality.** On decoded broadcast audio and speech, DAC at 3 kbit/s came about as
  close to the original as EnCodec at 12 kbit/s, and DAC at 6 kbit/s closer than
  EnCodec at 24.
- **CPU.** The network is large: decoding takes about a quarter of real time on a
  16-thread desktop CPU (0.83 on a single core), encoding about 0.15. A slow PC
  cannot keep up, and the audio then stutters. Joint stereo runs two decoders: about
  1.6 times the work of mono (on a Ryzen 7 4800H laptop 0.95 of real time, too close
  to keep up reliably).
- **Delay.** DAC looks ahead: the transmitter adds 107 ms, the receiver 131 ms.
- **EnCodec.** DecDRM 0.4.6 and earlier used EnCodec, Meta's neural codec, signalled
  as `ENC1`. Such services are recognised and shown as "EnCodec (no longer
  supported)"; station files with `codec = "encodec"` give an error that names DAC.

## Troubleshooting

**Nothing is found (the *Time* LED stays off).**
- Check the level: the *Level* meter, or `input_dbfs` in the log.
- Check the format: real versus I/Q, and the right channel of a stereo input.
- Check that the SDR's passband covers the whole DRM signal.
- The *Spectrum* tab should show the flat, roughly 10 kHz wide DRM block. If the block
  is cut off by the SDR's filter, widen the passband or use IQ mode.

**The local SDR does not open.**
- Close each other program that uses it, for example SDR++ or DecSIG. Only one program
  can use a receiver at a time.
- On Windows, "Access is denied" can also show that the WinUSB driver is missing.

**Found, but no FAC (Time and Frame on, FAC red).**
- The signal is too weak or too distorted. Look at the SNR, the constellations and the
  *SNR per carrier* tab for interference.
- A signal clipped by a high level looks like this too: lower the SDR's volume.

**FAC and SDC fine, but no audio.**
- The MSC needs more SNR than the FAC, about 15 dB for 64-QAM.
- Choose the audio service if a data service is selected.
- Check the log for "unsupported" (CELP/HVXC, DAC in a build without it, or the
  EnCodec of DecDRM 0.4.6 and earlier).

**The log says the FAC identity does not count through the super frame.** The
transmitter numbers its frames wrongly (one on 1557 kHz marks every frame as the last of
its super frame). DecDRM then counts the frames itself and finds where each super frame
starts from the SDC; SDC and MSC decode a few seconds later as usual.

**The audio is good, but a data service shows nothing.** Some stations announce a data
service and send only zeros in it. The log then says "the station sends an empty data
stream". DecDRM does not count these packets as errors.

**Audio drops out or stutters in live use.**
- Check the log for resynchronisations, which come from network gaps in the SDR
  stream.
- Check the *Buffer* and *Drift* figures of the audio output. The drift loop needs a
  few seconds after the start.

**The GUI is slow.** While the receiver runs it redraws ten times a second, which costs
a few percent of one core. Moving the mouse over the window adds a frame per event.

**Linux: no sound devices.** DecDRM uses ALSA through cpal. With PipeWire or PulseAudio
it records ALSA's `default` device; route that to the cable's monitor as described in
[step 1 above](#from-a-web-sdr-kiwisdr-and-others-through-a-virtual-audio-cable).

## Files and folders

| What | Where |
|---|---|
| GUI settings | `%APPDATA%\decdrm\gui.toml` (Windows), `$XDG_CONFIG_HOME/decdrm/gui.toml` or `~/.config/decdrm/gui.toml` (Linux); `--config FILE` uses another file |
| GUI's website copies (no data folder set) | `websites/<service id>/` next to the settings file |
| Received objects | the data folder (`--data-dir`, GUI *Data info → Folder…*): `slides/`, `website/`, `epg/`, `raw/` |
| DAC weights | `models/dac_24khz/model.safetensors` (see `decdrm models list`) |
| KiwiSDR list (*Find…*) | `kiwi/kiwisdr_com.js` next to the GUI settings (`%APPDATA%\decdrm\kiwi` on Windows) |
| Broadcast schedules | `schedule/` next to the GUI settings (`%APPDATA%\decdrm\schedule` on Windows): `sked-a26.csv` (EiBi), `DRMSchedule.ini` (Dream), optional `sources.toml`; `decdrm schedule --dir DIR` uses another folder |
