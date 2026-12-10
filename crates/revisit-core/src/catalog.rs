//! Catalog items: validation, CSV / pasted-rows import, and storage.
//! Money is integer paise everywhere; tax rates are basis points.

use crate::db::now_unix;
use crate::error::{AppError, AppResult};
use crate::gst::{self, RateCheck};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

pub const MAX_IMPORT_BYTES: usize = 1024 * 1024;
pub const MAX_IMPORT_ROWS: usize = 2000;
const MAX_CELL: usize = 200;
const MAX_VARIANTS: usize = 30;
pub const MAX_PRICE_PAISE: i64 = 100_000_000; // ₹10,00,000

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ItemType {
    Product,
    Service,
    Membership,
}

impl ItemType {
    pub fn as_str(self) -> &'static str {
        match self {
            ItemType::Product => "product",
            ItemType::Service => "service",
            ItemType::Membership => "membership",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "product" => Some(ItemType::Product),
            "service" => Some(ItemType::Service),
            "membership" | "plan" | "membership-plan" => Some(ItemType::Membership),
            _ => None,
        }
    }
}

/// An item as entered by the user (wizard, catalog screen or import).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemInput {
    #[serde(rename = "type")]
    pub item_type: ItemType,
    pub name: String,
    #[serde(default)]
    pub category: String,
    pub price_paise: i64,
    #[serde(default)]
    pub is_free: bool,
    pub gst_rate_bp: i64,
    #[serde(default)]
    pub hsn_sac: Option<String>,
    #[serde(default)]
    pub duration_min: Option<i64>,
    #[serde(default)]
    pub validity_days: Option<i64>,
    #[serde(default)]
    pub sessions: Option<i64>,
    #[serde(default)]
    pub variants: Vec<String>,
    #[serde(default)]
    pub stock: Option<i64>,
    /// Packages: the service a session can be used for (salon "5 haircuts").
    #[serde(default)]
    pub covers_item_id: Option<i64>,
    /// Boutique: warn when stock falls to this level.
    #[serde(default)]
    pub low_stock_at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FieldError {
    pub field: &'static str,
    pub message: String,
}

fn fe(field: &'static str, message: impl Into<String>) -> FieldError {
    FieldError {
        field,
        message: message.into(),
    }
}

/// Text that spreadsheets would run as a formula (CSV injection): anything
/// starting with `=` or `@`, a tab or CR, or `+`/`-` immediately followed by
/// something other than a space. "+ Extra shot" and "- 10% combo" are fine;
/// "+cmd|..." and "-2+3" are not. Exports escape cells as well (Phase 5).
pub fn looks_like_formula(s: &str) -> bool {
    let mut c = s.chars();
    match c.next() {
        Some('=' | '@' | '\t' | '\r') => true,
        Some('+' | '-') => !matches!(c.next(), Some(' ') | None),
        _ => false,
    }
}

/// Trim, collapse internal whitespace, and reject control characters.
fn clean_text(
    s: &str,
    field: &'static str,
    label: &str,
    min: usize,
    max: usize,
) -> Result<String, FieldError> {
    if s.chars().any(crate::text::hidden) {
        return Err(fe(
            field,
            format!("{label} contains characters that aren't allowed."),
        ));
    }
    let t = s.split_whitespace().collect::<Vec<_>>().join(" ");
    let n = t.chars().count();
    if n < min || n > max {
        return Err(fe(
            field,
            if min > 0 {
                format!("{label} must be {min}–{max} characters.")
            } else {
                format!("{label} can be at most {max} characters.")
            },
        ));
    }
    if looks_like_formula(&t) {
        return Err(fe(
            field,
            format!(
                "{label} can't start with = or @, or with + or - right before text (spreadsheets treat that as a formula). Add a space after + or -."
            ),
        ));
    }
    Ok(t)
}

