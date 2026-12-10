//! Business-specific modules (enabled by the business profile):
//! memberships and packages (gym, salon), appointments (salon), stock
//! (boutique), café table tokens and repeat orders, clinic follow-ups,
//! boutique alterations.

use crate::app::Core;
use crate::audit;
use crate::dates::{self, Ymd};
use crate::db::now_unix;
use crate::error::{AppError, AppResult};
use crate::profiles;
use crate::roles::Permission;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::HashMap;

type PackageRow = (
    i64,
    Option<i64>,
    String,
    String,
    String,
    Option<i64>,
    String,
);
type ItemRow = (String, String, Option<i64>, Option<i64>, Option<i64>);

pub fn has_module(core: &Core, m: &str) -> bool {
    profiles::json(core.business_type())["modules"]
        .as_array()
        .is_some_and(|a| a.iter().any(|x| x == m))
}

fn add_days(d: Ymd, n: i64) -> Ymd {
    dates::from_days(dates::to_days(d) + n)
}

// ---------------------------------------------------------------- bill extras

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BillExtras {
    /// Café table / token number.
    #[serde(default)]
    pub table_token: Option<String>,
    /// Clinic: next follow-up visit date (YYYY-MM-DD).
    #[serde(default)]
    pub follow_up_on: Option<String>,
    /// Boutique: alteration ready date (YYYY-MM-DD).
    #[serde(default)]
    pub alteration_due: Option<String>,
}

impl BillExtras {
    pub fn is_empty(&self) -> bool {
        self.table_token.is_none() && self.follow_up_on.is_none() && self.alteration_due.is_none()
    }
}

/// Validate the extras against the business's modules. Returns the cleaned
/// value.
pub fn check_extras(
    core: &Core,
    e: &BillExtras,
    today: Ymd,
    has_customer: bool,
) -> AppResult<BillExtras> {
    let mut out = BillExtras::default();
    if let Some(t) = e
        .table_token
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty())
    {
        if !has_module(core, "tableToken") {
            return Err(AppError::Forbidden);
        }
        if t.len() > 8 || !t.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
            return Err(AppError::validation(
                "Table/token: up to 8 letters or numbers.",
            ));
        }
        out.table_token = Some(t.to_string());
    }
    let date = |v: &Option<String>,
                module: &str,
                max_days: i64,
                what: &str|
     -> AppResult<Option<String>> {
        let Some(s) = v.as_deref().filter(|s| !s.is_empty()) else {
            return Ok(None);
        };
        if !has_module(core, module) {
            return Err(AppError::Forbidden);
        }
        if !has_customer {
            return Err(AppError::Validation(format!(
                "Add the customer's number to set a {what} date."
            )));
        }
        let d = Ymd::parse(s).ok_or_else(|| AppError::validation("Choose a valid date."))?;
        if d <= today || d > add_days(today, max_days) {
            return Err(AppError::Validation(format!(
                "The {what} date must be after today and within {} days.",
                max_days
            )));
        }
        Ok(Some(d.iso()))
    };
    out.follow_up_on = date(&e.follow_up_on, "followUpDate", 730, "follow-up")?;
    out.alteration_due = date(&e.alteration_due, "alterations", 120, "alteration")?;
    Ok(out)
}

pub(crate) fn save_extras(conn: &Connection, invoice_id: i64, e: &BillExtras) -> AppResult<()> {
    if !e.is_empty() {
        conn.execute(
            "INSERT INTO invoice_extras (invoice_id, table_token, follow_up_on, alteration_due) VALUES (?1, ?2, ?3, ?4)",
            params![invoice_id, e.table_token, e.follow_up_on, e.alteration_due],
        )?;
    }
    Ok(())
}

pub(crate) fn load_extras(conn: &Connection, invoice_id: i64) -> AppResult<BillExtras> {
    Ok(conn
        .query_row(
            "SELECT table_token, follow_up_on, alteration_due FROM invoice_extras WHERE invoice_id = ?1",
            [invoice_id],
            |r| Ok(BillExtras { table_token: r.get(0)?, follow_up_on: r.get(1)?, alteration_due: r.get(2)? }),
        )
        .optional()?
        .unwrap_or_default())
}

