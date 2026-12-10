//! Dates in India Standard Time (UTC+05:30, no daylight saving) and
//! financial-year labels. No external time crate needed.

pub const IST_OFFSET_SECS: i64 = 5 * 3600 + 30 * 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Ymd {
    pub y: i64,
    pub m: u32,
    pub d: u32,
}

impl Ymd {
    pub fn iso(self) -> String {
        format!("{:04}-{:02}-{:02}", self.y, self.m, self.d)
    }
    pub fn parse(s: &str) -> Option<Ymd> {
        let b = s.as_bytes();
        if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
            return None;
        }
        let y = s[0..4].parse().ok()?;
        let m = s[5..7].parse().ok()?;
        let d = s[8..10].parse().ok()?;
        let v = Ymd { y, m, d };
        (from_days(to_days(v)) == v).then_some(v)
    }
}

/// Days since 1970-01-01 for a civil date (Howard Hinnant's algorithm).
pub fn to_days(v: Ymd) -> i64 {
    let y = if v.m <= 2 { v.y - 1 } else { v.y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let m = v.m as i64;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + v.d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

pub fn from_days(z: i64) -> Ymd {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    Ymd { y, m, d }
}

/// Calendar date in IST for a Unix timestamp.
pub fn ist_date(unix: i64) -> Ymd {
    from_days((unix + IST_OFFSET_SECS).div_euclid(86_400))
}

/// Unix time of 00:00 IST on a date.
pub fn ist_midnight(v: Ymd) -> i64 {
    to_days(v) * 86_400 - IST_OFFSET_SECS
}

/// "HH:MM" in IST.
pub fn ist_time(unix: i64) -> String {
    let s = (unix + IST_OFFSET_SECS).rem_euclid(86_400);
    format!("{:02}:{:02}", s / 3600, (s % 3600) / 60)
}

/// Financial year label: "26-27" for a year starting April 2026; "26" if the
/// year starts in January.
pub fn fy_label(date: Ymd, fy_start_month: u32) -> String {
    let start_year = if date.m >= fy_start_month {
        date.y
    } else {
        date.y - 1
    };
    if fy_start_month == 1 {
        format!("{:02}", start_year.rem_euclid(100))
    } else {
        format!(
            "{:02}-{:02}",
            start_year.rem_euclid(100),
            (start_year + 1).rem_euclid(100)
        )
    }
}

pub fn days_between(a: Ymd, b: Ymd) -> i64 {
    to_days(b) - to_days(a)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_days() {
        for z in (-800_000..800_000).step_by(97) {
            assert_eq!(to_days(from_days(z)), z);
        }
        assert_eq!(
            from_days(0),
            Ymd {
                y: 1970,
                m: 1,
                d: 1
            }
        );
    }

    #[test]
    fn ist_boundaries() {
        // 2026-12-09 18:29:59 UTC = 23:59:59 IST on the 9th; one second later is the 10th.
        let t = ist_midnight(Ymd {
            y: 2026,
            m: 12,
            d: 10,
        });
        assert_eq!(ist_date(t - 1).iso(), "2026-12-09");
        assert_eq!(ist_date(t).iso(), "2026-12-10");
        assert_eq!(ist_time(t + 3600 + 5 * 60), "01:05");
    }

    #[test]
    fn financial_years() {
        let d = |y, m, d| Ymd { y, m, d };
        assert_eq!(fy_label(d(2026, 12, 10), 4), "26-27");
        assert_eq!(fy_label(d(2027, 3, 31), 4), "26-27");
        assert_eq!(fy_label(d(2027, 4, 1), 4), "27-28");
        assert_eq!(fy_label(d(2099, 12, 1), 4), "99-00");
        assert_eq!(fy_label(d(2026, 5, 1), 1), "26");
    }

    #[test]
    fn parse_dates() {
        assert_eq!(Ymd::parse("2026-02-28").unwrap().d, 28);
        assert!(Ymd::parse("2026-02-29").is_none()); // not a leap year
        assert!(Ymd::parse("2028-02-29").is_some());
        assert!(Ymd::parse("2026-13-01").is_none());
        assert!(Ymd::parse("26-1-1").is_none());
    }
}