/// Parse a rupee amount ("120", "120.5", "₹1,20,000.00") into paise.
/// No floating point. Returns None for anything else.
pub fn parse_rupees(input: &str) -> Option<i64> {
    let s: String = input
        .trim()
        .trim_start_matches('₹')
        .trim()
        .chars()
        .filter(|c| *c != ',')
        .collect();
    let s = s
        .strip_prefix("Rs.")
        .or_else(|| s.strip_prefix("Rs"))
        .unwrap_or(&s)
        .trim()
        .to_string();
    let (whole, frac) = match s.split_once('.') {
        Some((w, f)) => (w, f),
        None => (s.as_str(), ""),
    };
    if whole.is_empty() || whole.len() > 9 || frac.len() > 2 {
        return None;
    }
    if !whole.bytes().all(|b| b.is_ascii_digit()) || !frac.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let rupees: i64 = whole.parse().ok()?;
    let paise: i64 = if frac.is_empty() {
        0
    } else {
        format!("{frac:0<2}").parse().ok()?
    };
    rupees.checked_mul(100)?.checked_add(paise)
}

/// Parse a GST percentage ("5", "18%", "0.25") into basis points.
pub fn parse_percent_bp(input: &str) -> Option<i64> {
    let s = input.trim().trim_end_matches('%').trim();
    let (whole, frac) = s.split_once('.').unwrap_or((s, ""));
    if whole.is_empty() || whole.len() > 3 || frac.len() > 2 {
        return None;
    }
    if !whole.bytes().all(|b| b.is_ascii_digit()) || !frac.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let w: i64 = whole.parse().ok()?;
    let f: i64 = if frac.is_empty() {
        0
    } else {
        format!("{frac:0<2}").parse().ok()?
    };
    Some(w * 100 + f)
}

/// Validate and normalise one item. `allow_free` is true only for the owner.
pub fn validate_item(input: &ItemInput, allow_free: bool) -> Result<ItemInput, Vec<FieldError>> {
    let mut errs = Vec::new();
    let mut out = input.clone();

    match clean_text(&input.name, "name", "Name", 1, 80) {
        Ok(n) => out.name = n,
        Err(e) => errs.push(e),
    }
    match clean_text(&input.category, "category", "Category", 0, 40) {
        Ok(c) => out.category = c,
        Err(e) => errs.push(e),
    }
    if !(0..=MAX_PRICE_PAISE).contains(&input.price_paise) {
        errs.push(fe("price", "Enter a price between ₹0 and ₹10,00,000."));
    } else if input.price_paise == 0 && !input.is_free {
        errs.push(fe(
            "price",
            "Price can't be ₹0. Tick \"Free item\" if it really is free.",
        ));
    }
    if input.is_free && !allow_free {
        errs.push(fe("isFree", "Only the owner can mark an item as free."));
    }
    if input.is_free && input.price_paise != 0 {
        errs.push(fe("price", "A free item must have price ₹0."));
    }
    if let RateCheck::Invalid = gst::check_rate(input.gst_rate_bp) {
        errs.push(fe(
            "gstRate",
            "Choose a valid GST rate (0%, 5%, 18% or 40%).",
        ));
    }
    out.hsn_sac = match input.hsn_sac.as_deref().map(str::trim) {
        None | Some("") => None,
        // Same rule as GST billing, so a code accepted here never blocks a bill.
        Some(h) => match crate::gst::check_hsn(h, 4) {
            Ok(()) => Some(h.to_string()),
            Err(m) => {
                let mut c = m.chars();
                let msg = c
                    .next()
                    .map_or(String::new(), |f| f.to_uppercase().chain(c).collect());
                errs.push(fe("hsnSac", format!("{msg}.")));
                None
            }
        },
    };
    let range = |v: Option<i64>,
                 lo: i64,
                 hi: i64,
                 field: &'static str,
                 msg: &str,
                 errs: &mut Vec<FieldError>| {
        if let Some(x) = v
            && !(lo..=hi).contains(&x)
        {
            errs.push(fe(field, msg));
        }
    };
    range(
        input.duration_min,
        1,
        1440,
        "durationMin",
        "Duration must be 1–1440 minutes.",
        &mut errs,
    );
    range(
        input.validity_days,
        1,
        3660,
        "validityDays",
        "Validity must be 1–3660 days.",
        &mut errs,
    );
    range(
        input.sessions,
        1,
        1000,
        "sessions",
        "Sessions must be 1–1000.",
        &mut errs,
    );
    range(
        input.stock,
        0,
        1_000_000,
        "stock",
        "Stock must be 0 or more.",
        &mut errs,
    );

    range(
        input.low_stock_at,
        0,
        100_000,
        "lowStockAt",
        "Low-stock level must be 0 or more.",
        &mut errs,
    );
    if input.item_type != ItemType::Membership {
        out.covers_item_id = None;
    }
    if input.covers_item_id.is_some() && input.sessions.is_none() {
        errs.push(fe("sessions", "A package needs a number of sessions."));
    }
    match input.item_type {
        ItemType::Membership => {
            if input.validity_days.is_none() {
                errs.push(fe(
                    "validityDays",
                    "A membership plan needs a validity (in days).",
                ));
            }
            out.duration_min = None;
        }
        ItemType::Service => {
            out.validity_days = None;
            out.sessions = None;
        }
        ItemType::Product => {
            out.duration_min = None;
            out.validity_days = None;
            out.sessions = None;
        }
    }

    if input.variants.len() > MAX_VARIANTS {
        errs.push(fe(
            "variants",
            format!("At most {MAX_VARIANTS} sizes/variants."),
        ));
    }
    let mut seen = std::collections::HashSet::new();
    let mut variants = Vec::new();
    for v in &input.variants {
        match clean_text(v, "variants", "Each size/variant", 1, 30) {
            Ok(v) if seen.insert(v.to_lowercase()) => variants.push(v),
            Ok(_) => errs.push(fe("variants", "The same size/variant is listed twice.")),
            Err(e) => {
                errs.push(e);
                break;
            }
        }
    }
    out.variants = variants;

    if errs.is_empty() { Ok(out) } else { Err(errs) }
}