// ---------------------------------------------------------------- memberships

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Membership {
    pub id: i64,
    pub customer_id: i64,
    pub customer_name: String,
    pub name: String,
    pub covers_item_id: Option<i64>,
    pub start_on: String,
    pub end_on: String,
    pub sessions_total: Option<i64>,
    pub sessions_left: Option<i64>,
    pub status: String,
    pub frozen_on: Option<String>,
    /// Usable today: active, within dates, sessions left.
    pub usable: bool,
    pub days_left: i64,
}

const MEMBERSHIP_COLS: &str =
    "m.id, m.customer_id, c.name, m.name_snapshot, m.covers_item_id, m.start_on, m.end_on,
    m.sessions_total, m.sessions_left, m.status, m.frozen_on";

fn row_membership(r: &rusqlite::Row<'_>, today: Ymd) -> rusqlite::Result<Membership> {
    let start: String = r.get(5)?;
    let end: String = r.get(6)?;
    let left: Option<i64> = r.get(8)?;
    let status: String = r.get(9)?;
    let t = today.iso();
    let days_left = Ymd::parse(&end).map_or(0, |e| dates::days_between(today, e));
    Ok(Membership {
        id: r.get(0)?,
        customer_id: r.get(1)?,
        customer_name: r.get(2)?,
        name: r.get(3)?,
        covers_item_id: r.get(4)?,
        usable: status == "active" && start <= t && end >= t && left.is_none_or(|l| l > 0),
        start_on: start,
        end_on: end,
        sessions_total: r.get(7)?,
        sessions_left: left,
        status,
        frozen_on: r.get(10)?,
        days_left,
    })
}

