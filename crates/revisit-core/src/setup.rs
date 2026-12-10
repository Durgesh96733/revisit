//! First-run wizard (steps 1–4) data, validation, and the draft that is kept
//! in the encrypted DB until the owner finishes step 5. Also logo handling.

use crate::catalog::{self, FieldError, ItemInput};
use crate::db::{self, now_unix};
use crate::error::{AppError, AppResult};
use crate::gst;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum GstStatus {
    #[default]
    Unregistered,
    Regular,
    Composition,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct BusinessDetails {
    pub name: String,
    #[serde(default)]
    pub address: String,
    pub phone: String,
    pub invoice_prefix: String,
    pub gst_status: GstStatus,
    #[serde(default)]
    pub gstin: Option<String>,
    #[serde(default)]
    pub legal_name: Option<String>,
    pub state_code: String,
    pub fy_start_month: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PaymentMode {
    Cash,
    Upi,
    Card,
    Other,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BillingSettings {
    pub payment_modes: Vec<PaymentMode>,
    #[serde(default)]
    pub upi_id: Option<String>,
    #[serde(default)]
    pub footer: String,
    pub round_to_rupee: bool,
    pub paper_width_mm: u8,
    /// Catalog prices already include GST (what the customer pays). Most
    /// small shops price this way; cafés that add GST on top can switch it off.
    #[serde(default = "yes")]
    pub prices_include_tax: bool,
    /// Allow a bill without customer details ("Walk-in").
    #[serde(default = "yes")]
    pub allow_walkin: bool,
    /// Allow a loyalty reward and an offer on the same bill.
    #[serde(default)]
    pub allow_offer_stacking: bool,
    /// Largest total discount (basis points of the bill) without an
    /// owner/manager PIN. Owner: no limit.
    #[serde(default = "default_staff_cap")]
    pub staff_discount_cap_bp: i64,
    #[serde(default = "default_manager_cap")]
    pub manager_discount_cap_bp: i64,
}

fn yes() -> bool {
    true
}
fn default_staff_cap() -> i64 {
    1000
}
fn default_manager_cap() -> i64 {
    5000
}

impl Default for BillingSettings {
    fn default() -> Self {
        Self {
            payment_modes: vec![PaymentMode::Cash, PaymentMode::Upi],
            upi_id: None,
            footer: "Thank you! Visit again.".into(),
            round_to_rupee: true,
            paper_width_mm: 80,
            prices_include_tax: true,
            allow_walkin: true,
            allow_offer_stacking: false,
            staff_discount_cap_bp: default_staff_cap(),
            manager_discount_cap_bp: default_manager_cap(),
        }
    }
}

impl PaymentMode {
    pub fn as_str(self) -> &'static str {
        match self {
            PaymentMode::Cash => "cash",
            PaymentMode::Upi => "upi",
            PaymentMode::Card => "card",
            PaymentMode::Other => "other",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum MessagingMode {
    #[default]
    Assisted,
    Automatic,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MessagingSettings {
    pub mode: MessagingMode,
    #[serde(default)]
    pub owner_whatsapp: Option<String>,
    /// Minutes after midnight (IST).
    pub quiet_start_min: u16,
    pub quiet_end_min: u16,
}

impl Default for MessagingSettings {
    fn default() -> Self {
        Self {
            mode: MessagingMode::Assisted,
            owner_whatsapp: None,
            quiet_start_min: 20 * 60,
            quiet_end_min: 10 * 60,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SetupDraft {
    #[serde(default)]
    pub items: Vec<ItemInput>,
    #[serde(default)]
    pub business: Option<BusinessDetails>,
    #[serde(default)]
    pub billing: Option<BillingSettings>,
    #[serde(default)]
    pub messaging: Option<MessagingSettings>,
}

fn fe(field: &'static str, message: impl Into<String>) -> FieldError {
    FieldError {
        field,
        message: message.into(),
    }
}

fn plain(
    s: &str,
    field: &'static str,
    label: &str,
    min: usize,
    max: usize,
    errs: &mut Vec<FieldError>,
) -> String {
    let t = s.split_whitespace().collect::<Vec<_>>().join(" ");
    let n = t.chars().count();
    if s.chars().any(|c| crate::text::hidden(c) && c != '\n') {
        errs.push(fe(
            field,
            format!("{label} contains characters that aren't allowed."),
        ));
    } else if n < min || n > max {
        errs.push(fe(
            field,
            if min > 0 {
                format!("{label} must be {min}–{max} characters.")
            } else {
                format!("{label} can be at most {max} characters.")
            },
        ));
    } else if catalog::looks_like_formula(&t) {
        errs.push(fe(
            field,
            format!("{label} can't start with = or @, or with + or - right before text."),
        ));
    }
    t
}

/// Normalise an Indian phone number to +91XXXXXXXXXX. Mobiles start 6–9;
/// landlines (with STD code) start 1–5.
pub fn normalize_in_phone(input: &str) -> Option<String> {
    let d: String = input
        .chars()
        .filter(|c| !matches!(c, ' ' | '-' | '(' | ')'))
        .collect();
    let rest = if let Some(r) = d.strip_prefix("+91") {
        r
    } else if d.len() == 12 && d.starts_with("91") {
        &d[2..]
    } else if d.len() == 11 && d.starts_with('0') {
        &d[1..]
    } else {
        &d
    };
    (rest.len() == 10 && rest.bytes().all(|b| b.is_ascii_digit()) && rest.as_bytes()[0] != b'0')
        .then(|| format!("+91{rest}"))
}

/// Indian mobile numbers only (for WhatsApp).
pub fn normalize_in_mobile(input: &str) -> Option<String> {
    normalize_in_phone(input).filter(|p| matches!(p.as_bytes()[3], b'6'..=b'9'))
}

pub fn validate_business(b: &BusinessDetails) -> Result<BusinessDetails, Vec<FieldError>> {
    let mut errs = Vec::new();
    let mut out = b.clone();
    out.name = plain(&b.name, "name", "Business name", 1, 80, &mut errs);
    out.address = b
        .address
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    if out.address.chars().count() > 300
        || out
            .address
            .chars()
            .any(|c| crate::text::hidden(c) && c != '\n')
    {
        errs.push(fe("address", "Address can be at most 300 characters."));
    }
    match normalize_in_phone(&b.phone) {
        Some(p) => out.phone = p,
        None => errs.push(fe("phone", "Enter a 10-digit Indian phone number.")),
    }
    let prefix = b.invoice_prefix.trim().to_ascii_uppercase();
    if prefix.is_empty() || prefix.len() > 5 || !prefix.bytes().all(|c| c.is_ascii_alphanumeric()) {
        errs.push(fe(
            "invoicePrefix",
            "Invoice prefix must be 1–5 letters or digits, like INV.",
        ));
    }
    out.invoice_prefix = prefix;
    if !(1..=12).contains(&b.fy_start_month) {
        errs.push(fe(
            "fyStartMonth",
            "Choose the month your financial year starts.",
        ));
    }
    match gst::state(b.state_code.trim()) {
        Some(s) if !s.legacy => out.state_code = s.code.to_string(),
        _ => errs.push(fe("stateCode", "Choose your state.")),
    }
    match b.gst_status {
        GstStatus::Unregistered => {
            out.gstin = None;
            out.legal_name = None;
        }
        GstStatus::Regular | GstStatus::Composition => {
            match b.gstin.as_deref().map(gst::validate_gstin) {
                Some(Ok(g)) => {
                    if g[0..2] != *out.state_code {
                        errs.push(fe(
                            "gstin",
                            "The GSTIN's state code doesn't match the state you chose.",
                        ));
                    }
                    out.gstin = Some(g);
                }
                Some(Err(m)) => errs.push(fe("gstin", m)),
                None => errs.push(fe("gstin", "Enter your GSTIN.")),
            }
            let legal = plain(
                b.legal_name.as_deref().unwrap_or(""),
                "legalName",
                "Legal name",
                1,
                100,
                &mut errs,
            );
            out.legal_name = Some(legal);
        }
    }
    if errs.is_empty() { Ok(out) } else { Err(errs) }
}

pub fn validate_billing(b: &BillingSettings) -> Result<BillingSettings, Vec<FieldError>> {
    let mut errs = Vec::new();
    let mut out = b.clone();
    let mut modes = Vec::new();
    for m in &b.payment_modes {
        if !modes.contains(m) {
            modes.push(*m);
        }
    }
    if modes.is_empty() {
        errs.push(fe("paymentModes", "Choose at least one payment mode."));
    }
    out.payment_modes = modes;
    out.upi_id = match b.upi_id.as_deref().map(str::trim) {
        None | Some("") => None,
        Some(u) => {
            let ok = u.split_once('@').is_some_and(|(n, h)| {
                (2..=256).contains(&n.len())
                    && n.bytes()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-' | b'_'))
                    && (2..=64).contains(&h.len())
                    && h.bytes().all(|c| c.is_ascii_alphanumeric())
            });
            if !ok {
                errs.push(fe("upiId", "Enter a UPI ID like yourshop@okaxis."));
            }
            Some(u.to_string())
        }
    };
    out.footer = plain(&b.footer, "footer", "Bill footer", 0, 200, &mut errs);
    if !matches!(b.paper_width_mm, 58 | 80) {
        errs.push(fe("paperWidthMm", "Choose 58 mm or 80 mm paper."));
    }
    if !(0..=10_000).contains(&b.staff_discount_cap_bp)
        || !(0..=10_000).contains(&b.manager_discount_cap_bp)
    {
        errs.push(fe(
            "discountCaps",
            "Discount limits must be between 0% and 100%.",
        ));
    }
    if errs.is_empty() { Ok(out) } else { Err(errs) }
}

pub fn validate_messaging(m: &MessagingSettings) -> Result<MessagingSettings, Vec<FieldError>> {
    let mut errs = Vec::new();
    let mut out = m.clone();
    if m.mode == MessagingMode::Automatic {
        // Automatic sending needs a tested Cloud API connection, which is
        // made in Settings after setup (see Core::cloud_connect).
        errs.push(fe(
            "mode",
            "Start with \"Assisted send\". You can connect automatic sending later in Settings → WhatsApp.",
        ));
    }
    out.owner_whatsapp = match m.owner_whatsapp.as_deref().map(str::trim) {
        None | Some("") => None,
        Some(p) => match normalize_in_mobile(p) {
            Some(n) => Some(n),
            None => {
                errs.push(fe(
                    "ownerWhatsapp",
                    "Enter a 10-digit Indian mobile number.",
                ));
                None
            }
        },
    };
    if m.quiet_start_min >= 1440 || m.quiet_end_min >= 1440 || m.quiet_start_min == m.quiet_end_min
    {
        errs.push(fe(
            "quietHours",
            "Choose different start and end times for quiet hours.",
        ));
    }
    if errs.is_empty() { Ok(out) } else { Err(errs) }
}

// ---------------------------------------------------------------- draft storage

pub fn load_draft(conn: &Connection) -> AppResult<SetupDraft> {
    let json: Option<String> = conn
        .query_row("SELECT json FROM setup_draft WHERE id = 1", [], |r| {
            r.get(0)
        })
        .optional()?;
    Ok(json
        .and_then(|j| serde_json::from_str(&j).ok())
        .unwrap_or_default())
}

pub fn store_draft(conn: &Connection, d: &SetupDraft) -> AppResult<()> {
    let json = serde_json::to_string(d).map_err(|_| AppError::Internal("draft json".into()))?;
    conn.execute(
        "INSERT INTO setup_draft (id, json, updated_at) VALUES (1, ?1, ?2)
         ON CONFLICT(id) DO UPDATE SET json = excluded.json, updated_at = excluded.updated_at",
        params![json, now_unix()],
    )?;
    Ok(())
}

/// Plain-language reasons the draft can't be finished yet (empty = ready).
pub fn draft_missing(d: &SetupDraft) -> Vec<String> {
    let mut m = Vec::new();
    if d.items.is_empty() {
        m.push("Add at least one product or service (step 1).".into());
    }
    if d.business.is_none() {
        m.push("Fill in your business details (step 2).".into());
    }
    if d.billing.is_none() {
        m.push("Choose your bill and payment settings (step 3).".into());
    }
    m
}

/// Apply the whole draft inside the caller's transaction. Everything is
/// validated again here: the draft table could have been edited directly.
pub fn apply_draft(tx: &Connection) -> AppResult<usize> {
    let d = load_draft(tx)?;
    if let Some(first) = draft_missing(&d).into_iter().next() {
        return Err(AppError::Validation(first));
    }
    let invalid = || {
        AppError::validation("Some setup details are no longer valid. Go back and check each step.")
    };
    let business =
        validate_business(d.business.as_ref().expect("checked")).map_err(|_| invalid())?;
    let billing = validate_billing(d.billing.as_ref().expect("checked")).map_err(|_| invalid())?;
    let messaging =
        validate_messaging(&d.messaging.clone().unwrap_or_default()).map_err(|_| invalid())?;
    let mut names = std::collections::HashSet::new();
    for it in &d.items {
        let it = catalog::validate_item(it, true).map_err(|_| invalid())?;
        if !names.insert(catalog::name_key(&it.name)) {
            return Err(invalid());
        }
        catalog::insert(tx, &it)?;
    }
    db::set_setting(tx, "business", &to_json(&business))?;
    tx.execute(
        "INSERT INTO tax_registrations (status, gstin, legal_name, trade_name, address, effective_from, series, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, '2000-01-01', ?6, ?7)",
        rusqlite::params![
            crate::tax::status_str(business.gst_status),
            business.gstin,
            business.legal_name,
            business.name,
            business.address,
            business.invoice_prefix,
            crate::db::now_unix()
        ],
    )?;
    db::set_setting(tx, "billing", &to_json(&billing))?;
    db::set_setting(tx, "messaging", &to_json(&messaging))?;
    tx.execute(
        "INSERT INTO assets (key, mime, data, updated_at)
         SELECT 'logo', mime, data, updated_at FROM assets WHERE key = 'draft_logo'
         ON CONFLICT(key) DO UPDATE SET mime = excluded.mime, data = excluded.data, updated_at = excluded.updated_at",
        [],
    )?;
    tx.execute("DELETE FROM assets WHERE key = 'draft_logo'", [])?;
    tx.execute("DELETE FROM setup_draft", [])?;
    Ok(d.items.len())
}

fn to_json<T: Serialize>(v: &T) -> String {
    serde_json::to_string(v).expect("settings serialise")
}

// ---------------------------------------------------------------- logo

pub const MAX_LOGO_INPUT: usize = 2 * 1024 * 1024;
const MAX_LOGO_SIDE: u32 = 512;

/// Accept only PNG/JPEG (by content, not file name), within size limits,
/// and re-encode to a fresh PNG: strips metadata and any appended payload.
pub fn process_logo(bytes: &[u8]) -> AppResult<Vec<u8>> {
    use image::ImageFormat;
    if bytes.len() > MAX_LOGO_INPUT {
        return Err(AppError::validation(
            "The logo file is too large (limit 2 MB).",
        ));
    }
    let fmt = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        ImageFormat::Png
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        ImageFormat::Jpeg
    } else {
        return Err(AppError::validation("The logo must be a PNG or JPG image."));
    };
    let mut reader = image::ImageReader::with_format(std::io::Cursor::new(bytes), fmt);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(6000);
    limits.max_image_height = Some(6000);
    limits.max_alloc = Some(128 * 1024 * 1024);
    reader.limits(limits);
    let img = reader.decode().map_err(|_| {
        AppError::validation("That image couldn't be read. Try another PNG or JPG.")
    })?;
    let img = if img.width() > MAX_LOGO_SIDE || img.height() > MAX_LOGO_SIDE {
        img.thumbnail(MAX_LOGO_SIDE, MAX_LOGO_SIDE)
    } else {
        img
    };
    let mut out = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut out), ImageFormat::Png)
        .map_err(|_| AppError::Internal("png encode".into()))?;
    Ok(out)
}

pub fn store_asset(conn: &Connection, key: &str, png: &[u8]) -> AppResult<()> {
    conn.execute(
        "INSERT INTO assets (key, mime, data, updated_at) VALUES (?1, 'image/png', ?2, ?3)
         ON CONFLICT(key) DO UPDATE SET data = excluded.data, updated_at = excluded.updated_at",
        params![key, png, now_unix()],
    )?;
    Ok(())
}

pub fn asset_data_url(conn: &Connection, key: &str) -> AppResult<Option<String>> {
    use base64::Engine;
    let data: Option<Vec<u8>> = conn
        .query_row("SELECT data FROM assets WHERE key = ?1", [key], |r| {
            r.get(0)
        })
        .optional()?;
    Ok(data.map(|d| {
        format!(
            "data:image/png;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(d)
        )
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    pub fn biz() -> BusinessDetails {
        BusinessDetails {
            name: "Glow Salon".into(),
            address: "Shop 4, MG Road\nPune".into(),
            phone: "98220 12345".into(),
            invoice_prefix: "inv".into(),
            gst_status: GstStatus::Unregistered,
            gstin: None,
            legal_name: None,
            state_code: "27".into(),
            fy_start_month: 4,
        }
    }

    #[test]
    fn phones() {
        assert_eq!(
            normalize_in_phone("98220 12345").as_deref(),
            Some("+919822012345")
        );
        assert_eq!(
            normalize_in_phone("+91-98220-12345").as_deref(),
            Some("+919822012345")
        );
        assert_eq!(
            normalize_in_phone("09822012345").as_deref(),
            Some("+919822012345")
        );
        assert_eq!(
            normalize_in_phone("020 2612 3456").as_deref(),
            Some("+912026123456")
        ); // Pune landline
        assert_eq!(normalize_in_mobile("020 2612 3456"), None);
        for bad in [
            "",
            "12345",
            "0000000000",
            "+1 415 555 0100",
            "98220123456",
            "abcdefghij",
        ] {
            assert_eq!(normalize_in_phone(bad), None, "{bad}");
        }
    }

    #[test]
    fn business_rules() {
        let b = validate_business(&biz()).unwrap();
        assert_eq!(b.invoice_prefix, "INV");
        assert_eq!(b.phone, "+919822012345");
        // Registered needs a valid GSTIN whose state matches.
        let mut r = biz();
        r.gst_status = GstStatus::Regular;
        assert!(validate_business(&r).is_err());
        r.gstin = Some("29AAPFU0939F1ZV".into()); // wrong check digit for 29 and wrong state
        r.legal_name = Some("Glow Salon LLP".into());
        assert!(validate_business(&r).is_err());
        r.gstin = Some("27AAPFU0939F1ZV".into());
        assert!(validate_business(&r).is_ok());
        // Bad prefix, legacy state, bad month.
        let mut x = biz();
        x.invoice_prefix = "IN V/".into();
        x.state_code = "28".into();
        x.fy_start_month = 13;
        let e = validate_business(&x).unwrap_err();
        assert_eq!(e.len(), 3);
    }

    #[test]
    fn billing_and_messaging_rules() {
        assert!(validate_billing(&BillingSettings::default()).is_ok());
        let b = BillingSettings {
            payment_modes: vec![],
            upi_id: Some("not a upi".into()),
            paper_width_mm: 72,
            ..Default::default()
        };
        assert_eq!(validate_billing(&b).unwrap_err().len(), 3);
        let ok = BillingSettings {
            upi_id: Some("glow.salon@okaxis".into()),
            ..Default::default()
        };
        assert!(validate_billing(&ok).is_ok());

        assert!(validate_messaging(&MessagingSettings::default()).is_ok());
        let m = MessagingSettings {
            mode: MessagingMode::Automatic,
            ..Default::default()
        };
        assert!(validate_messaging(&m).is_err());
        // A landline can't receive WhatsApp.
        let m = MessagingSettings {
            owner_whatsapp: Some("020 2612 3456".into()),
            ..Default::default()
        };
        assert!(validate_messaging(&m).is_err());
    }

    fn tiny_png() -> Vec<u8> {
        let img = image::RgbaImage::from_pixel(900, 300, image::Rgba([10, 120, 110, 255]));
        let mut out = Vec::new();
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
            .unwrap();
        out
    }

    #[test]
    fn logo_is_sniffed_capped_and_reencoded() {
        let mut png = tiny_png();
        png.extend_from_slice(b"<script>alert(1)</script>"); // trailing payload
        let out = process_logo(&png).unwrap();
        let img = image::load_from_memory(&out).unwrap();
        assert!(img.width() <= 512 && img.height() <= 512);
        assert!(!out.windows(8).any(|w| w == b"<script>"));
        // Not an image / wrong type / too large / truncated.
        assert!(process_logo(b"<svg onload=alert(1)>").is_err());
        assert!(process_logo(b"GIF89a....").is_err());
        assert!(process_logo(&vec![0u8; MAX_LOGO_INPUT + 1]).is_err());
        assert!(process_logo(&png[..100]).is_err());
    }
}
