//! The margin of the signal: how far its SNR is above what the coding of the MSC needs.

use crate::indicators::Led;
use decdrm_core::fac::MscMode;
use decdrm_core::rx::MscConfig;

/// Below this margin (dB) the bar is amber: a normal fade takes the signal away.
const CLOSE_DB: f64 = 3.0;

/// The SNR (dB) at which 19 of 20 multiplex frames are without error on a steady channel,
/// per protection level of part B. Measured with DecDRM's own receiver, by the SNR that it
/// reports itself: `loopback.rs`, `msc_snr_needed`. ES 201 980 table A.1 gives 14.9 dB for
/// 64-QAM at level 1 with an ideal receiver.
fn table(mode: MscMode) -> &'static [f64] {
    match mode {
        MscMode::Qam16Sm => &[9.2, 11.6],
        MscMode::Qam64Sm => &[13.9, 15.4, 17.4, 18.9],
        MscMode::Qam64HmSym => &[14.7, 16.0, 18.2, 19.2],
        MscMode::Qam64HmMix => &[14.8, 15.5, 18.2, 18.9],
    }
}

/// The SNR that the coding needs. Part B is the weaker part, and its level counts.
pub fn needed_db(c: &MscConfig) -> Option<f64> {
    table(c.mode).get(c.protection.part_b).copied()
}

/// The protection as `EEP 1`, or `UEP 0+1` with a better protected part A.
pub fn protection_text(c: &MscConfig) -> String {
    let p = &c.protection;
    if c.part_a_bytes > 0 { format!("UEP {}+{}", p.part_a, p.part_b) } else { format!("EEP {}", p.part_b) }
}

/// The colour of the margin block. Lost frames count more than the SNR: on a fading
/// channel the signal can need more than on a steady one.
pub fn light(margin_db: Option<f64>, msc: Led) -> Led {
    match (margin_db, msc) {
        (None, _) => Led::Off,
        (Some(m), _) if m < 0.0 => Led::Red,
        (_, Led::Red) => Led::Red,
        (Some(m), _) if m < CLOSE_DB => Led::Yellow,
        (_, Led::Yellow) => Led::Yellow,
        _ => Led::Green,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use decdrm_core::fac::Interleaving;
    use decdrm_core::fec::mlc::MscProtection;

    fn coding(mode: MscMode, part_b: usize, part_a_bytes: usize) -> MscConfig {
        let protection = MscProtection { part_a: 0, part_b, hierarchical: 0 };
        MscConfig { mode, protection, part_a_bytes, interleaving: Interleaving::Long }
    }

    #[test]
    fn every_coding_has_its_snr() {
        for mode in [MscMode::Qam16Sm, MscMode::Qam64Sm, MscMode::Qam64HmSym, MscMode::Qam64HmMix] {
            let t = table(mode);
            assert!(t.windows(2).all(|w| w[0] < w[1]), "{mode:?}: less protection needs more");
        }
        assert_eq!(needed_db(&coding(MscMode::Qam16Sm, 0, 0)), Some(9.2));
        assert_eq!(needed_db(&coding(MscMode::Qam16Sm, 3, 0)), None, "a level that 16-QAM does not have");
        assert_eq!(protection_text(&coding(MscMode::Qam64Sm, 1, 0)), "EEP 1");
        assert_eq!(protection_text(&coding(MscMode::Qam64Sm, 1, 40)), "UEP 0+1");
    }

    #[test]
    fn colours() {
        assert_eq!(light(None, Led::Green), Led::Off);
        assert_eq!(light(Some(8.0), Led::Green), Led::Green);
        assert_eq!(light(Some(8.0), Led::Off), Led::Green, "not judged yet");
        assert_eq!(light(Some(2.0), Led::Green), Led::Yellow);
        assert_eq!(light(Some(8.0), Led::Yellow), Led::Yellow);
        assert_eq!(light(Some(8.0), Led::Red), Led::Red, "frames are lost in spite of the SNR");
        assert_eq!(light(Some(-0.1), Led::Yellow), Led::Red);
    }
}