pub fn memberships_of(
    conn: &Connection,
    customer_id: i64,
    today: Ymd,
) -> AppResult<Vec<Membership>> {
    let mut st = conn.prepare(&format!(
        "SELECT {MEMBERSHIP_COLS} FROM memberships m JOIN customers c ON c.id = m.customer_id
         WHERE m.customer_id = ?1 AND m.status <> 'cancelled' AND m.end_on >= ?2 ORDER BY m.end_on"
    ))?;
    let rows = st.query_map(params![customer_id, add_days(today, -30).iso()], |r| {
        row_membership(r, today)
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// For a bill line paid from a package: check it and return the package name.
pub(crate) fn check_package_use(
    conn: &Connection,
    customer_id: Option<i64>,
    membership_id: i64,
    item_id: i64,
    qty_total: i64,
    today: Ymd,
) -> AppResult<String> {
    let Some(cid) = customer_id else {
        return Err(AppError::validation(
            "Add the customer's number to use their package.",
        ));
    };
    let m: Option<PackageRow> = conn
        .query_row(
            "SELECT customer_id, covers_item_id, start_on, end_on, status, sessions_left, name_snapshot FROM memberships WHERE id = ?1",
            [membership_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?)),
        )
        .optional()?;
    let Some((owner, covers, start, end, status, left, name)) = m else {
        return Err(AppError::validation("That package doesn't exist."));
    };
    let t = today.iso();
    if owner != cid || covers != Some(item_id) {
        return Err(AppError::validation(
            "That package isn't this customer's, or doesn't cover this service.",
        ));
    }
    if status != "active" || start > t || end < t {
        return Err(AppError::validation(
            "That package isn't active today (expired or paused).",
        ));
    }
    if left.is_some_and(|l| l < qty_total) {
        return Err(AppError::Validation(format!(
            "Only {} session(s) left in {name}.",
            left.unwrap_or(0)
        )));
    }
    Ok(name)
}

/// After a bill is saved: create memberships for membership items sold,
/// and use sessions for package lines.
#[allow(clippy::too_many_arguments)]
pub(crate) fn on_bill_saved(
    conn: &Connection,
    invoice_id: i64,
    customer_id: Option<i64>,
    lines: &[(i64, Option<String>, i64, Option<i64>)], // item, variant, qty, membership used
    user_id: i64,
    today: Ymd,
    now: i64,
) -> AppResult<()> {
    let t = today.iso();
    for (item_id, variant, qty, used) in lines {
        // Stock.
        let tracked = match variant {
            Some(v) => conn.execute(
                "UPDATE item_variants SET stock = stock - ?3 WHERE item_id = ?1 AND label = ?2 AND stock IS NOT NULL",
                params![item_id, v, qty],
            )?,
            None => conn.execute(
                "UPDATE items SET stock = stock - ?2 WHERE id = ?1 AND stock IS NOT NULL",
                params![item_id, qty],
            )?,
        };
        if tracked > 0 {
            conn.execute(
                "INSERT INTO stock_movements (item_id, variant, change, reason, invoice_id, user_id, at)
                 VALUES (?1, ?2, ?3, 'sale', ?4, ?5, ?6)",
                params![item_id, variant, -qty, invoice_id, user_id, now],
            )?;
        }
        // Package sessions used.
        if let Some(mid) = used {
            let n = conn.execute(
                "UPDATE memberships SET sessions_left = sessions_left - ?2
                 WHERE id = ?1 AND status = 'active' AND (sessions_left IS NULL OR sessions_left >= ?2)",
                params![mid, qty],
            )?;
            if n != 1 {
                return Err(AppError::validation("The package has no sessions left."));
            }
            for _ in 0..*qty {
                conn.execute(
                    "INSERT INTO membership_uses (membership_id, used_on, source, invoice_id, user_id) VALUES (?1, ?2, 'invoice', ?3, ?4)",
                    params![mid, t, invoice_id, user_id],
                )?;
            }
        }
        // Membership or package bought.
        let it: Option<ItemRow> = conn
            .query_row(
                "SELECT type, name, validity_days, sessions, covers_item_id FROM items WHERE id = ?1",
                [item_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .optional()?;
        if let Some((ty, name, Some(validity), sessions, covers)) = it
            && ty == "membership"
            && used.is_none()
        {
            let cid = customer_id
                .ok_or_else(|| AppError::validation("A membership needs the customer's number."))?;
            // A renewal starts the day after the current one ends.
            let current_end: Option<String> = conn.query_row(
                "SELECT MAX(end_on) FROM memberships WHERE customer_id = ?1 AND item_id = ?2 AND status <> 'cancelled' AND end_on >= ?3",
                params![cid, item_id, t],
                |r| r.get(0),
            )?;
            let start = current_end
                .and_then(|e| Ymd::parse(&e))
                .map_or(today, |e| add_days(e, 1));
            let end = add_days(start, validity - 1);
            conn.execute(
                "INSERT INTO memberships (customer_id, item_id, name_snapshot, invoice_id, covers_item_id, start_on, end_on,
                                          sessions_total, sessions_left, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?8, ?9)",
                params![cid, item_id, name, invoice_id, covers, start.iso(), end.iso(), sessions, now],
            )?;
        }
    }
    Ok(())
}

/// When a bill is cancelled: put stock back, cancel memberships bought on
/// it, and give back package sessions used on it.
pub(crate) fn on_bill_cancelled(
    conn: &Connection,
    invoice_id: i64,
    credit_note_id: i64,
    user_id: i64,
    now: i64,
) -> AppResult<()> {
    let mut st = conn.prepare("SELECT item_id, variant, change FROM stock_movements WHERE invoice_id = ?1 AND reason = 'sale'")?;
    let sold: Vec<(i64, Option<String>, i64)> = st
        .query_map([invoice_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<Result<_, _>>()?;
    for (item, variant, change) in sold {
        let back = -change;
        match &variant {
            Some(v) => conn.execute(
                "UPDATE item_variants SET stock = stock + ?3 WHERE item_id = ?1 AND label = ?2 AND stock IS NOT NULL",
                params![item, v, back],
            )?,
            None => conn.execute("UPDATE items SET stock = stock + ?2 WHERE id = ?1 AND stock IS NOT NULL", params![item, back])?,
        };
        conn.execute(
            "INSERT INTO stock_movements (item_id, variant, change, reason, invoice_id, user_id, at) VALUES (?1, ?2, ?3, 'return', ?4, ?5, ?6)",
            params![item, variant, back, credit_note_id, user_id, now],
        )?;
    }
    conn.execute(
        "UPDATE memberships SET status = 'cancelled', frozen_on = NULL WHERE invoice_id = ?1",
        [invoice_id],
    )?;
    let mut st = conn.prepare("SELECT membership_id, COUNT(*) FROM membership_uses WHERE invoice_id = ?1 AND voided = 0 GROUP BY membership_id")?;
    let used: Vec<(i64, i64)> = st
        .query_map([invoice_id], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<_, _>>()?;
    for (mid, n) in used {
        conn.execute(
            "UPDATE memberships SET sessions_left = MIN(sessions_total, sessions_left + ?2) WHERE id = ?1 AND sessions_left IS NOT NULL",
            params![mid, n],
        )?;
    }
    conn.execute(
        "UPDATE membership_uses SET voided = 1 WHERE invoice_id = ?1",
        [invoice_id],
    )?;
    Ok(())
}

/// Check that stock covers what's on the bill (tracked items only).
pub(crate) fn check_stock(
    conn: &Connection,
    wanted: &HashMap<(i64, Option<String>), i64>,
) -> AppResult<()> {
    for ((item, variant), qty) in wanted {
        let have: Option<Option<i64>> = match variant {
            Some(v) => conn
                .query_row(
                    "SELECT stock FROM item_variants WHERE item_id = ?1 AND label = ?2",
                    params![item, v],
                    |r| r.get(0),
                )
                .optional()?,
            None => conn
                .query_row("SELECT stock FROM items WHERE id = ?1", [item], |r| {
                    r.get(0)
                })
                .optional()?,
        };
        if let Some(Some(h)) = have
            && h < *qty
        {
            let name: String =
                conn.query_row("SELECT name FROM items WHERE id = ?1", [item], |r| r.get(0))?;
            let label = variant
                .as_ref()
                .map_or(name.clone(), |v| format!("{name} ({v})"));
            return Err(AppError::Validation(if h == 0 {
                format!(
                    "{label} is out of stock. If that's wrong, fix the count in Catalog → Adjust stock."
                )
            } else {
                format!(
                    "Only {h} of {label} in stock. If that's wrong, fix the count in Catalog → Adjust stock."
                )
            }));
        }
    }
    Ok(())
}

// ---------------------------------------------------------------- appointments

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppointmentInput {
    pub customer_id: i64,
    #[serde(default)]
    pub item_id: Option<i64>,
    #[serde(default)]
    pub staff_id: Option<i64>,
    /// YYYY-MM-DD
    pub date: String,
    /// Minutes after midnight (IST).
    pub start_min: i64,
    #[serde(default)]
    pub duration_min: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Appointment {
    pub id: i64,
    pub customer_id: i64,
    pub customer_name: String,
    pub customer_phone: Option<String>,
    pub item_name: Option<String>,
    pub staff_name: Option<String>,
    pub staff_id: Option<i64>,
    pub starts_at: i64,
    pub time: String,
    pub duration_min: i64,
    pub status: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StockRow {
    pub item_id: i64,
    pub name: String,
    pub variant: Option<String>,
    pub stock: i64,
    pub low_stock_at: Option<i64>,
    pub low: bool,
}

// ---------------------------------------------------------------- Core

impl Core {
    pub fn memberships_for(&self, customer_id: i64) -> AppResult<Vec<Membership>> {
        self.require(Permission::CustomerLookup)?;
        memberships_of(&self.conn(), customer_id, dates::ist_date(now_unix()))
    }

    /// Memberships ending within `days` (renewals due), for the dashboard.
    pub fn memberships_expiring(&self, days: i64) -> AppResult<Vec<Membership>> {
        self.require(Permission::ViewReports)?;
        let conn = self.conn();
        let today = dates::ist_date(now_unix());
        let mut st = conn.prepare(&format!(
            "SELECT {MEMBERSHIP_COLS} FROM memberships m JOIN customers c ON c.id = m.customer_id
             WHERE m.status = 'active' AND m.end_on BETWEEN ?1 AND ?2 AND c.erased_at IS NULL
               AND m.covers_item_id IS NULL
               AND NOT EXISTS (SELECT 1 FROM memberships n WHERE n.customer_id = m.customer_id AND n.item_id = m.item_id
                               AND n.status <> 'cancelled' AND n.start_on > m.end_on)
             ORDER BY m.end_on"
        ))?;
        let rows = st.query_map(
            params![today.iso(), add_days(today, days.clamp(0, 60)).iso()],
            |r| row_membership(r, today),
        )?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Pause a membership (owner/manager). Unfreezing adds the paused days.
    pub fn membership_freeze(&self, id: i64, freeze: bool) -> AppResult<()> {
        let me = self.require(Permission::CancelInvoice)?;
        let conn = self.conn();
        let today = dates::ist_date(now_unix());
        let row: Option<(String, Option<String>, String)> = conn
            .query_row(
                "SELECT status, frozen_on, end_on FROM memberships WHERE id = ?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        let Some((status, frozen_on, end)) = row else {
            return Err(AppError::validation("Membership not found."));
        };
        let tx = conn.unchecked_transaction()?;
        match (freeze, status.as_str()) {
            (true, "active") => {
                if end < today.iso() {
                    return Err(AppError::validation("This membership has already ended."));
                }
                tx.execute(
                    "UPDATE memberships SET status = 'frozen', frozen_on = ?2 WHERE id = ?1",
                    params![id, today.iso()],
                )?;
            }
            (false, "frozen") => {
                let from = frozen_on.as_deref().and_then(Ymd::parse).unwrap_or(today);
                let days = dates::days_between(from, today).max(0);
                let new_end = Ymd::parse(&end).map_or(end.clone(), |e| add_days(e, days).iso());
                tx.execute(
                    "UPDATE memberships SET status = 'active', frozen_on = NULL, frozen_days = MIN(3660, frozen_days + ?2), end_on = ?3 WHERE id = ?1",
                    params![id, days, new_end],
                )?;
            }
            _ => {
                return Err(AppError::validation(
                    "That can't be done for this membership now.",
                ));
            }
        }
        audit::append(
            &tx,
            Some(me.user_id),
            if freeze {
                "membership.frozen"
            } else {
                "membership.unfrozen"
            },
            "membership",
            &id.to_string(),
            json!({}),
        )?;
        tx.commit()?;
        Ok(())
    }

    // ---------------------------------------------------------------- appointments

    pub fn appointments_for_day(&self, date: &str) -> AppResult<Vec<Appointment>> {
        self.require(Permission::Billing)?;
        let d = Ymd::parse(date).ok_or_else(|| AppError::validation("Invalid date."))?;
        let from = dates::ist_midnight(d);
        let conn = self.conn();
        let mut st = conn.prepare(
            "SELECT a.id, a.customer_id, c.name, c.phone_e164, i.name, u.name, a.staff_id, a.starts_at, a.duration_min, a.status
             FROM appointments a JOIN customers c ON c.id = a.customer_id
             LEFT JOIN items i ON i.id = a.item_id LEFT JOIN users u ON u.id = a.staff_id
             WHERE a.starts_at >= ?1 AND a.starts_at < ?2 ORDER BY a.starts_at",
        )?;
        let rows = st.query_map(params![from, from + 86_400], |r| {
            let at: i64 = r.get(7)?;
            Ok(Appointment {
                id: r.get(0)?,
                customer_id: r.get(1)?,
                customer_name: r.get(2)?,
                customer_phone: r.get(3)?,
                item_name: r.get(4)?,
                staff_name: r.get(5)?,
                staff_id: r.get(6)?,
                starts_at: at,
                time: dates::ist_time(at),
                duration_min: r.get(8)?,
                status: r.get(9)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn appointment_book(&self, a: AppointmentInput) -> AppResult<i64> {
        let me = self.require(Permission::Billing)?;
        if !has_module(self, "appointments") {
            return Err(AppError::Forbidden);
        }
        let d = Ymd::parse(&a.date).ok_or_else(|| AppError::validation("Choose a date."))?;
        let today = dates::ist_date(now_unix());
        if d < today || d > add_days(today, 180) {
            return Err(AppError::validation(
                "Choose a date from today to 6 months ahead.",
            ));
        }
        if !(0..24 * 60).contains(&a.start_min) {
            return Err(AppError::validation("Choose a time."));
        }
        let starts_at = dates::ist_midnight(d) + a.start_min * 60;
        if starts_at < now_unix() - 15 * 60 {
            return Err(AppError::validation("That time has already passed."));
        }
        let conn = self.conn();
        let ok = conn
            .query_row(
                "SELECT 1 FROM customers WHERE id = ?1 AND erased_at IS NULL",
                [a.customer_id],
                |_| Ok(()),
            )
            .optional()?
            .is_some();
        if !ok {
            return Err(AppError::validation("Customer not found."));
        }
        let mut duration = a.duration_min.unwrap_or(30);
        if let Some(item) = a.item_id {
            let dmin: Option<Option<i64>> = conn
                .query_row("SELECT duration_min FROM items WHERE id = ?1 AND active = 1 AND type = 'service'", [item], |r| r.get(0))
                .optional()?;
            let Some(dmin) = dmin else {
                return Err(AppError::validation("Choose an active service."));
            };
            if a.duration_min.is_none() {
                duration = dmin.unwrap_or(30);
            }
        }
        if !(5..=600).contains(&duration) {
            return Err(AppError::validation(
                "Duration must be 5 minutes to 10 hours.",
            ));
        }
        if let Some(s) = a.staff_id {
            let ok = conn
                .query_row(
                    "SELECT 1 FROM users WHERE id = ?1 AND active = 1",
                    [s],
                    |_| Ok(()),
                )
                .optional()?
                .is_some();
            if !ok {
                return Err(AppError::validation("Choose an active staff member."));
            }
            // The same person can't be booked twice at once.
            let clash = conn
                .query_row(
                    "SELECT 1 FROM appointments WHERE staff_id = ?1 AND status = 'booked'
                       AND starts_at < ?3 AND starts_at + duration_min * 60 > ?2",
                    params![s, starts_at, starts_at + duration * 60],
                    |_| Ok(()),
                )
                .optional()?
                .is_some();
            if clash {
                return Err(AppError::validation(
                    "That staff member already has an appointment then.",
                ));
            }
        }
        conn.execute(
            "INSERT INTO appointments (customer_id, item_id, staff_id, starts_at, duration_min, created_by, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![a.customer_id, a.item_id, a.staff_id, starts_at, duration, me.user_id, now_unix()],
        )?;
        Ok(conn.last_insert_rowid())
    }

    pub fn appointment_set_status(&self, id: i64, status: &str) -> AppResult<()> {
        let me = self.require(Permission::Billing)?;
        if !matches!(status, "booked" | "done" | "cancelled" | "no_show") {
            return Err(AppError::validation("Unknown status."));
        }
        let conn = self.conn();
        let n = conn.execute(
            "UPDATE appointments SET status = ?2 WHERE id = ?1",
            params![id, status],
        )?;
        if n == 0 {
            return Err(AppError::validation("Appointment not found."));
        }
        if status == "cancelled" {
            conn.execute(
                "UPDATE messages SET status = 'cancelled', error = 'Appointment cancelled'
                 WHERE kind = 'appointment' AND ref_id = ?1 AND status IN ('queued', 'opened')",
                [id],
            )?;
        }
        audit::append(
            &conn,
            Some(me.user_id),
            "appointment.status",
            "appointment",
            &id.to_string(),
            json!({"status": status}),
        )?;
        Ok(())
    }

    // ---------------------------------------------------------------- stock

    pub fn stock_list(&self) -> AppResult<Vec<StockRow>> {
        self.require(Permission::Billing)?;
        let conn = self.conn();
        let mut st = conn.prepare(
            "SELECT i.id, i.name, NULL, i.stock, i.low_stock_at FROM items i WHERE i.active = 1 AND i.stock IS NOT NULL
             UNION ALL
             SELECT i.id, i.name, v.label, v.stock, i.low_stock_at FROM item_variants v JOIN items i ON i.id = v.item_id
             WHERE i.active = 1 AND v.active = 1 AND v.stock IS NOT NULL
             ORDER BY 2, 3",
        )?;
        let rows = st.query_map([], |r| {
            let stock: i64 = r.get(3)?;
            let low: Option<i64> = r.get(4)?;
            Ok(StockRow {
                item_id: r.get(0)?,
                name: r.get(1)?,
                variant: r.get(2)?,
                stock,
                low_stock_at: low,
                low: low.is_some_and(|l| stock <= l),
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Set the counted stock (owner/manager), with a note. Recorded as an
    /// adjustment so the history always adds up.
    pub fn stock_adjust(
        &self,
        item_id: i64,
        variant: Option<String>,
        count: i64,
        note: &str,
    ) -> AppResult<()> {
        let me = self.require(Permission::EditCatalog)?;
        if !(0..=1_000_000).contains(&count) {
            return Err(AppError::validation("Stock must be 0 or more."));
        }
        let note: String = note
            .trim()
            .chars()
            .filter(|c| !crate::text::hidden(*c))
            .take(120)
            .collect();
        if note.chars().count() < 3 {
            return Err(AppError::validation(
                "Write a short reason (for example: counted the shelf).",
            ));
        }
        let conn = self.conn();
        let tx = conn.unchecked_transaction()?;
        let current: Option<Option<i64>> = match &variant {
            Some(v) => tx
                .query_row(
                    "SELECT stock FROM item_variants WHERE item_id = ?1 AND label = ?2",
                    params![item_id, v],
                    |r| r.get(0),
                )
                .optional()?,
            None => tx
                .query_row("SELECT stock FROM items WHERE id = ?1", [item_id], |r| {
                    r.get(0)
                })
                .optional()?,
        };
        let Some(current) = current else {
            return Err(AppError::validation("Item not found."));
        };
        let change = count - current.unwrap_or(0);
        match &variant {
            Some(v) => tx.execute(
                "UPDATE item_variants SET stock = ?3 WHERE item_id = ?1 AND label = ?2",
                params![item_id, v, count],
            )?,
            None => tx.execute(
                "UPDATE items SET stock = ?2 WHERE id = ?1",
                params![item_id, count],
            )?,
        };
        if change != 0 {
            tx.execute(
                "INSERT INTO stock_movements (item_id, variant, change, reason, note, user_id, at) VALUES (?1, ?2, ?3, 'adjust', ?4, ?5, ?6)",
                params![item_id, variant, change, note, me.user_id, now_unix()],
            )?;
        }
        audit::append(
            &tx,
            Some(me.user_id),
            "stock.adjusted",
            "item",
            &item_id.to_string(),
            json!({"from": current, "to": count}),
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Café: the customer's last order, to repeat it in one tap (active
    /// items only; prices are today's).
    pub fn last_order(&self, customer_id: i64) -> AppResult<Vec<(i64, Option<String>, i64)>> {
        self.require(Permission::Billing)?;
        let conn = self.conn();
        let last: Option<i64> = conn
            .query_row(
                "SELECT id FROM invoices WHERE customer_id = ?1 AND doc_type <> 'credit_note' AND status = 'final' ORDER BY id DESC LIMIT 1",
                [customer_id],
                |r| r.get(0),
            )
            .optional()?;
        let Some(inv) = last else { return Ok(vec![]) };
        let mut st = conn.prepare(
            "SELECT l.item_id, l.variant_snapshot, l.qty FROM invoice_lines l JOIN items i ON i.id = l.item_id
             WHERE l.invoice_id = ?1 AND i.active = 1 AND i.type <> 'membership' AND l.unit_price_paise > 0 ORDER BY l.line_no",
        )?;
        let rows = st.query_map([inv], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }
}
