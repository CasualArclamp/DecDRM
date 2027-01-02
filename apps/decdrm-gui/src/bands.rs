//! The names of the frequency bands below 30 MHz, from the ITU table. Amateur bands show their
//! widest range, because the limits are not the same in all countries.

use eframe::egui::Color32;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Use {
    Broadcast,
    Amateur,
    Aircraft,
    Military,
    Marine,
    Time,
    Citizens,
}

impl Use {
    pub fn colour(self) -> Color32 {
        match self {
            Self::Broadcast => Color32::from_rgb(0x3b, 0x5f, 0x8a),
            Self::Amateur => Color32::from_rgb(0x3c, 0x73, 0x46),
            Self::Aircraft => Color32::from_rgb(0x7a, 0x4a, 0x8c),
            Self::Military => Color32::from_rgb(0x7d, 0x5a, 0x32),
            Self::Marine => Color32::from_rgb(0x2a, 0x75, 0x7d),
            Self::Time => Color32::from_rgb(0x80, 0x80, 0x80),
            Self::Citizens => Color32::from_rgb(0x8a, 0x3f, 0x4a),
        }
    }
    fn word(self) -> &'static str {
        match self {
            Self::Broadcast => "broadcast",
            Self::Amateur => "amateur",
            Self::Aircraft => "aircraft",
            Self::Military => "military aircraft",
            Self::Marine => "marine",
            Self::Time => "time signal",
            Self::Citizens => "citizens band",
        }
    }
}

pub struct Band {
    /// kHz.
    pub from: f64,
    pub to: f64,
    /// "31 m", or nothing.
    pub short: &'static str,
    pub kind: Use,
}

impl Band {
    /// The names, the longest first.
    pub fn names(&self) -> [String; 3] {
        let word = self.kind.word();
        let long = if self.short.is_empty() { word.to_string() } else { format!("{} {word}", self.short) };
        let brief = match self.kind {
            Use::Aircraft => "air",
            Use::Military => "mil",
            Use::Marine => "sea",
            Use::Time => "time",
            Use::Citizens => "CB",
            _ => self.short,
        };
        [long, brief.into(), brief.trim_end_matches(" m").into()]
    }
}

const fn b(from: f64, to: f64, short: &'static str, kind: Use) -> Band {
    Band { from, to, short, kind }
}

use Use::{Aircraft, Amateur, Broadcast, Citizens, Marine, Military, Time};

pub const BANDS: [Band; 64] = [
    b(148.5, 283.5, "LW", Broadcast),
    b(472.0, 479.0, "630 m", Amateur),
    b(526.5, 1705.0, "MW", Broadcast),
    b(1800.0, 2000.0, "160 m", Amateur),
    b(2300.0, 2495.0, "120 m", Broadcast),
    b(2495.0, 2505.0, "", Time),
    b(2850.0, 3025.0, "", Aircraft),
    b(3025.0, 3155.0, "", Military),
    b(3200.0, 3400.0, "90 m", Broadcast),
    b(3400.0, 3500.0, "", Aircraft),
    b(3500.0, 4000.0, "80 m", Amateur),
    b(4063.0, 4438.0, "", Marine),
    b(4650.0, 4700.0, "", Aircraft),
    b(4700.0, 4750.0, "", Military),
    b(4750.0, 4995.0, "60 m", Broadcast),
    b(4995.0, 5005.0, "", Time),
    b(5005.0, 5060.0, "60 m", Broadcast),
    b(5351.5, 5366.5, "60 m", Amateur),
    b(5480.0, 5680.0, "", Aircraft),
    b(5680.0, 5730.0, "", Military),
    b(5900.0, 6200.0, "49 m", Broadcast),
    b(6200.0, 6525.0, "", Marine),
    b(6525.0, 6685.0, "", Aircraft),
    b(6685.0, 6765.0, "", Military),
    b(7000.0, 7200.0, "40 m", Amateur),
    b(7200.0, 7450.0, "41 m", Broadcast),
    b(8195.0, 8815.0, "", Marine),
    b(8815.0, 8965.0, "", Aircraft),
    b(8965.0, 9040.0, "", Military),
    b(9400.0, 9900.0, "31 m", Broadcast),
    b(9995.0, 10005.0, "", Time),
    b(10005.0, 10100.0, "", Aircraft),
    b(10100.0, 10150.0, "30 m", Amateur),
    b(11175.0, 11275.0, "", Military),
    b(11275.0, 11400.0, "", Aircraft),
    b(11600.0, 12100.0, "25 m", Broadcast),
    b(12230.0, 13200.0, "", Marine),
    b(13200.0, 13260.0, "", Military),
    b(13260.0, 13360.0, "", Aircraft),
    b(13570.0, 13870.0, "22 m", Broadcast),
    b(14000.0, 14350.0, "20 m", Amateur),
    b(14990.0, 15010.0, "", Time),
    b(15010.0, 15100.0, "", Military),
    b(15100.0, 15830.0, "19 m", Broadcast),
    b(16360.0, 17410.0, "", Marine),
    b(17480.0, 17900.0, "16 m", Broadcast),
    b(17900.0, 17970.0, "", Aircraft),
    b(17970.0, 18030.0, "", Military),
    b(18068.0, 18168.0, "17 m", Amateur),
    b(18780.0, 18900.0, "", Marine),
    b(18900.0, 19020.0, "15 m", Broadcast),
    b(19680.0, 19800.0, "", Marine),
    b(19990.0, 20010.0, "", Time),
    b(21000.0, 21450.0, "15 m", Amateur),
    b(21450.0, 21850.0, "13 m", Broadcast),
    b(21924.0, 22000.0, "", Aircraft),
    b(22000.0, 22855.0, "", Marine),
    b(23200.0, 23350.0, "", Military),
    b(24890.0, 24990.0, "12 m", Amateur),
    b(24990.0, 25010.0, "", Time),
    b(25070.0, 25210.0, "", Marine),
    b(25670.0, 26100.0, "11 m", Broadcast),
    b(26965.0, 27405.0, "", Citizens),
    b(28000.0, 29700.0, "10 m", Amateur),
];

pub fn at(khz: f64) -> Option<&'static Band> {
    BANDS.iter().find(|b| (b.from..b.to).contains(&khz))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bands_are_in_order_and_have_the_right_names() {
        assert!(BANDS.iter().all(|b| b.from < b.to));
        assert!(BANDS.windows(2).all(|w| w[0].to <= w[1].from));
        let name = |k: f64| at(k).map(|b| b.names()[0].clone()).unwrap_or_default();
        assert_eq!([name(17916.0), name(21074.0), name(9700.0), name(8000.0)], ["aircraft", "15 m amateur", "31 m broadcast", ""]);
    }
}
