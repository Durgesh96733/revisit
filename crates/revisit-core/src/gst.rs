//! GST reference data: allowed rates (versioned config), state codes, and
//! GSTIN validation (format + checksum).

use serde::{Deserialize, Serialize};
use std::sync::OnceLock;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GstConfig {
    pub version: String,
    pub checked_on: String,
    pub source: String,
    pub current_rates_bp: Vec<i64>,
    pub legacy_rates_bp: Vec<i64>,
}

pub fn config() -> &'static GstConfig {
    static CFG: OnceLock<GstConfig> = OnceLock::new();
    CFG.get_or_init(|| {
        serde_json::from_str(include_str!("../config/gst.json"))
            .expect("config/gst.json is valid (tested)")
    })
}

pub enum RateCheck {
    Current,
    /// Allowed but no longer a standard slab; UI shows a warning.
    Legacy,
    Invalid,
}

pub fn check_rate(bp: i64) -> RateCheck {
    let c = config();
    if c.current_rates_bp.contains(&bp) {
        RateCheck::Current
    } else if c.legacy_rates_bp.contains(&bp) {
        RateCheck::Legacy
    } else {
        RateCheck::Invalid
    }
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct State {
    pub code: &'static str,
    pub name: &'static str,
    /// Old codes still found in existing GSTINs but not offered for new setup.
    pub legacy: bool,
}

const fn s(code: &'static str, name: &'static str) -> State {
    State {
        code,
        name,
        legacy: false,
    }
}

pub const STATES: &[State] = &[
    s("01", "Jammu and Kashmir"),
    s("02", "Himachal Pradesh"),
    s("03", "Punjab"),
    s("04", "Chandigarh"),
    s("05", "Uttarakhand"),
    s("06", "Haryana"),
    s("07", "Delhi"),
    s("08", "Rajasthan"),
    s("09", "Uttar Pradesh"),
    s("10", "Bihar"),
    s("11", "Sikkim"),
    s("12", "Arunachal Pradesh"),
    s("13", "Nagaland"),
    s("14", "Manipur"),
    s("15", "Mizoram"),
    s("16", "Tripura"),
    s("17", "Meghalaya"),
    s("18", "Assam"),
    s("19", "West Bengal"),
    s("20", "Jharkhand"),
    s("21", "Odisha"),
    s("22", "Chhattisgarh"),
    s("23", "Madhya Pradesh"),
    s("24", "Gujarat"),
    State {
        code: "25",
        name: "Daman and Diu (old code)",
        legacy: true,
    },
    s("26", "Dadra and Nagar Haveli and Daman and Diu"),
    s("27", "Maharashtra"),
    State {
        code: "28",
        name: "Andhra Pradesh (old code)",
        legacy: true,
    },
    s("29", "Karnataka"),
    s("30", "Goa"),
    s("31", "Lakshadweep"),
    s("32", "Kerala"),
    s("33", "Tamil Nadu"),
    s("34", "Puducherry"),
    s("35", "Andaman and Nicobar Islands"),
    s("36", "Telangana"),
    s("37", "Andhra Pradesh"),
    s("38", "Ladakh"),
    s("97", "Other Territory"),
];

pub fn state(code: &str) -> Option<&'static State> {
    STATES.iter().find(|s| s.code == code)
}

const BASE36: &[u8] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ";

fn checksum_char(first14: &[u8]) -> Option<u8> {
    let mut sum = 0u32;
    for (i, c) in first14.iter().enumerate() {
        let v = BASE36.iter().position(|b| b == c)? as u32;
        let p = v * if i % 2 == 0 { 1 } else { 2 };
        sum += p / 36 + p % 36;
    }
    Some(BASE36[((36 - sum % 36) % 36) as usize])
}

/// Normalise and validate a GSTIN. Returns the uppercase GSTIN, or a
/// plain-language reason.
pub fn validate_gstin(input: &str) -> Result<String, String> {
    let g: String = input.trim().to_ascii_uppercase();
    let b = g.as_bytes();
    let bad = || {
        "That GSTIN doesn't look right. It should be 15 characters, like 27ABCDE1234F1Z5."
            .to_string()
    };
    if b.len() != 15 || !b.iter().all(|c| c.is_ascii_alphanumeric()) {
        return Err(bad());
    }
    let pan_ok = b[2..7].iter().all(u8::is_ascii_uppercase)
        && b[7..11].iter().all(u8::is_ascii_digit)
        && b[11].is_ascii_uppercase();
    if !b[0..2].iter().all(u8::is_ascii_digit) || !pan_ok || b[12] == b'0' || b[13] != b'Z' {
        return Err(bad());
    }
    if state(&g[0..2]).is_none() {
        return Err("The first two digits of the GSTIN aren't a valid state code.".into());
    }
    if checksum_char(&b[..14]) != Some(b[14]) {
        return Err(
            "That GSTIN has a typo (its check character doesn't match). Please check it.".into(),
        );
    }
    Ok(g)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Build a valid GSTIN for tests from its first 14 characters.
    pub fn make(first14: &str) -> String {
        let c = checksum_char(first14.as_bytes()).unwrap();
        format!("{first14}{}", c as char)
    }

    #[test]
    fn config_is_valid() {
        let c = config();
        assert!(c.current_rates_bp.contains(&500) && c.current_rates_bp.contains(&1800));
        assert!(!c.current_rates_bp.contains(&1200));
    }

    #[test]
    fn known_checksum() {
        // Widely published sample GSTIN with a correct check digit.
        assert_eq!(
            validate_gstin("27aapfu0939f1zv"),
            Ok("27AAPFU0939F1ZV".into())
        );
        assert!(validate_gstin("27AAPFU0939F1ZW").is_err()); // wrong check char
    }

    #[test]
    fn rejects_bad_shapes() {
        let good = make("27ABCDE1234F1Z");
        assert!(validate_gstin(&good).is_ok());
        for bad in [
            "",
            "27ABCDE1234F1Z",
            "99ABCDE1234F1Z5",
            "27ABCDE1234F0Z5",
            "27ABCDE1234F1X5",
            "27AB CDE1234F1Z5",
            "<script>alert(1)",
        ] {
            assert!(validate_gstin(bad).is_err(), "{bad}");
        }
        assert!(validate_gstin(&make("99ABCDE1234F1Z")).is_err()); // unknown state
    }

    #[test]
    fn every_single_char_typo_is_caught() {
        let good = make("29ABCDE1234F1Z");
        let alphabet = BASE36;
        for i in 0..14 {
            for &c in alphabet {
                let mut t = good.clone().into_bytes();
                if t[i] == c {
                    continue;
                }
                t[i] = c;
                let t = String::from_utf8(t).unwrap();
                assert!(validate_gstin(&t).is_err(), "typo at {i} not caught: {t}");
            }
        }
    }
}
