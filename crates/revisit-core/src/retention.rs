//! The retention engine: per-customer metrics and status, win-back nudges,
//! birthday/anniversary greetings, single-use offers, the message queue
//! (assisted and WhatsApp Cloud API), and the weekly "about to lose" report.
//!
//! Every anti-spam rule is enforced here (and the consent rule again by SQL
//! triggers), never in the UI.

use crate::app::Core;
use crate::audit;
use crate::billing::{self, Reward, RewardKind};
use crate::dates::{self, Ymd};
use crate::db::{self, now_unix};
use crate::error::{AppError, AppResult};
use crate::messaging::{self, CloudRequest, CloudTransport, MessageKind, SendOutcome, Values};
use crate::profiles;
use crate::roles::Permission;
use crate::setup::{MessagingMode, MessagingSettings};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::HashMap;
use zeroize::Zeroizing;

// ---------------------------------------------------------------- settings

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OfferTemplate {
    /// What the customer reads, e.g. "10% off your next visit".
    pub label: String,
    pub reward: Reward,
    pub validity_days: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Occasion {
    pub enabled: bool,
    /// Send this many days before the date (0 = on the day).
    pub days_before: i64,
    #[serde(default)]
    pub offer: Option<OfferTemplate>,
    pub template: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RetentionSettings {
    pub regular_window_days: i64,
    pub regular_min_visits: i64,
    /// `None`: no win-back nudges (clinic uses follow-up dates instead).
    pub overdue_days: Option<i64>,
    pub min_gap_floor_days: i64,
    /// At most one win-back per customer per this many days.
    pub nudge_gap_days: i64,
    /// Win-backs per absence ("lapse episode").
    pub max_nudges: i64,
    /// Days after the last nudge without a visit before "lapsed".
    pub lapse_after_days: i64,
    /// Marketing messages per day (protects the WhatsApp number's rating).
    pub daily_cap: i64,
    pub winback_enabled: bool,
    #[serde(default)]
    pub winback_offer: Option<OfferTemplate>,
    pub winback_template: String,
    pub birthday: Occasion,
    pub anniversary: Occasion,
    /// 1 = Monday … 7 = Sunday.
    pub report_weekday: u32,
    /// Also queue the weekly summary as a WhatsApp message to the owner.
    pub report_to_owner: bool,
}

impl RetentionSettings {
    pub fn defaults_for(core: &Core) -> Self {
        let p = profiles::json(core.business_type());
        let r = &p["retention"];
        let i = |k: &str, d: i64| r[k].as_i64().unwrap_or(d);
        let winback_offer = p["winbackOffer"]
            .is_object()
            .then(|| &p["winbackOffer"])
            .map(|o| OfferTemplate {
                label: o["text"].as_str().unwrap_or("A special offer").to_string(),
                reward: Reward {
                    kind: match o["kind"].as_str() {
                        Some("flat") => RewardKind::Flat,
                        Some("freeItem") => RewardKind::FreeItem,
                        _ => RewardKind::Percent,
                    },
                    value_bp: o["valueBp"].as_i64().unwrap_or(0),
                    value_paise: o["valuePaise"].as_i64().unwrap_or(0),
                    max_paise: o["maxPaise"].as_i64().unwrap_or(0),
                },
                validity_days: o["validityDays"].as_i64().unwrap_or(14),
            });
        let no_offers = p["messagingRestrictions"]["noHealthDetails"]
            .as_bool()
            .unwrap_or(false);
        Self {
            regular_window_days: i("regularWindowDays", 90),
            regular_min_visits: i("regularMinVisits", 3),
            overdue_days: r["overdueDays"].as_i64(),
            min_gap_floor_days: i("minGapFloorDays", 7),
            nudge_gap_days: 30,
            max_nudges: 2,
            lapse_after_days: 30,
            daily_cap: 50,
            winback_enabled: r["overdueDays"].as_i64().is_some(),
            winback_template: if winback_offer.is_some() {
                "Hi {name}, we miss you at {business}! Come back for {offer}, valid till {expiry}.".into()
            } else {
                "Hi {name}, it's been a while! We'd love to see you again at {business}.".into()
            },
            winback_offer,
            birthday: Occasion {
                enabled: true,
                days_before: 0,
                offer: None,
                template: "Happy birthday, {name}! Wishing you a wonderful year from all of us at {business}.".into(),
            },
            anniversary: Occasion {
                enabled: !no_offers,
                days_before: 0,
                offer: None,
                template: "Happy anniversary, {name}! Warm wishes from all of us at {business}.".into(),
            },
            report_weekday: 1,
            report_to_owner: false,
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        let between = |v: i64, lo: i64, hi: i64, what: &str| {
            if (lo..=hi).contains(&v) {
                Ok(())
            } else {
                Err(format!("{what} must be between {lo} and {hi}."))
            }
        };
        between(
            self.regular_window_days,
            7,
            730,
            "\"Regular\" window (days)",
        )?;
        between(self.regular_min_visits, 2, 50, "Visits to count as regular")?;
        if let Some(o) = self.overdue_days {
            between(o, 3, 365, "Days before a win-back message")?;
        }
        between(self.min_gap_floor_days, 1, 90, "Shortest usual gap (days)")?;
        between(
            self.nudge_gap_days,
            7,
            180,
            "Days between win-back messages",
        )?;
        between(self.max_nudges, 1, 2, "Win-back messages per absence")?;
        between(self.lapse_after_days, 7, 180, "Days before marking lapsed")?;
        between(self.daily_cap, 1, 250, "Messages per day")?;
        between(self.report_weekday as i64, 1, 7, "Report day")?;
        if self.winback_enabled && self.overdue_days.is_none() {
            return Err("Set the days before a win-back message.".into());
        }
        let offer_ok = |o: &Option<OfferTemplate>| -> Result<(), String> {
            if let Some(o) = o {
                let n = o.label.trim().chars().count();
                if n == 0 || n > 80 || o.label.chars().any(crate::text::hidden) {
                    return Err("Describe the offer in up to 80 characters.".into());
                }
                between(o.validity_days, 1, 90, "Offer valid for (days)")?;
                let r = &o.reward;
                let ok = (1..=10_000_000).contains(&r.max_paise)
                    && match r.kind {
                        RewardKind::Percent => (1..=10_000).contains(&r.value_bp),
                        RewardKind::Flat => (1..=10_000_000).contains(&r.value_paise),
                        RewardKind::FreeItem => true,
                    };
                if !ok {
                    return Err("Check the offer amount and its maximum.".into());
                }
            }
            Ok(())
        };
        offer_ok(&self.winback_offer)?;
        offer_ok(&self.birthday.offer)?;
        offer_ok(&self.anniversary.offer)?;
        between(self.birthday.days_before, 0, 7, "Days before the birthday")?;
        between(
            self.anniversary.days_before,
            0,
            7,
            "Days before the anniversary",
        )?;
        messaging::validate_template(&self.winback_template, MessageKind::Winback)?;
        messaging::validate_template(&self.birthday.template, MessageKind::Birthday)?;
        messaging::validate_template(&self.anniversary.template, MessageKind::Anniversary)?;
        Ok(())
    }
}

/// WhatsApp Cloud API connection (the access token is NOT here: it lives in
/// Windows Credential Manager).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct CloudConfig {
    pub phone_number_id: String,
    pub waba_id: String,
    pub language: String,
    /// Approved template name per message kind.
    pub template_winback: String,
    pub template_birthday: String,
    pub template_anniversary: String,
    #[serde(default)]
    pub template_report: String,
    /// Utility template for service reminders ({{1}} name, {{2}} business,
    /// {{3}} details such as the date).
    #[serde(default)]
    pub template_reminder: String,
    /// Last 4 characters of the token, for display only.
    #[serde(default)]
    pub token_hint: String,
    /// Set when Meta rejected the token; sending stops until it's replaced.
    #[serde(default)]
    pub paused_reason: Option<String>,
}

/// Where the Cloud API token is kept. Windows: Credential Manager.
pub trait SecretStore: Send + Sync {
    fn get(&self) -> AppResult<Option<Zeroizing<String>>>;
    fn set(&self, token: &str) -> AppResult<()>;
    fn delete(&self) -> AppResult<()>;
}

/// In-memory store for tests and non-Windows development builds.
#[derive(Default)]
pub struct MemorySecretStore(std::sync::Mutex<Option<Zeroizing<String>>>);

impl SecretStore for MemorySecretStore {
    fn get(&self) -> AppResult<Option<Zeroizing<String>>> {
        Ok(self.0.lock().unwrap_or_else(|e| e.into_inner()).clone())
    }
    fn set(&self, token: &str) -> AppResult<()> {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = Some(Zeroizing::new(token.to_string()));
        Ok(())
    }
    fn delete(&self) -> AppResult<()> {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = None;
        Ok(())
    }
}

pub fn retention_settings(core: &Core, conn: &Connection) -> AppResult<RetentionSettings> {
    Ok(db::get_setting(conn, "retention")?
        .and_then(|j| serde_json::from_str(&j).ok())
        .unwrap_or_else(|| RetentionSettings::defaults_for(core)))
}

pub fn messaging_settings(conn: &Connection) -> AppResult<MessagingSettings> {
    Ok(db::get_setting(conn, "messaging")?
        .and_then(|j| serde_json::from_str(&j).ok())
        .unwrap_or_default())
}

pub fn cloud_config(conn: &Connection) -> AppResult<Option<CloudConfig>> {
    Ok(db::get_setting(conn, "cloud")?.and_then(|j| serde_json::from_str(&j).ok()))
}

// ---------------------------------------------------------------- metrics

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Status {
    /// One visit so far.
    New,
    Active,
    /// Past their usual return date.
    AtRisk,
    /// Long enough to send a win-back.
    Overdue,
    /// Didn't come back after the nudges (or as long).
    Lapsed,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Metrics {
    pub visit_count: i64,
    pub last_visit: Option<String>,
    pub days_since: Option<i64>,
    pub median_gap_days: Option<i64>,
    pub expected_next: Option<String>,
    pub overdue_after_days: Option<i64>,
    pub regular: bool,
    pub status: Status,
}

/// Status from visit dates alone (sorted, unique). `lapsed_episode`: an
/// absence already closed as lapsed for the current last visit.
pub fn compute(visits: &[Ymd], today: Ymd, s: &RetentionSettings, lapsed_episode: bool) -> Metrics {
    let Some(&last) = visits.last() else {
        return Metrics {
            visit_count: 0,
            last_visit: None,
            days_since: None,
            median_gap_days: None,
            expected_next: None,
            overdue_after_days: None,
            regular: false,
            status: Status::New,
        };
    };
    let days_since = dates::days_between(last, today);
    let median = crate::customers::median_gap(visits);
    let gap = median.unwrap_or(0).max(s.min_gap_floor_days);
    let expected = dates::from_days(dates::to_days(last) + gap);
    // Regular is measured at the last visit, so being away doesn't hide a
    // regular from the "about to lose" list.
    let window_start = dates::to_days(last) - s.regular_window_days;
    let recent = visits
        .iter()
        .filter(|v| dates::to_days(**v) > window_start)
        .count() as i64;
    let regular = recent >= s.regular_min_visits;
    let overdue_after = s
        .overdue_days
        .map(|o| o.max((median.unwrap_or(0) * 3 + 1) / 2));
    let lapse_after =
        overdue_after.map(|o| o + s.nudge_gap_days * (s.max_nudges - 1) + s.lapse_after_days);
    let status = if lapsed_episode || lapse_after.is_some_and(|l| days_since >= l) {
        Status::Lapsed
    } else if overdue_after.is_some_and(|o| days_since >= o) {
        Status::Overdue
    } else if today > expected && median.is_some() {
        Status::AtRisk
    } else if visits.len() == 1 {
        Status::New
    } else {
        Status::Active
    };
    Metrics {
        visit_count: visits.len() as i64,
        last_visit: Some(last.iso()),
        days_since: Some(days_since),
        median_gap_days: median,
        expected_next: Some(expected.iso()),
        overdue_after_days: overdue_after,
        regular,
        status,
    }
}

/// The occasion date this year (Feb 29 → Feb 28 in non-leap years).
pub fn occasion_in_year(day: u32, month: u32, year: i64) -> Option<Ymd> {
    Ymd::parse(&format!("{year:04}-{month:02}-{day:02}")).or_else(|| {
        (day == 29 && month == 2).then_some(Ymd {
            y: year,
            m: 2,
            d: 28,
        })
    })
}

fn add_days(d: Ymd, n: i64) -> Ymd {
    dates::from_days(dates::to_days(d) + n)
}

fn short_date(d: Ymd) -> String {
    const M: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    format!("{} {}", d.d, M[(d.m - 1) as usize])
}

/// Within quiet hours (IST)? Quiet window may wrap midnight.
pub fn in_quiet_hours(m: &MessagingSettings, unix: i64) -> bool {
    let mins = ((unix + dates::IST_OFFSET_SECS).rem_euclid(86_400) / 60) as u16;
    let (s, e) = (m.quiet_start_min, m.quiet_end_min);
    if s == e {
        false
    } else if s > e {
        mins >= s || mins < e
    } else {
        mins >= s && mins < e
    }
}

fn hhmm(min: u16) -> String {
    let (h, m) = (min / 60, min % 60);
    let (h12, ap) = match h {
        0 => (12, "am"),
        1..=11 => (h, "am"),
        12 => (12, "pm"),
        _ => (h - 12, "pm"),
    };
    if m == 0 {
        format!("{h12} {ap}")
    } else {
        format!("{h12}:{m:02} {ap}")
    }
}

// ---------------------------------------------------------------- data access

struct CustomerRow {
    id: i64,
    name: String,
    phone: Option<String>,
    consent: bool,
    dob: Option<(u32, u32)>,
    anniversary: Option<(u32, u32)>,
}

fn load_customers(conn: &Connection) -> AppResult<Vec<CustomerRow>> {
    let mut st = conn.prepare(
        "SELECT id, name, phone_e164, marketing_consent = 1 AND opted_out_at IS NULL, dob_day, dob_month,
                anniversary_day, anniversary_month
         FROM customers WHERE erased_at IS NULL ORDER BY id",
    )?;
    let rows = st.query_map([], |r| {
        let pair = |a: Option<u32>, b: Option<u32>| a.zip(b);
        Ok(CustomerRow {
            id: r.get(0)?,
            name: r.get(1)?,
            phone: r.get(2)?,
            consent: r.get(3)?,
            dob: pair(r.get(4)?, r.get(5)?),
            anniversary: pair(r.get(6)?, r.get(7)?),
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

fn load_visits(conn: &Connection, up_to: &str) -> AppResult<HashMap<i64, Vec<Ymd>>> {
    let mut st = conn.prepare(
        "SELECT customer_id, date FROM visits WHERE date <= ?1 ORDER BY customer_id, date",
    )?;
    let mut out: HashMap<i64, Vec<Ymd>> = HashMap::new();
    for r in st.query_map([up_to], |r| {
        Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
    })? {
        let (id, d) = r?;
        if let Some(d) = Ymd::parse(&d) {
            out.entry(id).or_default().push(d);
        }
    }
    Ok(out)
}

fn load_spend(conn: &Connection) -> AppResult<HashMap<i64, i64>> {
    let mut st = conn.prepare(
        "SELECT customer_id, SUM(total_paise) FROM invoices
         WHERE customer_id IS NOT NULL AND doc_type <> 'credit_note' AND status = 'final' GROUP BY customer_id",
    )?;
    let rows = st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

fn lapsed_set(conn: &Connection) -> AppResult<std::collections::HashSet<(i64, String)>> {
    let mut st = conn
        .prepare("SELECT customer_id, last_visit FROM lapse_episodes WHERE outcome = 'lapsed'")?;
    let rows = st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

fn new_offer_code(conn: &Connection, prefix: &str) -> AppResult<String> {
    // Crockford-style alphabet: no I, L, O, U.
    const A: &[u8] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
    for _ in 0..20 {
        let mut b = [0u8; 6];
        getrandom::fill(&mut b).map_err(|_| AppError::Internal("rng".into()))?;
        let code: String = b.iter().map(|x| A[(*x as usize) % 32] as char).collect();
        let code = format!("{prefix}{code}");
        let taken = conn
            .query_row("SELECT 1 FROM offers WHERE code = ?1", [&code], |_| Ok(()))
            .optional()?
            .is_some();
        if !taken {
            return Ok(code);
        }
    }
    Err(AppError::Internal("could not make an offer code".into()))
}

fn create_offer(
    conn: &Connection,
    customer_id: i64,
    kind: MessageKind,
    year: Option<i64>,
    t: &OfferTemplate,
    from: Ymd,
    to: Ymd,
) -> AppResult<(i64, String)> {
    let prefix = match kind {
        MessageKind::Winback => "W",
        MessageKind::Birthday => "B",
        _ => "A",
    };
    let code = new_offer_code(conn, prefix)?;
    conn.execute(
        "INSERT INTO offers (code, customer_id, kind, occasion_year, reward_json, label, valid_from, valid_to, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            code,
            customer_id,
            kind.as_str(),
            year,
            serde_json::to_string(&t.reward).expect("serialise"),
            t.label.trim(),
            from.iso(),
            to.iso(),
            now_unix()
        ],
    )?;
    Ok((conn.last_insert_rowid(), code))
}

#[allow(clippy::too_many_arguments)]
fn queue_message(
    conn: &Connection,
    customer_id: Option<i64>,
    to: &str,
    kind: MessageKind,
    body: &str,
    params_: &[String],
    offer_id: Option<i64>,
    episode_id: Option<i64>,
    due: Ymd,
) -> AppResult<i64> {
    conn.execute(
        "INSERT INTO messages (customer_id, to_e164, kind, category, body, params_json, offer_id, episode_id, due_on, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        params![
            customer_id,
            to,
            kind.as_str(),
            if kind.is_marketing() { "marketing" } else { "transactional" },
            body,
            serde_json::to_string(params_).expect("serialise"),
            offer_id,
            episode_id,
            due.iso(),
            now_unix()
        ],
    )?;
    Ok(conn.last_insert_rowid())
}

fn marketing_today(conn: &Connection, today: Ymd) -> AppResult<(i64, i64)> {
    let start = dates::ist_midnight(today);
    let queued: i64 = conn.query_row(
        "SELECT COUNT(*) FROM messages WHERE category = 'marketing' AND due_on = ?1 AND status <> 'cancelled'",
        [today.iso()],
        |r| r.get(0),
    )?;
    let sent: i64 = conn.query_row(
        "SELECT COUNT(*) FROM messages WHERE category = 'marketing' AND status IN ('opened', 'sent') AND sent_at >= ?1",
        [start],
        |r| r.get(0),
    )?;
    Ok((queued, sent))
}

fn business_name(conn: &Connection) -> String {
    billing::business(conn).map(|b| b.name).unwrap_or_default()
}

fn offer_line(label: &str, to: Ymd) -> (String, String) {
    (label.to_string(), short_date(to))
}

// ---------------------------------------------------------------- planner

#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PlanResult {
    pub winbacks: i64,
    pub birthdays: i64,
    pub anniversaries: i64,
    pub returned: i64,
    pub lapsed: i64,
    pub expired: i64,
    pub report_queued: bool,
    pub capped: bool,
    pub reminders: i64,
}

/// Build today's queue. Safe to run any number of times a day.
pub(crate) fn plan(core: &Core, conn: &Connection, today: Ymd) -> AppResult<PlanResult> {
    let s = retention_settings(core, conn)?;
    let m = messaging_settings(conn)?;
    let business = business_name(conn);
    let today_s = today.iso();
    let mut out = PlanResult::default();
    let tx = conn.unchecked_transaction()?;

    // 1. Unsent messages older than 2 days are stale: cancel, free their offers.
    let stale_before = add_days(today, -2).iso();
    out.expired = tx.execute(
        "UPDATE offers SET voided_at = ?2 WHERE redeemed_invoice_id IS NULL AND voided_at IS NULL
           AND id IN (SELECT offer_id FROM messages WHERE status IN ('queued') AND due_on < ?1 AND offer_id IS NOT NULL)",
        params![stale_before, now_unix()],
    )? as i64;
    tx.execute(
        "UPDATE messages SET status = 'cancelled', error = 'Not sent in time' WHERE status = 'queued' AND due_on < ?1",
        [&stale_before],
    )?;
    // Assisted messages opened but never confirmed for 2 days: assume not sent.
    tx.execute(
        "UPDATE messages SET status = 'skipped', error = 'Not confirmed as sent'
         WHERE status = 'opened' AND mode = 'assisted' AND due_on < ?1",
        [&stale_before],
    )?;

    let customers = load_customers(&tx)?;
    let visits = load_visits(&tx, &today_s)?;
    let lapsed = lapsed_set(&tx)?;
    let (mut queued_today, _) = marketing_today(&tx, today)?;
    let cap = s.daily_cap;

    for c in &customers {
        let v = visits.get(&c.id).map(Vec::as_slice).unwrap_or(&[]);
        let last = v.last().copied();

        // 2. Absences ("lapse episodes").
        let open: Option<(i64, String, i64, Option<String>)> = tx
            .query_row(
                "SELECT id, last_visit, nudges, last_nudge_on FROM lapse_episodes WHERE customer_id = ?1 AND closed_on IS NULL",
                [c.id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?;
        let mut open = open;
        if let (Some((eid, ep_last, _, _)), Some(l)) = (&open, last)
            && l.iso() > *ep_last
        {
            // They came back.
            tx.execute(
                    "UPDATE lapse_episodes SET closed_on = (SELECT MIN(date) FROM visits WHERE customer_id = ?2 AND date > ?3),
                            outcome = 'returned' WHERE id = ?1",
                    params![eid, c.id, ep_last],
                )?;
            out.returned += 1;
            open = None;
        }
        let met = last.map(|l| compute(v, today, &s, lapsed.contains(&(c.id, l.iso()))));

        if let Some(met) = &met
            && let Some((eid, _, nudges, last_nudge)) = &open
        {
            let done_nudging = *nudges >= s.max_nudges
                && last_nudge
                    .as_deref()
                    .and_then(Ymd::parse)
                    .is_some_and(|d| dates::days_between(d, today) >= s.lapse_after_days);
            let by_time = met.status == Status::Lapsed;
            if done_nudging || by_time {
                tx.execute(
                    "UPDATE lapse_episodes SET closed_on = ?2, outcome = 'lapsed' WHERE id = ?1",
                    params![eid, today_s],
                )?;
                out.lapsed += 1;
                open = None;
            }
        } else if let (Some(met), Some(last)) = (&met, last)
            && met.status == Status::Overdue
        {
            let exists = tx
                .query_row(
                    "SELECT 1 FROM lapse_episodes WHERE customer_id = ?1 AND last_visit = ?2",
                    params![c.id, last.iso()],
                    |_| Ok(()),
                )
                .optional()?
                .is_some();
            if !exists {
                tx.execute(
                    "INSERT INTO lapse_episodes (customer_id, last_visit, started_on) VALUES (?1, ?2, ?3)",
                    params![c.id, last.iso(), today_s],
                )?;
                let id = tx.last_insert_rowid();
                open = Some((id, last.iso(), 0, None));
            }
        }

        let Some(phone) = c.phone.as_deref() else {
            continue;
        };
        if !c.consent {
            continue;
        }

        // 3. Win-back nudge.
        if let (Some((eid, _, nudges, _)), Some(met)) = (&open, &met)
            && s.winback_enabled
            && met.status == Status::Overdue
            && *nudges < s.max_nudges
            && queued_today < cap
            && winback_allowed(&tx, c.id, today, s.nudge_gap_days)?
        {
            let (offer_id, offer_label, expiry) = match &s.winback_offer {
                Some(t) => {
                    let to = add_days(today, t.validity_days - 1);
                    let (id, code) =
                        create_offer(&tx, c.id, MessageKind::Winback, None, t, today, to)?;
                    let (l, e) = offer_line(&t.label, to);
                    (Some(id), format!("{l} (code {code})"), e)
                }
                None => (None, String::new(), String::new()),
            };
            let body = messaging::render(
                &s.winback_template,
                &Values {
                    name: &c.name,
                    business: &business,
                    offer: &offer_label,
                    expiry: &expiry,
                },
                true,
            );
            let p = vec![c.name.clone(), business.clone(), offer_label, expiry];
            queue_message(
                &tx,
                Some(c.id),
                phone,
                MessageKind::Winback,
                &body,
                &p,
                offer_id,
                Some(*eid),
                today,
            )?;
            queued_today += 1;
            out.winbacks += 1;
        }

        // 4. Birthday and anniversary.
        for (kind, occ, date) in [
            (MessageKind::Birthday, &s.birthday, c.dob),
            (MessageKind::Anniversary, &s.anniversary, c.anniversary),
        ] {
            let Some((d, mo)) = date else { continue };
            if !occ.enabled || queued_today >= cap {
                continue;
            }
            // Today, or yesterday if the app wasn't opened.
            let due = [today, add_days(today, -1)].into_iter().find(|day| {
                [day.y, day.y + 1].iter().any(|y| {
                    occasion_in_year(d, mo, *y)
                        .is_some_and(|o| add_days(o, -occ.days_before) == *day)
                })
            });
            let Some(due_day) = due else { continue };
            let occ_date = [due_day.y, due_day.y + 1]
                .iter()
                .filter_map(|y| occasion_in_year(d, mo, *y))
                .find(|o| add_days(*o, -occ.days_before) == due_day)
                .expect("found above");
            // One greeting per occasion per year, however often the date is edited.
            let already = tx
                .query_row(
                    "SELECT 1 FROM messages WHERE customer_id = ?1 AND kind = ?2 AND substr(due_on, 1, 4) = ?3",
                    params![c.id, kind.as_str(), format!("{:04}", occ_date.y)],
                    |_| Ok(()),
                )
                .optional()?
                .is_some();
            if already {
                continue;
            }
            let mut offer_id = None;
            let (mut offer_label, mut expiry) = (String::new(), String::new());
            if let Some(t) = &occ.offer {
                let has = tx
                    .query_row(
                        "SELECT 1 FROM offers WHERE customer_id = ?1 AND kind = ?2 AND occasion_year = ?3",
                        params![c.id, kind.as_str(), occ_date.y],
                        |_| Ok(()),
                    )
                    .optional()?
                    .is_some();
                if !has {
                    let (from, to) = (add_days(occ_date, -7), add_days(occ_date, 7));
                    let (id, code) =
                        create_offer(&tx, c.id, kind, Some(occ_date.y), t, from.max(today), to)?;
                    offer_id = Some(id);
                    offer_label = format!("{} (code {code})", t.label.trim());
                    expiry = short_date(to);
                }
            }
            let mut template = occ.template.clone();
            if offer_id.is_some() && !template.contains("{offer}") {
                template.push_str(" Your gift: {offer}, valid till {expiry}.");
            }
            let body = messaging::render(
                &template,
                &Values {
                    name: &c.name,
                    business: &business,
                    offer: &offer_label,
                    expiry: &expiry,
                },
                true,
            );
            let p = vec![c.name.clone(), business.clone(), offer_label, expiry];
            queue_message(
                &tx,
                Some(c.id),
                phone,
                kind,
                &body,
                &p,
                offer_id,
                None,
                today,
            )?;
            queued_today += 1;
            if kind == MessageKind::Birthday {
                out.birthdays += 1;
            } else {
                out.anniversaries += 1;
            }
        }
    }
    out.capped = queued_today >= cap;

    // 5. Service reminders (transactional: no offers, no consent needed,
    // but never to anyone who asked us to stop).
    out.reminders = plan_reminders(&tx, today, &business)?;

    // 6. Weekly report to the owner.
    let weekday = ((dates::to_days(today) + 3).rem_euclid(7) + 1) as u32; // 1970-01-01 was a Thursday
    if s.report_to_owner
        && weekday == s.report_weekday
        && let Some(owner) = m.owner_whatsapp.as_deref()
    {
        let exists = tx
            .query_row(
                "SELECT 1 FROM messages WHERE kind = 'report' AND due_on = ?1",
                [&today_s],
                |_| Ok(()),
            )
            .optional()?
            .is_some();
        if !exists {
            let r = weekly_report(core, &tx, today)?;
            let body = report_text(&r, &business);
            queue_message(
                &tx,
                None,
                owner,
                MessageKind::Report,
                &body,
                &[],
                None,
                None,
                today,
            )?;
            out.report_queued = true;
        }
    }
    tx.commit()?;
    Ok(out)
}

/// Membership renewals (7 days before and on the last day), appointments
/// (the day before), clinic follow-ups and boutique alterations (on the day).
fn plan_reminders(conn: &Connection, today: Ymd, business: &str) -> AppResult<i64> {
    let t = today.iso();
    let in7 = add_days(today, 7).iso();
    let tomorrow = add_days(today, 1);
    let tm_from = dates::ist_midnight(tomorrow);
    // kind, ref, customer, phone, name, detail
    let mut rows: Vec<(MessageKind, i64, i64, String, String, String)> = Vec::new();
    let ok_customer = "c.erased_at IS NULL AND c.opted_out_at IS NULL AND c.phone_e164 IS NOT NULL";
    {
        let mut st = conn.prepare(&format!(
            "SELECT m.id, c.id, c.phone_e164, c.name, m.name_snapshot, m.end_on FROM memberships m JOIN customers c ON c.id = m.customer_id
             WHERE m.status = 'active' AND m.covers_item_id IS NULL AND m.end_on IN (?1, ?2) AND {ok_customer}
               AND NOT EXISTS (SELECT 1 FROM memberships n WHERE n.customer_id = m.customer_id AND n.item_id = m.item_id
                               AND n.status <> 'cancelled' AND n.start_on > m.end_on)"
        ))?;
        let found = st.query_map(params![t, in7], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, String>(5)?,
            ))
        })?;
        for r in found {
            let (mid, cid, phone, name, plan, end) = r?;
            let end_d = Ymd::parse(&end).map(short_date).unwrap_or(end);
            rows.push((
                MessageKind::Renewal,
                mid,
                cid,
                phone,
                name,
                format!("{plan} ends on {end_d}"),
            ));
        }
    }
    {
        let mut st = conn.prepare(&format!(
            "SELECT a.id, c.id, c.phone_e164, c.name, a.starts_at FROM appointments a JOIN customers c ON c.id = a.customer_id
             WHERE a.status = 'booked' AND a.starts_at >= ?1 AND a.starts_at < ?2 AND {ok_customer}"
        ))?;
        let found = st.query_map(params![tm_from, tm_from + 86_400], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, i64>(4)?,
            ))
        })?;
        for r in found {
            let (aid, cid, phone, name, at) = r?;
            rows.push((
                MessageKind::Appointment,
                aid,
                cid,
                phone,
                name,
                format!("{} at {}", short_date(tomorrow), dates::ist_time(at)),
            ));
        }
    }
    for (kind, col) in [
        (MessageKind::Followup, "follow_up_on"),
        (MessageKind::Alteration, "alteration_due"),
    ] {
        let mut st = conn.prepare(&format!(
            "SELECT i.id, c.id, c.phone_e164, c.name FROM invoice_extras x JOIN invoices i ON i.id = x.invoice_id
             JOIN customers c ON c.id = i.customer_id
             WHERE x.{col} = ?1 AND i.status = 'final' AND {ok_customer}"
        ))?;
        let found = st.query_map([&t], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
            ))
        })?;
        for r in found {
            let (iid, cid, phone, name) = r?;
            rows.push((kind, iid, cid, phone, name, String::new()));
        }
    }
    let mut n = 0;
    for (kind, ref_id, cid, phone, name, detail) in rows {
        let exists = conn
            .query_row(
                "SELECT 1 FROM messages WHERE kind = ?1 AND ref_id = ?2 AND due_on = ?3",
                params![kind.as_str(), ref_id, t],
                |_| Ok(()),
            )
            .optional()?
            .is_some();
        if exists {
            continue;
        }
        let body = messaging::reminder_text(kind, &name, business, &detail);
        let p = vec![name.clone(), business.to_string(), detail];
        let id = queue_message(conn, Some(cid), &phone, kind, &body, &p, None, None, today)?;
        conn.execute(
            "UPDATE messages SET ref_id = ?2 WHERE id = ?1",
            params![id, ref_id],
        )?;
        n += 1;
    }
    Ok(n)
}