pub fn name_key(name: &str) -> String {
    crate::text::compare_key(name)
}

// ---------------------------------------------------------------- import

#[derive(Debug, Clone, Serialize)]
pub struct RowError {
    /// 1-based row number as the user sees it in their file.
    pub row: usize,
    pub messages: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ImportPreview {
    pub valid: Vec<ItemInput>,
    pub errors: Vec<RowError>,
    pub total_rows: usize,
}

pub const CSV_COLUMNS: &[&str] = &[
    "name",
    "type",
    "price",
    "category",
    "gst_rate",
    "hsn_sac",
    "duration_min",
    "validity_days",
    "sessions",
    "variants",
    "stock",
];

pub fn csv_template() -> String {
    let mut s = CSV_COLUMNS.join(",");
    s.push('\n');
    s.push_str("Haircut - Men,service,250,Hair,18,,30,,,,\n");
    s.push_str("Monthly Membership,membership,1500,Membership,18,,,30,,,\n");
    s.push_str("Kurti,product,899,Women,5,,,,,S|M|L|XL,10\n");
    s
}

/// Parse CSV text (from a file) or rows pasted from a spreadsheet (tab
/// separated). A header row is optional; without one, columns are taken in
/// `CSV_COLUMNS` order. Every row is validated; bad rows are reported and
/// never returned as valid.
pub fn parse_import(
    text: &str,
    default_gst_bp: i64,
    allow_free: bool,
    existing_names: &[String],
) -> AppResult<ImportPreview> {
    if text.len() > MAX_IMPORT_BYTES {
        return Err(AppError::validation("That file is too large (limit 1 MB)."));
    }
    let text = text.strip_prefix('\u{feff}').unwrap_or(text); // Excel BOM
    let first_line = text.lines().next().unwrap_or("");
    let delim = if first_line.contains('\t') {
        b'\t'
    } else {
        b','
    };
    let mut rdr = csv::ReaderBuilder::new()
        .delimiter(delim)
        .has_headers(false)
        .flexible(true)
        .trim(csv::Trim::None)
        .from_reader(text.as_bytes());

    let mut columns: Vec<String> = CSV_COLUMNS.iter().map(|s| s.to_string()).collect();
    let mut valid = Vec::new();
    let mut errors = Vec::new();
    let mut total = 0usize;
    let mut seen: std::collections::HashSet<String> =
        existing_names.iter().map(|n| name_key(n)).collect();

    for (i, rec) in rdr.records().enumerate() {
        let row = i + 1;
        let rec = match rec {
            Ok(r) => r,
            Err(_) => {
                errors.push(RowError {
                    row,
                    messages: vec!["This row couldn't be read (check quotes and commas).".into()],
                });
                total += 1;
                continue;
            }
        };
        if rec.iter().all(|c| c.trim().is_empty()) {
            continue;
        }
        if i == 0
            && rec
                .get(0)
                .is_some_and(|c| c.trim().eq_ignore_ascii_case("name"))
        {
            let hdr: Vec<String> = rec.iter().map(|c| c.trim().to_ascii_lowercase()).collect();
            if let Some(bad) = hdr.iter().find(|h| !CSV_COLUMNS.contains(&h.as_str())) {
                return Err(AppError::validation(format!(
                    "Unknown column \"{}\". Use the template's columns: {}.",
                    bad.chars().take(30).collect::<String>(),
                    CSV_COLUMNS.join(", ")
                )));
            }
            columns = hdr;
            continue;
        }
        total += 1;
        if total > MAX_IMPORT_ROWS {
            return Err(AppError::validation(format!(
                "Too many rows (limit {MAX_IMPORT_ROWS}). Split the file."
            )));
        }
        let mut msgs = Vec::new();
        let get = |col: &str| -> String {
            columns
                .iter()
                .position(|c| c == col)
                .and_then(|i| rec.get(i))
                .unwrap_or("")
                .to_string()
        };
        if rec.len() > columns.len() {
            msgs.push(format!(
                "Has {} columns; expected at most {}.",
                rec.len(),
                columns.len()
            ));
        }
        for cell in rec.iter() {
            if cell.chars().count() > MAX_CELL {
                msgs.push(format!("A cell is longer than {MAX_CELL} characters."));
                break;
            }
            if looks_like_formula(cell) || looks_like_formula(cell.trim_start()) {
                msgs.push(
                    "A cell starts with =, +, - or @ (looks like a spreadsheet formula).".into(),
                );
                break;
            }
        }
        if !msgs.is_empty() {
            errors.push(RowError {
                row,
                messages: msgs,
            });
            continue;
        }

        let item_type = match get("type").trim() {
            "" => Some(ItemType::Product),
            t => ItemType::parse(t),
        };
        let price = parse_rupees(&get("price"));
        let gst = match get("gst_rate").trim() {
            "" => Some(default_gst_bp),
            g => parse_percent_bp(g),
        };
        let int = |col: &str, msgs: &mut Vec<String>| -> Option<i64> {
            let v = get(col);
            let v = v.trim();
            if v.is_empty() {
                return None;
            }
            match v.parse::<i64>() {
                Ok(n) => Some(n),
                Err(_) => {
                    msgs.push(format!("{col} must be a whole number."));
                    None
                }
            }
        };
        if item_type.is_none() {
            msgs.push("type must be product, service or membership.".into());
        }
        if price.is_none() {
            msgs.push("price must be an amount in rupees, like 250 or 99.50.".into());
        }
        if gst.is_none() {
            msgs.push("gst_rate must be a percentage, like 5 or 18.".into());
        }
        let duration_min = int("duration_min", &mut msgs);
        let validity_days = int("validity_days", &mut msgs);
        let sessions = int("sessions", &mut msgs);
        let stock = int("stock", &mut msgs);
        let variants: Vec<String> = get("variants")
            .split('|')
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(String::from)
            .collect();
        let hsn = get("hsn_sac");

        if msgs.is_empty() {
            let input = ItemInput {
                item_type: item_type.expect("checked"),
                name: get("name"),
                category: get("category"),
                price_paise: price.expect("checked"),
                is_free: false,
                gst_rate_bp: gst.expect("checked"),
                hsn_sac: Some(hsn).filter(|h| !h.trim().is_empty()),
                duration_min,
                validity_days,
                sessions,
                variants,
                stock,
                covers_item_id: None,
                low_stock_at: None,
            };
            match validate_item(&input, allow_free) {
                Ok(item) => {
                    if seen.insert(name_key(&item.name)) {
                        valid.push(item);
                        continue;
                    }
                    msgs.push(format!("\"{}\" is already in your list.", item.name));
                }
                Err(fes) => msgs.extend(fes.into_iter().map(|e| e.message)),
            }
        }
        errors.push(RowError {
            row,
            messages: msgs,
        });
    }
    Ok(ImportPreview {
        valid,
        errors,
        total_rows: total,
    })
}

// ---------------------------------------------------------------- storage

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    pub id: i64,
    #[serde(flatten)]
    pub input: ItemInput,
    pub active: bool,
}

