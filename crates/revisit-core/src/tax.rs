//! GST registrations over time (Settings → Tax), tax settings, and the
//! catalog checks GST billing needs. A change of status or GSTIN takes
//! effect from a date and starts a new invoice series; old bills keep the
//! registration they were issued under.

use crate::app::Core;
use crate::audit;
use crate::billing;
use crate::catalog::FieldError;
use crate::dates::{self, Ymd};
use crate::db::{self, now_unix};
use crate::error::{AppError, AppResult};
use crate::gst::{self, HsnSuggestion};
use crate::roles::Permission;
use crate::setup::{BusinessDetails, GstStatus};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::json;

/// Credit notes have their own series, so no registration may use it.
pub const CREDIT_NOTE_SERIES: &str = "CN";
/// A change can be scheduled at most this far ahead.
pub const MAX_DAYS_AHEAD: i64 = 90;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Registration {
    pub id: i64,
    pub status: GstStatus,
    pub gstin: Option<String>,
    pub legal_name: Option<String>,
    pub trade_name: String,
    pub address: String,
    pub effective_from: String,
    pub series: String,
}

const REG_COLS: &str = "id, status, gstin, legal_name, trade_name, address, effective_from, series";

fn status_from(s: &str) -> GstStatus {
    match s {
        "regular" => GstStatus::Regular,
        "composition" => GstStatus::Composition,
        _ => GstStatus::Unregistered,
    }
}

pub fn status_str(s: GstStatus) -> &'static str {
    match s {
        GstStatus::Regular => "regular",
        GstStatus::Composition => "composition",
        GstStatus::Unregistered => "unregistered",
    }
}

fn reg_row(r: &rusqlite::Row) -> rusqlite::Result<Registration> {
    let status: String = r.get(1)?;
    Ok(Registration {
        id: r.get(0)?,
        status: status_from(&status),
        gstin: r.get(2)?,
        legal_name: r.get(3)?,
        trade_name: r.get(4)?,
        address: r.get(5)?,
        effective_from: r.get(6)?,
        series: r.get(7)?,
    })
}

/// The registration in force on `date` (YYYY-MM-DD).
pub fn registration_on(conn: &Connection, date: &str) -> AppResult<Registration> {
    conn.query_row(
        &format!(
            "SELECT {REG_COLS} FROM tax_registrations WHERE effective_from <= ?1
             ORDER BY effective_from DESC LIMIT 1"
        ),
        [date],
        reg_row,
    )
    .optional()?
    .ok_or(AppError::NotSetUp)
}

pub fn registration_by_id(conn: &Connection, id: i64) -> AppResult<Registration> {
    Ok(conn.query_row(
        &format!("SELECT {REG_COLS} FROM tax_registrations WHERE id = ?1"),
        [id],
        reg_row,
    )?)
}

pub fn registrations(conn: &Connection) -> AppResult<Vec<Registration>> {
    let mut st = conn.prepare(&format!(
        "SELECT {REG_COLS} FROM tax_registrations ORDER BY effective_from"
    ))?;
    let v = st.query_map([], reg_row)?.collect::<Result<_, _>>()?;
    Ok(v)
}

