//! Bill maths. Integer paise only; tax rates in basis points.
//!
//! Rounding rules (documented in DECISIONS.md, D39):
//! - Percentages are applied per line and rounded half up to the paisa.
//! - A bill-level discount (loyalty reward) is shared across lines in
//!   proportion to their value (largest-remainder), so tax is charged on the
//!   discounted amount.
//! - Prices may include GST (default) or exclude it.
//!   - Inclusive: taxable = round(amount × 100 / (100 + rate)); tax = amount − taxable.
//!   - Exclusive: taxable = amount; CGST and SGST are each round(taxable × rate/2).
//! - Intra-state: CGST + SGST (equal halves; an odd paisa goes to CGST when
//!   prices include tax). Inter-state: IGST.
//! - Unregistered / composition businesses charge no GST (Bill of Supply).
//! - The bill total may be rounded to the nearest rupee with a round-off line.
//!
//! Invariant (property-tested): Σ line(taxable + tax) + round-off = total.

use serde::{Deserialize, Serialize};

pub const MAX_LINES: usize = 200;
pub const MAX_QTY: i64 = 999;

/// Divide non-negative `n` by positive `d`, rounding half up.
pub fn div_round(n: i128, d: i128) -> i128 {
    debug_assert!(n >= 0 && d > 0);
    (n + d / 2) / d
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(tag = "kind", content = "value", rename_all = "lowercase")]
pub enum Discount {
    #[default]
    None,
    /// Basis points of the line amount (1000 = 10%).
    Percent(i64),
    /// Fixed paise off the line.
    Flat(i64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaxMode {
    /// GST registered (regular): charge GST.
    Gst { inter_state: bool },
    /// Not registered / composition: Bill of Supply, no GST charged.
    NoTax,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CalcLine {
    pub unit_price_paise: i64,
    pub qty: i64,
    pub gst_rate_bp: i64,
    pub discount: Discount,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LineResult {
    pub gross_paise: i64,
    /// Line discount plus this line's share of the bill-level discount.
    pub discount_paise: i64,
    pub line_discount_paise: i64,
    pub taxable_paise: i64,
    pub cgst_paise: i64,
    pub sgst_paise: i64,
    pub igst_paise: i64,
    pub total_paise: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BillResult {
    pub lines: Vec<LineResult>,
    pub subtotal_paise: i64,
    pub line_discount_paise: i64,
    pub bill_discount_paise: i64,
    pub discount_paise: i64,
    pub taxable_paise: i64,
    pub cgst_paise: i64,
    pub sgst_paise: i64,
    pub igst_paise: i64,
    pub tax_paise: i64,
    pub roundoff_paise: i64,
    pub total_paise: i64,
    /// Total discount as basis points of the subtotal (for role caps).
    pub discount_bp: i64,
}

#[derive(Debug, Clone)]
pub struct CalcInput {
    pub lines: Vec<CalcLine>,
    /// Bill-level discount in paise (e.g. a loyalty reward), already capped.
    pub bill_discount_paise: i64,
    pub prices_include_tax: bool,
    pub tax_mode: TaxMode,
    pub round_to_rupee: bool,
}

fn line_discount(gross: i64, d: Discount) -> Result<i64, String> {
    match d {
        Discount::None => Ok(0),
        Discount::Percent(bp) if (0..=10_000).contains(&bp) => {
            Ok(div_round(gross as i128 * bp as i128, 10_000) as i64)
        }
        Discount::Flat(p) if p >= 0 && p <= gross => Ok(p),
        Discount::Percent(_) => Err("A discount must be between 0% and 100%.".into()),
        Discount::Flat(_) => Err("A discount can't be more than the item's price.".into()),
    }
}

/// Share `amount` across `weights` in proportion (largest remainder).
/// Never gives a line more than its weight.
fn allocate(amount: i64, weights: &[i64]) -> Vec<i64> {
    let total: i128 = weights.iter().map(|&w| w as i128).sum();
    if amount == 0 || total == 0 {
        return vec![0; weights.len()];
    }
    let mut shares: Vec<i64> = Vec::with_capacity(weights.len());
    let mut rems: Vec<(i128, usize)> = Vec::with_capacity(weights.len());
    for (i, &w) in weights.iter().enumerate() {
        let num = amount as i128 * w as i128;
        shares.push((num / total) as i64);
        rems.push((num % total, i));
    }
    let mut left = amount - shares.iter().sum::<i64>();
    rems.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    for (_, i) in rems {
        if left == 0 {
            break;
        }
        if shares[i] < weights[i] {
            shares[i] += 1;
            left -= 1;
        }
    }
    shares
}

pub fn compute(input: &CalcInput) -> Result<BillResult, String> {
    if input.lines.is_empty() {
        return Err("Add at least one item.".into());
    }
    if input.lines.len() > MAX_LINES {
        return Err(format!("A bill can have at most {MAX_LINES} lines."));
    }
    let mut gross = Vec::with_capacity(input.lines.len());
    let mut ldisc = Vec::with_capacity(input.lines.len());
    for l in &input.lines {
        if !(1..=MAX_QTY).contains(&l.qty) {
            return Err(format!("Quantity must be 1 to {MAX_QTY}."));
        }
        if l.unit_price_paise < 0 || !(0..=4000).contains(&l.gst_rate_bp) {
            return Err("Invalid item price or tax rate.".into());
        }
        let g = l
            .unit_price_paise
            .checked_mul(l.qty)
            .ok_or("Amount too large.")?;
        ldisc.push(line_discount(g, l.discount)?);
        gross.push(g);
    }
    let net_before_bill: Vec<i64> = gross.iter().zip(&ldisc).map(|(g, d)| g - d).collect();
    let net_sum: i64 = net_before_bill.iter().sum();
    if input.bill_discount_paise < 0 || input.bill_discount_paise > net_sum {
        return Err("The bill discount can't be more than the bill.".into());
    }
    let shares = allocate(input.bill_discount_paise, &net_before_bill);

    let mut lines = Vec::with_capacity(input.lines.len());
    for (i, l) in input.lines.iter().enumerate() {
        let amount = net_before_bill[i] - shares[i];
        let rate = l.gst_rate_bp as i128;
        let (taxable, cgst, sgst, igst) = match input.tax_mode {
            TaxMode::NoTax => (amount, 0, 0, 0),
            TaxMode::Gst { inter_state } => {
                if input.prices_include_tax {
                    let taxable = div_round(amount as i128 * 10_000, 10_000 + rate) as i64;
                    let tax = amount - taxable;
                    if inter_state {
                        (taxable, 0, 0, tax)
                    } else {
                        let c = (tax + 1) / 2;
                        (taxable, c, tax - c, 0)
                    }
                } else if inter_state {
                    (
                        amount,
                        0,
                        0,
                        div_round(amount as i128 * rate, 10_000) as i64,
                    )
                } else {
                    let half = div_round(amount as i128 * rate, 20_000) as i64;
                    (amount, half, half, 0)
                }
            }
        };
        lines.push(LineResult {
            gross_paise: gross[i],
            discount_paise: ldisc[i] + shares[i],
            line_discount_paise: ldisc[i],
            taxable_paise: taxable,
            cgst_paise: cgst,
            sgst_paise: sgst,
            igst_paise: igst,
            total_paise: taxable + cgst + sgst + igst,
        });
    }
    let sum = |f: fn(&LineResult) -> i64| lines.iter().map(f).sum::<i64>();
    let subtotal = sum(|l| l.gross_paise);
    let line_discount_paise = sum(|l| l.line_discount_paise);
    let discount = sum(|l| l.discount_paise);
    let taxable = sum(|l| l.taxable_paise);
    let (cgst, sgst, igst) = (
        sum(|l| l.cgst_paise),
        sum(|l| l.sgst_paise),
        sum(|l| l.igst_paise),
    );
    let tax = cgst + sgst + igst;
    let before = taxable + tax;
    let roundoff = if input.round_to_rupee {
        div_round(before as i128, 100) as i64 * 100 - before
    } else {
        0
    };
    let discount_bp = if subtotal == 0 {
        0
    } else {
        div_round(discount as i128 * 10_000, subtotal as i128) as i64
    };
    Ok(BillResult {
        lines,
        subtotal_paise: subtotal,
        line_discount_paise,
        bill_discount_paise: input.bill_discount_paise,
        discount_paise: discount,
        taxable_paise: taxable,
        cgst_paise: cgst,
        sgst_paise: sgst,
        igst_paise: igst,
        tax_paise: tax,
        roundoff_paise: roundoff,
        total_paise: before + roundoff,
        discount_bp,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn line(price: i64, qty: i64, rate: i64, d: Discount) -> CalcLine {
        CalcLine {
            unit_price_paise: price,
            qty,
            gst_rate_bp: rate,
            discount: d,
        }
    }
    fn input(lines: Vec<CalcLine>, incl: bool, mode: TaxMode, round: bool, bill: i64) -> CalcInput {
        CalcInput {
            lines,
            bill_discount_paise: bill,
            prices_include_tax: incl,
            tax_mode: mode,
            round_to_rupee: round,
        }
    }
    const INTRA: TaxMode = TaxMode::Gst { inter_state: false };

    #[test]
    fn exclusive_gst_example() {
        // ₹100 + 18% GST = ₹118 (CGST 9 + SGST 9).
        let r = compute(&input(
            vec![line(10_000, 1, 1800, Discount::None)],
            false,
            INTRA,
            true,
            0,
        ))
        .unwrap();
        assert_eq!(
            (r.taxable_paise, r.cgst_paise, r.sgst_paise, r.total_paise),
            (10_000, 900, 900, 11_800)
        );
    }

    #[test]
    fn inclusive_gst_example() {
        // ₹250 incl. 18%: taxable 211.86, tax 38.14, customer pays ₹250.
        let r = compute(&input(
            vec![line(25_000, 1, 1800, Discount::None)],
            true,
            INTRA,
            true,
            0,
        ))
        .unwrap();
        assert_eq!(r.taxable_paise, 21_186);
        assert_eq!(r.tax_paise, 3_814);
        assert_eq!((r.cgst_paise, r.sgst_paise), (1_907, 1_907));
        assert_eq!((r.roundoff_paise, r.total_paise), (0, 25_000));
    }

    #[test]
    fn bill_of_supply_has_no_tax_and_rounds() {
        let r = compute(&input(
            vec![line(4_050, 3, 500, Discount::Percent(1000))],
            false,
            TaxMode::NoTax,
            true,
            0,
        ))
        .unwrap();
        // 121.50 − 12.15 = 109.35 → rounds to 109.00
        assert_eq!(
            (
                r.tax_paise,
                r.taxable_paise,
                r.roundoff_paise,
                r.total_paise
            ),
            (0, 10_935, -35, 10_900)
        );
    }

    #[test]
    fn bill_discount_is_shared_and_taxed_after() {
        let r = compute(&input(
            vec![
                line(30_000, 1, 1800, Discount::None),
                line(10_000, 1, 1800, Discount::None),
            ],
            false,
            INTRA,
            false,
            4_000,
        ))
        .unwrap();
        assert_eq!(r.lines[0].discount_paise, 3_000);
        assert_eq!(r.lines[1].discount_paise, 1_000);
        assert_eq!(r.taxable_paise, 36_000);
        assert_eq!(r.discount_bp, 1000);
    }

    #[test]
    fn rejects_bad_input() {
        assert!(compute(&input(vec![], false, INTRA, true, 0)).is_err());
        assert!(
            compute(&input(
                vec![line(100, 0, 500, Discount::None)],
                false,
                INTRA,
                true,
                0
            ))
            .is_err()
        );
        assert!(
            compute(&input(
                vec![line(100, 1, 500, Discount::Flat(101))],
                false,
                INTRA,
                true,
                0
            ))
            .is_err()
        );
        assert!(
            compute(&input(
                vec![line(100, 1, 500, Discount::Percent(10_001))],
                false,
                INTRA,
                true,
                0
            ))
            .is_err()
        );
        assert!(
            compute(&input(
                vec![line(100, 1, 500, Discount::Percent(-1))],
                false,
                INTRA,
                true,
                0
            ))
            .is_err()
        );
        assert!(
            compute(&input(
                vec![line(100, 1, 500, Discount::None)],
                false,
                INTRA,
                true,
                101
            ))
            .is_err()
        );
        assert!(
            compute(&input(
                vec![line(-1, 1, 500, Discount::None)],
                false,
                INTRA,
                true,
                0
            ))
            .is_err()
        );
    }

    fn arb_discount() -> impl Strategy<Value = Discount> {
        prop_oneof![
            Just(Discount::None),
            (0i64..=10_000).prop_map(Discount::Percent),
            (0i64..=500).prop_map(Discount::Flat)
        ]
    }
    fn arb_line() -> impl Strategy<Value = CalcLine> {
        (
            500i64..=5_000_000,
            1i64..=20,
            prop::sample::select(vec![0i64, 25, 300, 500, 1200, 1800, 2800, 4000]),
            arb_discount(),
        )
            .prop_map(|(p, q, r, d)| line(p, q, r, d))
    }
    fn arb_mode() -> impl Strategy<Value = TaxMode> {
        prop_oneof![
            Just(TaxMode::NoTax),
            any::<bool>().prop_map(|i| TaxMode::Gst { inter_state: i })
        ]
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(3000))]
        #[test]
        fn money_invariants(lines in prop::collection::vec(arb_line(), 1..15), incl in any::<bool>(), mode in arb_mode(),
                            round in any::<bool>(), bill_pct in 0i64..=10_000) {
            let base = compute(&input(lines.clone(), incl, mode, round, 0)).unwrap();
            let net: i64 = base.lines.iter().map(|l| l.gross_paise - l.line_discount_paise).sum();
            let bill = div_round(net as i128 * bill_pct as i128, 10_000) as i64;
            let r = compute(&input(lines, incl, mode, round, bill)).unwrap();

            // The headline invariant: lines + round-off = total.
            let line_sum: i64 = r.lines.iter().map(|l| l.taxable_paise + l.cgst_paise + l.sgst_paise + l.igst_paise).sum();
            prop_assert_eq!(line_sum + r.roundoff_paise, r.total_paise);
            prop_assert_eq!(r.taxable_paise + r.tax_paise + r.roundoff_paise, r.total_paise);
            prop_assert_eq!(r.tax_paise, r.cgst_paise + r.sgst_paise + r.igst_paise);
            prop_assert!(r.roundoff_paise.abs() <= 50);
            if round { prop_assert_eq!(r.total_paise % 100, 0); }
            prop_assert_eq!(r.subtotal_paise - r.discount_paise, r.lines.iter().map(|l| l.gross_paise - l.discount_paise).sum::<i64>());
            prop_assert_eq!(r.bill_discount_paise, bill);
            for l in &r.lines {
                prop_assert!(l.discount_paise >= 0 && l.discount_paise <= l.gross_paise);
                prop_assert!(l.taxable_paise >= 0 && l.cgst_paise >= 0 && l.sgst_paise >= 0 && l.igst_paise >= 0);
                let amount = l.gross_paise - l.discount_paise;
                match mode {
                    TaxMode::NoTax => prop_assert_eq!(l.total_paise, amount),
                    TaxMode::Gst { inter_state } => {
                        if incl { prop_assert_eq!(l.total_paise, amount) } else { prop_assert_eq!(l.taxable_paise, amount) }
                        if inter_state { prop_assert_eq!(l.cgst_paise + l.sgst_paise, 0) } else { prop_assert_eq!(l.igst_paise, 0) }
                        prop_assert!((l.cgst_paise - l.sgst_paise).abs() <= 1);
                    }
                }
            }
        }

        #[test]
        fn allocation_is_exact_and_bounded(weights in prop::collection::vec(0i64..1_000_000, 1..30), pct in 0i64..=10_000) {
            let total: i64 = weights.iter().sum();
            let amount = div_round(total as i128 * pct as i128, 10_000) as i64;
            let s = allocate(amount, &weights);
            prop_assert_eq!(s.iter().sum::<i64>(), amount);
            for (a, w) in s.iter().zip(&weights) { prop_assert!(*a >= 0 && a <= w); }
        }
    }
}
