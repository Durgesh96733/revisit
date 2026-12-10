//! Bills at the counter: preview, save (gap-free numbering, immutable and
//! hash-chained), loyalty rewards, discounts with PIN override, cancel via
//! credit note, held bills, and the day-end report.
//!
//! The UI never decides prices, tax, discounts or eligibility: it sends item
//! ids, quantities and requested discounts; everything is recomputed here
//! from the catalog and settings inside the save transaction.

use crate::app::Core;
use crate::audit;
use crate::billcalc::{self, BillResult, CalcInput, CalcLine, Discount, TaxMode};
use crate::customers::{self, CustomerInput, CustomerSummary};
use crate::dates::{self, Ymd};
use crate::db::{self, now_unix};
use crate::error::{AppError, AppResult};
use crate::profiles;
use crate::roles::{Permission, Role};
use crate::setup::{BillingSettings, BusinessDetails, GstStatus, PaymentMode};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};

/// The clock may drift a little between saves (e.g. Windows time sync).
const CLOCK_TOLERANCE_SECS: i64 = 5 * 60;
const MAX_PAYMENTS: usize = 4;

// ---------------------------------------------------------------- loyalty settings

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RewardKind {
    Percent,
    Flat,
    FreeItem,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Reward {
    pub kind: RewardKind,
    #[serde(default)]
    pub value_bp: i64,
    #[serde(default)]
    pub value_paise: i64,
    pub max_paise: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Milestone {
    pub visit: i64,
    pub reward: Reward,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoyaltySettings {
    /// Show "Nth visit — suggested reward" at the counter.
    pub suggestions_enabled: bool,
    pub milestones: Vec<Milestone>,
    /// Optional repeating reward, e.g. every 10th visit.
    #[serde(default)]
    pub every_n: Option<Milestone>,
    /// A bill must be at least this much to count as a visit (0 = any bill).
    #[serde(default)]
    pub min_visit_paise: i64,
    /// Show customers' total spend to staff at the counter.
    #[serde(default = "yes")]
    pub show_spend_to_staff: bool,
}

fn yes() -> bool {
    true
}

impl LoyaltySettings {
    pub fn defaults_for(core: &Core) -> Self {
        let p = profiles::json(core.business_type());
        let l = &p["loyalty"];
        let milestones = serde_json::from_value(l["milestones"].clone()).unwrap_or_default();
        Self {
            suggestions_enabled: l["enabled"].as_bool().unwrap_or(false),
            milestones,
            every_n: None,
            min_visit_paise: 0,
            show_spend_to_staff: true,
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        let mut seen = std::collections::HashSet::new();
        let ok_reward = |r: &Reward| {
            (0..=10_000_000).contains(&r.max_paise)
                && match r.kind {
                    RewardKind::Percent => (1..=10_000).contains(&r.value_bp),
                    RewardKind::Flat => (1..=10_000_000).contains(&r.value_paise),
                    RewardKind::FreeItem => r.max_paise > 0,
                }
        };
        if self.milestones.len() > 20 {
            return Err("At most 20 milestones.".into());
        }
        for m in &self.milestones {
            if !(2..=10_000).contains(&m.visit) || !seen.insert(m.visit) {
                return Err("Each milestone needs a different visit number (2 or more).".into());
            }
            if !ok_reward(&m.reward) {
                return Err(format!("Check the reward for visit {}.", m.visit));
            }
        }
        if let Some(e) = &self.every_n
            && (!(2..=1000).contains(&e.visit) || !ok_reward(&e.reward))
        {
            return Err("Check the \"every N visits\" reward.".into());
        }
        if !(0..=10_000_000).contains(&self.min_visit_paise) {
            return Err("Minimum bill for a visit must be ₹0 to ₹1,00,000.".into());
        }
        Ok(())
    }

    /// Reward for visit number `n`, if any. Specific milestones win over
    /// "every N".
    fn reward_for(&self, n: i64) -> Option<&Reward> {
        self.milestones
            .iter()
            .find(|m| m.visit == n)
            .map(|m| &m.reward)
            .or_else(|| {
                self.every_n
                    .as_ref()
                    .filter(|e| n % e.visit == 0)
                    .map(|e| &e.reward)
            })
    }
}

fn reward_amount(r: &Reward, eligible_paise: i64) -> i64 {
    let raw = match r.kind {
        RewardKind::Percent => {
            billcalc::div_round(eligible_paise as i128 * r.value_bp as i128, 10_000) as i64
        }
        RewardKind::Flat => r.value_paise,
        RewardKind::FreeItem => r.max_paise,
    };
    raw.min(r.max_paise).min(eligible_paise).max(0)
}

pub fn reward_label(r: &Reward) -> String {
    let rupees = |p: i64| {
        if p % 100 == 0 {
            format!("₹{}", p / 100)
        } else {
            format!("₹{}.{:02}", p / 100, p % 100)
        }
    };
    match r.kind {
        RewardKind::Percent => {
            let pct = if r.value_bp % 100 == 0 {
                format!("{}", r.value_bp / 100)
            } else {
                format!("{}.{:02}", r.value_bp / 100, r.value_bp % 100)
            };
            format!("{pct}% off (max {})", rupees(r.max_paise))
        }
        RewardKind::Flat => format!("{} off", rupees(r.value_paise.min(r.max_paise))),
        RewardKind::FreeItem => format!("A free item (up to {})", rupees(r.max_paise)),
    }
}

// ---------------------------------------------------------------- API types

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BillLineInput {
    pub item_id: i64,
    #[serde(default)]
    pub variant: Option<String>,
    pub qty: i64,
    #[serde(default)]
    pub discount: Discount,
    #[serde(default)]
    pub staff_id: Option<i64>,
    /// Pay for this line from the customer's package (membership id).
    #[serde(default)]
    pub use_membership: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BillDraft {
    #[serde(default)]
    pub customer_id: Option<i64>,
    pub lines: Vec<BillLineInput>,
    /// Apply the loyalty reward the counter suggested (visit number).
    #[serde(default)]
    pub apply_milestone: Option<i64>,
    /// Apply one of this customer's open offers (win-back, birthday…).
    #[serde(default)]
    pub offer_code: Option<String>,
    /// Table/token (café), follow-up date (clinic), alteration date (boutique).
    #[serde(default)]
    pub extras: crate::modules::BillExtras,
    /// "GST bill for business": the buyer's GSTIN, legal name and address.
    #[serde(default)]
    pub buyer: Option<GstBuyerInput>,
    /// Owner-only change of place of supply, with a reason.
    #[serde(default)]
    pub place_of_supply: Option<PosOverride>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct GstBuyerInput {
    pub gstin: String,
    pub name: String,
    #[serde(default)]
    pub address: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PosOverride {
    pub code: String,
    pub reason: String,
}

/// GST details of a bill being made (tax invoices only).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GstPreview {
    pub pos_code: String,
    pub pos_name: String,
    pub inter_state: bool,
    /// Place of supply was changed from the default (needs the owner).
    pub pos_changed: bool,
    pub buyer_state_name: Option<String>,
    /// Remind the owner to check the buyer's GSTIN on the GST portal.
    pub check_gstin_warning: bool,
}

/// pos_code, pos_reason, buyer_gstin, buyer_name, buyer_address
type GstRow = (
    String,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
);

#[derive(Debug, Clone)]
struct GstResolved {
    pos_code: String,
    pos_reason: Option<String>,
    buyer: Option<(String, String, String)>,
}

/// An open, customer-bound offer the cashier can apply.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OfferChoice {
    pub code: String,
    pub label: String,
    pub valid_to: String,
    pub amount_paise: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PaymentInput {
    pub mode: PaymentMode,
    pub amount_paise: i64,
    #[serde(default)]
    pub reference: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Approver {
    pub user_id: i64,
    pub secret: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveBillInput {
    pub draft: BillDraft,
    pub payments: Vec<PaymentInput>,
    /// The total the cashier saw; refuses to save if anything changed since.
    pub expected_total_paise: i64,
    #[serde(default)]
    pub approver: Option<Approver>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewLine {
    pub item_id: i64,
    pub name: String,
    pub variant: Option<String>,
    pub unit_price_paise: i64,
    pub qty: i64,
    pub gst_rate_bp: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LoyaltyOffer {
    pub visit: i64,
    pub label: String,
    pub amount_paise: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BillPreview {
    pub lines: Vec<PreviewLine>,
    pub calc: BillResult,
    pub doc_type: &'static str,
    /// The loyalty reward this customer can get today (if any, not yet used).
    pub loyalty_offer: Option<LoyaltyOffer>,
    pub loyalty_applied_paise: i64,
    pub offers_available: Vec<OfferChoice>,
    pub offer_applied_paise: i64,
    /// The customer's memberships and packages (for "use package").
    pub memberships: Vec<crate::modules::Membership>,
    /// Discount above the signed-in user's limit: needs an owner/manager PIN.
    pub needs_approval: bool,
    pub discount_cap_bp: Option<i64>,
    /// Place of supply and buyer (GST-registered businesses only).
    pub gst: Option<GstPreview>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedBill {
    pub id: i64,
    pub number: String,
    pub total_paise: i64,
}

// ---------------------------------------------------------------- helpers

/// Business details as entered at setup (GST fields may be out of date).
pub fn business_raw(conn: &Connection) -> AppResult<BusinessDetails> {
    db::get_setting(conn, "business")?
        .and_then(|j| serde_json::from_str(&j).ok())
        .ok_or(AppError::NotSetUp)
}

/// Business details with today's GST registration applied.
pub fn business(conn: &Connection) -> AppResult<BusinessDetails> {
    crate::tax::current_business(conn)
}

pub fn billing_settings(conn: &Connection) -> AppResult<BillingSettings> {
    Ok(db::get_setting(conn, "billing")?
        .and_then(|j| serde_json::from_str(&j).ok())
        .unwrap_or_default())
}

pub fn loyalty_settings(core: &Core, conn: &Connection) -> AppResult<LoyaltySettings> {
    Ok(db::get_setting(conn, "loyalty")?
        .and_then(|j| serde_json::from_str(&j).ok())
        .unwrap_or_else(|| LoyaltySettings::defaults_for(core)))
}

fn tax_mode(status: GstStatus, inter_state: bool) -> (TaxMode, &'static str) {
    match status {
        GstStatus::Regular => (TaxMode::Gst { inter_state }, "tax_invoice"),
        GstStatus::Composition | GstStatus::Unregistered => (TaxMode::NoTax, "bill_of_supply"),
    }
}

fn clean_text(s: &str, max: usize) -> Option<String> {
    let t = s.split_whitespace().collect::<Vec<_>>().join(" ");
    (t.chars().count() <= max && !t.chars().any(crate::text::hidden)).then_some(t)
}

/// Place of supply and buyer for a GST bill. The tax type (CGST+SGST or
/// IGST) follows from this in the backend; the UI never chooses it.
fn resolve_gst(
    draft: &BillDraft,
    reg: &crate::tax::Registration,
    home_state: &str,
) -> AppResult<Option<GstResolved>> {
    if reg.status != GstStatus::Regular {
        if draft.buyer.is_some() || draft.place_of_supply.is_some() {
            return Err(AppError::validation(
                "GST bills for businesses need a GST registration (Settings → Tax).",
            ));
        }
        return Ok(None);
    }
    let buyer = match &draft.buyer {
        None => None,
        Some(b) => {
            let g = crate::gst::validate_gstin(&b.gstin)
                .map_err(|m| AppError::Validation(format!("Customer GSTIN: {m}")))?;
            if reg.gstin.as_deref() == Some(g.as_str()) {
                return Err(AppError::validation(
                    "That's your own GSTIN. Enter the customer's GSTIN.",
                ));
            }
            let name = clean_text(&b.name, 100)
                .filter(|n| !n.is_empty())
                .ok_or_else(|| {
                    AppError::validation(
                        "Enter the customer's business name (as on their GST certificate).",
                    )
                })?;
            let addr = b.address.trim().to_string();
            if addr.chars().count() > 300
                || addr.chars().any(|c| crate::text::hidden(c) && c != '\n')
            {
                return Err(AppError::validation(
                    "The customer's address can be at most 300 characters.",
                ));
            }
            Some((g, name, addr))
        }
    };
    let default_pos = buyer
        .as_ref()
        .map_or(home_state.to_string(), |(g, _, _)| g[0..2].to_string());
    let (pos_code, pos_reason) = match &draft.place_of_supply {
        Some(o) if o.code.trim() != default_pos => {
            let code = o.code.trim();
            if crate::gst::state(code).is_none() {
                return Err(AppError::validation("Choose a valid place of supply."));
            }
            let reason = clean_text(&o.reason, 200)
                .filter(|r| r.chars().count() >= 3)
                .ok_or_else(|| {
                    AppError::validation(
                        "Write why the place of supply is different (3 to 200 characters).",
                    )
                })?;
            (code.to_string(), Some(reason))
        }
        _ => (default_pos, None),
    };
    Ok(Some(GstResolved {
        pos_code,
        pos_reason,
        buyer,
    }))
}

fn role_cap(role: Role, s: &BillingSettings) -> Option<i64> {
    match role {
        Role::Owner => None,
        Role::Manager => Some(s.manager_discount_cap_bp),
        Role::Staff => Some(s.staff_discount_cap_bp),
    }
}

/// Visit number today's bill counts as, and whether a visit is already
/// recorded today.
fn visit_number(conn: &Connection, customer_id: i64, today: &str) -> AppResult<(i64, bool)> {
    let before: i64 = conn.query_row(
        "SELECT COUNT(*) FROM visits WHERE customer_id = ?1 AND date < ?2",
        params![customer_id, today],
        |r| r.get(0),
    )?;
    let today_v = conn
        .query_row(
            "SELECT 1 FROM visits WHERE customer_id = ?1 AND date = ?2",
            params![customer_id, today],
            |_| Ok(()),
        )
        .optional()?;
    Ok((before + 1, today_v.is_some()))
}

fn milestone_used(conn: &Connection, customer_id: i64, visit: i64) -> AppResult<bool> {
    Ok(conn
        .query_row(
            "SELECT 1 FROM loyalty_redemptions WHERE customer_id = ?1 AND milestone = ?2 AND voided = 0",
            params![customer_id, visit],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

struct Resolved {
    lines: Vec<PreviewLine>,
    staff: Vec<Option<i64>>,
    hsn: Vec<Option<String>>,
    calc: BillResult,
    doc_type: &'static str,
    registration_id: i64,
    gst: Option<GstResolved>,
    home_state: String,
    prices_include_tax: bool,
    offer: Option<LoyaltyOffer>,
    applied: Option<LoyaltyOffer>,
    offers: Vec<OfferChoice>,
    /// (offer id, amount) of the offer applied.
    applied_offer: Option<(i64, i64)>,
    memberships: Vec<crate::modules::Membership>,
    extras: crate::modules::BillExtras,
    settings: BillingSettings,
    /// Discount the cashier chose (loyalty rewards excluded: they are earned,
    /// not given, so they never need a manager PIN).
    manual_discount_bp: i64,
}

/// Recompute a bill from the catalog and settings (never from the UI).
fn resolve(core: &Core, conn: &Connection, draft: &BillDraft, today: &str) -> AppResult<Resolved> {
    let biz = business(conn)?;
    let settings = billing_settings(conn)?;
    let loyalty = loyalty_settings(core, conn)?;
    let reg = crate::tax::registration_on(conn, today)?;
    let gst_info = resolve_gst(draft, &reg, &biz.state_code)?;
    let inter_state = gst_info
        .as_ref()
        .is_some_and(|g| g.pos_code != biz.state_code);
    let (mode, doc_type) = tax_mode(reg.status, inter_state);
    let hsn_min = crate::tax::hsn_min_digits(&crate::tax::tax_settings(conn)?);
    if draft.lines.is_empty() {
        return Err(AppError::validation("Add at least one item."));
    }
    if draft.lines.len() > billcalc::MAX_LINES {
        return Err(AppError::validation("Too many lines on one bill."));
    }
    let mut lines = Vec::with_capacity(draft.lines.len());
    let mut calc_lines = Vec::with_capacity(draft.lines.len());
    let mut staff = Vec::with_capacity(draft.lines.len());
    let mut hsn = Vec::with_capacity(draft.lines.len());
    let today_ymd = Ymd::parse(today).ok_or_else(|| AppError::Internal("bad date".into()))?;
    let mut stock_wanted: std::collections::HashMap<(i64, Option<String>), i64> =
        Default::default();
    let mut package_qty: std::collections::HashMap<i64, i64> = Default::default();
    for l in &draft.lines {
        if let Some(m) = l.use_membership {
            *package_qty.entry(m).or_default() += l.qty;
        }
    }
    for l in &draft.lines {
        let item: Option<(String, i64, i64, Option<String>, String)> = conn
            .query_row(
                "SELECT name, price_paise, gst_rate_bp, hsn_sac, type FROM items WHERE id = ?1 AND active = 1",
                [l.item_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .optional()?;
        let Some((mut name, mut price, rate, hsn_sac, item_type)) = item else {
            return Err(AppError::validation(
                "An item on this bill is no longer in the catalog. Remove it and add it again.",
            ));
        };
        if reg.status == GstStatus::Regular
            && let Err(p) = crate::gst::check_hsn(hsn_sac.as_deref().unwrap_or(""), hsn_min)
        {
            return Err(AppError::Validation(format!(
                "{name}: {p}. A GST bill needs it — add it in Catalog (edit the item → HSN/SAC), or ask the owner or a manager."
            )));
        }
        if let Some(v) = &l.variant {
            let ok = conn
                .query_row(
                    "SELECT 1 FROM item_variants WHERE item_id = ?1 AND label = ?2 AND active = 1",
                    params![l.item_id, v],
                    |_| Ok(()),
                )
                .optional()?
                .is_some();
            if !ok {
                return Err(AppError::validation(format!(
                    "\"{v}\" isn't a size of {name}."
                )));
            }
        }
        if let Some(sid) = l.staff_id {
            let ok = conn
                .query_row(
                    "SELECT 1 FROM users WHERE id = ?1 AND active = 1",
                    [sid],
                    |_| Ok(()),
                )
                .optional()?
                .is_some();
            if !ok {
                return Err(AppError::validation("Choose an active staff member."));
            }
        }
        if item_type == "membership" {
            if draft.customer_id.is_none() {
                return Err(AppError::Validation(format!(
                    "Add the customer's number to sell {name}."
                )));
            }
            if l.qty != 1 || l.use_membership.is_some() {
                return Err(AppError::Validation(format!("Sell one {name} at a time.")));
            }
        }
        if let Some(mid) = l.use_membership {
            let pkg = crate::modules::check_package_use(
                conn,
                draft.customer_id,
                mid,
                l.item_id,
                package_qty[&mid],
                today_ymd,
            )?;
            if !matches!(l.discount, Discount::None) {
                return Err(AppError::validation(
                    "A service paid from a package can't also have a discount.",
                ));
            }
            name = format!("{name} (from {pkg})");
            price = 0;
        }
        *stock_wanted
            .entry((l.item_id, l.variant.clone()))
            .or_default() += l.qty;
        lines.push(PreviewLine {
            item_id: l.item_id,
            name,
            variant: l.variant.clone(),
            unit_price_paise: price,
            qty: l.qty,
            gst_rate_bp: rate,
        });
        calc_lines.push(CalcLine {
            unit_price_paise: price,
            qty: l.qty,
            gst_rate_bp: rate,
            discount: l.discount,
        });
        staff.push(l.staff_id);
        hsn.push(hsn_sac);
    }
    crate::modules::check_stock(conn, &stock_wanted)?;
    let extras =
        crate::modules::check_extras(core, &draft.extras, today_ymd, draft.customer_id.is_some())?;
    let base_input = CalcInput {
        lines: calc_lines,
        bill_discount_paise: 0,
        prices_include_tax: settings.prices_include_tax,
        tax_mode: mode,
        round_to_rupee: settings.round_to_rupee,
    };
    let base = billcalc::compute(&base_input).map_err(AppError::Validation)?;

    // Loyalty: what this customer can get today.
    let mut offer = None;
    if let Some(cid) = draft.customer_id {
        let exists = conn
            .query_row(
                "SELECT 1 FROM customers WHERE id = ?1 AND erased_at IS NULL",
                [cid],
                |_| Ok(()),
            )
            .optional()?
            .is_some();
        if !exists {
            return Err(AppError::validation("That customer no longer exists."));
        }
        let (n, _) = visit_number(conn, cid, today)?;
        let eligible = base.subtotal_paise - base.line_discount_paise;
        if loyalty.suggestions_enabled
            && let Some(r) = loyalty.reward_for(n)
            && !milestone_used(conn, cid, n)?
            && eligible >= loyalty.min_visit_paise
        {
            offer = Some(LoyaltyOffer {
                visit: n,
                label: reward_label(r),
                amount_paise: reward_amount(r, eligible),
            });
        }
    } else if !settings.allow_walkin {
        return Err(AppError::validation(
            "Add the customer's mobile number first (walk-in bills are turned off).",
        ));
    }
    let applied = match draft.apply_milestone {
        None => None,
        Some(v) => match &offer {
            Some(o) if o.visit == v => Some(o.clone()),
            _ => {
                return Err(AppError::validation(
                    "That reward isn't available for this customer today.",
                ));
            }
        },
    };
    // Customer-bound offers (single use, within their dates).
    let eligible = base.subtotal_paise - base.line_discount_paise;
    let loyalty_paise = applied.as_ref().map_or(0, |a| a.amount_paise);
    let mut offers = Vec::new();
    let mut offer_ids = Vec::new();
    if let Some(cid) = draft.customer_id {
        let mut st = conn.prepare(
            "SELECT id, code, label, valid_to, reward_json FROM offers
             WHERE customer_id = ?1 AND redeemed_invoice_id IS NULL AND voided_at IS NULL
               AND valid_from <= ?2 AND valid_to >= ?2 ORDER BY valid_to, id",
        )?;
        let rows = st.query_map(params![cid, today], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
            ))
        })?;
        for row in rows {
            let (id, code, label, valid_to, rj) = row?;
            let Ok(reward) = serde_json::from_str::<Reward>(&rj) else {
                continue;
            };
            let amount = reward_amount(&reward, (eligible - loyalty_paise).max(0));
            offers.push(OfferChoice {
                code,
                label,
                valid_to,
                amount_paise: amount,
            });
            offer_ids.push(id);
        }
    }
    let applied_offer = match draft.offer_code.as_deref().map(|c| c.trim().to_uppercase()) {
        None => None,
        Some(code) => match offers.iter().position(|o| o.code == code) {
            Some(i) => Some((offer_ids[i], offers[i].amount_paise)),
            None => {
                return Err(AppError::validation(
                    "That offer isn't valid for this customer today (used, expired, or for someone else).",
                ));
            }
        },
    };
    if applied.is_some() && applied_offer.is_some() && !settings.allow_offer_stacking {
        return Err(AppError::validation(
            "Use either the loyalty reward or the offer on one bill, not both.",
        ));
    }
    let memberships = match draft.customer_id {
        Some(cid) => crate::modules::memberships_of(conn, cid, today_ymd)?,
        None => vec![],
    };
    let manual_discount_bp = base.discount_bp;
    let bill_discount = loyalty_paise + applied_offer.map_or(0, |o| o.1);
    let calc = if bill_discount == 0 {
        base
    } else {
        billcalc::compute(&CalcInput {
            bill_discount_paise: bill_discount.min(eligible),
            ..base_input
        })
        .map_err(AppError::Validation)?
    };
    Ok(Resolved {
        lines,
        staff,
        hsn,
        calc,
        doc_type,
        registration_id: reg.id,
        gst: gst_info,
        home_state: biz.state_code.clone(),
        prices_include_tax: settings.prices_include_tax,
        offer,
        applied,
        offers,
        applied_offer,
        memberships,
        extras,
        settings,
        manual_discount_bp,
    })
}

fn invoice_hash(prev: &str, fields: &[&[u8]]) -> String {
    let mut h = Sha256::new();
    for f in std::iter::once(b"revisit-invoice-v1".as_slice())
        .chain(fields.iter().copied())
        .chain(std::iter::once(prev.as_bytes()))
    {
        h.update((f.len() as u64).to_be_bytes());
        h.update(f);
    }
    hex::encode(h.finalize())
}

/// Advance the counter for a series/FY and return the new sequence number.
/// Must be called inside the saving transaction: if it rolls back, so does
/// the counter, so numbers never have gaps.
pub(crate) fn next_seq(tx: &Connection, series: &str, fy: &str) -> AppResult<i64> {
    tx.execute(
        "INSERT INTO invoice_counters (series, fy, last) VALUES (?1, ?2, 1)
         ON CONFLICT(series, fy) DO UPDATE SET last = last + 1",
        params![series, fy],
    )?;
    Ok(tx.query_row(
        "SELECT last FROM invoice_counters WHERE series = ?1 AND fy = ?2",
        params![series, fy],
        |r| r.get(0),
    )?)
}

fn format_number(series: &str, fy: &str, seq: i64) -> AppResult<String> {
    let n = format!("{series}/{fy}/{seq:04}");
    if n.len() > 16 {
        return Err(AppError::validation(
            "The bill number would be longer than 16 characters. Use a shorter prefix.",
        ));
    }
    Ok(n)
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct NumberingGap {
    pub series: String,
    pub fy: String,
    pub missing: Vec<i64>,
}

/// Detect gaps or counter mismatches in bill numbering.
pub fn numbering_gaps(conn: &Connection) -> AppResult<Vec<NumberingGap>> {
    let mut out = Vec::new();
    let mut st =
        conn.prepare("SELECT series, fy, last FROM invoice_counters ORDER BY series, fy")?;
    let counters: Vec<(String, String, i64)> = st
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<Result<_, _>>()?;
    for (series, fy, last) in counters {
        let mut q =
            conn.prepare("SELECT seq FROM invoices WHERE series = ?1 AND fy = ?2 ORDER BY seq")?;
        let seqs: Vec<i64> = q
            .query_map(params![series, fy], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        let present: std::collections::HashSet<i64> = seqs.iter().copied().collect();
        let missing: Vec<i64> = (1..=last)
            .filter(|s| !present.contains(s))
            .take(50)
            .collect();
        if !missing.is_empty() || seqs.last().copied().unwrap_or(0) != last {
            out.push(NumberingGap {
                series,
                fy,
                missing,
            });
        }
    }
    Ok(out)
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ChainReport {
    pub ok: bool,
    pub checked: i64,
    pub broken_at: Option<String>,
}

/// Recompute every bill's hash from its stored data.
pub fn verify_invoice_chain(conn: &Connection) -> AppResult<ChainReport> {
    let mut st = conn.prepare("SELECT id, number FROM invoices ORDER BY id")?;
    let ids: Vec<(i64, String)> = st
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<_, _>>()?;
    let mut prev = audit::GENESIS.to_string();
    for (n, (id, number)) in ids.iter().enumerate() {
        let (stored_prev, stored_hash): (String, String) = conn.query_row(
            "SELECT prev_hash, hash FROM invoices WHERE id = ?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let expect = hash_stored_invoice(conn, *id, &stored_prev)?;
        if stored_prev != prev || expect != stored_hash {
            return Ok(ChainReport {
                ok: false,
                checked: n as i64,
                broken_at: Some(number.clone()),
            });
        }
        prev = stored_hash;
    }
    Ok(ChainReport {
        ok: true,
        checked: ids.len() as i64,
        broken_at: None,
    })
}

/// The hash covers the header, every line and every payment.
fn hash_stored_invoice(conn: &Connection, id: i64, prev: &str) -> AppResult<String> {
    let header: String = conn.query_row(
        "SELECT json_array(number, doc_type, customer_id, user_id, approved_by, created_at, business_date, prices_include_tax,
                inter_state, subtotal_paise, discount_paise, taxable_paise, cgst_paise, sgst_paise, igst_paise, tax_paise,
                roundoff_paise, total_paise, loyalty_paise, cancels_invoice_id, cancel_reason)
         FROM invoices WHERE id = ?1",
        [id],
        |r| r.get(0),
    )?;
    let lines: String = conn.query_row(
        "SELECT COALESCE(json_group_array(json_array(line_no, item_id, name_snapshot, variant_snapshot, hsn_sac_snapshot,
                unit_price_paise, qty, discount_paise, taxable_paise, gst_rate_bp, cgst_paise, sgst_paise, igst_paise, staff_id)), '[]')
         FROM (SELECT * FROM invoice_lines WHERE invoice_id = ?1 ORDER BY line_no)",
        [id],
        |r| r.get(0),
    )?;
    let pays: String = conn.query_row(
        "SELECT COALESCE(json_group_array(json_array(mode, amount_paise, reference)), '[]')
         FROM (SELECT * FROM payments WHERE invoice_id = ?1 ORDER BY id)",
        [id],
        |r| r.get(0),
    )?;
    Ok(invoice_hash(
        prev,
        &[header.as_bytes(), lines.as_bytes(), pays.as_bytes()],
    ))
}

/// Recompute today's visit for a customer from their active bills.
fn refresh_visit(
    conn: &Connection,
    customer_id: i64,
    date: &str,
    min_visit_paise: i64,
) -> AppResult<()> {
    let inv: Option<i64> = conn
        .query_row(
            "SELECT id FROM invoices WHERE customer_id = ?1 AND business_date = ?2 AND doc_type <> 'credit_note'
               AND status = 'final' AND total_paise >= ?3 ORDER BY id LIMIT 1",
            params![customer_id, date, min_visit_paise],
            |r| r.get(0),
        )
        .optional()?;
    match inv {
        Some(id) => {
            conn.execute(
                "INSERT INTO visits (customer_id, date, source, invoice_id) VALUES (?1, ?2, 'invoice', ?3)
                 ON CONFLICT(customer_id, date) DO UPDATE SET invoice_id = excluded.invoice_id WHERE source = 'invoice'",
                params![customer_id, date, id],
            )?;
        }
        None => {
            conn.execute(
                "DELETE FROM visits WHERE customer_id = ?1 AND date = ?2 AND source = 'invoice'",
                params![customer_id, date],
            )?;
        }
    }
    Ok(())
}

// ---------------------------------------------------------------- held bills / reports types

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ParkedBill {
    pub id: i64,
    pub label: String,
    pub created_at: i64,
    pub draft: serde_json::Value,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BillListItem {
    pub id: i64,
    pub number: String,
    pub doc_type: String,
    pub created_at: i64,
    pub time: String,
    pub customer_name: Option<String>,
    pub total_paise: i64,
    pub status: String,
    pub user_name: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BillLineOut {
    pub name: String,
    pub variant: Option<String>,
    pub hsn_sac: Option<String>,
    pub unit_price_paise: i64,
    pub qty: i64,
    pub gross_paise: i64,
    pub discount_paise: i64,
    pub taxable_paise: i64,
    pub gst_rate_bp: i64,
    pub cgst_paise: i64,
    pub sgst_paise: i64,
    pub igst_paise: i64,
    pub staff_name: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PaymentOut {
    pub mode: String,
    pub amount_paise: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BillDetail {
    pub id: i64,
    pub number: String,
    pub doc_type: String,
    pub status: String,
    pub created_at: i64,
    pub date: String,
    pub time: String,
    pub customer_name: Option<String>,
    pub customer_phone: Option<String>,
    pub user_name: String,
    pub lines: Vec<BillLineOut>,
    pub payments: Vec<PaymentOut>,
    pub subtotal_paise: i64,
    pub discount_paise: i64,
    pub loyalty_paise: i64,
    pub taxable_paise: i64,
    pub cgst_paise: i64,
    pub sgst_paise: i64,
    pub igst_paise: i64,
    pub roundoff_paise: i64,
    pub total_paise: i64,
    pub prices_include_tax: bool,
    pub cancels_number: Option<String>,
    pub cancelled_by_number: Option<String>,
    pub cancel_reason: Option<String>,
    /// Offer used on this bill (part of the discount).
    pub offer_label: Option<String>,
    pub offer_paise: i64,
    pub extras: crate::modules::BillExtras,
    /// Date of the bill a credit note reverses.
    pub cancels_date: Option<String>,
    pub inter_state: bool,
    pub gst: Option<BillGstOut>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BillGstOut {
    pub pos_code: String,
    pub pos_name: String,
    pub pos_reason: Option<String>,
    pub buyer_gstin: Option<String>,
    pub buyer_name: Option<String>,
    pub buyer_address: Option<String>,
}

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct DayReport {
    pub date: String,
    pub bills: i64,
    pub bills_without_customer: i64,
    pub sales_paise: i64,
    pub credit_notes: i64,
    pub refunds_paise: i64,
    pub net_sales_paise: i64,
    pub discount_paise: i64,
    pub loyalty_paise: i64,
    pub loyalty_rewards: i64,
    pub overrides: i64,
    pub tax_paise: i64,
    pub by_mode: Vec<PaymentOut>,
    pub cash_in_paise: i64,
    pub cash_refunds_paise: i64,
    pub stale_parked: Vec<ParkedSummary>,
    pub loyalty_by_staff: Vec<StaffCount>,
    pub numbering_gaps: Vec<NumberingGap>,
    pub invoices_ok: bool,
    pub closing: Option<Closing>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ParkedSummary {
    pub id: i64,
    pub label: String,
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StaffCount {
    pub name: String,
    pub count: i64,
    pub amount_paise: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Closing {
    pub opening_paise: i64,
    pub expected_paise: i64,
    pub counted_paise: i64,
    pub difference_paise: i64,
    pub note: String,
    pub closed_by: String,
    pub closed_at: i64,
}

// ---------------------------------------------------------------- Core methods

impl Core {
    fn today(&self) -> Ymd {
        dates::ist_date(now_unix())
    }

    /// Anti-backdating: refuse to bill if the clock went back before the
    /// latest time already seen. Also advances the stored high-water mark.
    pub(crate) fn clock_check(&self, conn: &Connection) -> AppResult<i64> {
        let now = now_unix();
        let last: Option<i64> = conn
            .query_row("SELECT last_seen FROM clock_guard WHERE id = 1", [], |r| {
                r.get(0)
            })
            .optional()?;
        if let Some(l) = last
            && now + CLOCK_TOLERANCE_SECS < l
        {
            let _ = audit::append(
                conn,
                None,
                "clock.went_back",
                "app",
                "",
                json!({"seconds_back": l - now}),
            );
            let d = dates::ist_date(l);
            return Err(AppError::Validation(format!(
                "This computer's date or time is wrong: it's earlier than your last bill ({:02}/{:02}/{} {}). Please correct the Windows date and time, then try again.",
                d.d,
                d.m,
                d.y,
                dates::ist_time(l)
            )));
        }
        conn.execute(
            "INSERT INTO clock_guard (id, last_seen) VALUES (1, ?1)
             ON CONFLICT(id) DO UPDATE SET last_seen = max(last_seen, excluded.last_seen)",
            [now],
        )?;
        Ok(now)
    }

    // ---------------------------------------------------------------- customers

    pub fn customer_lookup(&self, phone: &str) -> AppResult<Option<CustomerSummary>> {
        let me = self.require(Permission::CustomerLookup)?;
        let Some(p) = crate::setup::normalize_in_mobile(phone) else {
            return Ok(None);
        };
        let conn = self.conn();
        let Some(id) = customers::find_by_phone(&conn, &p)? else {
            return Ok(None);
        };
        let show = me.role != Role::Staff || loyalty_settings(self, &conn)?.show_spend_to_staff;
        customers::summary(&conn, id, self.today(), show)
    }

    pub fn customer_create(&self, input: CustomerInput) -> AppResult<CustomerSummary> {
        let me = self.require(Permission::CustomerAdd)?;
        let c = customers::validate(&input, self.today()).map_err(AppError::Fields)?;
        let conn = self.conn();
        // Fake customers to farm offers: staff can add only so many a day.
        if me.role == Role::Staff {
            let since = dates::ist_midnight(self.today());
            let added: i64 = conn.query_row(
                "SELECT COUNT(*) FROM customers WHERE created_by_user = ?1 AND created_at >= ?2",
                params![me.user_id, since],
                |r| r.get(0),
            )?;
            if added >= customers::STAFF_DAILY_NEW_CUSTOMERS {
                return Err(AppError::validation(
                    "You've added a lot of new customers today. Ask the owner or a manager to add this one.",
                ));
            }
        }
        let tx = conn.unchecked_transaction()?;
        let id = customers::create(&tx, &c, me.user_id)?;
        audit::append(
            &tx,
            Some(me.user_id),
            "customer.created",
            "customer",
            &id.to_string(),
            json!({"consent": c.marketing_consent}),
        )?;
        tx.commit()?;
        let show = me.role != Role::Staff || loyalty_settings(self, &conn)?.show_spend_to_staff;
        customers::summary(&conn, id, self.today(), show)?
            .ok_or_else(|| AppError::Internal("customer vanished".into()))
    }

    pub fn consent_text(&self) -> &'static str {
        customers::CONSENT_TEXT_V1
    }

    // ---------------------------------------------------------------- bills

    pub fn bill_preview(&self, draft: &BillDraft) -> AppResult<BillPreview> {
        let me = self.require(Permission::Billing)?;
        let conn = self.conn();
        let today = self.today().iso();
        let r = resolve(self, &conn, draft, &today)?;
        let cap = role_cap(me.role, &r.settings);
        let gst = r.gst.as_ref().map(|g| GstPreview {
            pos_name: crate::gst::state(&g.pos_code).map_or(String::new(), |s| s.name.to_string()),
            inter_state: g.pos_code != r.home_state,
            pos_changed: g.pos_reason.is_some(),
            buyer_state_name: g
                .buyer
                .as_ref()
                .and_then(|(b, _, _)| crate::gst::state(&b[0..2]))
                .map(|s| s.name.to_string()),
            check_gstin_warning: g.buyer.is_some()
                && r.calc.total_paise >= crate::gst::config().b2b_check_warning_paise,
            pos_code: g.pos_code.clone(),
        });
        Ok(BillPreview {
            gst,
            needs_approval: cap.is_some_and(|c| r.manual_discount_bp > c),
            discount_cap_bp: cap,
            loyalty_applied_paise: r.applied.as_ref().map_or(0, |a| a.amount_paise),
            offer_applied_paise: r.applied_offer.map_or(0, |o| o.1),
            offers_available: r.offers,
            memberships: r.memberships,
            loyalty_offer: r.offer,
            lines: r.lines,
            calc: r.calc,
            doc_type: r.doc_type,
        })
    }

    pub fn bill_save(&self, input: &SaveBillInput) -> AppResult<SavedBill> {
        let me = self.require(Permission::Billing)?;
        // Approver PIN is checked first (with lockout), outside the DB lock.
        let approver = match &input.approver {
            None => None,
            Some(a) => {
                if a.secret.len() > 256 {
                    return Err(AppError::InvalidCredentials(None));
                }
                let mut st = self.st();
                let (_, role) = self.verify_user_secret(&mut st, a.user_id, &a.secret)?;
                Some((a.user_id, role))
            }
        };

        let conn = self.conn();
        let now = self.clock_check(&conn)?;
        let today_ymd = dates::ist_date(now);
        let today = today_ymd.iso();
        let r = resolve(self, &conn, &input.draft, &today)?;
        if r.calc.total_paise != input.expected_total_paise {
            return Err(AppError::validation(
                "The bill changed (a price or discount was updated). Please check the total and try again.",
            ));
        }
        if r.gst.as_ref().is_some_and(|g| g.pos_reason.is_some()) && me.role != Role::Owner {
            return Err(AppError::validation(
                "Only the owner can change the place of supply.",
            ));
        }

        // Discount limits.
        let my_cap = role_cap(me.role, &r.settings);
        let mut approved_by = None;
        if my_cap.is_some_and(|c| r.manual_discount_bp > c) {
            match approver {
                Some((uid, role))
                    if role != Role::Staff
                        && role_cap(role, &r.settings)
                            .is_none_or(|c| r.manual_discount_bp <= c) =>
                {
                    approved_by = Some(uid);
                }
                Some(_) => {
                    return Err(AppError::validation(
                        "That person can't approve a discount this large.",
                    ));
                }
                None => {
                    return Err(AppError::validation(
                        "This discount needs an owner or manager PIN.",
                    ));
                }
            }
        }

        // Payments must exactly cover the total, using enabled modes.
        if input.payments.len() > MAX_PAYMENTS {
            return Err(AppError::validation("Too many payment parts."));
        }
        let paid: i64 = input.payments.iter().map(|p| p.amount_paise).sum();
        for p in &input.payments {
            if p.amount_paise <= 0 || !r.settings.payment_modes.contains(&p.mode) {
                return Err(AppError::validation("Check the payment amounts and modes."));
            }
            if p.reference
                .as_ref()
                .is_some_and(|x| x.chars().count() > 40 || x.chars().any(crate::text::hidden))
            {
                return Err(AppError::validation("Payment reference is too long."));
            }
        }
        if paid != r.calc.total_paise || (r.calc.total_paise > 0 && input.payments.is_empty()) {
            return Err(AppError::validation(
                "Payments must add up exactly to the bill total.",
            ));
        }

        let biz = business(&conn)?;
        let fy = dates::fy_label(today_ymd, biz.fy_start_month as u32);
        let loyalty = loyalty_settings(self, &conn)?;

        let tx = conn.unchecked_transaction()?;
        let seq = next_seq(&tx, &biz.invoice_prefix, &fy)?;
        let number = format_number(&biz.invoice_prefix, &fy, seq)?;
        let c = &r.calc;
        let loyalty_paise = r.applied.as_ref().map_or(0, |a| a.amount_paise);
        tx.execute(
            "INSERT INTO invoices (number, series, fy, seq, doc_type, customer_id, user_id, approved_by, created_at, business_date,
                                   prices_include_tax, inter_state, subtotal_paise, discount_paise, taxable_paise, cgst_paise,
                                   sgst_paise, igst_paise, tax_paise, roundoff_paise, total_paise, loyalty_paise, prev_hash, hash)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?23, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, '', ?22)",
            params![
                number, biz.invoice_prefix, fy, seq, r.doc_type, input.draft.customer_id, me.user_id, approved_by, now, today,
                r.prices_include_tax as i64, c.subtotal_paise, c.discount_paise, c.taxable_paise, c.cgst_paise, c.sgst_paise,
                c.igst_paise, c.tax_paise, c.roundoff_paise, c.total_paise, loyalty_paise, format!("pending-{number}"),
                r.gst.as_ref().is_some_and(|g| g.pos_code != r.home_state) as i64
            ],
        )?;
        let id = tx.last_insert_rowid();
        let (pos, pos_reason, buyer) = match &r.gst {
            Some(g) => (g.pos_code.clone(), g.pos_reason.clone(), g.buyer.clone()),
            None => (r.home_state.clone(), None, None),
        };
        tx.execute(
            "INSERT INTO invoice_gst (invoice_id, registration_id, pos_code, pos_reason, buyer_gstin, buyer_name, buyer_address)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                id,
                r.registration_id,
                pos,
                pos_reason,
                buyer.as_ref().map(|b| &b.0),
                buyer.as_ref().map(|b| &b.1),
                buyer.as_ref().map(|b| b.2.as_str()).filter(|a| !a.is_empty()),
            ],
        )?;
        if let (Some(cid), Some((g, n, a))) = (input.draft.customer_id, &buyer) {
            // Filled in for this customer's next GST bill.
            tx.execute(
                "UPDATE customers SET gstin = ?2, gst_name = ?3, gst_address = ?4, updated_at = ?5 WHERE id = ?1",
                params![cid, g, n, Some(a.as_str()).filter(|a| !a.is_empty()), now],
            )?;
        }
        if let Some(reason) = &pos_reason {
            audit::append(
                &tx,
                Some(me.user_id),
                "bill.place_of_supply_changed",
                "invoice",
                &id.to_string(),
                json!({"pos": pos, "home_state": r.home_state, "reason": reason}),
            )?;
        }
        for (i, (l, lr)) in r.lines.iter().zip(&c.lines).enumerate() {
            tx.execute(
                "INSERT INTO invoice_lines (invoice_id, line_no, item_id, name_snapshot, variant_snapshot, hsn_sac_snapshot,
                        unit_price_paise, qty, gross_paise, discount_paise, taxable_paise, gst_rate_bp, cgst_paise, sgst_paise,
                        igst_paise, staff_id)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)",
                params![
                    id, i as i64 + 1, l.item_id, l.name, l.variant, r.hsn[i], l.unit_price_paise, l.qty, lr.gross_paise,
                    lr.discount_paise, lr.taxable_paise, l.gst_rate_bp, lr.cgst_paise, lr.sgst_paise, lr.igst_paise, r.staff[i]
                ],
            )?;
        }
        for p in &input.payments {
            tx.execute(
                "INSERT INTO payments (invoice_id, mode, amount_paise, reference) VALUES (?1, ?2, ?3, ?4)",
                params![id, p.mode.as_str(), p.amount_paise, p.reference.as_deref().map(str::trim).filter(|s| !s.is_empty())],
            )?;
        }
        // Seal: hash covers the stored header, lines and payments. Done via
        // a delete-free path: the row was inserted with a placeholder hash
        // that the immutability trigger lets us set exactly once here.
        let prev = {
            let p: Option<String> = tx
                .query_row(
                    "SELECT hash FROM invoices WHERE id < ?1 ORDER BY id DESC LIMIT 1",
                    [id],
                    |r| r.get(0),
                )
                .optional()?;
            p.unwrap_or_else(|| audit::GENESIS.to_string())
        };
        let hash = hash_stored_invoice(&tx, id, &prev)?;
        tx.execute(
            "UPDATE invoices SET prev_hash = ?1, hash = ?2 WHERE id = ?3 AND hash = ?4",
            params![prev, hash, id, format!("pending-{number}")],
        )?;

        crate::modules::save_extras(&tx, id, &r.extras)?;
        let module_lines: Vec<(i64, Option<String>, i64, Option<i64>)> = input
            .draft
            .lines
            .iter()
            .map(|l| (l.item_id, l.variant.clone(), l.qty, l.use_membership))
            .collect();
        crate::modules::on_bill_saved(
            &tx,
            id,
            input.draft.customer_id,
            &module_lines,
            me.user_id,
            today_ymd,
            now,
        )?;
        if let Some((offer_id, amount)) = r.applied_offer {
            // Single use: only an open offer can be claimed, even in a race.
            let claimed = tx.execute(
                "UPDATE offers SET redeemed_invoice_id = ?2, redeemed_paise = ?3, redeemed_at = ?4
                 WHERE id = ?1 AND redeemed_invoice_id IS NULL AND voided_at IS NULL",
                params![offer_id, id, amount, now],
            )?;
            if claimed != 1 {
                return Err(AppError::validation("This offer has already been used."));
            }
        }
        if let Some(cid) = input.draft.customer_id {
            refresh_visit(&tx, cid, &today, loyalty.min_visit_paise)?;
            if let Some(a) = &r.applied {
                // The unique index makes a second redemption of the same
                // milestone impossible, even in a race.
                let ins = tx.execute(
                    "INSERT INTO loyalty_redemptions (customer_id, milestone, invoice_id, amount_paise, user_id, created_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    params![cid, a.visit, id, a.amount_paise, me.user_id, now],
                );
                if let Err(rusqlite::Error::SqliteFailure(e, _)) = &ins
                    && e.code == rusqlite::ErrorCode::ConstraintViolation
                {
                    return Err(AppError::validation(
                        "This loyalty reward has already been used.",
                    ));
                }
                ins?;
            }
        }
        audit::append(
            &tx,
            Some(me.user_id),
            "bill.saved",
            "invoice",
            &id.to_string(),
            json!({"total_paise": c.total_paise, "discount_bp": c.discount_bp, "loyalty_paise": loyalty_paise, "approved_by": approved_by}),
        )?;
        if let Some(a) = approved_by {
            audit::append(
                &tx,
                Some(a),
                "bill.discount_override",
                "invoice",
                &id.to_string(),
                json!({"discount_bp": r.manual_discount_bp, "for_user": me.user_id}),
            )?;
        }
        tx.commit()?;
        Ok(SavedBill {
            id,
            number,
            total_paise: c.total_paise,
        })
    }

    pub fn bills_for_day(&self, date: Option<&str>) -> AppResult<Vec<BillListItem>> {
        let me = self.require(Permission::Billing)?;
        let today = self.today().iso();
        let date = match date {
            Some(d) if Ymd::parse(d).is_some() => d.to_string(),
            Some(_) => return Err(AppError::validation("Invalid date.")),
            None => today.clone(),
        };
        // Staff see only today's bills (for reprints).
        if date != today && !crate::roles::role_allows(me.role, Permission::ViewReports) {
            return Err(AppError::Forbidden);
        }
        let conn = self.conn();
        let mut st = conn.prepare(
            "SELECT i.id, i.number, i.doc_type, i.created_at, c.name, i.total_paise, i.status, u.name
             FROM invoices i LEFT JOIN customers c ON c.id = i.customer_id JOIN users u ON u.id = i.user_id
             WHERE i.business_date = ?1 ORDER BY i.id DESC",
        )?;
        let rows = st.query_map([&date], |r| {
            let at: i64 = r.get(3)?;
            Ok(BillListItem {
                id: r.get(0)?,
                number: r.get(1)?,
                doc_type: r.get(2)?,
                created_at: at,
                time: dates::ist_time(at),
                customer_name: r.get(4)?,
                total_paise: r.get(5)?,
                status: r.get(6)?,
                user_name: r.get(7)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn bill_detail(&self, id: i64) -> AppResult<BillDetail> {
        let me = self.require(Permission::Billing)?;
        let conn = self.conn();
        let d = load_detail(&conn, id)?.ok_or_else(|| AppError::validation("Bill not found."))?;
        if d.date != self.today().iso()
            && !crate::roles::role_allows(me.role, Permission::ViewReports)
        {
            return Err(AppError::Forbidden);
        }
        Ok(d)
    }

    /// Cancel a saved bill by issuing a credit note (owner/manager, with a
    /// reason). The original is never edited or deleted.
    pub fn bill_cancel(
        &self,
        id: i64,
        reason: &str,
        refund_mode: PaymentMode,
    ) -> AppResult<SavedBill> {
        let me = self.require(Permission::CancelInvoice)?;
        let reason = reason.split_whitespace().collect::<Vec<_>>().join(" ");
        if !(3..=200).contains(&reason.chars().count()) || reason.chars().any(crate::text::hidden) {
            return Err(AppError::validation(
                "Write a short reason (3 to 200 characters).",
            ));
        }
        let conn = self.conn();
        let now = self.clock_check(&conn)?;
        let today_ymd = dates::ist_date(now);
        let today = today_ymd.iso();
        let orig: Option<(String, String, Option<i64>, String)> = conn
            .query_row(
                "SELECT doc_type, status, customer_id, business_date FROM invoices WHERE id = ?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?;
        let Some((doc_type, status, customer_id, orig_date)) = orig else {
            return Err(AppError::validation("Bill not found."));
        };
        if doc_type == "credit_note" {
            return Err(AppError::validation("A credit note can't be cancelled."));
        }
        if status != "final" {
            return Err(AppError::validation("This bill is already cancelled."));
        }
        let biz = business(&conn)?;
        let fy = dates::fy_label(today_ymd, biz.fy_start_month as u32);
        let loyalty = loyalty_settings(self, &conn)?;

        let tx = conn.unchecked_transaction()?;
        let seq = next_seq(&tx, "CN", &fy)?;
        let number = format_number("CN", &fy, seq)?;
        tx.execute(
            "INSERT INTO invoices (number, series, fy, seq, doc_type, customer_id, user_id, created_at, business_date,
                                   prices_include_tax, inter_state, subtotal_paise, discount_paise, taxable_paise, cgst_paise,
                                   sgst_paise, igst_paise, tax_paise, roundoff_paise, total_paise, loyalty_paise,
                                   cancels_invoice_id, cancel_reason, prev_hash, hash)
             SELECT ?1, 'CN', ?2, ?3, 'credit_note', customer_id, ?4, ?5, ?6, prices_include_tax, inter_state, subtotal_paise,
                    discount_paise, taxable_paise, cgst_paise, sgst_paise, igst_paise, tax_paise, roundoff_paise, total_paise,
                    loyalty_paise, id, ?7, '', ?8
             FROM invoices WHERE id = ?9",
            params![number, fy, seq, me.user_id, now, today, reason, format!("pending-{number}"), id],
        )?;
        let cn = tx.last_insert_rowid();
        // The credit note keeps the original's registration, place of
        // supply and buyer, so the tax is reversed exactly.
        let orig_reg = crate::tax::registration_of_invoice(&tx, id)?;
        let orig_gst: Option<GstRow> = tx
            .query_row(
                "SELECT pos_code, pos_reason, buyer_gstin, buyer_name, buyer_address FROM invoice_gst WHERE invoice_id = ?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .optional()?;
        let (pos, pr, bg, bn, ba) =
            orig_gst.unwrap_or_else(|| (biz.state_code.clone(), None, None, None, None));
        tx.execute(
            "INSERT INTO invoice_gst (invoice_id, registration_id, pos_code, pos_reason, buyer_gstin, buyer_name, buyer_address)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![cn, orig_reg.id, pos, pr, bg, bn, ba],
        )?;
        tx.execute(
            "INSERT INTO invoice_lines (invoice_id, line_no, item_id, name_snapshot, variant_snapshot, hsn_sac_snapshot,
                    unit_price_paise, qty, gross_paise, discount_paise, taxable_paise, gst_rate_bp, cgst_paise, sgst_paise,
                    igst_paise, staff_id)
             SELECT ?1, line_no, item_id, name_snapshot, variant_snapshot, hsn_sac_snapshot, unit_price_paise, qty, gross_paise,
                    discount_paise, taxable_paise, gst_rate_bp, cgst_paise, sgst_paise, igst_paise, staff_id
             FROM invoice_lines WHERE invoice_id = ?2",
            params![cn, id],
        )?;
        let total: i64 = tx.query_row(
            "SELECT total_paise FROM invoices WHERE id = ?1",
            [id],
            |r| r.get(0),
        )?;
        if total > 0 {
            tx.execute(
                "INSERT INTO payments (invoice_id, mode, amount_paise) VALUES (?1, ?2, ?3)",
                params![cn, refund_mode.as_str(), total],
            )?;
        }
        let prev: String = tx.query_row(
            "SELECT hash FROM invoices WHERE id < ?1 ORDER BY id DESC LIMIT 1",
            [cn],
            |r| r.get(0),
        )?;
        let hash = hash_stored_invoice(&tx, cn, &prev)?;
        tx.execute(
            "UPDATE invoices SET prev_hash = ?1, hash = ?2 WHERE id = ?3 AND hash = ?4",
            params![prev, hash, cn, format!("pending-{number}")],
        )?;
        tx.execute(
            "UPDATE invoices SET status = 'cancelled' WHERE id = ?1",
            [id],
        )?;
        let mut reopened = tx.execute(
            "UPDATE loyalty_redemptions SET voided = 1 WHERE invoice_id = ?1 AND voided = 0",
            [id],
        )?;
        // An offer used on a cancelled bill can be used again (while valid).
        reopened += tx.execute(
            "UPDATE offers SET redeemed_invoice_id = NULL, redeemed_paise = NULL, redeemed_at = NULL
             WHERE redeemed_invoice_id = ?1",
            [id],
        )?;
        crate::modules::on_bill_cancelled(&tx, id, cn, me.user_id, now)?;
        if let Some(cid) = customer_id {
            refresh_visit(&tx, cid, &orig_date, loyalty.min_visit_paise)?;
        }
        audit::append(
            &tx,
            Some(me.user_id),
            "bill.cancelled",
            "invoice",
            &id.to_string(),
            json!({"credit_note_id": cn, "refund_mode": refund_mode.as_str()}),
        )?;
        if reopened > 0 {
            audit::append(
                &tx,
                Some(me.user_id),
                "loyalty.reopened",
                "invoice",
                &id.to_string(),
                json!({}),
            )?;
        }
        tx.commit()?;
        Ok(SavedBill {
            id: cn,
            number,
            total_paise: total,
        })
    }

    // ---------------------------------------------------------------- held bills

    pub fn bill_park(&self, label: &str, draft: serde_json::Value) -> AppResult<i64> {
        let me = self.require(Permission::Billing)?;
        let label: String = label
            .trim()
            .chars()
            .filter(|c| !crate::text::hidden(*c))
            .take(40)
            .collect();
        let json = draft.to_string();
        if json.len() > 200_000 {
            return Err(AppError::validation("That bill is too large to hold."));
        }
        let conn = self.conn();
        conn.execute(
            "INSERT INTO parked_bills (label, json, user_id, created_at) VALUES (?1, ?2, ?3, ?4)",
            params![label, json, me.user_id, now_unix()],
        )?;
        Ok(conn.last_insert_rowid())
    }

    pub fn parked_list(&self) -> AppResult<Vec<ParkedBill>> {
        self.require(Permission::Billing)?;
        let conn = self.conn();
        let mut st =
            conn.prepare("SELECT id, label, created_at, json FROM parked_bills ORDER BY id")?;
        let rows = st.query_map([], |r| {
            let j: String = r.get(3)?;
            Ok(ParkedBill {
                id: r.get(0)?,
                label: r.get(1)?,
                created_at: r.get(2)?,
                draft: serde_json::from_str(&j).unwrap_or_default(),
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Take a held bill back to the counter (removes it from the held list).
    pub fn parked_take(&self, id: i64) -> AppResult<serde_json::Value> {
        self.require(Permission::Billing)?;
        let conn = self.conn();
        let j: Option<String> = conn
            .query_row("SELECT json FROM parked_bills WHERE id = ?1", [id], |r| {
                r.get(0)
            })
            .optional()?;
        let j = j.ok_or_else(|| AppError::validation("That held bill is gone."))?;
        conn.execute("DELETE FROM parked_bills WHERE id = ?1", [id])?;
        Ok(serde_json::from_str(&j).unwrap_or_default())
    }

    // ---------------------------------------------------------------- day end

    pub fn day_report(&self, date: &str) -> AppResult<DayReport> {
        self.require(Permission::ViewReports)?;
        let d = Ymd::parse(date).ok_or_else(|| AppError::validation("Invalid date."))?;
        let conn = self.conn();
        day_report(&conn, d)
    }

    pub fn day_close(
        &self,
        date: &str,
        opening_paise: i64,
        counted_paise: i64,
        note: &str,
    ) -> AppResult<DayReport> {
        let me = self.require(Permission::ViewReports)?;
        let d = Ymd::parse(date).ok_or_else(|| AppError::validation("Invalid date."))?;
        if d > self.today() {
            return Err(AppError::validation(
                "You can't close a day that hasn't happened yet.",
            ));
        }
        if !(0..=100_000_000).contains(&opening_paise)
            || !(0..=100_000_000).contains(&counted_paise)
        {
            return Err(AppError::validation(
                "Enter cash amounts between ₹0 and ₹10,00,000.",
            ));
        }
        let note: String = note
            .trim()
            .chars()
            .filter(|c| !crate::text::hidden(*c))
            .take(300)
            .collect();
        let conn = self.conn();
        let rep = day_report(&conn, d)?;
        if rep.closing.is_some() {
            return Err(AppError::validation("This day is already closed."));
        }
        let expected = opening_paise + rep.cash_in_paise - rep.cash_refunds_paise;
        let tx = conn.unchecked_transaction()?;
        tx.execute(
            "INSERT INTO day_closings (business_date, opening_paise, expected_paise, counted_paise, difference_paise, note, user_id, closed_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![d.iso(), opening_paise, expected, counted_paise, counted_paise - expected, note, me.user_id, now_unix()],
        )?;
        audit::append(
            &tx,
            Some(me.user_id),
            "day.closed",
            "day",
            &d.iso(),
            json!({"difference_paise": counted_paise - expected}),
        )?;
        tx.commit()?;
        day_report(&conn, d)
    }

    // ---------------------------------------------------------------- settings

    pub fn billing_settings_get(&self) -> AppResult<BillingSettings> {
        self.require(Permission::Billing)?;
        billing_settings(&self.conn())
    }

    pub fn billing_settings_update(&self, s: BillingSettings) -> AppResult<BillingSettings> {
        let me = self.require(Permission::ManageSecurity)?;
        let v = crate::setup::validate_billing(&s).map_err(AppError::Fields)?;
        let conn = self.conn();
        let tx = conn.unchecked_transaction()?;
        db::set_setting(
            &tx,
            "billing",
            &serde_json::to_string(&v).expect("serialise"),
        )?;
        audit::append(
            &tx,
            Some(me.user_id),
            "settings.billing",
            "settings",
            "",
            json!({"staff_cap_bp": v.staff_discount_cap_bp, "manager_cap_bp": v.manager_discount_cap_bp, "incl": v.prices_include_tax, "walkin": v.allow_walkin}),
        )?;
        tx.commit()?;
        Ok(v)
    }

    pub fn loyalty_settings_get(&self) -> AppResult<LoyaltySettings> {
        self.require(Permission::Billing)?;
        loyalty_settings(self, &self.conn())
    }

    pub fn loyalty_settings_update(&self, s: LoyaltySettings) -> AppResult<LoyaltySettings> {
        let me = self.require(Permission::ManageSecurity)?;
        s.validate().map_err(AppError::Validation)?;
        let conn = self.conn();
        let tx = conn.unchecked_transaction()?;
        db::set_setting(
            &tx,
            "loyalty",
            &serde_json::to_string(&s).expect("serialise"),
        )?;
        audit::append(
            &tx,
            Some(me.user_id),
            "settings.loyalty",
            "settings",
            "",
            json!({"milestones": s.milestones.len()}),
        )?;
        tx.commit()?;
        Ok(s)
    }

    /// Most-used items in the last 30 days (for quick tiles).
    pub fn top_items(&self, limit: i64) -> AppResult<Vec<i64>> {
        self.require(Permission::Billing)?;
        let conn = self.conn();
        let since = now_unix() - 30 * 86_400;
        let mut st = conn.prepare(
            "SELECT l.item_id FROM invoice_lines l JOIN invoices i ON i.id = l.invoice_id JOIN items it ON it.id = l.item_id
             WHERE i.created_at >= ?1 AND i.doc_type <> 'credit_note' AND it.active = 1
             GROUP BY l.item_id ORDER BY SUM(l.qty) DESC LIMIT ?2",
        )?;
        let ids: Vec<i64> = st
            .query_map(params![since, limit.clamp(1, 24)], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        Ok(ids)
    }

    pub fn verify_invoices(&self) -> AppResult<ChainReport> {
        self.require(Permission::ViewAuditLog)?;
        verify_invoice_chain(&self.conn())
    }

    /// Users who can be picked as "served by" on a bill line.
    pub fn staff_for_billing(&self) -> AppResult<Vec<(i64, String)>> {
        self.require(Permission::Billing)?;
        let conn = self.conn();
        let mut st = conn.prepare("SELECT id, name FROM users WHERE active = 1 ORDER BY name")?;
        Ok(st
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_, _>>()?)
    }
}

pub(crate) fn load_detail(conn: &Connection, id: i64) -> AppResult<Option<BillDetail>> {
    let head = conn
        .query_row(
            "SELECT i.number, i.doc_type, i.status, i.created_at, i.business_date, c.name, c.phone_e164, u.name,
                    i.subtotal_paise, i.discount_paise, i.loyalty_paise, i.taxable_paise, i.cgst_paise, i.sgst_paise,
                    i.igst_paise, i.roundoff_paise, i.total_paise, i.prices_include_tax,
                    (SELECT number FROM invoices o WHERE o.id = i.cancels_invoice_id),
                    (SELECT number FROM invoices cn WHERE cn.cancels_invoice_id = i.id),
                    i.cancel_reason,
                    (SELECT label || ' (' || code || ')' FROM offers WHERE redeemed_invoice_id = i.id),
                    COALESCE((SELECT redeemed_paise FROM offers WHERE redeemed_invoice_id = i.id), 0),
                    (SELECT business_date FROM invoices o WHERE o.id = i.cancels_invoice_id), i.inter_state
             FROM invoices i LEFT JOIN customers c ON c.id = i.customer_id JOIN users u ON u.id = i.user_id
             WHERE i.id = ?1",
            [id],
            |r| {
                let at: i64 = r.get(3)?;
                Ok(BillDetail {
                    id,
                    number: r.get(0)?,
                    doc_type: r.get(1)?,
                    status: r.get(2)?,
                    created_at: at,
                    date: r.get(4)?,
                    time: dates::ist_time(at),
                    customer_name: r.get(5)?,
                    customer_phone: r.get(6)?,
                    user_name: r.get(7)?,
                    lines: vec![],
                    payments: vec![],
                    subtotal_paise: r.get(8)?,
                    discount_paise: r.get(9)?,
                    loyalty_paise: r.get(10)?,
                    taxable_paise: r.get(11)?,
                    cgst_paise: r.get(12)?,
                    sgst_paise: r.get(13)?,
                    igst_paise: r.get(14)?,
                    roundoff_paise: r.get(15)?,
                    total_paise: r.get(16)?,
                    prices_include_tax: r.get::<_, i64>(17)? == 1,
                    cancels_number: r.get(18)?,
                    cancelled_by_number: r.get(19)?,
                    cancel_reason: r.get(20)?,
                    offer_label: r.get(21)?,
                    offer_paise: r.get(22)?,
                    extras: Default::default(),
                    cancels_date: r.get(23)?,
                    inter_state: r.get::<_, i64>(24)? == 1,
                    gst: None,
                })
            },
        )
        .optional()?;
    let Some(mut d) = head else { return Ok(None) };
    d.extras = crate::modules::load_extras(conn, id)?;
    d.gst = conn
        .query_row(
            "SELECT pos_code, pos_reason, buyer_gstin, buyer_name, buyer_address FROM invoice_gst WHERE invoice_id = ?1",
            [id],
            |r| {
                let pos: String = r.get(0)?;
                Ok(BillGstOut {
                    pos_name: crate::gst::state(&pos).map_or(String::new(), |s| s.name.to_string()),
                    pos_code: pos,
                    pos_reason: r.get(1)?,
                    buyer_gstin: r.get(2)?,
                    buyer_name: r.get(3)?,
                    buyer_address: r.get(4)?,
                })
            },
        )
        .optional()?;
    let mut st = conn.prepare(
        "SELECT l.name_snapshot, l.variant_snapshot, l.hsn_sac_snapshot, l.unit_price_paise, l.qty, l.gross_paise, l.discount_paise,
                l.taxable_paise, l.gst_rate_bp, l.cgst_paise, l.sgst_paise, l.igst_paise, u.name
         FROM invoice_lines l LEFT JOIN users u ON u.id = l.staff_id WHERE l.invoice_id = ?1 ORDER BY l.line_no",
    )?;
    d.lines = st
        .query_map([id], |r| {
            Ok(BillLineOut {
                name: r.get(0)?,
                variant: r.get(1)?,
                hsn_sac: r.get(2)?,
                unit_price_paise: r.get(3)?,
                qty: r.get(4)?,
                gross_paise: r.get(5)?,
                discount_paise: r.get(6)?,
                taxable_paise: r.get(7)?,
                gst_rate_bp: r.get(8)?,
                cgst_paise: r.get(9)?,
                sgst_paise: r.get(10)?,
                igst_paise: r.get(11)?,
                staff_name: r.get(12)?,
            })
        })?
        .collect::<Result<_, _>>()?;
    let mut st =
        conn.prepare("SELECT mode, amount_paise FROM payments WHERE invoice_id = ?1 ORDER BY id")?;
    d.payments = st
        .query_map([id], |r| {
            Ok(PaymentOut {
                mode: r.get(0)?,
                amount_paise: r.get(1)?,
            })
        })?
        .collect::<Result<_, _>>()?;
    Ok(Some(d))
}

fn day_report(conn: &Connection, d: Ymd) -> AppResult<DayReport> {
    let date = d.iso();
    let mut r = DayReport {
        date: date.clone(),
        ..Default::default()
    };
    let q = |sql: &str| -> AppResult<i64> { Ok(conn.query_row(sql, [&date], |x| x.get(0))?) };
    r.bills =
        q("SELECT COUNT(*) FROM invoices WHERE business_date = ?1 AND doc_type <> 'credit_note'")?;
    r.bills_without_customer = q(
        "SELECT COUNT(*) FROM invoices WHERE business_date = ?1 AND doc_type <> 'credit_note' AND customer_id IS NULL",
    )?;
    r.sales_paise = q(
        "SELECT COALESCE(SUM(total_paise),0) FROM invoices WHERE business_date = ?1 AND doc_type <> 'credit_note'",
    )?;
    r.credit_notes =
        q("SELECT COUNT(*) FROM invoices WHERE business_date = ?1 AND doc_type = 'credit_note'")?;
    r.refunds_paise = q(
        "SELECT COALESCE(SUM(total_paise),0) FROM invoices WHERE business_date = ?1 AND doc_type = 'credit_note'",
    )?;
    r.net_sales_paise = r.sales_paise - r.refunds_paise;
    r.discount_paise = q(
        "SELECT COALESCE(SUM(discount_paise),0) FROM invoices WHERE business_date = ?1 AND doc_type <> 'credit_note'",
    )?;
    r.loyalty_paise = q(
        "SELECT COALESCE(SUM(loyalty_paise),0) FROM invoices WHERE business_date = ?1 AND doc_type <> 'credit_note'",
    )?;
    r.loyalty_rewards = q(
        "SELECT COUNT(*) FROM invoices WHERE business_date = ?1 AND doc_type <> 'credit_note' AND loyalty_paise > 0",
    )?;
    r.overrides =
        q("SELECT COUNT(*) FROM invoices WHERE business_date = ?1 AND approved_by IS NOT NULL")?;
    r.tax_paise = q(
        "SELECT COALESCE(SUM(CASE WHEN doc_type = 'credit_note' THEN -tax_paise ELSE tax_paise END),0) FROM invoices WHERE business_date = ?1",
    )?;
    r.cash_in_paise = q(
        "SELECT COALESCE(SUM(p.amount_paise),0) FROM payments p JOIN invoices i ON i.id = p.invoice_id WHERE i.business_date = ?1 AND i.doc_type <> 'credit_note' AND p.mode = 'cash'",
    )?;
    r.cash_refunds_paise = q(
        "SELECT COALESCE(SUM(p.amount_paise),0) FROM payments p JOIN invoices i ON i.id = p.invoice_id WHERE i.business_date = ?1 AND i.doc_type = 'credit_note' AND p.mode = 'cash'",
    )?;
    let mut st = conn.prepare(
        "SELECT p.mode, SUM(CASE WHEN i.doc_type = 'credit_note' THEN -p.amount_paise ELSE p.amount_paise END)
         FROM payments p JOIN invoices i ON i.id = p.invoice_id WHERE i.business_date = ?1 GROUP BY p.mode ORDER BY p.mode",
    )?;
    r.by_mode = st
        .query_map([&date], |x| {
            Ok(PaymentOut {
                mode: x.get(0)?,
                amount_paise: x.get(1)?,
            })
        })?
        .collect::<Result<_, _>>()?;
    let end_of_day = dates::ist_midnight(dates::from_days(dates::to_days(d) + 1));
    let mut st = conn.prepare(
        "SELECT id, label, created_at FROM parked_bills WHERE created_at < ?1 ORDER BY id",
    )?;
    r.stale_parked = st
        .query_map([end_of_day], |x| {
            Ok(ParkedSummary {
                id: x.get(0)?,
                label: x.get(1)?,
                created_at: x.get(2)?,
            })
        })?
        .collect::<Result<_, _>>()?;
    let mut st = conn.prepare(
        "SELECT u.name, COUNT(*), SUM(lr.amount_paise) FROM loyalty_redemptions lr
         JOIN invoices i ON i.id = lr.invoice_id JOIN users u ON u.id = lr.user_id
         WHERE i.business_date = ?1 AND lr.voided = 0 GROUP BY u.id ORDER BY COUNT(*) DESC",
    )?;
    r.loyalty_by_staff = st
        .query_map([&date], |x| {
            Ok(StaffCount {
                name: x.get(0)?,
                count: x.get(1)?,
                amount_paise: x.get(2)?,
            })
        })?
        .collect::<Result<_, _>>()?;
    r.numbering_gaps = numbering_gaps(conn)?;
    r.invoices_ok = verify_invoice_chain(conn)?.ok;
    r.closing = conn
        .query_row(
            "SELECT c.opening_paise, c.expected_paise, c.counted_paise, c.difference_paise, c.note, u.name, c.closed_at
             FROM day_closings c JOIN users u ON u.id = c.user_id WHERE c.business_date = ?1",
            [&date],
            |x| {
                Ok(Closing {
                    opening_paise: x.get(0)?,
                    expected_paise: x.get(1)?,
                    counted_paise: x.get(2)?,
                    difference_paise: x.get(3)?,
                    note: x.get(4)?,
                    closed_by: x.get(5)?,
                    closed_at: x.get(6)?,
                })
            },
        )
        .optional()?;
    Ok(r)
}
