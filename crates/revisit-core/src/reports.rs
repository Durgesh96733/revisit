//! Dashboard, reports and exports (CSV and Excel), with formula-injection
//! protection. Exports are built here as bytes; the app shell asks the
//! owner where to save them (Windows file dialog) and writes them there.

use crate::app::Core;
use crate::audit;
use crate::dates::{self, Ymd};
use crate::db::now_unix;
use crate::error::{AppError, AppResult};
use crate::retention::{self, Status};
use crate::roles::Permission;
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use serde_json::json;

pub const MAX_RANGE_DAYS: i64 = 366;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ReportKind {
    SalesByDay,
    SalesByItem,
    SalesByStaff,
    SalesByUser,
    PaymentModes,
    GstByRate,
    HsnSummary,
    Discounts,
    NewCustomers,
    StockMovements,
    CustomerList,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ColKind {
    Text,
    Int,
    Money,
    /// GST rate in basis points (1800 = 18%).
    Rate,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(untagged)]
pub enum Cell {
    Text(String),
    Int(i64),
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Column {
    pub label: String,
    pub kind: ColKind,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Table {
    pub title: String,
    pub from: String,
    pub to: String,
    pub columns: Vec<Column>,
    pub rows: Vec<Vec<Cell>>,
    /// Sum of each money/int column (None for text).
    pub totals: Vec<Option<i64>>,
}

pub(crate) fn col(label: &str, kind: ColKind) -> Column {
    Column {
        label: label.into(),
        kind,
    }
}

pub(crate) fn finish(
    title: &str,
    from: Ymd,
    to: Ymd,
    columns: Vec<Column>,
    rows: Vec<Vec<Cell>>,
    sum: bool,
) -> Table {
    let totals = columns
        .iter()
        .enumerate()
        .map(|(i, c)| {
            (sum && matches!(c.kind, ColKind::Int | ColKind::Money)).then(|| {
                rows.iter()
                    .map(|r| match &r[i] {
                        Cell::Int(v) => *v,
                        Cell::Text(_) => 0,
                    })
                    .sum()
            })
        })
        .collect();
    Table {
        title: title.into(),
        from: from.iso(),
        to: to.iso(),
        columns,
        rows,
        totals,
    }
}

/// Signed amount: credit notes count as negative on their own date.
const SIGN: &str = "CASE WHEN i.doc_type = 'credit_note' THEN -1 ELSE 1 END";

type Rows = Vec<Vec<Cell>>;

fn query(conn: &Connection, sql: &str, from: &str, to: &str, kinds: &[ColKind]) -> AppResult<Rows> {
    let mut st = conn.prepare(sql)?;
    let rows = st.query_map(params![from, to], |r| {
        kinds
            .iter()
            .enumerate()
            .map(|(i, k)| match k {
                ColKind::Text => Ok(Cell::Text(
                    r.get::<_, Option<String>>(i)?.unwrap_or_default(),
                )),
                _ => Ok(Cell::Int(r.get::<_, Option<i64>>(i)?.unwrap_or(0))),
            })
            .collect::<rusqlite::Result<Vec<Cell>>>()
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub(crate) fn build(conn: &Connection, kind: ReportKind, from: Ymd, to: Ymd) -> AppResult<Table> {
    use ColKind::*;
    let (f, t) = (from.iso(), to.iso());
    let in_range = "i.business_date BETWEEN ?1 AND ?2";
    Ok(match kind {
        ReportKind::SalesByDay => {
            let sql = format!(
                "SELECT i.business_date, SUM(CASE WHEN i.doc_type <> 'credit_note' THEN 1 ELSE 0 END),
                        SUM({SIGN} * i.taxable_paise), SUM({SIGN} * i.tax_paise), SUM({SIGN} * i.discount_paise),
                        SUM({SIGN} * i.total_paise)
                 FROM invoices i WHERE {in_range} GROUP BY i.business_date ORDER BY i.business_date"
            );
            let k = [Text, Int, Money, Money, Money, Money];
            let cols = vec![
                col("Date", Text),
                col("Bills", Int),
                col("Taxable value", Money),
                col("GST", Money),
                col("Discounts", Money),
                col("Net sales", Money),
            ];
            finish(
                "Sales by day",
                from,
                to,
                cols,
                query(conn, &sql, &f, &t, &k)?,
                true,
            )
        }
        ReportKind::SalesByItem => {
            let sql = format!(
                "SELECT l.name_snapshot, COALESCE(l.variant_snapshot, ''), SUM({SIGN} * l.qty), SUM({SIGN} * (l.gross_paise - l.discount_paise))
                 FROM invoice_lines l JOIN invoices i ON i.id = l.invoice_id WHERE {in_range}
                 GROUP BY l.name_snapshot, l.variant_snapshot ORDER BY 4 DESC"
            );
            let k = [Text, Text, Int, Money];
            let cols = vec![
                col("Item", Text),
                col("Size/variant", Text),
                col("Quantity", Int),
                col("Sales (after discount)", Money),
            ];
            finish(
                "Sales by item",
                from,
                to,
                cols,
                query(conn, &sql, &f, &t, &k)?,
                true,
            )
        }
        ReportKind::SalesByStaff => {
            // Commission report: who served each line (salon/gym/clinic).
            let sql = format!(
                "SELECT COALESCE(u.name, '(not set)'), SUM({SIGN} * l.qty), SUM({SIGN} * (l.gross_paise - l.discount_paise))
                 FROM invoice_lines l JOIN invoices i ON i.id = l.invoice_id LEFT JOIN users u ON u.id = l.staff_id
                 WHERE {in_range} GROUP BY l.staff_id ORDER BY 3 DESC"
            );
            let k = [Text, Int, Money];
            let cols = vec![
                col("Served by", Text),
                col("Services/items", Int),
                col("Value (after discount)", Money),
            ];
            finish(
                "Sales by staff who served",
                from,
                to,
                cols,
                query(conn, &sql, &f, &t, &k)?,
                true,
            )
        }
        ReportKind::SalesByUser => {
            let sql = format!(
                "SELECT u.name, SUM(CASE WHEN i.doc_type <> 'credit_note' THEN 1 ELSE 0 END),
                        SUM(CASE WHEN i.doc_type = 'credit_note' THEN 1 ELSE 0 END),
                        SUM(CASE WHEN i.approved_by IS NOT NULL THEN 1 ELSE 0 END), SUM({SIGN} * i.discount_paise), SUM({SIGN} * i.total_paise)
                 FROM invoices i JOIN users u ON u.id = i.user_id WHERE {in_range} GROUP BY i.user_id ORDER BY 6 DESC"
            );
            let k = [Text, Int, Int, Int, Money, Money];
            let cols = vec![
                col("Billed by", Text),
                col("Bills", Int),
                col("Credit notes", Int),
                col("PIN-approved discounts", Int),
                col("Discounts", Money),
                col("Net sales", Money),
            ];
            finish(
                "Sales by person billing",
                from,
                to,
                cols,
                query(conn, &sql, &f, &t, &k)?,
                true,
            )
        }
        ReportKind::PaymentModes => {
            let sql = format!(
                "SELECT p.mode, COUNT(*), SUM({SIGN} * p.amount_paise) FROM payments p JOIN invoices i ON i.id = p.invoice_id
                 WHERE {in_range} GROUP BY p.mode ORDER BY 3 DESC"
            );
            let k = [Text, Int, Money];
            let cols = vec![
                col("Payment mode", Text),
                col("Payments", Int),
                col("Amount", Money),
            ];
            finish(
                "Payments by mode",
                from,
                to,
                cols,
                query(conn, &sql, &f, &t, &k)?,
                true,
            )
        }
        ReportKind::GstByRate => {
            let sql = format!(
                "SELECT printf('%d%%', l.gst_rate_bp / 100), SUM({SIGN} * l.taxable_paise), SUM({SIGN} * l.cgst_paise),
                        SUM({SIGN} * l.sgst_paise), SUM({SIGN} * l.igst_paise),
                        SUM({SIGN} * (l.cgst_paise + l.sgst_paise + l.igst_paise))
                 FROM invoice_lines l JOIN invoices i ON i.id = l.invoice_id
                 WHERE {in_range} AND i.doc_type IN ('tax_invoice', 'credit_note') GROUP BY l.gst_rate_bp ORDER BY l.gst_rate_bp"
            );
            let k = [Text, Money, Money, Money, Money, Money];
            let cols = vec![
                col("GST rate", Text),
                col("Taxable value", Money),
                col("CGST", Money),
                col("SGST", Money),
                col("IGST", Money),
                col("Total GST", Money),
            ];
            finish(
                "GST summary by rate (for your accountant)",
                from,
                to,
                cols,
                query(conn, &sql, &f, &t, &k)?,
                true,
            )
        }
        ReportKind::HsnSummary => {
            let sql = format!(
                "SELECT COALESCE(l.hsn_sac_snapshot, '(none)'), printf('%d%%', l.gst_rate_bp / 100), SUM({SIGN} * l.qty),
                        SUM({SIGN} * l.taxable_paise), SUM({SIGN} * (l.cgst_paise + l.sgst_paise + l.igst_paise))
                 FROM invoice_lines l JOIN invoices i ON i.id = l.invoice_id
                 WHERE {in_range} AND i.doc_type IN ('tax_invoice', 'credit_note')
                 GROUP BY l.hsn_sac_snapshot, l.gst_rate_bp ORDER BY 1, l.gst_rate_bp"
            );
            let k = [Text, Text, Int, Money, Money];
            let cols = vec![
                col("HSN/SAC", Text),
                col("GST rate", Text),
                col("Quantity", Int),
                col("Taxable value", Money),
                col("GST", Money),
            ];
            finish(
                "HSN/SAC summary",
                from,
                to,
                cols,
                query(conn, &sql, &f, &t, &k)?,
                true,
            )
        }
        ReportKind::Discounts => {
            let sql = format!(
                "SELECT i.business_date, i.number, u.name, COALESCE(a.name, ''), i.discount_paise, i.loyalty_paise,
                        COALESCE((SELECT redeemed_paise FROM offers o WHERE o.redeemed_invoice_id = i.id), 0)
                 FROM invoices i JOIN users u ON u.id = i.user_id LEFT JOIN users a ON a.id = i.approved_by
                 WHERE {in_range} AND i.doc_type <> 'credit_note' AND i.discount_paise > 0 ORDER BY i.id"
            );
            let k = [Text, Text, Text, Text, Money, Money, Money];
            let cols = vec![
                col("Date", Text),
                col("Bill", Text),
                col("Billed by", Text),
                col("Approved by", Text),
                col("Total discount", Money),
                col("Loyalty reward", Money),
                col("Offer", Money),
            ];
            finish(
                "Discounts, loyalty rewards and offers",
                from,
                to,
                cols,
                query(conn, &sql, &f, &t, &k)?,
                true,
            )
        }
        ReportKind::NewCustomers => {
            let sql =
                "SELECT date(c.created_at + 19800, 'unixepoch'), COALESCE(u.name, ''), COUNT(*),
                              SUM(c.marketing_consent)
                       FROM customers c LEFT JOIN users u ON u.id = c.created_by_user
                       WHERE date(c.created_at + 19800, 'unixepoch') BETWEEN ?1 AND ?2
                       GROUP BY 1, c.created_by_user ORDER BY 1, 2";
            let k = [Text, Text, Int, Int];
            let cols = vec![
                col("Date", Text),
                col("Added by", Text),
                col("New customers", Int),
                col("Agreed to messages", Int),
            ];
            finish(
                "New customers by person",
                from,
                to,
                cols,
                query(conn, sql, &f, &t, &k)?,
                true,
            )
        }
        ReportKind::StockMovements => {
            let sql = "SELECT date(m.at + 19800, 'unixepoch'), it.name, COALESCE(m.variant, ''), m.reason, m.change,
                              COALESCE(inv.number, ''), m.note, u.name
                       FROM stock_movements m JOIN items it ON it.id = m.item_id JOIN users u ON u.id = m.user_id
                       LEFT JOIN invoices inv ON inv.id = m.invoice_id
                       WHERE date(m.at + 19800, 'unixepoch') BETWEEN ?1 AND ?2 ORDER BY m.id";
            let k = [Text, Text, Text, Text, Int, Text, Text, Text];
            let cols = vec![
                col("Date", Text),
                col("Item", Text),
                col("Size/variant", Text),
                col("Reason", Text),
                col("Change", Int),
                col("Bill", Text),
                col("Note", Text),
                col("By", Text),
            ];
            finish(
                "Stock movements",
                from,
                to,
                cols,
                query(conn, sql, &f, &t, &k)?,
                false,
            )
        }
        ReportKind::CustomerList => {
            let sql = "SELECT c.name, c.phone_e164,
                              CASE WHEN c.dob_day IS NULL THEN '' ELSE printf('%02d/%02d', c.dob_day, c.dob_month) END,
                              CASE WHEN c.marketing_consent = 1 AND c.opted_out_at IS NULL THEN 'yes' ELSE 'no' END,
                              (SELECT COUNT(*) FROM visits v WHERE v.customer_id = c.id),
                              (SELECT MAX(date) FROM visits v WHERE v.customer_id = c.id),
                              (SELECT COALESCE(SUM(total_paise), 0) FROM invoices i WHERE i.customer_id = c.id
                                 AND i.doc_type <> 'credit_note' AND i.status = 'final')
                       FROM customers c WHERE c.erased_at IS NULL AND ?1 <= ?2 ORDER BY c.name COLLATE NOCASE";
            let k = [Text, Text, Text, Text, Int, Text, Money];
            let cols = vec![
                col("Name", Text),
                col("Mobile", Text),
                col("Birthday", Text),
                col("WhatsApp consent", Text),
                col("Visits", Int),
                col("Last visit", Text),
                col("Total spent", Money),
            ];
            finish(
                "Customer list",
                from,
                to,
                cols,
                query(conn, sql, &f, &t, &k)?,
                false,
            )
        }
    })
}

// ---------------------------------------------------------------- export

/// Cells a spreadsheet could run as a formula get a leading apostrophe.
pub fn neutralize(s: &str) -> String {
    let s: String = s.chars().take(500).collect();
    match s.chars().next() {
        Some('=' | '+' | '-' | '@' | '\t' | '\r' | '|' | '%') => format!("'{s}"),
        _ => s,
    }
}

fn money_text(p: i64) -> String {
    let sign = if p < 0 { "-" } else { "" };
    format!("{sign}{}.{:02}", p.abs() / 100, p.abs() % 100)
}

pub(crate) fn rate_text(bp: i64) -> String {
    let whole = bp / 100;
    match bp % 100 {
        0 => whole.to_string(),
        f if f % 10 == 0 => format!("{whole}.{}", f / 10),
        f => format!("{whole}.{f:02}"),
    }
}

fn csv_field(s: &str) -> String {
    if s.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

pub fn to_csv(t: &Table) -> String {
    let mut out = String::from("\u{feff}"); // BOM so Excel reads ₹ and Indian names correctly
    out.push_str(
        &t.columns
            .iter()
            .map(|c| csv_field(&neutralize(&c.label)))
            .collect::<Vec<_>>()
            .join(","),
    );
    out.push_str("\r\n");
    for r in &t.rows {
        let line: Vec<String> = r
            .iter()
            .zip(&t.columns)
            .map(|(cell, c)| match (cell, c.kind) {
                (Cell::Text(s), _) => csv_field(&neutralize(s)),
                (Cell::Int(v), ColKind::Money) => money_text(*v),
                (Cell::Int(v), ColKind::Rate) => rate_text(*v),
                (Cell::Int(v), _) => v.to_string(),
            })
            .collect();
        out.push_str(&line.join(","));
        out.push_str("\r\n");
    }
    out
}

pub fn to_xlsx(t: &Table) -> AppResult<Vec<u8>> {
    to_xlsx_sheets(&[("Report", t)], true)
}

/// One workbook, one sheet per table. `heading` adds the title and date
/// rows above the column names (off for files other tools import).
pub fn to_xlsx_sheets(sheets: &[(&str, &Table)], heading: bool) -> AppResult<Vec<u8>> {
    use rust_xlsxwriter::Workbook;
    let err = |_| AppError::Internal("xlsx".into());
    let mut wb = Workbook::new();
    for (name, t) in sheets {
        let ws = wb.add_worksheet();
        ws.set_name(*name).map_err(err)?;
        write_sheet(ws, t, heading)?;
    }
    wb.save_to_buffer().map_err(err)
}

fn write_sheet(ws: &mut rust_xlsxwriter::Worksheet, t: &Table, heading: bool) -> AppResult<()> {
    use rust_xlsxwriter::Format;
    let err = |_| AppError::Internal("xlsx".into());
    let bold = Format::new().set_bold();
    let money = Format::new().set_num_format("#,##0.00");
    let top: u32 = if heading { 3 } else { 0 };
    if heading {
        ws.write_string_with_format(0, 0, neutralize(&t.title), &bold)
            .map_err(err)?;
        ws.write_string(1, 0, format!("{} to {}", t.from, t.to))
            .map_err(err)?;
    }
    for (c, h) in t.columns.iter().enumerate() {
        ws.write_string_with_format(top, c as u16, neutralize(&h.label), &bold)
            .map_err(err)?;
    }
    for (r, row) in t.rows.iter().enumerate() {
        let r = r as u32 + top + 1;
        for (c, (cell, colm)) in row.iter().zip(&t.columns).enumerate() {
            let c = c as u16;
            match (cell, colm.kind) {
                // Written as text cells: Excel never runs them, and the
                // apostrophe rule keeps them safe if re-saved as CSV.
                (Cell::Text(s), _) => ws.write_string(r, c, neutralize(s)).map(|_| ()),
                (Cell::Int(v), ColKind::Money) => ws
                    .write_number_with_format(r, c, *v as f64 / 100.0, &money)
                    .map(|_| ()),
                (Cell::Int(v), ColKind::Rate) => {
                    ws.write_number(r, c, *v as f64 / 100.0).map(|_| ())
                }
                (Cell::Int(v), _) => ws.write_number(r, c, *v as f64).map(|_| ()),
            }
            .map_err(err)?;
        }
    }
    let tr = t.rows.len() as u32 + top + 1;
    if t.totals.iter().any(Option::is_some) {
        ws.write_string_with_format(tr, 0, "Total", &bold)
            .map_err(err)?;
        for (c, (tot, colm)) in t.totals.iter().zip(&t.columns).enumerate() {
            if let Some(v) = tot {
                let c = c as u16;
                if colm.kind == ColKind::Money {
                    ws.write_number_with_format(tr, c, *v as f64 / 100.0, &money)
                        .map_err(err)?;
                } else {
                    ws.write_number(tr, c, *v as f64).map_err(err)?;
                }
            }
        }
    }
    ws.autofit();
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ExportFormat {
    Csv,
    Xlsx,
}

pub struct ExportFile {
    pub file_name: String,
    pub bytes: Vec<u8>,
}

// ---------------------------------------------------------------- dashboard

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Dashboard {
    pub date: String,
    pub sales_paise: i64,
    pub bills: i64,
    pub new_customers: i64,
    pub returning_customers: i64,
    /// % of today's bills with no customer details (basis points).
    pub walkin_bp: i64,
    pub regulars: i64,
    pub at_risk: i64,
    /// Win-back messages sent in the last 30 days, and how many came back.
    pub winbacks_30d: i64,
    pub came_back_30d: i64,
    pub recovered_month_paise: i64,
    pub recovered_all_time_paise: i64,
    pub low_stock: i64,
    pub memberships_expiring_7d: i64,
    pub appointments_today: i64,
    pub messages_waiting: i64,
}

fn parse_range(from: &str, to: &str) -> AppResult<(Ymd, Ymd)> {
    let f = Ymd::parse(from).ok_or_else(|| AppError::validation("Choose a start date."))?;
    let t = Ymd::parse(to).ok_or_else(|| AppError::validation("Choose an end date."))?;
    if f > t {
        return Err(AppError::validation(
            "The start date is after the end date.",
        ));
    }
    if dates::days_between(f, t) >= MAX_RANGE_DAYS {
        return Err(AppError::validation("Choose up to one year at a time."));
    }
    Ok((f, t))
}

impl Core {
    pub fn dashboard(&self) -> AppResult<Dashboard> {
        self.require(Permission::ViewReports)?;
        let conn = self.conn();
        let today = dates::ist_date(now_unix());
        let t = today.iso();
        let one = |sql: &str| -> AppResult<i64> {
            Ok(conn
                .query_row(sql, [&t], |r| r.get::<_, Option<i64>>(0))?
                .unwrap_or(0))
        };
        let sales = one(
            "SELECT SUM(CASE WHEN doc_type = 'credit_note' THEN -total_paise ELSE total_paise END) FROM invoices WHERE business_date = ?1",
        )?;
        let bills = one(
            "SELECT COUNT(*) FROM invoices WHERE business_date = ?1 AND doc_type <> 'credit_note'",
        )?;
        let walkins = one(
            "SELECT COUNT(*) FROM invoices WHERE business_date = ?1 AND doc_type <> 'credit_note' AND customer_id IS NULL",
        )?;
        let new_c = one(
            "SELECT COUNT(*) FROM visits v WHERE v.date = ?1 AND NOT EXISTS (SELECT 1 FROM visits w WHERE w.customer_id = v.customer_id AND w.date < ?1)",
        )?;
        let returning = one(
            "SELECT COUNT(*) FROM visits v WHERE v.date = ?1 AND EXISTS (SELECT 1 FROM visits w WHERE w.customer_id = v.customer_id AND w.date < ?1)",
        )?;
        let low_stock = one(
            "SELECT (SELECT COUNT(*) FROM items WHERE active = 1 AND stock IS NOT NULL AND low_stock_at IS NOT NULL AND stock <= low_stock_at)
                  + (SELECT COUNT(*) FROM item_variants v JOIN items i ON i.id = v.item_id
                     WHERE i.active = 1 AND v.active = 1 AND v.stock IS NOT NULL AND i.low_stock_at IS NOT NULL AND v.stock <= i.low_stock_at)
                  + 0 * length(?1)",
        )?;
        let expiring: i64 = conn.query_row(
            "SELECT COUNT(*) FROM memberships WHERE status = 'active' AND covers_item_id IS NULL AND end_on BETWEEN ?1 AND ?2",
            params![t, dates::from_days(dates::to_days(today) + 7).iso()],
            |r| r.get(0),
        )?;
        let from = dates::ist_midnight(today);
        let appts: i64 = conn.query_row(
            "SELECT COUNT(*) FROM appointments WHERE status = 'booked' AND starts_at >= ?1 AND starts_at < ?2",
            params![from, from + 86_400],
            |r| r.get(0),
        )?;
        let waiting = one(
            "SELECT COUNT(*) FROM messages WHERE status IN ('queued', 'opened') AND due_on <= ?1",
        )?;
        let report = retention::weekly_report(self, &conn, today)?;
        let s = retention::retention_settings(self, &conn)?;
        // Regulars: classify everyone once.
        let mut regulars = 0;
        {
            let mut st = conn.prepare("SELECT v.customer_id, v.date FROM visits v JOIN customers c ON c.id = v.customer_id WHERE c.erased_at IS NULL AND v.date <= ?1 ORDER BY 1, 2")?;
            let mut cur: Option<i64> = None;
            let mut list: Vec<Ymd> = Vec::new();
            let mut flush = |list: &mut Vec<Ymd>| {
                if !list.is_empty() {
                    let m = retention::compute(list, today, &s, false);
                    if m.regular && !matches!(m.status, Status::Lapsed) {
                        regulars += 1;
                    }
                    list.clear();
                }
            };
            for r in st.query_map([&t], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))? {
                let (cid, d) = r?;
                if cur != Some(cid) {
                    flush(&mut list);
                    cur = Some(cid);
                }
                if let Some(d) = Ymd::parse(&d) {
                    list.push(d);
                }
            }
            flush(&mut list);
        }
        let month_start = Ymd {
            y: today.y,
            m: today.m,
            d: 1,
        };
        let (w30, back30, _) = retention::recovered_between(
            &conn,
            dates::from_days(dates::to_days(today) - 29),
            dates::from_days(dates::to_days(today) + 1),
            &s,
        )?;
        let (_, _, month) = retention::recovered_between(
            &conn,
            month_start,
            dates::from_days(dates::to_days(today) + 1),
            &s,
        )?;
        let (_, _, all) = retention::recovered_between(
            &conn,
            Ymd {
                y: 2000,
                m: 1,
                d: 1,
            },
            dates::from_days(dates::to_days(today) + 1),
            &s,
        )?;
        Ok(Dashboard {
            date: t.clone(),
            sales_paise: sales,
            bills,
            new_customers: new_c,
            returning_customers: returning,
            walkin_bp: if bills > 0 {
                walkins * 10_000 / bills
            } else {
                0
            },
            regulars,
            at_risk: report.at_risk.len() as i64,
            winbacks_30d: w30,
            came_back_30d: back30,
            recovered_month_paise: month,
            recovered_all_time_paise: all,
            low_stock,
            memberships_expiring_7d: expiring,
            appointments_today: appts,
            messages_waiting: waiting,
        })
    }

    pub fn report(&self, kind: ReportKind, from: &str, to: &str) -> AppResult<Table> {
        if kind == ReportKind::CustomerList {
            // Full customer list: owner only, PIN re-entry, logged.
            let me = self.require(Permission::ExportCustomers)?;
            let conn = self.conn();
            let t = build(
                &conn,
                kind,
                Ymd {
                    y: 2000,
                    m: 1,
                    d: 1,
                },
                dates::ist_date(now_unix()),
            )?;
            audit::append(
                &conn,
                Some(me.user_id),
                "customers.viewed_list",
                "customers",
                "",
                json!({"rows": t.rows.len()}),
            )?;
            return Ok(t);
        }
        self.require(Permission::ViewReports)?;
        let (f, t) = parse_range(from, to)?;
        build(&self.conn(), kind, f, t)
    }

    /// Build an export file. Every export is logged; the customer list is
    /// owner-only with PIN re-entry.
    pub fn report_export(
        &self,
        kind: ReportKind,
        from: &str,
        to: &str,
        format: ExportFormat,
    ) -> AppResult<ExportFile> {
        let me = if kind == ReportKind::CustomerList {
            self.require(Permission::ExportCustomers)?
        } else {
            self.require(Permission::ViewReports)?
        };
        let table = if kind == ReportKind::CustomerList {
            build(
                &self.conn(),
                kind,
                Ymd {
                    y: 2000,
                    m: 1,
                    d: 1,
                },
                dates::ist_date(now_unix()),
            )?
        } else {
            let (f, t) = parse_range(from, to)?;
            build(&self.conn(), kind, f, t)?
        };
        let slug = serde_json::to_value(kind)
            .ok()
            .and_then(|v| v.as_str().map(String::from))
            .unwrap_or_default();
        let (bytes, ext) = match format {
            ExportFormat::Csv => (to_csv(&table).into_bytes(), "csv"),
            ExportFormat::Xlsx => (to_xlsx(&table)?, "xlsx"),
        };
        audit::append(
            &self.conn(),
            Some(me.user_id),
            "report.exported",
            "report",
            &slug,
            json!({"format": ext, "rows": table.rows.len(), "from": table.from, "to": table.to}),
        )?;
        Ok(ExportFile {
            file_name: format!("revisit-{slug}-{}-to-{}.{ext}", table.from, table.to),
            bytes,
        })
    }

    /// Staff: their own bills today (they can't see wider reports).
    pub fn my_day(&self) -> AppResult<Table> {
        let me = self.require(Permission::Billing)?;
        let conn = self.conn();
        let today = dates::ist_date(now_unix());
        let mut st = conn.prepare(&format!(
            "SELECT p.mode, COUNT(DISTINCT i.id), SUM({SIGN} * p.amount_paise) FROM invoices i JOIN payments p ON p.invoice_id = i.id
             WHERE i.business_date = ?1 AND i.user_id = ?2 GROUP BY p.mode ORDER BY p.mode"
        ))?;
        let rows: Rows = st
            .query_map(params![today.iso(), me.user_id], |r| {
                Ok(vec![
                    Cell::Text(r.get(0)?),
                    Cell::Int(r.get(1)?),
                    Cell::Int(r.get(2)?),
                ])
            })?
            .collect::<Result<_, _>>()?;
        Ok(finish(
            &format!("{}'s bills today", me.name),
            today,
            today,
            vec![
                col("Paid by", ColKind::Text),
                col("Bills", ColKind::Int),
                col("Amount", ColKind::Money),
            ],
            rows,
            true,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formulas_are_neutralized_in_csv() {
        let t = Table {
            title: "x".into(),
            from: "2026-01-01".into(),
            to: "2026-01-02".into(),
            columns: vec![
                col("Name", ColKind::Text),
                col("Amount", ColKind::Money),
                col("Qty", ColKind::Int),
            ],
            rows: vec![
                vec![
                    Cell::Text("=HYPERLINK(\"http://evil\",\"x\")".into()),
                    Cell::Int(-1250),
                    Cell::Int(-2),
                ],
                vec![Cell::Text("+91 98220".into()), Cell::Int(5), Cell::Int(1)],
                vec![Cell::Text("@SUM(A1)".into()), Cell::Int(0), Cell::Int(0)],
                vec![Cell::Text("-2+3".into()), Cell::Int(0), Cell::Int(0)],
                vec![Cell::Text("\tcmd".into()), Cell::Int(0), Cell::Int(0)],
                vec![Cell::Text("Asha, \"A\"".into()), Cell::Int(0), Cell::Int(0)],
            ],
            totals: vec![None, Some(0), Some(0)],
        };
        let csv = to_csv(&t);
        let lines: Vec<&str> = csv.trim_start_matches('\u{feff}').lines().collect();
        assert_eq!(
            lines[1],
            "\"'=HYPERLINK(\"\"http://evil\"\",\"\"x\"\")\",-12.50,-2"
        );
        assert_eq!(lines[2], "'+91 98220,0.05,1");
        assert!(lines[3].starts_with("'@SUM"));
        assert!(lines[4].starts_with("'-2+3"));
        assert!(lines[5].starts_with("'\tcmd"));
        assert_eq!(lines[6], "\"Asha, \"\"A\"\"\",0.00,0");
        let x = to_xlsx(&t).unwrap();
        assert_eq!(&x[..2], b"PK");
    }
}