pub fn active_names(conn: &Connection) -> AppResult<Vec<String>> {
    let mut st = conn.prepare("SELECT name FROM items WHERE active = 1")?;
    Ok(st.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?)
}

/// Insert an already-validated item (and its variants).
/// A package must cover an active service in the catalog.
fn check_covers(conn: &Connection, it: &ItemInput) -> AppResult<()> {
    if let Some(c) = it.covers_item_id {
        let ok = conn
            .query_row(
                "SELECT 1 FROM items WHERE id = ?1 AND active = 1 AND type = 'service'",
                [c],
                |_| Ok(()),
            )
            .optional()?
            .is_some();
        if !ok {
            return Err(AppError::validation(
                "Choose an active service for the package.",
            ));
        }
    }
    Ok(())
}

pub fn insert(conn: &Connection, it: &ItemInput) -> AppResult<i64> {
    check_covers(conn, it)?;
    let now = now_unix();
    let r = conn.execute(
        "INSERT INTO items (type, name, name_key, category, price_paise, is_free, gst_rate_bp, hsn_sac,
                            duration_min, validity_days, sessions, stock, created_at, updated_at,
                            covers_item_id, low_stock_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?13, ?14, ?15)",
        params![
            it.item_type.as_str(),
            it.name,
            name_key(&it.name),
            it.category,
            it.price_paise,
            it.is_free as i64,
            it.gst_rate_bp,
            it.hsn_sac,
            it.duration_min,
            it.validity_days,
            it.sessions,
            if it.variants.is_empty() { it.stock } else { None },
            now,
            it.covers_item_id,
            it.low_stock_at
        ],
    );
    match r {
        Ok(_) => {}
        Err(rusqlite::Error::SqliteFailure(e, _))
            if e.code == rusqlite::ErrorCode::ConstraintViolation =>
        {
            return Err(AppError::validation(format!(
                "\"{}\" is already in your catalog.",
                it.name
            )));
        }
        Err(e) => return Err(e.into()),
    }
    let id = conn.last_insert_rowid();
    for v in &it.variants {
        conn.execute(
            "INSERT INTO item_variants (item_id, label, stock) VALUES (?1, ?2, ?3)",
            params![id, v, it.stock],
        )?;
    }
    Ok(id)
}