/// At most one win-back per customer per `gap` days: anything sent, failed,
/// skipped or still waiting in that time counts (only cancelled ones don't).
fn winback_allowed(conn: &Connection, customer_id: i64, today: Ymd, gap: i64) -> AppResult<bool> {
    let since = add_days(today, -(gap - 1)).iso();
    let recent = conn
        .query_row(
            "SELECT 1 FROM messages WHERE customer_id = ?1 AND kind = 'winback'
               AND (status IN ('queued', 'opened') OR (status <> 'cancelled' AND due_on >= ?2))",
            params![customer_id, since],
            |_| Ok(()),
        )
        .optional()?
        .is_some();
    Ok(!recent)
}

// ---------------------------------------------------------------- report

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AtRiskRow {
    pub customer_id: i64,
    pub name: String,
    pub phone: String,
    pub last_visit: String,
    pub days_since: i64,
    pub usual_gap_days: Option<i64>,
    pub total_spend_paise: i64,
    pub status: Status,
    pub wa_link: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpcomingOccasion {
    pub customer_id: i64,
    pub name: String,
    pub kind: MessageKind,
    pub date: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WeeklyReport {
    pub date: String,
    pub at_risk: Vec<AtRiskRow>,
    pub overdue_count: i64,
    pub lapsed_count: i64,
    pub nudges_sent: i64,
    pub came_back: i64,
    pub revenue_recovered_paise: i64,
    pub revenue_recovered_30d_paise: i64,
    pub upcoming: Vec<UpcomingOccasion>,
    pub cloud_sent_this_month: i64,
}

/// Win-backs sent in [from, to): how many customers came back within the
/// offer's validity, and what they spent in that time.
fn recovered(
    conn: &Connection,
    from: Ymd,
    to: Ymd,
    validity_default: i64,
) -> AppResult<(i64, i64, i64)> {
    let mut st = conn.prepare(
        "SELECT m.customer_id, m.sent_at, o.valid_to FROM messages m LEFT JOIN offers o ON o.id = m.offer_id
         WHERE m.kind = 'winback' AND m.status = 'sent' AND m.sent_at >= ?1 AND m.sent_at < ?2",
    )?;
    let rows: Vec<(Option<i64>, i64, Option<String>)> = st
        .query_map(
            params![dates::ist_midnight(from), dates::ist_midnight(to)],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?
        .collect::<Result<_, _>>()?;
    let (mut back, mut revenue) = (0, 0);
    for (cid, sent_at, valid_to) in &rows {
        let Some(cid) = cid else { continue };
        let start = dates::ist_date(*sent_at);
        let end = valid_to
            .clone()
            .unwrap_or_else(|| add_days(start, validity_default - 1).iso());
        let spent: (i64, i64) = conn.query_row(
            "SELECT COUNT(*), COALESCE(SUM(total_paise), 0) FROM invoices
             WHERE customer_id = ?1 AND doc_type <> 'credit_note' AND status = 'final'
               AND created_at >= ?2 AND business_date <= ?3",
            params![cid, sent_at, end],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        if spent.0 > 0 {
            back += 1;
            revenue += spent.1;
        }
    }
    Ok((rows.len() as i64, back, revenue))
}

/// Win-backs sent in [from, to): (sent, came back, revenue recovered).
pub(crate) fn recovered_between(
    conn: &Connection,
    from: Ymd,
    to: Ymd,
    s: &RetentionSettings,
) -> AppResult<(i64, i64, i64)> {
    recovered(
        conn,
        from,
        to,
        s.winback_offer.as_ref().map_or(14, |o| o.validity_days),
    )
}

pub(crate) fn weekly_report(core: &Core, conn: &Connection, today: Ymd) -> AppResult<WeeklyReport> {
    let s = retention_settings(core, conn)?;
    let customers = load_customers(conn)?;
    let visits = load_visits(conn, &today.iso())?;
    let spend = load_spend(conn)?;
    let lapsed = lapsed_set(conn)?;
    let mut at_risk = Vec::new();
    let (mut overdue_count, mut lapsed_count) = (0, 0);
    let mut upcoming = Vec::new();
    for c in &customers {
        if let Some(v) = visits.get(&c.id).filter(|v| !v.is_empty()) {
            let last = *v.last().expect("non-empty");
            let met = compute(v, today, &s, lapsed.contains(&(c.id, last.iso())));
            match met.status {
                Status::Overdue => overdue_count += 1,
                Status::Lapsed => lapsed_count += 1,
                _ => {}
            }
            if met.regular && matches!(met.status, Status::AtRisk | Status::Overdue) {
                let phone = c.phone.clone().unwrap_or_default();
                at_risk.push(AtRiskRow {
                    customer_id: c.id,
                    name: c.name.clone(),
                    wa_link: messaging::wa_link(&phone, None),
                    phone,
                    last_visit: last.iso(),
                    days_since: met.days_since.unwrap_or(0),
                    usual_gap_days: met.median_gap_days,
                    total_spend_paise: spend.get(&c.id).copied().unwrap_or(0),
                    status: met.status,
                });
            }
        }
        for (kind, date) in [
            (MessageKind::Birthday, c.dob),
            (MessageKind::Anniversary, c.anniversary),
        ] {
            let Some((d, m)) = date else { continue };
            for i in 0..7 {
                let day = add_days(today, i);
                if occasion_in_year(d, m, day.y) == Some(day) {
                    upcoming.push(UpcomingOccasion {
                        customer_id: c.id,
                        name: c.name.clone(),
                        kind,
                        date: day.iso(),
                    });
                }
            }
        }
    }
    at_risk.sort_by(|a, b| {
        b.total_spend_paise
            .cmp(&a.total_spend_paise)
            .then(a.name.cmp(&b.name))
    });
    upcoming.sort_by(|a, b| a.date.cmp(&b.date));
    let validity = s.winback_offer.as_ref().map_or(14, |o| o.validity_days);
    let tomorrow = add_days(today, 1);
    let (nudges_sent, came_back, revenue) =
        recovered(conn, add_days(today, -6), tomorrow, validity)?;
    let (_, _, revenue30) = recovered(conn, add_days(today, -29), tomorrow, validity)?;
    let month_start = Ymd {
        y: today.y,
        m: today.m,
        d: 1,
    };
    let cloud_sent_this_month: i64 = conn.query_row(
        "SELECT COUNT(*) FROM messages WHERE mode = 'cloud' AND status = 'sent' AND sent_at >= ?1",
        [dates::ist_midnight(month_start)],
        |r| r.get(0),
    )?;
    Ok(WeeklyReport {
        date: today.iso(),
        at_risk,
        overdue_count,
        lapsed_count,
        nudges_sent,
        came_back,
        revenue_recovered_paise: revenue,
        revenue_recovered_30d_paise: revenue30,
        upcoming,
        cloud_sent_this_month,
    })
}

fn rupees(p: i64) -> String {
    format!("Rs {}", p / 100)
}

fn report_text(r: &WeeklyReport, business: &str) -> String {
    let mut t = format!("{} weekly summary\n", messaging::clean_value(business, 60));
    t.push_str(&format!(
        "Win-back messages last week: {}. Came back: {}. Revenue recovered: {}.\n",
        r.nudges_sent,
        r.came_back,
        rupees(r.revenue_recovered_paise)
    ));
    t.push_str(&format!(
        "Regulars you're about to lose: {}\n",
        r.at_risk.len()
    ));
    for a in r.at_risk.iter().take(10) {
        t.push_str(&format!(
            "- {} (last visit {} days ago, spent {})\n",
            messaging::clean_value(&a.name, 40),
            a.days_since,
            rupees(a.total_spend_paise)
        ));
    }
    if !r.upcoming.is_empty() {
        t.push_str(&format!(
            "Birthdays/anniversaries this week: {}\n",
            r.upcoming.len()
        ));
    }
    t.chars().take(1000).collect()
}

// ---------------------------------------------------------------- queue API types

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QueueItem {
    pub id: i64,
    pub customer_id: Option<i64>,
    pub name: String,
    pub phone: String,
    pub kind: MessageKind,
    pub body: String,
    pub status: String,
    pub mode: Option<String>,
    pub error: Option<String>,
    pub due_on: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QueueView {
    pub items: Vec<QueueItem>,
    pub mode: MessagingMode,
    pub quiet_now: bool,
    pub quiet_message: Option<String>,
    pub sent_today: i64,
    pub daily_cap: i64,
    pub plan: PlanResult,
    pub cloud_paused: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CloudSendSummary {
    pub sent: i64,
    pub failed: i64,
    pub retry_later: i64,
    pub stopped: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CloudSetup {
    pub phone_number_id: String,
    pub waba_id: String,
    pub language: String,
    pub template_winback: String,
    pub template_birthday: String,
    pub template_anniversary: String,
    #[serde(default)]
    pub template_report: String,
    #[serde(default)]
    pub template_reminder: String,
    /// Empty = keep the saved token.
    #[serde(default)]
    pub token: String,
}

fn quiet_message(m: &MessagingSettings) -> String {
    format!(
        "It's quiet hours ({} to {}). Messages can be sent after {}.",
        hhmm(m.quiet_start_min),
        hhmm(m.quiet_end_min),
        hhmm(m.quiet_end_min)
    )
}

/// Everything a send must satisfy right now (both modes).
fn check_sendable(
    conn: &Connection,
    s: &RetentionSettings,
    m: &MessagingSettings,
    id: i64,
    now: i64,
) -> AppResult<(String, String, String, Option<i64>)> {
    type Row = (Option<i64>, Option<String>, String, String, String);
    let row: Option<Row> = conn
        .query_row(
            "SELECT customer_id, to_e164, kind, category, status FROM messages WHERE id = ?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )
        .optional()?;
    let Some((cid, to, kind, category, status)) = row else {
        return Err(AppError::validation("That message is gone."));
    };
    if !matches!(status.as_str(), "queued" | "opened") {
        return Err(AppError::validation("That message was already dealt with."));
    }
    let to = to.ok_or_else(|| AppError::validation("That message is gone."))?;
    if in_quiet_hours(m, now) {
        return Err(AppError::Validation(quiet_message(m)));
    }
    if category == "marketing" {
        let cid = cid.ok_or_else(|| AppError::Internal("marketing without customer".into()))?;
        let ok = conn
            .query_row(
                "SELECT 1 FROM customers WHERE id = ?1 AND marketing_consent = 1 AND opted_out_at IS NULL AND erased_at IS NULL",
                [cid],
                |_| Ok(()),
            )
            .optional()?
            .is_some();
        if !ok {
            conn.execute(
                "UPDATE messages SET status = 'cancelled', error = 'No consent' WHERE id = ?1",
                [id],
            )?;
            return Err(AppError::validation(
                "This customer has stopped messages, so it wasn't sent.",
            ));
        }
        let (_, sent_today) = marketing_today(conn, dates::ist_date(now))?;
        if status == "queued" && sent_today >= s.daily_cap {
            return Err(AppError::Validation(format!(
                "Today's limit of {} messages is reached. The rest can go tomorrow.",
                s.daily_cap
            )));
        }
        if kind == "winback" {
            let since = now - (s.nudge_gap_days - 1) * 86_400 - 86_400;
            let recent = conn
                .query_row(
                    "SELECT 1 FROM messages WHERE customer_id = ?1 AND kind = 'winback' AND status = 'sent'
                       AND sent_at >= ?2 AND id <> ?3",
                    params![cid, since, id],
                    |_| Ok(()),
                )
                .optional()?
                .is_some();
            if recent {
                conn.execute("UPDATE messages SET status = 'cancelled', error = 'Too soon after the last one' WHERE id = ?1", [id])?;
                return Err(AppError::validation(
                    "This customer already got a win-back message recently.",
                ));
            }
        }
    }
    let body: String = conn.query_row("SELECT body FROM messages WHERE id = ?1", [id], |r| {
        r.get(0)
    })?;
    Ok((to, body, kind, cid))
}

pub(crate) fn mark_sent(conn: &Connection, id: i64, at: i64, user_id: i64) -> AppResult<()> {
    conn.execute(
        "UPDATE messages SET status = 'sent', sent_at = ?2, sent_by = ?3 WHERE id = ?1",
        params![id, at, user_id],
    )?;
    after_sent(conn, id, dates::ist_date(at))?;
    audit::append(
        conn,
        Some(user_id),
        "message.sent",
        "message",
        &id.to_string(),
        json!({"mode": "assisted"}),
    )?;
    Ok(())
}

/// After a message is confirmed sent: count the nudge.
fn after_sent(conn: &Connection, id: i64, today: Ymd) -> AppResult<()> {
    conn.execute(
        "UPDATE lapse_episodes SET nudges = min(nudges + 1, 2), last_nudge_on = ?2
         WHERE id = (SELECT episode_id FROM messages WHERE id = ?1 AND kind = 'winback') AND closed_on IS NULL",
        params![id, today.iso()],
    )?;
    Ok(())
}

fn void_offer_of(conn: &Connection, id: i64) -> AppResult<()> {
    conn.execute(
        "UPDATE offers SET voided_at = ?2 WHERE id = (SELECT offer_id FROM messages WHERE id = ?1)
           AND redeemed_invoice_id IS NULL AND voided_at IS NULL",
        params![id, now_unix()],
    )?;
    Ok(())
}

// ---------------------------------------------------------------- Core methods

impl Core {
    /// Today's queue (plans first, so it's always up to date).
    pub fn messages_queue(&self) -> AppResult<QueueView> {
        self.require(Permission::Billing)?;
        let conn = self.conn();
        let now = now_unix();
        let today = dates::ist_date(now);
        let plan = plan(self, &conn, today)?;
        let s = retention_settings(self, &conn)?;
        let m = messaging_settings(&conn)?;
        let mut st = conn.prepare(
            "SELECT m.id, m.customer_id, COALESCE(c.name, 'You (owner)'), m.to_e164, m.kind, m.body, m.status, m.mode, m.error, m.due_on
             FROM messages m LEFT JOIN customers c ON c.id = m.customer_id
             WHERE m.status IN ('queued', 'opened') OR (m.status IN ('failed') AND m.due_on >= ?1)
                OR (m.status = 'sent' AND m.sent_at >= ?2)
             ORDER BY CASE m.status WHEN 'opened' THEN 0 WHEN 'queued' THEN 1 WHEN 'failed' THEN 2 ELSE 3 END, m.id",
        )?;
        let items = st
            .query_map(
                params![add_days(today, -2).iso(), dates::ist_midnight(today)],
                |r| {
                    let kind: String = r.get(4)?;
                    Ok(QueueItem {
                        id: r.get(0)?,
                        customer_id: r.get(1)?,
                        name: r.get(2)?,
                        phone: r.get::<_, Option<String>>(3)?.unwrap_or_default(),
                        kind: serde_json::from_value(json!(kind)).unwrap_or(MessageKind::Report),
                        body: r.get(5)?,
                        status: r.get(6)?,
                        mode: r.get(7)?,
                        error: r.get(8)?,
                        due_on: r.get(9)?,
                    })
                },
            )?
            .collect::<Result<Vec<_>, _>>()?;
        let (_, sent_today) = marketing_today(&conn, today)?;
        let quiet_now = in_quiet_hours(&m, now);
        Ok(QueueView {
            items,
            mode: m.mode,
            quiet_now,
            quiet_message: quiet_now.then(|| quiet_message(&m)),
            sent_today,
            daily_cap: s.daily_cap,
            plan,
            cloud_paused: cloud_config(&conn)?.and_then(|c| c.paused_reason),
        })
    }

    /// Assisted send: checks every rule, marks the message opened and
    /// returns the `https://wa.me/…` link for the shell to open.
    pub fn message_open(&self, id: i64) -> AppResult<String> {
        let me = self.require(Permission::Billing)?;
        let conn = self.conn();
        let now = now_unix();
        let s = retention_settings(self, &conn)?;
        let m = messaging_settings(&conn)?;
        let (to, body, _, _) = check_sendable(&conn, &s, &m, id, now)?;
        let link = messaging::wa_link(&to, Some(&body))
            .ok_or_else(|| AppError::validation("That number isn't valid."))?;
        conn.execute(
            "UPDATE messages SET status = 'opened', mode = 'assisted', sent_at = ?2, sent_by = ?3 WHERE id = ?1",
            params![id, now, me.user_id],
        )?;
        Ok(link)
    }

    /// Assisted send: staff confirm whether they pressed Send in WhatsApp.
    pub fn message_mark(&self, id: i64, sent: bool) -> AppResult<()> {
        let me = self.require(Permission::Billing)?;
        let conn = self.conn();
        let now = now_unix();
        let tx = conn.unchecked_transaction()?;
        let status: Option<String> = tx
            .query_row("SELECT status FROM messages WHERE id = ?1", [id], |r| {
                r.get(0)
            })
            .optional()?;
        match (status.as_deref(), sent) {
            (Some("opened"), true) => mark_sent(&tx, id, now, me.user_id)?,
            (Some("opened" | "queued" | "failed"), false) => {
                tx.execute("UPDATE messages SET status = 'skipped' WHERE id = ?1", [id])?;
                void_offer_of(&tx, id)?;
            }
            (Some("queued"), true) => {
                return Err(AppError::validation("Press Send first to open WhatsApp."));
            }
            _ => return Err(AppError::validation("That message was already dealt with.")),
        }
        tx.commit()?;
        Ok(())
    }

    /// Cloud mode: send everything that's due, within all limits. Network
    /// calls happen without holding the database lock.
    pub fn messages_send_due(
        &self,
        transport: &dyn CloudTransport,
        secrets: &dyn SecretStore,
    ) -> AppResult<CloudSendSummary> {
        let me = self.require(Permission::Billing)?;
        let mut sum = CloudSendSummary {
            sent: 0,
            failed: 0,
            retry_later: 0,
            stopped: None,
        };
        let (cfg, token, ids) = {
            let conn = self.conn();
            let m = messaging_settings(&conn)?;
            if m.mode != MessagingMode::Automatic {
                return Err(AppError::validation(
                    "Automatic sending is off. Use the Send buttons.",
                ));
            }
            let Some(cfg) = cloud_config(&conn)? else {
                return Err(AppError::validation("Connect WhatsApp in Settings first."));
            };
            if let Some(r) = cfg.paused_reason.clone() {
                return Err(AppError::Validation(r));
            }
            let Some(token) = secrets.get()? else {
                return Err(AppError::validation(
                    "The WhatsApp token is missing. Enter it in Settings → WhatsApp.",
                ));
            };
            let now = now_unix();
            plan(self, &conn, dates::ist_date(now))?;
            // A cloud send that never finished (crash) is not retried blindly:
            // it might have gone out.
            conn.execute(
                "UPDATE messages SET status = 'failed', error = 'Interrupted. Check WhatsApp before sending again.'
                 WHERE status = 'opened' AND mode = 'cloud' AND sent_at < ?1",
                [now - 600],
            )?;
            let mut st = conn.prepare(
                "SELECT id FROM messages WHERE status = 'queued' AND due_on <= ?1 AND (next_try_at IS NULL OR next_try_at <= ?2)
                 ORDER BY id LIMIT 250",
            )?;
            let ids: Vec<i64> = st
                .query_map(params![dates::ist_date(now).iso(), now], |r| r.get(0))?
                .collect::<Result<_, _>>()?;
            (cfg, token, ids)
        };
        for id in ids {
            // Claim under the lock, after re-checking every rule.
            let claimed = {
                let conn = self.conn();
                let now = now_unix();
                let s = retention_settings(self, &conn)?;
                let m = messaging_settings(&conn)?;
                match check_sendable(&conn, &s, &m, id, now) {
                    Ok((to, _, kind, _)) => {
                        let params_json: String = conn.query_row(
                            "SELECT params_json FROM messages WHERE id = ?1",
                            [id],
                            |r| r.get(0),
                        )?;
                        conn.execute(
                            "UPDATE messages SET status = 'opened', mode = 'cloud', sent_at = ?2, sent_by = ?3, attempts = attempts + 1 WHERE id = ?1",
                            params![id, now, me.user_id],
                        )?;
                        Some((to, kind, params_json))
                    }
                    Err(AppError::Validation(msg))
                        if msg.contains("quiet hours") || msg.contains("limit") =>
                    {
                        sum.stopped = Some(msg);
                        break;
                    }
                    Err(_) => None,
                }
            };
            let Some((to, kind, params_json)) = claimed else {
                continue;
            };
            let template = match kind.as_str() {
                "winback" => &cfg.template_winback,
                "birthday" => &cfg.template_birthday,
                "anniversary" => &cfg.template_anniversary,
                "report" => &cfg.template_report,
                _ => &cfg.template_reminder,
            };
            let ps: Vec<String> = serde_json::from_str(&params_json).unwrap_or_default();
            let outcome = if template.is_empty() {
                SendOutcome::Failed {
                    reason: "No approved WhatsApp template is set for this kind of message.".into(),
                }
            } else {
                messaging::classify(transport.call(&CloudRequest {
                    path: format!("{}/messages", cfg.phone_number_id),
                    body: Some(messaging::template_body(&to, template, &cfg.language, &ps)),
                    token: token.clone(),
                }))
            };
            let conn = self.conn();
            let now = now_unix();
            match outcome {
                SendOutcome::Sent { provider_id } => {
                    let tx = conn.unchecked_transaction()?;
                    tx.execute(
                        "UPDATE messages SET status = 'sent', sent_at = ?2, provider_id = ?3, error = NULL WHERE id = ?1",
                        params![id, now, provider_id],
                    )?;
                    after_sent(&tx, id, dates::ist_date(now))?;
                    tx.commit()?;
                    sum.sent += 1;
                }
                SendOutcome::Retry { reason } => {
                    let attempts: i64 =
                        conn.query_row("SELECT attempts FROM messages WHERE id = ?1", [id], |r| {
                            r.get(0)
                        })?;
                    if attempts >= 5 {
                        conn.execute(
                            "UPDATE messages SET status = 'failed', error = ?2 WHERE id = ?1",
                            params![id, reason],
                        )?;
                        sum.failed += 1;
                    } else {
                        // Back off: 5, 10, 20, 40 minutes.
                        let wait = 300 * (1 << (attempts - 1).clamp(0, 3));
                        conn.execute(
                            "UPDATE messages SET status = 'queued', error = ?2, next_try_at = ?3, sent_at = NULL, sent_by = NULL WHERE id = ?1",
                            params![id, reason, now + wait],
                        )?;
                        sum.retry_later += 1;
                    }
                }
                SendOutcome::Failed { reason } => {
                    conn.execute(
                        "UPDATE messages SET status = 'failed', error = ?2 WHERE id = ?1",
                        params![id, reason],
                    )?;
                    sum.failed += 1;
                }
                SendOutcome::AuthFailed { reason } => {
                    conn.execute(
                        "UPDATE messages SET status = 'queued', error = ?2, sent_at = NULL, sent_by = NULL WHERE id = ?1",
                        params![id, reason],
                    )?;
                    let mut c = cfg.clone();
                    c.paused_reason = Some(reason.clone());
                    db::set_setting(
                        &conn,
                        "cloud",
                        &serde_json::to_string(&c).expect("serialise"),
                    )?;
                    audit::append(
                        &conn,
                        Some(me.user_id),
                        "cloud.paused",
                        "settings",
                        "",
                        json!({}),
                    )?;
                    sum.stopped = Some(reason);
                    break;
                }
            }
        }
        Ok(sum)
    }

    pub fn weekly_report(&self) -> AppResult<WeeklyReport> {
        self.require(Permission::ViewReports)?;
        let conn = self.conn();
        let today = dates::ist_date(now_unix());
        plan(self, &conn, today)?;
        weekly_report(self, &conn, today)
    }

    pub fn retention_settings_get(&self) -> AppResult<RetentionSettings> {
        self.require(Permission::ViewReports)?;
        retention_settings(self, &self.conn())
    }

    pub fn retention_settings_update(&self, s: RetentionSettings) -> AppResult<RetentionSettings> {
        let me = self.require(Permission::ManageSecurity)?;
        s.validate().map_err(AppError::Validation)?;
        if self.is_clinic()
            && (s.winback_offer.is_some()
                || s.birthday.offer.is_some()
                || s.anniversary.offer.is_some())
        {
            return Err(AppError::validation(
                "Clinics can't attach offers to messages.",
            ));
        }
        let conn = self.conn();
        let tx = conn.unchecked_transaction()?;
        db::set_setting(
            &tx,
            "retention",
            &serde_json::to_string(&s).expect("serialise"),
        )?;
        audit::append(
            &tx,
            Some(me.user_id),
            "settings.retention",
            "settings",
            "",
            json!({"daily_cap": s.daily_cap, "winback": s.winback_enabled}),
        )?;
        tx.commit()?;
        Ok(s)
    }

    fn is_clinic(&self) -> bool {
        profiles::json(self.business_type())["messagingRestrictions"]["noHealthDetails"]
            .as_bool()
            .unwrap_or(false)
    }

    pub fn messaging_settings_get(&self) -> AppResult<(MessagingSettings, Option<CloudConfig>)> {
        self.require(Permission::ViewReports)?;
        let conn = self.conn();
        Ok((messaging_settings(&conn)?, cloud_config(&conn)?))
    }

    /// Quiet hours, owner number and sending mode. Switching to automatic
    /// needs a working Cloud API connection first.
    pub fn messaging_settings_update(&self, m: MessagingSettings) -> AppResult<MessagingSettings> {
        let me = self.require(Permission::ManageSecurity)?;
        let mut check = m.clone();
        check.mode = MessagingMode::Assisted;
        let mut v = crate::setup::validate_messaging(&check).map_err(AppError::Fields)?;
        v.mode = m.mode;
        let conn = self.conn();
        if v.mode == MessagingMode::Automatic {
            let ok = cloud_config(&conn)?
                .is_some_and(|c| c.paused_reason.is_none() && !c.token_hint.is_empty());
            if !ok {
                return Err(AppError::validation(
                    "Connect WhatsApp (Cloud API) first, then switch to automatic.",
                ));
            }
        }
        let tx = conn.unchecked_transaction()?;
        db::set_setting(
            &tx,
            "messaging",
            &serde_json::to_string(&v).expect("serialise"),
        )?;
        audit::append(
            &tx,
            Some(me.user_id),
            "settings.messaging",
            "settings",
            "",
            json!({"mode": v.mode}),
        )?;
        tx.commit()?;
        Ok(v)
    }

    /// Save the Cloud API connection. The token goes to the secret store
    /// (Credential Manager) and is checked with a harmless read call first.
    pub fn cloud_connect(
        &self,
        setup: CloudSetup,
        transport: &dyn CloudTransport,
        secrets: &dyn SecretStore,
    ) -> AppResult<CloudConfig> {
        let me = self.require(Permission::ManageSecurity)?;
        if !messaging::valid_meta_id(&setup.phone_number_id)
            || !messaging::valid_meta_id(&setup.waba_id)
        {
            return Err(AppError::validation(
                "Phone number ID and WhatsApp Business Account ID are numbers from Meta's WhatsApp Manager.",
            ));
        }
        if !messaging::valid_lang(&setup.language) {
            return Err(AppError::validation(
                "Language code looks like \"en\" or \"en_US\".",
            ));
        }
        for t in [
            &setup.template_winback,
            &setup.template_birthday,
            &setup.template_anniversary,
        ] {
            if !t.is_empty() && !messaging::valid_template_name(t) {
                return Err(AppError::validation(
                    "Template names use small letters, numbers and _ only (as in WhatsApp Manager).",
                ));
            }
        }
        if [&setup.template_report, &setup.template_reminder]
            .iter()
            .any(|t| !t.is_empty() && !messaging::valid_template_name(t))
        {
            return Err(AppError::validation(
                "Template names use small letters, numbers and _ only (as in WhatsApp Manager).",
            ));
        }
        let new_token = setup.token.trim();
        let token = if new_token.is_empty() {
            secrets
                .get()?
                .ok_or_else(|| AppError::validation("Paste the access token."))?
        } else {
            if new_token.len() > 1024
                || !new_token
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
            {
                return Err(AppError::validation(
                    "That doesn't look like a WhatsApp access token.",
                ));
            }
            Zeroizing::new(new_token.to_string())
        };
        // Check the token can see this phone number (GET, sends nothing).
        let r = transport.call(&CloudRequest {
            path: format!("{}?fields=display_phone_number", setup.phone_number_id),
            body: None,
            token: token.clone(),
        });
        match r {
            Ok(resp) if (200..300).contains(&resp.status) => {}
            Ok(resp) if resp.status == 401 || resp.body.contains("\"code\":190") => {
                return Err(AppError::validation(
                    "Meta didn't accept that token. Check it and try again.",
                ));
            }
            Ok(_) => {
                return Err(AppError::validation(
                    "Meta couldn't find that phone number ID for this token.",
                ));
            }
            Err(_) => {
                return Err(AppError::validation(
                    "Couldn't reach WhatsApp. Check the internet connection.",
                ));
            }
        }
        if !new_token.is_empty() {
            secrets.set(new_token)?;
        }
        let hint: String = token
            .chars()
            .rev()
            .take(4)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        let cfg = CloudConfig {
            phone_number_id: setup.phone_number_id,
            waba_id: setup.waba_id,
            language: setup.language,
            template_winback: setup.template_winback,
            template_birthday: setup.template_birthday,
            template_anniversary: setup.template_anniversary,
            template_report: setup.template_report,
            template_reminder: setup.template_reminder,
            token_hint: hint,
            paused_reason: None,
        };
        let conn = self.conn();
        db::set_setting(
            &conn,
            "cloud",
            &serde_json::to_string(&cfg).expect("serialise"),
        )?;
        audit::append(
            &conn,
            Some(me.user_id),
            "cloud.connected",
            "settings",
            "",
            json!({"token_replaced": !new_token.is_empty()}),
        )?;
        Ok(cfg)
    }

    pub fn cloud_disconnect(&self, secrets: &dyn SecretStore) -> AppResult<()> {
        let me = self.require(Permission::ManageSecurity)?;
        secrets.delete()?;
        let conn = self.conn();
        let tx = conn.unchecked_transaction()?;
        tx.execute("DELETE FROM settings WHERE key = 'cloud'", [])?;
        let mut m = messaging_settings(&tx)?;
        m.mode = MessagingMode::Assisted;
        db::set_setting(
            &tx,
            "messaging",
            &serde_json::to_string(&m).expect("serialise"),
        )?;
        audit::append(
            &tx,
            Some(me.user_id),
            "cloud.disconnected",
            "settings",
            "",
            json!({}),
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Link to open a personal WhatsApp chat (no text) from the report.
    pub fn customer_chat_link(&self, customer_id: i64) -> AppResult<String> {
        self.require(Permission::ViewReports)?;
        let conn = self.conn();
        let phone: Option<String> = conn
            .query_row(
                "SELECT phone_e164 FROM customers WHERE id = ?1 AND erased_at IS NULL",
                [customer_id],
                |r| r.get(0),
            )
            .optional()?
            .flatten();
        phone
            .and_then(|p| messaging::wa_link(&p, None))
            .ok_or_else(|| AppError::validation("No number for this customer."))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> Ymd {
        Ymd::parse(s).unwrap()
    }

    fn settings() -> RetentionSettings {
        RetentionSettings {
            regular_window_days: 120,
            regular_min_visits: 3,
            overdue_days: Some(45),
            min_gap_floor_days: 14,
            nudge_gap_days: 30,
            max_nudges: 2,
            lapse_after_days: 30,
            daily_cap: 50,
            winback_enabled: true,
            winback_offer: None,
            winback_template: "Hi {name}".into(),
            birthday: Occasion {
                enabled: true,
                days_before: 0,
                offer: None,
                template: "HB {name}".into(),
            },
            anniversary: Occasion {
                enabled: true,
                days_before: 0,
                offer: None,
                template: "HA {name}".into(),
            },
            report_weekday: 1,
            report_to_owner: false,
        }
    }

    #[test]
    fn classification_follows_the_spec() {
        let s = settings();
        // Every 30 days: median 30 → expected +30, overdue at max(45, 45) = 45.
        let v = [
            d("2026-06-01"),
            d("2026-07-01"),
            d("2026-07-31"),
            d("2026-08-30"),
        ];
        let at = |day: &str| compute(&v, d(day), &s, false);
        assert_eq!(at("2026-09-15").status, Status::Active);
        assert!(at("2026-09-15").regular);
        assert_eq!(at("2026-09-29").status, Status::Active); // exactly the expected day
        assert_eq!(at("2026-09-30").status, Status::AtRisk);
        assert_eq!(at("2026-10-13").status, Status::AtRisk); // 44 days
        assert_eq!(at("2026-10-14").status, Status::Overdue); // 45 days
        assert_eq!(at("2026-12-12").status, Status::Overdue); // 104 days
        assert_eq!(at("2026-12-13").status, Status::Lapsed); // 45 + 30 + 30 = 105
        // Long gaps raise the overdue line: median 60 → 1.5 × 60 = 90.
        let slow = [d("2026-01-01"), d("2026-03-02"), d("2026-05-01")];
        assert_eq!(
            compute(&slow, d("2026-07-29"), &s, false).status,
            Status::AtRisk
        );
        assert_eq!(
            compute(&slow, d("2026-07-30"), &s, false).status,
            Status::Overdue
        );
        // One visit: "new" until overdue.
        assert_eq!(
            compute(&[d("2026-09-01")], d("2026-09-20"), &s, false).status,
            Status::New
        );
        assert_eq!(
            compute(&[d("2026-09-01")], d("2026-10-16"), &s, false).status,
            Status::Overdue
        );
        // A closed-lapsed absence wins.
        assert_eq!(
            compute(&v, d("2026-10-20"), &s, true).status,
            Status::Lapsed
        );
        // No overdue threshold (clinic): never overdue or lapsed.
        let mut c = s.clone();
        c.overdue_days = None;
        assert_eq!(
            compute(&v, d("2027-12-01"), &c, false).status,
            Status::AtRisk
        );
    }

    #[test]
    fn feb_29_and_quiet_hours() {
        assert_eq!(occasion_in_year(29, 2, 2027), Some(d("2027-02-28")));
        assert_eq!(occasion_in_year(29, 2, 2028), Some(d("2028-02-29")));
        let m = MessagingSettings::default(); // quiet 8 pm – 10 am
        let at = |h: i64, mi: i64| dates::ist_midnight(d("2026-12-10")) + h * 3600 + mi * 60;
        assert!(in_quiet_hours(&m, at(9, 59)));
        assert!(!in_quiet_hours(&m, at(10, 0)));
        assert!(!in_quiet_hours(&m, at(19, 59)));
        assert!(in_quiet_hours(&m, at(20, 0)));
        assert!(in_quiet_hours(&m, at(2, 0)));
        assert_eq!(hhmm(20 * 60), "8 pm");
        assert_eq!(hhmm(10 * 60 + 30), "10:30 am");
    }
}
