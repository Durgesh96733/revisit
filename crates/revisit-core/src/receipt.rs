//! Everything needed to print a bill, gathered in one call, and the UPI QR
//! shown on screen at the counter. Printing itself
//! happens in the window (58/80 mm CSS); "Save as PDF" uses the Windows
//! "Microsoft Print to PDF" printer, so no PDF library is bundled.

use crate::app::Core;
use crate::billing::{self, BillDetail};
use crate::error::{AppError, AppResult};
use crate::roles::Permission;
use crate::setup::{self, BusinessDetails};
use crate::tax;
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
    /// Business details as registered when this bill was made.
    pub business: BusinessDetails,
    pub state_name: String,
    pub logo: Option<String>,
    pub footer: String,
    pub paper_width_mm: u8,
    pub bill: BillDetail,
    pub amount_in_words: String,
    /// Taxable value and tax per GST rate (tax invoices).
    pub tax_by_rate: Vec<RateTotal>,
    pub show_reverse_charge: bool,
    pub signatory: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RateTotal {
    pub gst_rate_bp: i64,
    pub taxable_paise: i64,
    pub cgst_paise: i64,
    pub sgst_paise: i64,
    pub igst_paise: i64,
}

pub fn tax_by_rate(bill: &BillDetail) -> Vec<RateTotal> {
    let mut out: Vec<RateTotal> = Vec::new();
    for l in &bill.lines {
        match out.iter_mut().find(|r| r.gst_rate_bp == l.gst_rate_bp) {
            Some(r) => {
                r.taxable_paise += l.taxable_paise;
                r.cgst_paise += l.cgst_paise;
                r.sgst_paise += l.sgst_paise;
                r.igst_paise += l.igst_paise;
            }
            None => out.push(RateTotal {
                gst_rate_bp: l.gst_rate_bp,
                taxable_paise: l.taxable_paise,
                cgst_paise: l.cgst_paise,
                sgst_paise: l.sgst_paise,
                igst_paise: l.igst_paise,
            }),
        }
    }
    out.sort_by_key(|r| r.gst_rate_bp);
    out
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
        // The registration the bill was issued under, not today's: an old
        // bill reprints exactly as it was.
        let reg = tax::registration_of_invoice(&conn, bill_id)?;
        let business = tax::overlay(billing::business_raw(&conn)?, &reg);
        let settings = billing::billing_settings(&conn)?;
        let tax_settings = tax::tax_settings(&conn)?;
        let logo = setup::asset_data_url(&conn, "logo")?;
        let state_name =
            crate::gst::state(&business.state_code).map_or(String::new(), |s| s.name.to_string());
        Ok(Receipt {
            state_name,
            amount_in_words: crate::gst::rupees_in_words(bill.total_paise),
            tax_by_rate: tax_by_rate(&bill),
            show_reverse_charge: tax_settings.show_reverse_charge,
            signatory: tax_settings.signatory,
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