fn row_to_item(conn: &Connection, r: &rusqlite::Row<'_>) -> rusqlite::Result<Item> {
    let id: i64 = r.get(0)?;
    let mut vs = conn.prepare_cached(
        "SELECT label FROM item_variants WHERE item_id = ?1 AND active = 1 ORDER BY id",
    )?;
    let variants = vs
        .query_map([id], |r| r.get(0))?
        .collect::<Result<Vec<String>, _>>()?;
    Ok(Item {
        id,
        input: ItemInput {
            item_type: ItemType::parse(&r.get::<_, String>(1)?).unwrap_or(ItemType::Product),
            name: r.get(2)?,
            category: r.get(3)?,
            price_paise: r.get(4)?,
            is_free: r.get::<_, i64>(5)? == 1,
            gst_rate_bp: r.get(6)?,
            hsn_sac: r.get(7)?,
            duration_min: r.get(8)?,
            validity_days: r.get(9)?,
            sessions: r.get(10)?,
            variants,
            stock: r.get(11)?,
            covers_item_id: r.get(13)?,
            low_stock_at: r.get(14)?,
        },
        active: r.get::<_, i64>(12)? == 1,
    })
}

const ITEM_COLS: &str =
    "id, type, name, category, price_paise, is_free, gst_rate_bp, hsn_sac, duration_min,
                         validity_days, sessions, stock, active, covers_item_id, low_stock_at";