/// The registration a saved bill was issued under. Bills from before this
/// module have no GST row; their series tells.
pub fn registration_of_invoice(conn: &Connection, invoice_id: i64) -> AppResult<Registration> {
    let id: Option<i64> = conn
        .query_row(
            "SELECT registration_id FROM invoice_gst WHERE invoice_id = ?1",
            [invoice_id],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(id) = id {
        return registration_by_id(conn, id);
    }
    let (series, orig, date): (String, Option<i64>, String) = conn.query_row(
        "SELECT series, cancels_invoice_id, business_date FROM invoices WHERE id = ?1",
        [invoice_id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    if let Some(o) = orig {
        return registration_of_invoice(conn, o);
    }
    let by_series = conn
        .query_row(
            &format!("SELECT {REG_COLS} FROM tax_registrations WHERE series = ?1"),
            [&series],
            reg_row,
        )
        .optional()?;
    match by_series {
        Some(r) => Ok(r),
        None => registration_on(conn, &date),
    }
}

/// Business details as they apply today: GST fields come from the
/// registration in force.
pub fn overlay(mut b: BusinessDetails, r: &Registration) -> BusinessDetails {
    b.gst_status = r.status;
    b.gstin = r.gstin.clone();
    b.legal_name = r.legal_name.clone();
    b.invoice_prefix = r.series.clone();
    if !r.trade_name.is_empty() {
        b.name = r.trade_name.clone();
    }
    if !r.address.is_empty() {
        b.address = r.address.clone();
    }
    b
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaxSettings {
    /// Annual turnover above ₹5 crore: HSN codes need 6 digits.
    #[serde(default)]
    pub large_taxpayer: bool,
    /// Print "Whether tax is payable on reverse charge: No" on tax invoices.
    #[serde(default = "yes")]
    pub show_reverse_charge: bool,
    /// Name printed under "Authorised signatory" (optional).
    #[serde(default)]
    pub signatory: String,
}

fn yes() -> bool {
    true
}

impl Default for TaxSettings {
    fn default() -> Self {
        TaxSettings {
            large_taxpayer: false,
            show_reverse_charge: true,
            signatory: String::new(),
        }
    }
}

pub fn tax_settings(conn: &Connection) -> AppResult<TaxSettings> {
    Ok(db::get_setting(conn, "tax")?
        .and_then(|j| serde_json::from_str(&j).ok())
        .unwrap_or_default())
}

pub fn hsn_min_digits(s: &TaxSettings) -> usize {
    let c = gst::config();
    if s.large_taxpayer {
        c.hsn_min_digits_large
    } else {
        c.hsn_min_digits_small
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaxChangeInput {
    pub status: GstStatus,
    #[serde(default)]
    pub gstin: Option<String>,
    #[serde(default)]
    pub legal_name: Option<String>,
    pub trade_name: String,
    #[serde(default)]
    pub address: String,
    pub effective_from: String,
    pub series: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaxOverview {
    pub current: Registration,
    pub pending: Option<Registration>,
    pub history: Vec<Registration>,
    pub settings: TaxSettings,
    pub state_code: String,
    pub today: String,
    pub last_bill_date: Option<String>,
    /// Series names already used (a new one must differ).
    pub used_series: Vec<String>,
    pub einvoice_turnover_label: String,
    pub large_turnover_label: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MissingHsn {
    pub item_id: i64,
    pub name: String,
    pub hsn_sac: Option<String>,
    pub problem: String,
}

/// Active items that can't go on a GST bill yet.
pub fn items_missing_hsn(conn: &Connection, min_digits: usize) -> AppResult<Vec<MissingHsn>> {
    let mut st = conn.prepare(
        "SELECT id, name, hsn_sac FROM items WHERE active = 1 ORDER BY name COLLATE NOCASE",
    )?;
    let rows: Vec<(i64, String, Option<String>)> = st
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<Result<_, _>>()?;
    Ok(rows
        .into_iter()
        .filter_map(|(id, name, h)| {
            gst::check_hsn(h.as_deref().unwrap_or(""), min_digits)
                .err()
                .map(|p| MissingHsn {
                    item_id: id,
                    name,
                    hsn_sac: h,
                    problem: p,
                })
        })
        .collect())
}

fn used_series(conn: &Connection) -> AppResult<Vec<String>> {
    let mut st = conn.prepare(
        "SELECT series FROM tax_registrations UNION SELECT DISTINCT series FROM invoices ORDER BY 1",
    )?;
    let v = st.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
    Ok(v)
}

fn fe(field: &'static str, message: impl Into<String>) -> FieldError {
    FieldError {
        field,
        message: message.into(),
    }
}

fn plain_text(s: &str, max: usize) -> Option<String> {
    let t = s.trim();
    if t.is_empty()
        || t.chars().count() > max
        || t.chars().any(|c| crate::text::hidden(c) && c != '\n')
    {
        None
    } else {
        Some(t.to_string())
    }
}

impl Core {
    fn tax_today() -> String {
        dates::ist_date(now_unix()).iso()
    }

    pub fn tax_overview(&self) -> AppResult<TaxOverview> {
        self.require(Permission::ManageTax)?;
        let conn = self.conn();
        let today = Self::tax_today();
        let current = registration_on(&conn, &today)?;
        let history = registrations(&conn)?;
        let pending = history.iter().find(|r| r.effective_from > today).cloned();
        let biz: BusinessDetails = db::get_setting(&conn, "business")?
            .and_then(|j| serde_json::from_str(&j).ok())
            .ok_or(AppError::NotSetUp)?;
        let last_bill_date =
            conn.query_row("SELECT MAX(business_date) FROM invoices", [], |r| r.get(0))?;
        let c = gst::config();
        Ok(TaxOverview {
            current,
            pending,
            history,
            settings: tax_settings(&conn)?,
            state_code: biz.state_code,
            today,
            last_bill_date,
            used_series: used_series(&conn)?,
            einvoice_turnover_label: c.einvoice_turnover_label.clone(),
            large_turnover_label: c.large_turnover_label.clone(),
        })
    }

    /// Schedule a change of GST status or GSTIN. Owner only, fresh PIN.
    /// Never backdated: it starts today or later, never before the last bill.
    pub fn tax_change(&self, input: &TaxChangeInput) -> AppResult<Registration> {
        let me = self.require(Permission::ManageTax)?;
        let mut conn = self.conn();
        let today = Self::tax_today();
        let today_ymd = Ymd::parse(&today).expect("iso");
        let biz: BusinessDetails = db::get_setting(&conn, "business")?
            .and_then(|j| serde_json::from_str(&j).ok())
            .ok_or(AppError::NotSetUp)?;
        let current = registration_on(&conn, &today)?;
        let mut errs = Vec::new();

        let eff = Ymd::parse(input.effective_from.trim());
        let last_bill: Option<String> =
            conn.query_row("SELECT MAX(business_date) FROM invoices", [], |r| r.get(0))?;
        match eff {
            None => errs.push(fe("effectiveFrom", "Choose the date this starts from.")),
            Some(d) if d < today_ymd => errs.push(fe(
                "effectiveFrom",
                "This can't start in the past. Choose today or a later date.",
            )),
            Some(d) if dates::days_between(today_ymd, d) > MAX_DAYS_AHEAD => errs.push(fe(
                "effectiveFrom",
                format!("Choose a date within the next {MAX_DAYS_AHEAD} days."),
            )),
            Some(d) if last_bill.as_deref().is_some_and(|l| d.iso().as_str() < l) => errs.push(fe(
                "effectiveFrom",
                "This can't start before your last bill.",
            )),
            Some(d) if d.iso() == current.effective_from => errs.push(fe(
                "effectiveFrom",
                "Your current GST details already start on this date. Choose a later date.",
            )),
            _ => {}
        }
        let pending = registrations(&conn)?
            .into_iter()
            .find(|r| r.effective_from > today);
        if let Some(p) = &pending {
            errs.push(fe(
                "effectiveFrom",
                format!(
                    "A change is already waiting to start on {}. Remove it first.",
                    Ymd::parse(&p.effective_from)
                        .map(|d| format!("{:02}/{:02}/{}", d.d, d.m, d.y))
                        .unwrap_or_default()
                ),
            ));
        }

        let (gstin, legal_name) = match input.status {
            GstStatus::Unregistered => (None, None),
            GstStatus::Regular | GstStatus::Composition => {
                let g = match input.gstin.as_deref().map(gst::validate_gstin) {
                    Some(Ok(g)) => {
                        if g[0..2] != *biz.state_code {
                            errs.push(fe(
                                "gstin",
                                "The GSTIN's state code doesn't match your business state.",
                            ));
                        }
                        Some(g)
                    }
                    Some(Err(m)) => {
                        errs.push(fe("gstin", m));
                        None
                    }
                    None => {
                        errs.push(fe("gstin", "Enter your GSTIN."));
                        None
                    }
                };
                let l = plain_text(input.legal_name.as_deref().unwrap_or(""), 100);
                if l.is_none() {
                    errs.push(fe(
                        "legalName",
                        "Enter the legal name as on your GST certificate.",
                    ));
                }
                (g, l)
            }
        };
        if input.status == current.status && gstin == current.gstin {
            errs.push(fe(
                "status",
                "This is the same as your current GST status. Nothing to change.",
            ));
        }
        let trade_name = plain_text(&input.trade_name, 100);
        if trade_name.is_none() {
            errs.push(fe("tradeName", "Enter the name printed on your bills."));
        }
        let address = input.address.trim().to_string();
        if address.chars().count() > 300
            || address.chars().any(|c| crate::text::hidden(c) && c != '\n')
        {
            errs.push(fe("address", "Address can be at most 300 characters."));
        }
        let series = input.series.trim().to_ascii_uppercase();
        if series.is_empty()
            || series.len() > 5
            || !series.bytes().all(|c| c.is_ascii_alphanumeric())
        {
            errs.push(fe(
                "series",
                "Bill number prefix must be 1–5 letters or digits, like INV.",
            ));
        } else if series == CREDIT_NOTE_SERIES {
            errs.push(fe(
                "series",
                "CN is used for credit notes. Choose another prefix.",
            ));
        } else if used_series(&conn)?.contains(&series) {
            errs.push(fe(
                "series",
                "This prefix was used before. Choose a new one so old and new bills don't mix.",
            ));
        } else if let Some(d) = eff {
            let fy = dates::fy_label(d, u32::from(biz.fy_start_month));
            if format!("{series}/{fy}/9999").len() > 16 {
                errs.push(fe(
                    "series",
                    "This prefix is too long for GST bill numbers. Use a shorter one.",
                ));
            }
        }
        if !errs.is_empty() {
            return Err(AppError::Fields(errs));
        }
        let eff = eff.expect("checked").iso();
        let tx = conn.transaction()?;
        tx.execute(
            "INSERT INTO tax_registrations (status, gstin, legal_name, trade_name, address, effective_from, series, created_by, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                status_str(input.status),
                gstin,
                legal_name,
                trade_name,
                address,
                eff,
                series,
                me.user_id,
                now_unix()
            ],
        )?;
        let id = tx.last_insert_rowid();
        audit::append(
            &tx,
            Some(me.user_id),
            "tax.registration_scheduled",
            "tax_registration",
            &id.to_string(),
            json!({
                "from": status_str(current.status),
                "to": status_str(input.status),
                "gstin": gstin,
                "effective_from": eff,
                "series": series,
            }),
        )?;
        let r = registration_by_id(&tx, id)?;
        tx.commit()?;
        Ok(r)
    }

    /// Withdraw a change that hasn't started yet.
    pub fn tax_withdraw(&self, id: i64) -> AppResult<()> {
        let me = self.require(Permission::ManageTax)?;
        let mut conn = self.conn();
        let today = Self::tax_today();
        let tx = conn.transaction()?;
        let r = registration_by_id(&tx, id)
            .map_err(|_| AppError::validation("That change was not found."))?;
        if r.effective_from <= today {
            return Err(AppError::validation(
                "This has already started and can't be removed. Schedule a new change instead.",
            ));
        }
        tx.execute("DELETE FROM tax_registrations WHERE id = ?1", [id])?;
        audit::append(
            &tx,
            Some(me.user_id),
            "tax.registration_withdrawn",
            "tax_registration",
            &id.to_string(),
            json!({"effective_from": r.effective_from, "to": status_str(r.status)}),
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn tax_settings_update(&self, s: TaxSettings) -> AppResult<TaxSettings> {
        let me = self.require(Permission::ManageTax)?;
        let mut out = s.clone();
        out.signatory = s.signatory.trim().to_string();
        if out.signatory.chars().count() > 60 || out.signatory.chars().any(crate::text::hidden) {
            return Err(AppError::Fields(vec![fe(
                "signatory",
                "The signatory name can be at most 60 characters.",
            )]));
        }
        let conn = self.conn();
        db::set_setting(&conn, "tax", &serde_json::to_string(&out).expect("json"))?;
        audit::append(
            &conn,
            Some(me.user_id),
            "tax.settings_changed",
            "settings",
            "tax",
            json!({"large_taxpayer": out.large_taxpayer, "show_reverse_charge": out.show_reverse_charge}),
        )?;
        Ok(out)
    }

    /// Items that need an HSN/SAC code before a GST bill. Shown in Catalog
    /// while the business is GST-registered.
    pub fn gst_items_missing_hsn(&self) -> AppResult<Vec<MissingHsn>> {
        self.require(Permission::EditCatalog)?;
        let conn = self.conn();
        let r = registration_on(&conn, &Self::tax_today())?;
        if r.status != GstStatus::Regular {
            return Ok(Vec::new());
        }
        items_missing_hsn(&conn, hsn_min_digits(&tax_settings(&conn)?))
    }

    /// Show the GST menu: registered now, or at any time before (returns
    /// for those months are still needed after de-registering).
    pub fn gst_menu(&self) -> AppResult<bool> {
        self.require(Permission::Billing)?;
        Ok(registrations(&self.conn())?
            .iter()
            .any(|r| r.status != GstStatus::Unregistered))
    }

    /// Reference data (no customer or business data), also used by the
    /// setup wizard before anyone has signed in.
    pub fn hsn_suggestions(&self) -> AppResult<Vec<HsnSuggestion>> {
        Ok(gst::hsn_suggestions(self.business_type().as_str()))
    }
}

/// Used by billing: today's registration (falls back to setup details for
/// databases that somehow lack one).
pub fn current_business(conn: &Connection) -> AppResult<BusinessDetails> {
    let b = billing::business_raw(conn)?;
    let today = dates::ist_date(now_unix()).iso();
    match registration_on(conn, &today) {
        Ok(r) => Ok(overlay(b, &r)),
        Err(AppError::NotSetUp) => Ok(b),
        Err(e) => Err(e),
    }
}
