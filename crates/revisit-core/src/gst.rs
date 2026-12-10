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
    /// Inter-state bills to unregistered buyers above this go to B2CL.
    pub b2cl_limit_paise: i64,
    /// B2B bills at or above this remind the owner to check the GSTIN.
    pub b2b_check_warning_paise: i64,
    pub hsn_min_digits_small: usize,
    pub hsn_min_digits_large: usize,
    pub large_turnover_label: String,
    pub einvoice_turnover_label: String,
    pub gstr1_json_version: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HsnSuggestion {
    pub code: String,
    pub desc: String,
}

/// Common HSN/SAC codes for a business type (editable choice, never forced).
pub fn hsn_suggestions(business: &str) -> Vec<HsnSuggestion> {
    static ALL: OnceLock<serde_json::Value> = OnceLock::new();
    let v = ALL.get_or_init(|| {
        serde_json::from_str(include_str!("../config/hsn_suggestions.json"))
            .expect("config/hsn_suggestions.json is valid (tested)")
    });
    serde_json::from_value(v.get(business).cloned().unwrap_or_default()).unwrap_or_default()
}

/// Is this a services (SAC) code? SAC codes start with 99.
pub fn is_sac(code: &str) -> bool {
    code.starts_with("99")
}

/// Check an HSN/SAC code for a GST bill: digits only, 4/6/8 long, at least
/// `min_digits`; SAC codes are always 6 digits.
pub fn check_hsn(code: &str, min_digits: usize) -> Result<(), String> {
    let c = code.trim();
    if c.is_empty() {
        return Err("no HSN/SAC code".into());
    }
    if !c.bytes().all(|b| b.is_ascii_digit()) || ![4, 6, 8].contains(&c.len()) {
        return Err("the HSN/SAC code should be 4, 6 or 8 digits".into());
    }
    if is_sac(c) && c.len() != 6 {
        return Err("service (SAC) codes are 6 digits, starting with 99".into());
    }
    if c.len() < min_digits {
        return Err(format!(
            "the HSN/SAC code needs at least {min_digits} digits"
        ));
    }
    Ok(())
}

/// Indian number words for the "amount in words" line on tax invoices.
pub fn rupees_in_words(paise: i64) -> String {
    const ONES: [&str; 20] = [
        "Zero",
        "One",
        "Two",
        "Three",
        "Four",
        "Five",
        "Six",
        "Seven",
        "Eight",
        "Nine",
        "Ten",
        "Eleven",
        "Twelve",
        "Thirteen",
        "Fourteen",
        "Fifteen",
        "Sixteen",
        "Seventeen",
        "Eighteen",
        "Nineteen",
    ];
    const TENS: [&str; 10] = [
        "", "", "Twenty", "Thirty", "Forty", "Fifty", "Sixty", "Seventy", "Eighty", "Ninety",
    ];
    fn two(n: i64) -> String {
        let n = n as usize;
        if n < 20 {
            ONES[n].to_string()
        } else if n.is_multiple_of(10) {
            TENS[n / 10].to_string()
        } else {
            format!("{} {}", TENS[n / 10], ONES[n % 10])
        }
    }
    fn three(n: i64) -> String {
        let (h, r) = (n / 100, n % 100);
        match (h, r) {
            (0, r) => two(r),
            (h, 0) => format!("{} Hundred", ONES[h as usize]),
            (h, r) => format!("{} Hundred {}", ONES[h as usize], two(r)),
        }
    }
    fn words(mut n: i64) -> String {
        if n == 0 {
            return "Zero".into();
        }
        let mut parts = Vec::new();
        let crore = n / 10_000_000;
        n %= 10_000_000;
        if crore > 0 {
            parts.push(format!("{} Crore", words(crore)));
        }
        for (div, name) in [(100_000, "Lakh"), (1_000, "Thousand")] {
            let q = n / div;
            n %= div;
            if q > 0 {
                parts.push(format!("{} {name}", two(q)));
            }
        }
        if n > 0 {
            parts.push(three(n));
        }
        parts.join(" ")
    }
    let neg = paise < 0;
    let p = paise.unsigned_abs() as i64;
    let mut s = format!("Rupees {}", words(p / 100));
    if p % 100 > 0 {
        s.push_str(&format!(" and {} Paise", two(p % 100)));
    }
    s.push_str(" Only");
    if neg { format!("Minus {s}") } else { s }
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
    fn amounts_in_words_use_lakh_and_crore() {
        assert_eq!(rupees_in_words(0), "Rupees Zero Only");
        assert_eq!(
            rupees_in_words(52_350),
            "Rupees Five Hundred Twenty Three and Fifty Paise Only"
        );
        assert_eq!(
            rupees_in_words(11_800_000),
            "Rupees One Lakh Eighteen Thousand Only"
        );
        assert_eq!(
            rupees_in_words(1_234_567_805),
            "Rupees One Crore Twenty Three Lakh Forty Five Thousand Six Hundred Seventy Eight and Five Paise Only"
        );
        assert_eq!(rupees_in_words(-1_000), "Minus Rupees Ten Only");
    }

    #[test]
    fn hsn_rules_and_suggestions() {
        assert!(check_hsn("999721", 4).is_ok());
        assert!(check_hsn("6204", 4).is_ok());
        assert!(check_hsn("6204", 6).is_err());
        assert!(check_hsn("9997", 4).is_err()); // SAC must be 6 digits
        assert!(check_hsn("62a4", 4).is_err());
        assert!(check_hsn("", 4).is_err());
        assert!(check_hsn("62041", 4).is_err());
        for b in ["cafe", "salon", "gym", "boutique", "clinic"] {
            let s = hsn_suggestions(b);
            assert!(!s.is_empty(), "{b}");
            for x in s {
                assert!(check_hsn(&x.code, 4).is_ok(), "{b} {}", x.code);
            }
        }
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