pub fn list(conn: &Connection, include_inactive: bool) -> AppResult<Vec<Item>> {
    let sql = format!(
        "SELECT {ITEM_COLS} FROM items {} ORDER BY active DESC, category, name",
        if include_inactive {
            ""
        } else {
            "WHERE active = 1"
        }
    );
    let mut st = conn.prepare(&sql)?;
    let rows = st.query_map([], |r| row_to_item(conn, r))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub fn get(conn: &Connection, id: i64) -> AppResult<Option<Item>> {
    let sql = format!("SELECT {ITEM_COLS} FROM items WHERE id = ?1");
    Ok(conn
        .query_row(&sql, [id], |r| row_to_item(conn, r))
        .optional()?)
}

/// Update an item. Existing variants not in the new list are deactivated
/// (never deleted), so later bills that referenced them stay valid.
/// Stock is not changed here (it moves with sales and "Adjust stock"), so
/// editing a price can never overwrite sales made in the meantime.
pub fn update(conn: &Connection, id: i64, it: &ItemInput) -> AppResult<()> {
    check_covers(conn, it)?;
    if it.covers_item_id == Some(id) {
        return Err(AppError::validation("A package can't cover itself."));
    }
    let r = conn.execute(
        "UPDATE items SET type = ?1, name = ?2, name_key = ?3, category = ?4, price_paise = ?5, is_free = ?6,
                gst_rate_bp = ?7, hsn_sac = ?8, duration_min = ?9, validity_days = ?10, sessions = ?11,
                stock = CASE WHEN ?12 THEN NULL ELSE COALESCE(stock, ?15) END, updated_at = ?13,
                covers_item_id = ?16, low_stock_at = ?17
         WHERE id = ?14",
        params![
            it.item_type.as_str(),
            it.name,
            name_key(&it.name),
            it.category,
            it.price_paise,
            it.is_free as i64,
            it.gst_rate_bp,
            it.hsn_sac,
            it.duration_min,
            it.validity_days,
            it.sessions,
            !it.variants.is_empty(),
            now_unix(),
            id,
            it.stock,
            it.covers_item_id,
            it.low_stock_at
        ],
    );
    match r {
        Ok(0) => return Err(AppError::validation("Item not found.")),
        Ok(_) => {}
        Err(rusqlite::Error::SqliteFailure(e, _))
            if e.code == rusqlite::ErrorCode::ConstraintViolation =>
        {
            return Err(AppError::validation(format!(
                "\"{}\" is already in your catalog.",
                it.name
            )));
        }
        Err(e) => return Err(e.into()),
    }
    conn.execute(
        "UPDATE item_variants SET active = 0 WHERE item_id = ?1",
        [id],
    )?;
    for v in &it.variants {
        conn.execute(
            "INSERT INTO item_variants (item_id, label, stock, active) VALUES (?1, ?2, ?3, 1)
             ON CONFLICT(item_id, label) DO UPDATE SET active = 1",
            params![id, v, it.stock],
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(name: &str, price: i64) -> ItemInput {
        ItemInput {
            item_type: ItemType::Product,
            name: name.into(),
            category: "Food".into(),
            price_paise: price,
            is_free: false,
            gst_rate_bp: 500,
            hsn_sac: None,
            duration_min: None,
            validity_days: None,
            sessions: None,
            variants: vec![],
            stock: None,
            covers_item_id: None,
            low_stock_at: None,
        }
    }

    #[test]
    fn rupees_parse_to_integer_paise() {
        let ok = [
            ("120", 12000),
            ("120.5", 12050),
            ("120.05", 12005),
            ("₹1,20,000", 12000000),
            ("Rs. 99.99", 9999),
            ("0", 0),
            (" 7 ", 700),
        ];
        for (s, p) in ok {
            assert_eq!(parse_rupees(s), Some(p), "{s}");
        }
        for s in [
            "",
            "-5",
            "1.234",
            "1e3",
            "abc",
            "12.3.4",
            "0x10",
            "9999999999",
            "١٢٣",
        ] {
            assert_eq!(parse_rupees(s), None, "{s}");
        }
    }

    #[test]
    fn percent_parse() {
        assert_eq!(parse_percent_bp("5"), Some(500));
        assert_eq!(parse_percent_bp("18%"), Some(1800));
        assert_eq!(parse_percent_bp("0.25"), Some(25));
        assert_eq!(parse_percent_bp("-5"), None);
        assert_eq!(parse_percent_bp("5.555"), None);
    }

    #[test]
    fn item_rules() {
        assert!(validate_item(&item("Tea", 4000), false).is_ok());
        // Zero price needs the free flag, and only the owner can set it.
        assert!(validate_item(&item("Water", 0), false).is_err());
        let mut free = item("Water", 0);
        free.is_free = true;
        assert!(validate_item(&free, false).is_err());
        assert!(validate_item(&free, true).is_ok());
        // Negative / huge prices, bad GST, formulas, control chars.
        assert!(validate_item(&item("X", -1), true).is_err());
        assert!(validate_item(&item("X", MAX_PRICE_PAISE + 1), true).is_err());
        let mut g = item("X", 100);
        g.gst_rate_bp = 700;
        assert!(validate_item(&g, true).is_err());
        assert!(validate_item(&item("=HYPERLINK(\"x\")", 100), true).is_err());
        assert!(validate_item(&item("+cmd|' /C calc'!A0", 100), true).is_err());
        assert!(validate_item(&item("@SUM(1)", 100), true).is_err());
        assert!(validate_item(&item("+ Extra shot", 100), true).is_ok());
        assert!(validate_item(&item("- 10% Combo", 100), true).is_ok());
        assert!(validate_item(&item("Tea\u{0000}", 100), true).is_err());
        assert!(validate_item(&item(&"a".repeat(81), 100), true).is_err());
        // Legacy 12% is allowed (with a UI warning).
        let mut l = item("X", 100);
        l.gst_rate_bp = 1200;
        assert!(validate_item(&l, true).is_ok());
        // Membership needs validity.
        let mut m = item("Monthly", 150000);
        m.item_type = ItemType::Membership;
        assert!(validate_item(&m, true).is_err());
        m.validity_days = Some(30);
        assert!(validate_item(&m, true).is_ok());
        // Whitespace is normalised; HTML is kept as plain text (rendered as text).
        let v = validate_item(&item("  Masala   Chai ", 4000), true).unwrap();
        assert_eq!(v.name, "Masala Chai");
        assert!(validate_item(&item("<img src=x onerror=alert(1)>", 4000), true).is_ok());
    }

    #[test]
    fn csv_bad_rows_are_reported_not_imported() {
        let csv = "name,type,price,category,gst_rate\n\
                   Tea,product,40,Drinks,5\n\
                   =cmd|' /C calc'!A0,product,10,x,5\n\
                   Coffee,product,-10,Drinks,5\n\
                   Cake,product,abc,Food,5\n\
                   Juice,drink,60,Drinks,5\n\
                   Water,product,0,Drinks,5\n\
                   tea,product,45,Drinks,5\n\
                   Sandwich,product,120.50,Food,\n\
                   Plan,membership,1500,M,18\n\
                   Soda,product,30,Drinks,7\n";
        let p = parse_import(csv, 500, false, &[]).unwrap();
        let names: Vec<_> = p.valid.iter().map(|i| i.name.as_str()).collect();
        assert_eq!(names, vec!["Tea", "Sandwich"]);
        assert_eq!(p.valid[1].price_paise, 12050);
        assert_eq!(p.valid[1].gst_rate_bp, 500); // default applied
        let bad_rows: Vec<_> = p.errors.iter().map(|e| e.row).collect();
        assert_eq!(bad_rows, vec![3, 4, 5, 6, 7, 8, 10, 11]);
        assert_eq!(p.total_rows, 10);
    }

    #[test]
    fn pasted_tab_rows_without_header() {
        let pasted = "Espresso\tproduct\t90\tCoffee\t5\nLatte\tproduct\t160\tCoffee\t5\n";
        let p = parse_import(pasted, 500, false, &["Espresso".into()]).unwrap();
        assert_eq!(p.valid.len(), 1);
        assert_eq!(p.valid[0].name, "Latte");
        assert_eq!(p.errors[0].row, 1); // duplicate of existing
    }

    #[test]
    fn import_limits_and_headers() {
        assert!(parse_import(&"x".repeat(MAX_IMPORT_BYTES + 1), 500, false, &[]).is_err());
        assert!(parse_import("name,evil_column\nTea,1\n", 500, false, &[]).is_err());
        let many: String = (0..=MAX_IMPORT_ROWS)
            .map(|i| format!("Item{i},product,10\n"))
            .collect();
        assert!(parse_import(&many, 500, false, &[]).is_err());
        let p = parse_import(&csv_template(), 500, false, &[]).unwrap();
        assert_eq!(p.valid.len(), 3, "{:?}", p.errors);
        assert_eq!(p.valid[2].variants, vec!["S", "M", "L", "XL"]);
    }
}
