//! Customer management: list with retention status, profile, edits,
//! consent and opt-out, erasure, and gym check-in.

use crate::app::Core;
use crate::audit;
use crate::billing::loyalty_settings;
use crate::customers::{self, CONSENT_VERSION, CustomerInput, CustomerSummary};
use crate::dates::{self, Ymd};
use crate::db::now_unix;
use crate::error::{AppError, AppResult};
use crate::retention::{self, Metrics, Status};
use crate::roles::{Permission, Role};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::json;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CustomerFilter {
    All,
    Regular,
    AtRisk,
    Overdue,
    Lapsed,
    Birthdays,
    NoConsent,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomerRow {
    pub id: i64,
    pub name: String,
    pub phone: String,
    pub status: Status,
    pub regular: bool,
    pub visits: i64,
    pub last_visit: Option<String>,
    pub total_spend_paise: Option<i64>,
    pub consent: bool,
    pub opted_out: bool,
    pub birthday_this_week: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TimelineEntry {
    pub date: String,
    pub source: String,
    pub bill_number: Option<String>,
    pub total_paise: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OfferOut {
    pub code: String,
    pub kind: String,
    pub label: String,
    pub valid_from: String,
    pub valid_to: String,
    pub state: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MessageOut {
    pub kind: String,
    pub status: String,
    pub due_on: String,
    pub sent_at: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConsentOut {
    pub consent: bool,
    pub source: String,
    pub text_version: Option<String>,
    pub by: Option<String>,
    pub at: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomerProfile {
    pub id: i64,
    pub name: String,
    pub phone: String,
    pub dob_day: Option<u32>,
    pub dob_month: Option<u32>,
    pub dob_year: Option<i64>,
    pub anniversary_day: Option<u32>,
    pub anniversary_month: Option<u32>,
    pub notes: String,
    pub consent: bool,
    pub opted_out: bool,
    pub metrics: Metrics,
    pub total_spend_paise: Option<i64>,
    pub timeline: Vec<TimelineEntry>,
    pub offers: Vec<OfferOut>,
    pub messages: Vec<MessageOut>,
    pub consent_history: Vec<ConsentOut>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomerEdit {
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
    pub notes: String,
}

fn birthday_within_week(dob: Option<(u32, u32)>, today: Ymd) -> bool {
    let Some((d, m)) = dob else { return false };
    (0..7).any(|i| {
        let day = dates::from_days(dates::to_days(today) + i);
        retention::occasion_in_year(d, m, day.y) == Some(day)
    })
}

/// Remove a customer's personal data, keeping the record (bills point to
/// it). Shared by "Erase customer" and by restore (an erase made after a
/// backup must not be undone by restoring it).
pub(crate) fn erase_rows(
    tx: &Connection,
    id: i64,
    user_id: Option<i64>,
    now: i64,
) -> AppResult<()> {
    tx.execute(
        "UPDATE customers SET name = ?2, phone_e164 = NULL, dob_day = NULL, dob_month = NULL, dob_year = NULL,
                anniversary_day = NULL, anniversary_month = NULL, notes = '', marketing_consent = 0, gstin = NULL, gst_name = NULL, gst_address = NULL,
                opted_out_at = COALESCE(opted_out_at, ?3), erased_at = ?3, updated_at = ?3 WHERE id = ?1",
        params![id, format!("Erased customer #{id}"), now],
    )?;
    tx.execute(
        "INSERT INTO consent_events (customer_id, consent, source, user_id, at) VALUES (?1, 0, 'erase', ?2, ?3)",
        params![id, user_id, now],
    )?;
    tx.execute(
        "UPDATE messages SET status = 'cancelled' WHERE customer_id = ?1 AND status IN ('queued', 'opened')",
        [id],
    )?;
    tx.execute(
        "UPDATE messages SET body = '(erased)', to_e164 = NULL, params_json = '[]' WHERE customer_id = ?1",
        [id],
    )?;
    tx.execute(
        "UPDATE offers SET voided_at = ?2 WHERE customer_id = ?1 AND redeemed_invoice_id IS NULL AND voided_at IS NULL",
        params![id, now],
    )?;
    Ok(())
}

/// Record an opt-out (no staff member when it comes from restore).
pub(crate) fn opt_out_rows(
    tx: &Connection,
    id: i64,
    user_id: Option<i64>,
    now: i64,
) -> AppResult<()> {
    tx.execute(
        "UPDATE customers SET marketing_consent = 0, opted_out_at = ?2, updated_at = ?2 WHERE id = ?1",
        params![id, now],
    )?;
    tx.execute(
        "INSERT INTO consent_events (customer_id, consent, source, user_id, at) VALUES (?1, 0, 'opt_out', ?2, ?3)",
        params![id, user_id, now],
    )?;
    tx.execute(
        "UPDATE messages SET status = 'cancelled', error = 'Customer opted out'
         WHERE customer_id = ?1 AND category = 'marketing' AND status IN ('queued', 'opened', 'failed')",
        [id],
    )?;
    Ok(())
}

impl Core {
    fn shows_spend(&self, role: Role) -> AppResult<bool> {
        Ok(role != Role::Staff || loyalty_settings(self, &self.conn())?.show_spend_to_staff)
    }

    pub fn customers_list(
        &self,
        filter: CustomerFilter,
        query: &str,
    ) -> AppResult<Vec<CustomerRow>> {
        let me = self.require(Permission::CustomerLookup)?;
        let show = self.shows_spend(me.role)?;
        let conn = self.conn();
        let today = dates::ist_date(now_unix());
        let s = retention::retention_settings(self, &conn)?;
        let q = query.trim().to_lowercase();
        let digits: String = q.chars().filter(char::is_ascii_digit).collect();
        let mut visits: std::collections::HashMap<i64, Vec<Ymd>> = std::collections::HashMap::new();
        {
            let mut st = conn.prepare(
                "SELECT customer_id, date FROM visits WHERE date <= ?1 ORDER BY customer_id, date",
            )?;
            for r in st.query_map([today.iso()], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
            })? {
                let (id, d) = r?;
                if let Some(d) = Ymd::parse(&d) {
                    visits.entry(id).or_default().push(d);
                }
            }
        }
        let lapsed: std::collections::HashSet<(i64, String)> = {
            let mut st = conn.prepare(
                "SELECT customer_id, last_visit FROM lapse_episodes WHERE outcome = 'lapsed'",
            )?;
            st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<Result<_, _>>()?
        };
        let spend: std::collections::HashMap<i64, i64> = {
            let mut st = conn.prepare(
                "SELECT COALESCE(c.merged_into, i.customer_id), SUM(i.total_paise)
                 FROM invoices i JOIN customers c ON c.id = i.customer_id
                 WHERE i.doc_type <> 'credit_note' AND i.status = 'final' GROUP BY 1",
            )?;
            st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<Result<_, _>>()?
        };
        let mut st = conn.prepare(
            "SELECT id, name, phone_e164, marketing_consent, opted_out_at IS NOT NULL, dob_day, dob_month
             FROM customers WHERE erased_at IS NULL ORDER BY name COLLATE NOCASE",
        )?;
        let rows = st.query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, bool>(3)?,
                r.get::<_, bool>(4)?,
                r.get::<_, Option<u32>>(5)?.zip(r.get::<_, Option<u32>>(6)?),
            ))
        })?;
        let mut out = Vec::new();
        for r in rows {
            let (id, name, phone, consent, opted_out, dob) = r?;
            if !q.is_empty()
                && !name.to_lowercase().contains(&q)
                && (digits.len() < 3 || !phone.contains(&digits))
            {
                continue;
            }
            let v = visits.get(&id).map(Vec::as_slice).unwrap_or(&[]);
            let last = v.last().map(|l| l.iso()).unwrap_or_default();
            let m = retention::compute(v, today, &s, lapsed.contains(&(id, last)));
            let row = CustomerRow {
                id,
                name,
                phone,
                status: m.status,
                regular: m.regular,
                visits: m.visit_count,
                last_visit: m.last_visit,
                total_spend_paise: show.then(|| spend.get(&id).copied().unwrap_or(0)),
                consent: consent && !opted_out,
                opted_out,
                birthday_this_week: birthday_within_week(dob, today),
            };
            let keep = match filter {
                CustomerFilter::All => true,
                CustomerFilter::Regular => row.regular && !matches!(row.status, Status::Lapsed),
                CustomerFilter::AtRisk => row.status == Status::AtRisk,
                CustomerFilter::Overdue => row.status == Status::Overdue,
                CustomerFilter::Lapsed => row.status == Status::Lapsed,
                CustomerFilter::Birthdays => row.birthday_this_week,
                CustomerFilter::NoConsent => !row.consent,
            };
            if keep {
                out.push(row);
            }
            if out.len() >= 1000 {
                break;
            }
        }
        Ok(out)
    }

    pub fn customer_profile(&self, id: i64) -> AppResult<CustomerProfile> {
        let me = self.require(Permission::CustomerLookup)?;
        let show = self.shows_spend(me.role)?;
        let conn = self.conn();
        let today = dates::ist_date(now_unix());
        type Row = (
            String,
            String,
            Option<u32>,
            Option<u32>,
            Option<i64>,
            Option<u32>,
            Option<u32>,
            String,
            bool,
            bool,
        );
        let row: Option<Row> = conn
            .query_row(
                "SELECT name, phone_e164, dob_day, dob_month, dob_year, anniversary_day, anniversary_month, notes,
                        marketing_consent, opted_out_at IS NOT NULL
                 FROM customers WHERE id = ?1 AND erased_at IS NULL",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?, r.get(8)?, r.get(9)?)),
            )
            .optional()?;
        let Some((
            name,
            phone,
            dob_day,
            dob_month,
            dob_year,
            anniversary_day,
            anniversary_month,
            notes,
            consent,
            opted_out,
        )) = row
        else {
            return Err(AppError::validation("Customer not found."));
        };
        let mut st = conn.prepare(
            "SELECT v.date, v.source, i.number, i.total_paise FROM visits v LEFT JOIN invoices i ON i.id = v.invoice_id
             WHERE v.customer_id = ?1 ORDER BY v.date DESC LIMIT 200",
        )?;
        let timeline: Vec<TimelineEntry> = st
            .query_map([id], |r| {
                Ok(TimelineEntry {
                    date: r.get(0)?,
                    source: r.get(1)?,
                    bill_number: r.get(2)?,
                    total_paise: if show { r.get(3)? } else { None },
                })
            })?
            .collect::<Result<_, _>>()?;
        let dates_asc: Vec<Ymd> = timeline
            .iter()
            .rev()
            .filter_map(|t| Ymd::parse(&t.date))
            .filter(|d| *d <= today)
            .collect();
        let s = retention::retention_settings(self, &conn)?;
        let lapsed = dates_asc
            .last()
            .map(|l| {
                conn.query_row(
                    "SELECT 1 FROM lapse_episodes WHERE customer_id = ?1 AND last_visit = ?2 AND outcome = 'lapsed'",
                    params![id, l.iso()],
                    |_| Ok(()),
                )
                .optional()
            })
            .transpose()?
            .flatten()
            .is_some();
        let metrics = retention::compute(&dates_asc, today, &s, lapsed);
        let spend: i64 = conn.query_row(
            &format!(
                "SELECT COALESCE(SUM(total_paise), 0) FROM invoices WHERE customer_id IN {} AND doc_type <> 'credit_note' AND status = 'final'",
                crate::customers::OWN_OR_MERGED
            ),
            [id],
            |r| r.get(0),
        )?;
        let today_s = today.iso();
        let mut st = conn.prepare(
            "SELECT code, kind, label, valid_from, valid_to, redeemed_invoice_id IS NOT NULL, voided_at IS NOT NULL
             FROM offers WHERE customer_id = ?1 ORDER BY id DESC LIMIT 50",
        )?;
        let offers = st
            .query_map([id], |r| {
                let (redeemed, voided, to): (bool, bool, String) =
                    (r.get(5)?, r.get(6)?, r.get(4)?);
                Ok(OfferOut {
                    code: r.get(0)?,
                    kind: r.get(1)?,
                    label: r.get(2)?,
                    valid_from: r.get(3)?,
                    state: if redeemed {
                        "used"
                    } else if voided {
                        "cancelled"
                    } else if to < today_s {
                        "expired"
                    } else {
                        "open"
                    }
                    .into(),
                    valid_to: to,
                })
            })?
            .collect::<Result<_, _>>()?;
        let mut st = conn.prepare("SELECT kind, status, due_on, sent_at FROM messages WHERE customer_id = ?1 ORDER BY id DESC LIMIT 50")?;
        let messages = st
            .query_map([id], |r| {
                Ok(MessageOut {
                    kind: r.get(0)?,
                    status: r.get(1)?,
                    due_on: r.get(2)?,
                    sent_at: r.get(3)?,
                })
            })?
            .collect::<Result<_, _>>()?;
        let mut st = conn.prepare(
            "SELECT e.consent, e.source, e.text_version, u.name, e.at FROM consent_events e LEFT JOIN users u ON u.id = e.user_id
             WHERE e.customer_id = ?1 ORDER BY e.id DESC",
        )?;
        let consent_history = st
            .query_map([id], |r| {
                Ok(ConsentOut {
                    consent: r.get(0)?,
                    source: r.get(1)?,
                    text_version: r.get(2)?,
                    by: r.get(3)?,
                    at: r.get(4)?,
                })
            })?
            .collect::<Result<_, _>>()?;
        Ok(CustomerProfile {
            id,
            name,
            phone,
            dob_day,
            dob_month,
            dob_year,
            anniversary_day,
            anniversary_month,
            notes,
            consent: consent && !opted_out,
            opted_out,
            metrics,
            total_spend_paise: show.then_some(spend),
            timeline,
            offers,
            messages,
            consent_history,
        })
    }

    pub fn customer_update(&self, id: i64, e: CustomerEdit) -> AppResult<()> {
        let me = self.require(Permission::CustomerAdd)?;
        let today = dates::ist_date(now_unix());
        let phone: Option<String> = self
            .conn()
            .query_row(
                "SELECT phone_e164 FROM customers WHERE id = ?1 AND erased_at IS NULL",
                [id],
                |r| r.get(0),
            )
            .optional()?;
        let phone = phone.ok_or_else(|| AppError::validation("Customer not found."))?;
        let input = CustomerInput {
            phone,
            name: e.name.clone(),
            dob_day: e.dob_day,
            dob_month: e.dob_month,
            dob_year: e.dob_year,
            anniversary_day: e.anniversary_day,
            anniversary_month: e.anniversary_month,
            marketing_consent: false,
        };
        let mut errs = customers::validate(&input, today).err().unwrap_or_default();
        let notes: String = e.notes.trim().to_string();
        if notes.chars().count() > 500 || notes.chars().any(|c| crate::text::hidden(c) && c != '\n')
        {
            errs.push(crate::catalog::FieldError {
                field: "notes",
                message: "Notes can be up to 500 characters.".into(),
            });
        }
        if !errs.is_empty() {
            return Err(AppError::Fields(errs));
        }
        let v = customers::validate(&input, today).expect("checked");
        let conn = self.conn();
        // Changing a birthday once set needs a manager or the owner (it
        // decides birthday offers) and is logged.
        let old_dob: (Option<u32>, Option<u32>, Option<i64>) = conn.query_row(
            "SELECT dob_day, dob_month, dob_year FROM customers WHERE id = ?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        let dob_changed = old_dob.0.is_some()
            && (old_dob.0, old_dob.1, old_dob.2) != (v.dob_day, v.dob_month, v.dob_year);
        if dob_changed && me.role == Role::Staff {
            return Err(AppError::validation(
                "Only the owner or a manager can change a birthday once it's saved.",
            ));
        }
        let tx = conn.unchecked_transaction()?;
        if dob_changed {
            audit::append(
                &tx,
                Some(me.user_id),
                "customer.dob_changed",
                "customer",
                &id.to_string(),
                json!({}),
            )?;
        }
        tx.execute(
            "UPDATE customers SET name = ?2, dob_day = ?3, dob_month = ?4, dob_year = ?5, anniversary_day = ?6,
                    anniversary_month = ?7, notes = ?8, updated_at = ?9 WHERE id = ?1",
            params![id, v.name, v.dob_day, v.dob_month, v.dob_year, v.anniversary_day, v.anniversary_month, notes, now_unix()],
        )?;
        audit::append(
            &tx,
            Some(me.user_id),
            "customer.updated",
            "customer",
            &id.to_string(),
            json!({}),
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Give consent (the customer agreed to the current wording) or record
    /// an opt-out. Opting out cancels every unsent marketing message.
    pub fn customer_set_consent(&self, id: i64, consent: bool) -> AppResult<()> {
        let me = self.require(if consent {
            Permission::CustomerAdd
        } else {
            Permission::CustomerLookup
        })?;
        let conn = self.conn();
        let now = now_unix();
        let tx = conn.unchecked_transaction()?;
        let exists = tx
            .query_row(
                "SELECT 1 FROM customers WHERE id = ?1 AND erased_at IS NULL",
                [id],
                |_| Ok(()),
            )
            .optional()?
            .is_some();
        if !exists {
            return Err(AppError::validation("Customer not found."));
        }
        if consent {
            customers::ensure_consent_text(&tx)?;
            tx.execute(
                "UPDATE customers SET marketing_consent = 1, consent_text_version = ?2, consent_at = ?3, consent_by_user = ?4,
                        opted_out_at = NULL, updated_at = ?3 WHERE id = ?1",
                params![id, CONSENT_VERSION, now, me.user_id],
            )?;
            tx.execute(
                "INSERT INTO consent_events (customer_id, consent, text_version, source, user_id, at) VALUES (?1, 1, ?2, 'profile', ?3, ?4)",
                params![id, CONSENT_VERSION, me.user_id, now],
            )?;
        } else {
            opt_out_rows(&tx, id, Some(me.user_id), now)?;
        }
        audit::append(
            &tx,
            Some(me.user_id),
            if consent {
                "customer.consent"
            } else {
                "customer.opt_out"
            },
            "customer",
            &id.to_string(),
            json!({}),
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Erase personal data (data deletion request). Bills keep their amounts
    /// for tax records but no longer point to a name or number.
    pub fn customer_erase(&self, id: i64) -> AppResult<()> {
        let me = self.require(Permission::EraseCustomer)?;
        let conn = self.conn();
        let now = now_unix();
        let tx = conn.unchecked_transaction()?;
        let exists = tx
            .query_row(
                "SELECT 1 FROM customers WHERE id = ?1 AND erased_at IS NULL",
                [id],
                |_| Ok(()),
            )
            .optional()?
            .is_some();
        if !exists {
            return Err(AppError::validation("Customer not found."));
        }
        erase_rows(&tx, id, Some(me.user_id), now)?;
        audit::append(
            &tx,
            Some(me.user_id),
            "customer.erased",
            "customer",
            &id.to_string(),
            json!({}),
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Gym front desk: count a visit without a bill.
    pub fn customer_checkin(&self, phone: &str) -> AppResult<CustomerSummary> {
        let me = self.require(Permission::Billing)?;
        let has = crate::profiles::json(self.business_type())["modules"]
            .as_array()
            .is_some_and(|m| m.iter().any(|x| x == "checkIn"));
        if !has {
            return Err(AppError::Forbidden);
        }
        let p = crate::setup::normalize_in_mobile(phone)
            .ok_or_else(|| AppError::validation("Enter a 10-digit mobile number."))?;
        let show = self.shows_spend(me.role)?;
        let conn = self.conn();
        let now = self.clock_check(&conn)?;
        let today = dates::ist_date(now);
        let id = customers::find_by_phone(&conn, &p)?.ok_or_else(|| {
            AppError::validation("No member with this number. Add them at the counter first.")
        })?;
        // Members need a usable membership; people who never had one can
        // still be checked in (day pass, trial).
        let all = crate::modules::memberships_of(&conn, id, today)?;
        let gym: Vec<_> = all.iter().filter(|m| m.covers_item_id.is_none()).collect();
        let usable = gym.iter().find(|m| m.usable);
        let ever: bool = conn
            .query_row(
                "SELECT 1 FROM memberships WHERE customer_id = ?1 AND covers_item_id IS NULL AND status <> 'cancelled'",
                [id],
                |_| Ok(()),
            )
            .optional()?
            .is_some();
        if ever && usable.is_none() {
            let why = if gym.iter().any(|m| m.status == "frozen") {
                "This membership is paused. Unpause it first (owner or manager)."
            } else if gym.iter().any(|m| {
                m.status == "active" && m.sessions_left == Some(0) && m.end_on >= today.iso()
            }) {
                "No sessions left on this membership. Renew at the counter."
            } else {
                "This membership has ended. Renew at the counter."
            };
            return Err(AppError::validation(why));
        }
        let tx = conn.unchecked_transaction()?;
        let added = tx.execute(
            "INSERT INTO visits (customer_id, date, source) VALUES (?1, ?2, 'checkin') ON CONFLICT DO NOTHING",
            params![id, today.iso()],
        )?;
        if let Some(m) = usable {
            let used = tx.execute(
                "INSERT INTO membership_uses (membership_id, used_on, source, user_id) VALUES (?1, ?2, 'checkin', ?3)
                 ON CONFLICT DO NOTHING",
                params![m.id, today.iso(), me.user_id],
            )?;
            if used > 0 {
                tx.execute(
                    "UPDATE memberships SET sessions_left = sessions_left - 1 WHERE id = ?1 AND sessions_left > 0",
                    [m.id],
                )?;
            }
        }
        if added > 0 {
            audit::append(
                &tx,
                Some(me.user_id),
                "customer.checkin",
                "customer",
                &id.to_string(),
                json!({}),
            )?;
        }
        tx.commit()?;
        customers::summary(&conn, id, today, show)?
            .ok_or_else(|| AppError::Internal("member vanished".into()))
    }
}

// ---------------------------------------------------------------- duplicates

/// Two customer records that look like the same person.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DuplicatePair {
    pub a: CustomerRow2,
    pub b: CustomerRow2,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomerRow2 {
    pub id: i64,
    pub name: String,
    pub phone: String,
    pub visits: i64,
}

fn row2(conn: &rusqlite::Connection, id: i64) -> AppResult<CustomerRow2> {
    Ok(conn.query_row(
        "SELECT c.id, c.name, COALESCE(c.phone_e164, ''), (SELECT COUNT(*) FROM visits v WHERE v.customer_id = c.id)
         FROM customers c WHERE c.id = ?1",
        [id],
        |r| {
            Ok(CustomerRow2 {
                id: r.get(0)?,
                name: r.get(1)?,
                phone: r.get(2)?,
                visits: r.get(3)?,
            })
        },
    )?)
}

impl Core {
    /// Customers with the same name (ignoring case and spaces): likely the
    /// same person under two numbers. The owner decides; nothing is merged
    /// automatically.
    pub fn customer_duplicates(&self) -> AppResult<Vec<DuplicatePair>> {
        self.require(Permission::MergeCustomers)?;
        let conn = self.conn();
        let mut st = conn.prepare(
            "SELECT a.id, b.id FROM customers a JOIN customers b
               ON lower(replace(a.name, ' ', '')) = lower(replace(b.name, ' ', '')) AND a.id < b.id
             WHERE a.erased_at IS NULL AND b.erased_at IS NULL AND length(a.name) >= 3
             ORDER BY a.name COLLATE NOCASE LIMIT 100",
        )?;
        let ids: Vec<(i64, i64)> = st
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_, _>>()?;
        ids.into_iter()
            .map(|(a, b)| {
                Ok(DuplicatePair {
                    a: row2(&conn, a)?,
                    b: row2(&conn, b)?,
                })
            })
            .collect()
    }

    /// Merge `remove` into `keep` (owner, fresh PIN). Visits, open offers,
    /// memberships and appointments move to `keep`; bills stay on the old
    /// record (they're tax records and can't change) and count for `keep`.
    /// The old number still finds `keep`. Marketing consent is not copied:
    /// it stays as `keep` gave it.
    pub fn customer_merge(&self, keep: i64, remove: i64) -> AppResult<CustomerSummary> {
        let me = self.require(Permission::MergeCustomers)?;
        if keep == remove {
            return Err(AppError::validation("Choose two different customers."));
        }
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        type Rec = (
            Option<String>,
            Option<i64>,
            Option<u32>,
            Option<u32>,
            Option<u32>,
            Option<u32>,
            Option<u32>,
            Option<String>,
            Option<String>,
            Option<String>,
        );
        let get = |id: i64| -> AppResult<Option<Rec>> {
            Ok(tx
                .query_row(
                    "SELECT phone_e164, merged_into, dob_day, dob_month, dob_year, anniversary_day, anniversary_month,
                            gstin, gst_name, gst_address
                     FROM customers WHERE id = ?1 AND erased_at IS NULL",
                    [id],
                    |r| {
                        Ok((
                            r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?,
                            r.get(7)?, r.get(8)?, r.get(9)?,
                        ))
                    },
                )
                .optional()?)
        };
        let (Some(k), Some(r)) = (get(keep)?, get(remove)?) else {
            return Err(AppError::validation(
                "One of these customers no longer exists.",
            ));
        };
        if k.1.is_some() || r.1.is_some() {
            return Err(AppError::validation(
                "One of these customers was already merged.",
            ));
        }
        let now = now_unix();
        // Visits: one per day; the kept customer's own visit wins.
        tx.execute(
            "INSERT OR IGNORE INTO visits (customer_id, date, source, invoice_id)
             SELECT ?1, date, source, invoice_id FROM visits WHERE customer_id = ?2",
            params![keep, remove],
        )?;
        tx.execute("DELETE FROM visits WHERE customer_id = ?1", [remove])?;
        for table in ["offers", "memberships", "appointments"] {
            tx.execute(
                &format!("UPDATE {table} SET customer_id = ?1 WHERE customer_id = ?2"),
                params![keep, remove],
            )?;
        }
        // Anything waiting to be sent to the old record is cancelled; the
        // planner works from the merged history next time.
        tx.execute(
            "UPDATE messages SET status = 'cancelled' WHERE customer_id = ?1 AND status IN ('queued', 'opened')",
            [remove],
        )?;
        tx.execute(
            "UPDATE lapse_episodes SET closed_on = ?2, outcome = 'returned' WHERE customer_id = ?1 AND closed_on IS NULL",
            params![remove, dates::ist_date(now).iso()],
        )?;
        // Fill gaps in the kept record (same person) without overwriting.
        let (dd, dm, dy) = if k.3.is_some() {
            (k.2, k.3, k.4)
        } else {
            (r.2, r.3, r.4)
        };
        let (ad, am) = if k.6.is_some() {
            (k.5, k.6)
        } else {
            (r.5, r.6)
        };
        let (g, gn, ga) = if k.7.is_some() {
            (k.7, k.8, k.9)
        } else {
            (r.7, r.8, r.9)
        };
        tx.execute(
            "UPDATE customers SET dob_day = ?2, dob_month = ?3, dob_year = ?4, anniversary_day = ?5,
                    anniversary_month = ?6, gstin = ?7, gst_name = ?8, gst_address = ?9, updated_at = ?10
             WHERE id = ?1",
            params![keep, dd, dm, dy, ad, am, g, gn, ga, now],
        )?;
        // The old record: no personal data, points to the kept one.
        tx.execute(
            "UPDATE customers SET merged_into = ?2, merged_phone = phone_e164, phone_e164 = NULL,
                    name = ?3, dob_day = NULL, dob_month = NULL, dob_year = NULL, anniversary_day = NULL,
                    anniversary_month = NULL, notes = '', marketing_consent = 0, gstin = NULL, gst_name = NULL,
                    gst_address = NULL, erased_at = ?4, updated_at = ?4
             WHERE id = ?1",
            params![remove, keep, format!("Merged into #{keep}"), now],
        )?;
        // Records merged into the old one now point to the kept one.
        tx.execute(
            "UPDATE customers SET merged_into = ?1 WHERE merged_into = ?2",
            params![keep, remove],
        )?;
        audit::append(
            &tx,
            Some(me.user_id),
            "customer.merged",
            "customer",
            &keep.to_string(),
            json!({"merged": remove}),
        )?;
        tx.commit()?;
        let today = dates::ist_date(now);
        customers::summary(&conn, keep, today, true)?
            .ok_or_else(|| AppError::validation("Customer not found."))
    }
}
