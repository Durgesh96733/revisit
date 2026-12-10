//! Customers: lookup by phone, quick add at the counter (with marketing
//! consent recorded exactly), and visit statistics for the counter banner.

use crate::catalog::{FieldError, looks_like_formula};
use crate::dates::{self, Ymd};
use crate::db::now_unix;
use crate::error::{AppError, AppResult};
use crate::setup::normalize_in_mobile;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

/// The exact consent wording shown at the counter. Never edit a released
/// version: add a new one, so every customer's consent stays traceable.
pub const CONSENT_VERSION: &str = "v1";
pub const CONSENT_TEXT_V1: &str = "I agree to receive occasional offers, reminders and birthday wishes from this business on WhatsApp. I can reply STOP at any time to stop them.";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomerInput {
    pub phone: String,
    pub name: String,
    #[serde(default)]
    pub dob_day: Option<u32>,
    #[serde(default)]
    pub dob_month: Option<u32>,
    #[serde(default)]
    pub dob_year: Option<i64>,
    #[serde(default)]
    pub anniversary_day: Option<u32>,
    #[serde(default)]
    pub anniversary_month: Option<u32>,
    #[serde(default)]
    pub marketing_consent: bool,
}

fn fe(field: &'static str, m: impl Into<String>) -> FieldError {
    FieldError {
        field,
        message: m.into(),
    }
}

fn valid_day_month(day: u32, month: u32) -> bool {
    // Feb 29 is allowed (birthdays): it uses a leap year for the check.
    Ymd::parse(&format!("2028-{month:02}-{day:02}")).is_some()
}

