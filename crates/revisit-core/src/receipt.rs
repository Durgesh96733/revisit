//! Everything needed to print a bill, gathered in one call, and the UPI QR
//! shown on screen at the counter. Printing itself
//! happens in the window (58/80 mm CSS); "Save as PDF" uses the Windows
//! "Microsoft Print to PDF" printer, so no PDF library is bundled.

use crate::app::Core;
use crate::billing::{self, BillDetail};
use crate::error::{AppError, AppResult};
use crate::roles::Permission;
use crate::setup::{self, BusinessDetails};
use qrcode::{EcLevel, QrCode};
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpiQr {
    /// The exact link encoded (shown as text under the code).
    pub link: String,
    /// Square module grid, row-major; `true` = dark.
    pub size: usize,
    pub modules: Vec<bool>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Receipt {
    pub business: BusinessDetails,
    pub logo: Option<String>,
    pub footer: String,
    pub paper_width_mm: u8,
    pub bill: BillDetail,
}

/// Percent-encode a UPI link parameter (RFC 3986 unreserved kept).
fn enc(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~@".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

pub fn upi_link(vpa: &str, payee: &str, amount_paise: i64, note: &str) -> String {
    format!(
        "upi://pay?pa={}&pn={}&am={}.{:02}&cu=INR&tn={}",
        enc(vpa),
        enc(payee),
        amount_paise / 100,
        amount_paise % 100,
        enc(note)
    )
}

pub fn qr(link: &str) -> AppResult<UpiQr> {
    let code = QrCode::with_error_correction_level(link.as_bytes(), EcLevel::M)
        .map_err(|_| AppError::validation("Couldn't make the UPI QR code."))?;
    let size = code.width();
    let modules = code
        .to_colors()
        .into_iter()
        .map(|c| c == qrcode::Color::Dark)
        .collect();
    Ok(UpiQr {
        link: link.to_string(),
        size,
        modules,
    })
}

impl Core {
    pub fn receipt(&self, bill_id: i64) -> AppResult<Receipt> {
        let bill = self.bill_detail(bill_id)?;
        self.require(Permission::Billing)?;
        let conn = self.conn();
        let business = billing::business(&conn)?;
        let settings = billing::billing_settings(&conn)?;
        let logo = setup::asset_data_url(&conn, "logo")?;
        Ok(Receipt {
            business,
            logo,
            footer: settings.footer,
            paper_width_mm: settings.paper_width_mm,
            bill,
        })
    }

    /// QR for the customer to scan at the counter before the bill is saved
    /// (amount pre-filled). `None` if no UPI ID is set.
    pub fn upi_qr(&self, amount_paise: i64) -> AppResult<Option<UpiQr>> {
        self.require(Permission::Billing)?;
        if !(1..=1_000_000_000).contains(&amount_paise) {
            return Err(AppError::validation("Invalid amount."));
        }
        let conn = self.conn();
        let settings = billing::billing_settings(&conn)?;
        let Some(vpa) = settings.upi_id else {
            return Ok(None);
        };
        let business = billing::business(&conn)?;
        qr(&upi_link(
            &vpa,
            &business.name,
            amount_paise,
            "Bill payment",
        ))
        .map(Some)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upi_link_is_encoded_and_exact() {
        let l = upi_link("glow.salon@okaxis", "Glow & Co", 52_350, "INV/26-27/0001");
        assert_eq!(
            l,
            "upi://pay?pa=glow.salon@okaxis&pn=Glow%20%26%20Co&am=523.50&cu=INR&tn=INV%2F26-27%2F0001"
        );
        let q = qr(&l).unwrap();
        assert_eq!(q.modules.len(), q.size * q.size);
        assert!(q.modules.iter().any(|m| *m));
    }
}