pub fn validate(input: &CustomerInput, today: Ymd) -> Result<CustomerInput, Vec<FieldError>> {
    let mut errs = Vec::new();
    let mut out = input.clone();
    match normalize_in_mobile(&input.phone) {
        Some(p) => out.phone = p,
        None => errs.push(fe("phone", "Enter a 10-digit mobile number.")),
    }
    let name = input.name.split_whitespace().collect::<Vec<_>>().join(" ");
    if name.is_empty() || name.chars().count() > 80 || name.chars().any(crate::text::hidden) {
        errs.push(fe("name", "Enter a name (up to 80 characters)."));
    } else if looks_like_formula(&name) {
        errs.push(fe("name", "A name can't start with = or @."));
    }
    out.name = name;
    let pair = |d: Option<u32>,
                m: Option<u32>,
                field: &'static str,
                label: &str,
                errs: &mut Vec<FieldError>| match (d, m) {
        (None, None) => {}
        (Some(d), Some(m)) if valid_day_month(d, m) => {}
        _ => errs.push(fe(
            field,
            format!("Choose a valid {label} (day and month)."),
        )),
    };
    pair(input.dob_day, input.dob_month, "dob", "birthday", &mut errs);
    pair(
        input.anniversary_day,
        input.anniversary_month,
        "anniversary",
        "anniversary",
        &mut errs,
    );
    if let Some(y) = input.dob_year {
        if input.dob_day.is_none() || !(1900..=today.y).contains(&y) {
            errs.push(fe("dob", "Birth year must be between 1900 and this year."));
        } else if let (Some(d), Some(m)) = (input.dob_day, input.dob_month)
            && Ymd::parse(&format!("{y:04}-{m:02}-{d:02}")).is_none()
        {
            errs.push(fe("dob", "That date doesn't exist in that year."));
        }
    }
    if errs.is_empty() { Ok(out) } else { Err(errs) }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomerSummary {
    pub id: i64,
    pub name: String,
    pub phone: String,
    pub marketing_consent: bool,
    /// Completed visits before today.
    pub past_visits: i64,
    /// What today's bill counts as ("12th visit").
    pub visit_number: i64,
    pub visited_today: bool,
    pub last_visit: Option<String>,
    pub days_since_last_visit: Option<i64>,
    pub usual_gap_days: Option<i64>,
    /// Hidden from staff when the owner says so.
    pub total_spend_paise: Option<i64>,
    pub birthday_this_week: bool,
    pub top_ten: bool,
    /// Business customer's GST details from their last GST bill.
    pub gst: Option<CustomerGst>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CustomerGst {
    pub gstin: String,
    pub name: String,
    pub address: String,
}

/// New customers a staff member can add per day (anti offer-farming).
pub const STAFF_DAILY_NEW_CUSTOMERS: i64 = 40;

/// With fewer paying customers than this, nobody is badged "Top 10".
pub const TOP_TEN_MIN_CUSTOMERS: i64 = 50;

pub fn ensure_consent_text(conn: &Connection) -> AppResult<()> {
    conn.execute(
        "INSERT OR IGNORE INTO consent_texts (version, text) VALUES (?1, ?2)",
        params![CONSENT_VERSION, CONSENT_TEXT_V1],
    )?;
    Ok(())
}

pub fn create(conn: &Connection, c: &CustomerInput, user_id: i64) -> AppResult<i64> {
    ensure_consent_text(conn)?;
    let now = now_unix();
    let r = conn.execute(
        "INSERT INTO customers (phone_e164, name, dob_day, dob_month, dob_year, anniversary_day, anniversary_month,
                                marketing_consent, consent_text_version, consent_at, consent_by_user,
                                created_by_user, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?13)",
        params![
            c.phone,
            c.name,
            c.dob_day,
            c.dob_month,
            c.dob_year,
            c.anniversary_day,
            c.anniversary_month,
            c.marketing_consent as i64,
            c.marketing_consent.then_some(CONSENT_VERSION),
            c.marketing_consent.then_some(now),
            c.marketing_consent.then_some(user_id),
            user_id,
            now
        ],
    );
    match r {
        Ok(_) => {
            let id = conn.last_insert_rowid();
            if c.marketing_consent {
                conn.execute(
                    "INSERT INTO consent_events (customer_id, consent, text_version, source, user_id, at)
                     VALUES (?1, 1, ?2, 'counter', ?3, ?4)",
                    params![id, CONSENT_VERSION, user_id, now],
                )?;
            }
            Ok(id)
        }
        Err(rusqlite::Error::SqliteFailure(e, _))
            if e.code == rusqlite::ErrorCode::ConstraintViolation =>
        {
            Err(AppError::validation(
                "A customer with this mobile number already exists.",
            ))
        }
        Err(e) => Err(e.into()),
    }
}

pub fn find_by_phone(conn: &Connection, phone_e164: &str) -> AppResult<Option<i64>> {
    let direct = conn
        .query_row(
            "SELECT id FROM customers WHERE phone_e164 = ?1 AND erased_at IS NULL",
            [phone_e164],
            |r| r.get(0),
        )
        .optional()?;
    if direct.is_some() {
        return Ok(direct);
    }
    // A number from a customer who was merged into another finds that one.
    Ok(conn
        .query_row(
            "SELECT t.id FROM customers m JOIN customers t ON t.id = m.merged_into
             WHERE m.merged_phone = ?1 AND t.erased_at IS NULL ORDER BY m.id DESC LIMIT 1",
            [phone_e164],
            |r| r.get(0),
        )
        .optional()?)
}

/// Bills of a customer include those of customers merged into them.
pub const OWN_OR_MERGED: &str =
    "(SELECT ?1 UNION ALL SELECT id FROM customers WHERE merged_into = ?1)";

/// Median of the last up-to-10 gaps between visit dates, in days.
pub fn median_gap(dates: &[Ymd]) -> Option<i64> {
    let mut gaps: Vec<i64> = dates
        .windows(2)
        .map(|w| dates::days_between(w[0], w[1]))
        .collect();
    if gaps.is_empty() {
        return None;
    }
    let n = gaps.len();
    gaps = gaps.split_off(n.saturating_sub(10));
    gaps.sort_unstable();
    let m = gaps.len();
    Some(if m % 2 == 1 {
        gaps[m / 2]
    } else {
        (gaps[m / 2 - 1] + gaps[m / 2]).div_euclid(2)
    })
}

type SummaryRow = (
    String,
    String,
    bool,
    Option<u32>,
    Option<u32>,
    Option<String>,
    Option<String>,
    Option<String>,
);

pub fn summary(
    conn: &Connection,
    id: i64,
    today: Ymd,
    show_spend: bool,
) -> AppResult<Option<CustomerSummary>> {
    let row: Option<SummaryRow> = conn
        .query_row(
            "SELECT name, phone_e164, marketing_consent = 1 AND opted_out_at IS NULL, dob_day, dob_month,
                    gstin, gst_name, gst_address
             FROM customers WHERE id = ?1 AND erased_at IS NULL",
            [id],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                    r.get(7)?,
                ))
            },
        )
        .optional()?;
    let Some((name, phone, consent, dob_d, dob_m, gstin, gst_name, gst_address)) = row else {
        return Ok(None);
    };
    let today_s = today.iso();
    let dates: Vec<Ymd> = {
        let mut st = conn.prepare_cached(
            "SELECT date FROM visits WHERE customer_id = ?1 AND date < ?2 ORDER BY date",
        )?;
        st.query_map(params![id, today_s], |r| r.get::<_, String>(0))?
            .filter_map(|r| r.ok().and_then(|s| Ymd::parse(&s)))
            .collect()
    };
    let visited_today: bool = conn
        .query_row(
            "SELECT 1 FROM visits WHERE customer_id = ?1 AND date = ?2",
            params![id, today_s],
            |_| Ok(()),
        )
        .optional()?
        .is_some();
    let spend: i64 = conn.query_row(
        &format!(
            "SELECT COALESCE(SUM(total_paise), 0) FROM invoices
             WHERE customer_id IN {OWN_OR_MERGED} AND doc_type <> 'credit_note' AND status = 'final'"
        ),
        [id],
        |r| r.get(0),
    )?;
    let rank: i64 = conn.query_row(
        "SELECT COUNT(*) FROM (SELECT customer_id, SUM(total_paise) s FROM invoices
                               WHERE customer_id IS NOT NULL AND doc_type <> 'credit_note' AND status = 'final'
                               GROUP BY customer_id) WHERE s > ?1",
        [spend],
        |r| r.get(0),
    )?;
    // "Top 10" only means something once there are enough customers.
    let paying: i64 = conn.query_row(
        "SELECT COUNT(DISTINCT customer_id) FROM invoices
         WHERE customer_id IS NOT NULL AND doc_type <> 'credit_note' AND status = 'final'",
        [],
        |r| r.get(0),
    )?;
    let birthday_this_week = match (dob_d, dob_m) {
        (Some(d), Some(m)) => (0..7).any(|i| {
            let day = dates::from_days(dates::to_days(today) + i);
            day.m == m
                && (day.d == d
                    || (m == 2
                        && d == 29
                        && day.d == 28
                        && Ymd::parse(&format!("{}-02-29", day.y)).is_none()))
        }),
        _ => false,
    };
    let last = dates.last().copied();
    Ok(Some(CustomerSummary {
        id,
        name,
        phone,
        marketing_consent: consent,
        past_visits: dates.len() as i64,
        visit_number: dates.len() as i64 + 1,
        visited_today,
        last_visit: last.map(Ymd::iso),
        days_since_last_visit: last.map(|l| dates::days_between(l, today)),
        usual_gap_days: median_gap(&dates),
        total_spend_paise: show_spend.then_some(spend),
        birthday_this_week,
        top_ten: spend > 0 && rank < 10 && paying >= TOP_TEN_MIN_CUSTOMERS,
        gst: match (gstin, gst_name) {
            (Some(gstin), Some(name)) => Some(CustomerGst {
                gstin,
                name,
                address: gst_address.unwrap_or_default(),
            }),
            _ => None,
        },
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn today() -> Ymd {
        Ymd {
            y: 2026,
            m: 12,
            d: 10,
        }
    }

    #[test]
    fn validation() {
        let ok = CustomerInput {
            phone: "98220 12345".into(),
            name: " Ravi  Kumar ".into(),
            ..Default::default()
        };
        let v = validate(&ok, today()).unwrap();
        assert_eq!(
            (v.phone.as_str(), v.name.as_str()),
            ("+919822012345", "Ravi Kumar")
        );
        let leap = CustomerInput {
            dob_day: Some(29),
            dob_month: Some(2),
            ..ok.clone()
        };
        assert!(validate(&leap, today()).is_ok());
        for bad in [
            CustomerInput {
                phone: "020 2612 3456".into(),
                ..ok.clone()
            }, // landline
            CustomerInput {
                name: "".into(),
                ..ok.clone()
            },
            CustomerInput {
                name: "=cmd".into(),
                ..ok.clone()
            },
            CustomerInput {
                dob_day: Some(31),
                dob_month: Some(2),
                ..ok.clone()
            },
            CustomerInput {
                dob_day: Some(5),
                dob_month: None,
                ..ok.clone()
            },
            CustomerInput {
                dob_day: Some(29),
                dob_month: Some(2),
                dob_year: Some(2025),
                ..ok.clone()
            },
            CustomerInput {
                dob_day: Some(1),
                dob_month: Some(1),
                dob_year: Some(2030),
                ..ok.clone()
            },
        ] {
            assert!(validate(&bad, today()).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn median_gap_uses_last_ten() {
        let d = |n: i64| dates::from_days(20_000 + n);
        assert_eq!(median_gap(&[d(0)]), None);
        assert_eq!(median_gap(&[d(0), d(9), d(18), d(30)]), Some(9));
        // Early long gaps are forgotten after 10 more visits.
        let mut v = vec![d(0), d(100)];
        for i in 1..=10 {
            v.push(d(100 + i * 7));
        }
        assert_eq!(median_gap(&v), Some(7));
    }
}
