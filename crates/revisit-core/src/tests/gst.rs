//! Phase 5b: GST module — registrations and series, B2B bills and place of
//! supply, the tax invoice's mandatory fields, GSTR-1 (schema + totals to
//! the paisa), 3B helper, filed periods and export integrity.

use super::*;
use crate::billcalc::Discount;
use crate::billing::{
    BillDraft, BillLineInput, GstBuyerInput, PaymentInput, PosOverride, SaveBillInput,
};
use crate::catalog::ItemType;
use crate::dates::{self, Ymd};
use crate::gstr::GstExport;
use crate::setup::{GstStatus, PaymentMode};
use crate::tax::TaxChangeInput;
use serde_json::Value;

/// A valid GSTIN from its first 14 characters (finds the check character).
fn gstin(first14: &str) -> String {
    "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ"
        .chars()
        .map(|c| format!("{first14}{c}"))
        .find(|g| crate::gst::validate_gstin(g).is_ok())
        .unwrap()
}

fn own_gstin() -> String {
    gstin("27AAPFG1234K1Z")
}

fn today() -> Ymd {
    dates::ist_date(crate::db::now_unix())
}

fn add(d: Ymd, n: i64) -> Ymd {
    dates::from_days(dates::to_days(d) + n)
}

fn month(d: Ymd) -> (String, String) {
    let next = if d.m == 12 {
        Ymd {
            y: d.y + 1,
            m: 1,
            d: 1,
        }
    } else {
        Ymd {
            y: d.y,
            m: d.m + 1,
            d: 1,
        }
    };
    (
        Ymd {
            y: d.y,
            m: d.m,
            d: 1,
        }
        .iso(),
        add(next, -1).iso(),
    )
}

fn change(status: GstStatus, effective: Ymd, series: &str) -> TaxChangeInput {
    TaxChangeInput {
        status,
        gstin: (status != GstStatus::Unregistered).then(own_gstin),
        legal_name: (status != GstStatus::Unregistered).then(|| "Glow Beauty Services LLP".into()),
        trade_name: "Glow Salon".into(),
        address: "12 MG Road, Pune 411001".into(),
        effective_from: effective.iso(),
        series: series.into(),
    }
}

fn item(core: &Core, name: &str, price: i64, rate: i64, hsn: Option<&str>) -> i64 {
    let mut it = sample_item(name, price);
    it.gst_rate_bp = rate;
    it.hsn_sac = hsn.map(str::to_string);
    if hsn.is_some_and(|h| !h.starts_with("99")) {
        it.item_type = ItemType::Product;
        it.duration_min = None;
    }
    core.catalog_create(it).unwrap().id
}

fn line(item_id: i64, qty: i64) -> BillLineInput {
    BillLineInput {
        item_id,
        variant: None,
        qty,
        discount: Discount::None,
        staff_id: None,
        use_membership: None,
    }
}

fn draft(lines: Vec<BillLineInput>) -> BillDraft {
    BillDraft {
        customer_id: None,
        lines,
        apply_milestone: None,
        offer_code: None,
        extras: Default::default(),
        buyer: None,
        place_of_supply: None,
    }
}

fn b2b(lines: Vec<BillLineInput>, g: &str) -> BillDraft {
    BillDraft {
        buyer: Some(GstBuyerInput {
            gstin: g.into(),
            name: "Acme Traders Pvt Ltd".into(),
            address: "Plot 4, Industrial Area".into(),
        }),
        ..draft(lines)
    }
}

fn save(core: &Core, d: BillDraft) -> crate::error::AppResult<crate::billing::SavedBill> {
    let p = core.bill_preview(&d)?;
    let total = p.calc.total_paise;
    core.bill_save(&SaveBillInput {
        draft: d,
        payments: vec![PaymentInput {
            mode: PaymentMode::Upi,
            amount_paise: total,
            reference: None,
        }],
        expected_total_paise: total,
        approver: None,
    })
}

fn enable_upi(core: &Core) {
    let mut s = core.billing_settings_get().unwrap();
    s.payment_modes = vec![PaymentMode::Cash, PaymentMode::Upi];
    s.upi_id = Some("glow@okaxis".into());
    s.prices_include_tax = false; // GST added on top: easy-to-check figures
    s.round_to_rupee = false;
    core.billing_settings_update(s).unwrap();
}

/// Salon registered for regular GST from today, with HSN codes on its items.
fn registered() -> (Fixture, Core, i64, i64) {
    let f = Fixture::new();
    let core = f.open();
    setup_owner(&core);
    let (s, m) = add_users(&core);
    core.reauth(OWNER_PIN).unwrap();
    core.tax_change(&change(GstStatus::Regular, today(), "GST"))
        .unwrap();
    core.with_conn(|c| {
        c.execute("UPDATE items SET hsn_sac = '999721'", [])
            .unwrap()
    });
    enable_upi(&core);
    (f, core, s, m)
}

fn audit_has(core: &Core, action: &str) -> bool {
    core.with_conn(|c| {
        c.query_row(
            "SELECT COUNT(*) FROM audit_log WHERE action = ?1",
            [action],
            |r| r.get::<_, i64>(0),
        )
        .unwrap()
            > 0
    })
}

fn haircut(core: &Core) -> i64 {
    core.with_conn(|c| {
        c.query_row(
            "SELECT id FROM items WHERE name = 'Haircut - Men'",
            [],
            |r| r.get(0),
        )
        .unwrap()
    })
}

// ------------------------------------------------------------ 9.7a #55, 5.9 on/off

#[test]
fn switching_gst_starts_a_new_series_and_old_bills_keep_theirs() {
    let f = Fixture::new();
    let core = f.open();
    setup_owner(&core);
    let (staff, _) = add_users(&core);
    core.reauth(OWNER_PIN).unwrap();
    enable_upi(&core);
    let cut = haircut(&core);

    // Not registered: Bill of Supply in the setup series; no B2B bills.
    let old = save(&core, draft(vec![line(cut, 1)])).unwrap();
    assert!(old.number.starts_with("INV/"));
    let e = save(&core, b2b(vec![line(cut, 1)], &gstin("29AABCA1234B1Z"))).unwrap_err();
    assert!(e.to_string().contains("GST registration"), "{e}");

    // Owner only, with a fresh PIN.
    core.login(staff, STAFF_PIN).unwrap();
    assert!(matches!(
        core.tax_change(&change(GstStatus::Regular, today(), "GST")),
        Err(AppError::Forbidden)
    ));
    core.login(owner_id(&core), OWNER_PIN).unwrap();
    let r = core.tax_change(&change(GstStatus::Regular, today(), "GST"));
    assert!(matches!(r, Err(AppError::ReauthRequired)), "{r:?}");
    core.reauth(OWNER_PIN).unwrap();

    // Never backdated, never reusing an old prefix or the credit-note one.
    let fields = |r: crate::error::AppResult<crate::tax::Registration>| match r {
        Err(AppError::Fields(f)) => f.into_iter().map(|e| e.field).collect::<Vec<_>>(),
        other => panic!("{other:?}"),
    };
    assert!(
        fields(core.tax_change(&change(GstStatus::Regular, add(today(), -1), "GST")))
            .contains(&"effectiveFrom")
    );
    assert!(
        fields(core.tax_change(&change(GstStatus::Regular, today(), "INV"))).contains(&"series")
    );
    assert!(
        fields(core.tax_change(&change(GstStatus::Regular, today(), "CN"))).contains(&"series")
    );
    let mut wrong_state = change(GstStatus::Regular, today(), "GST");
    wrong_state.gstin = Some(gstin("29AAPFG1234K1Z"));
    assert!(fields(core.tax_change(&wrong_state)).contains(&"gstin"));
    assert!(
        fields(core.tax_change(&change(GstStatus::Unregistered, today(), "BOS")))
            .contains(&"status")
    );

    core.tax_change(&change(GstStatus::Regular, today(), "GST"))
        .unwrap();
    assert!(audit_has(&core, "tax.registration_scheduled"));
    // Registrations can't be edited behind the app's back.
    core.with_conn(|c| {
        assert!(
            c.execute("UPDATE tax_registrations SET gstin = NULL", [])
                .is_err()
        );
        assert!(
            c.execute("DELETE FROM tax_registrations WHERE series = 'GST'", [])
                .is_err()
        );
    });

    // GST billing needs an HSN/SAC on every item.
    let e = save(&core, draft(vec![line(cut, 1)])).unwrap_err();
    assert!(e.to_string().contains("HSN"), "{e}");
    assert_eq!(core.gst_items_missing_hsn().unwrap().len(), 2);
    core.with_conn(|c| {
        c.execute("UPDATE items SET hsn_sac = '999721'", [])
            .unwrap()
    });
    assert!(core.gst_items_missing_hsn().unwrap().is_empty());

    let new = save(&core, draft(vec![line(cut, 1)])).unwrap();
    assert!(new.number.starts_with("GST/"), "{}", new.number);

    // The old bill reprints exactly as issued: no GSTIN, Bill of Supply.
    let ro = core.receipt(old.id).unwrap();
    assert_eq!(ro.bill.doc_type, "bill_of_supply");
    assert_eq!(ro.business.gst_status, GstStatus::Unregistered);
    assert_eq!(ro.business.gstin, None);
    let rn = core.receipt(new.id).unwrap();
    assert_eq!(rn.bill.doc_type, "tax_invoice");
    assert_eq!(rn.business.gstin, Some(own_gstin()));

    // A future change can be withdrawn before it starts; a started one can't.
    core.reauth(OWNER_PIN).unwrap();
    let pending = core
        .tax_change(&change(GstStatus::Composition, add(today(), 10), "CMP"))
        .unwrap();
    assert!(core.tax_overview().unwrap().pending.is_some());
    assert!(
        fields(core.tax_change(&change(GstStatus::Unregistered, add(today(), 20), "BOS")))
            .contains(&"effectiveFrom")
    );
    core.tax_withdraw(pending.id).unwrap();
    assert!(core.tax_overview().unwrap().pending.is_none());
    let current = core.tax_overview().unwrap().current;
    assert!(core.tax_withdraw(current.id).is_err());
}

// ------------------------------------------------------------ 9.7a #51, #52, B2B

#[test]
fn place_of_supply_decides_the_tax_type_in_the_backend() {
    let (_f, core, _s, mgr) = registered();
    let cut = haircut(&core);

    // B2C at the counter: same state, CGST + SGST.
    let p = core.bill_preview(&draft(vec![line(cut, 1)])).unwrap();
    let g = p.gst.unwrap();
    assert_eq!((g.pos_code.as_str(), g.inter_state), ("27", false));
    assert_eq!(
        (p.calc.cgst_paise, p.calc.sgst_paise, p.calc.igst_paise),
        (2250, 2250, 0)
    );

    // Business in Karnataka: IGST, place of supply from their GSTIN.
    let ka = gstin("29AABCA1234B1Z");
    let p = core.bill_preview(&b2b(vec![line(cut, 1)], &ka)).unwrap();
    let g = p.gst.unwrap();
    assert_eq!((g.pos_code.as_str(), g.inter_state), ("29", true));
    assert_eq!(g.buyer_state_name.as_deref(), Some("Karnataka"));
    assert_eq!(
        (p.calc.cgst_paise, p.calc.sgst_paise, p.calc.igst_paise),
        (0, 0, 4500)
    );
    let saved = save(&core, b2b(vec![line(cut, 1)], &ka)).unwrap();
    let d = core.bill_detail(saved.id).unwrap();
    assert!(d.inter_state);
    assert_eq!(
        d.gst.as_ref().unwrap().buyer_gstin.as_deref(),
        Some(ka.as_str())
    );

    // Same-state business: CGST + SGST.
    let mh = gstin("27AABCB9876C1Z");
    let p = core.bill_preview(&b2b(vec![line(cut, 1)], &mh)).unwrap();
    assert_eq!(p.calc.igst_paise, 0);
    assert!(p.calc.cgst_paise > 0);

    // Typos, own GSTIN and missing names are refused.
    let mut bad = ka.clone().into_bytes();
    bad[5] = if bad[5] == b'B' { b'C' } else { b'B' };
    let e = core
        .bill_preview(&b2b(vec![line(cut, 1)], &String::from_utf8(bad).unwrap()))
        .unwrap_err();
    assert!(e.to_string().contains("Customer GSTIN"), "{e}");
    assert!(
        core.bill_preview(&b2b(vec![line(cut, 1)], &own_gstin()))
            .is_err()
    );
    let mut noname = b2b(vec![line(cut, 1)], &ka);
    noname.buyer.as_mut().unwrap().name = " ".into();
    assert!(core.bill_preview(&noname).is_err());

    // The buyer's details are kept on their customer profile.
    let cid = core
        .customer_create(crate::customers::CustomerInput {
            phone: "9876501234".into(),
            name: "Acme".into(),
            ..Default::default()
        })
        .unwrap()
        .id;
    let mut d = b2b(vec![line(cut, 1)], &ka);
    d.customer_id = Some(cid);
    save(&core, d).unwrap();
    let kept: String = core.with_conn(|c| {
        c.query_row("SELECT gstin FROM customers WHERE id = ?1", [cid], |r| {
            r.get(0)
        })
        .unwrap()
    });
    assert_eq!(kept, ka);

    // Changing the place of supply: owner only, with a reason, logged.
    let mut o = draft(vec![line(cut, 1)]);
    o.place_of_supply = Some(PosOverride {
        code: "29".into(),
        reason: "x".into(),
    });
    assert!(core.bill_preview(&o).is_err()); // reason too short
    o.place_of_supply = Some(PosOverride {
        code: "29".into(),
        reason: "Delivered to customer's office in Bengaluru".into(),
    });
    let p = core.bill_preview(&o).unwrap();
    assert!(p.gst.as_ref().unwrap().pos_changed && p.calc.igst_paise > 0);
    core.login(mgr, MANAGER_PIN).unwrap();
    let e = save(&core, o.clone()).unwrap_err();
    assert!(e.to_string().contains("Only the owner"), "{e}");
    core.login(owner_id(&core), OWNER_PIN).unwrap();
    save(&core, o).unwrap();
    assert!(audit_has(&core, "bill.place_of_supply_changed"));

    // High-value B2B bills remind the owner to check the GSTIN on the portal.
    let big = item(&core, "Bridal package", 6_000_000, 1800, Some("999722"));
    assert!(
        core.bill_preview(&b2b(vec![line(big, 1)], &ka))
            .unwrap()
            .gst
            .unwrap()
            .check_gstin_warning
    );
    assert!(
        !core
            .bill_preview(&b2b(vec![line(cut, 1)], &ka))
            .unwrap()
            .gst
            .unwrap()
            .check_gstin_warning
    );

    // A credit note keeps the original's place of supply and buyer.
    let cn = core
        .bill_cancel(saved.id, "Customer cancelled", PaymentMode::Upi)
        .unwrap();
    let d = core.bill_detail(cn.id).unwrap();
    assert!(d.inter_state);
    assert_eq!(d.gst.unwrap().buyer_gstin, Some(ka));
    assert!(d.cancels_date.is_some());
}

// ------------------------------------------------------------ 5.9 tax invoice fields

#[test]
fn sample_tax_invoice_has_every_mandatory_field() {
    let (_f, core, _s, _m) = registered();
    core.reauth(OWNER_PIN).unwrap();
    core.tax_settings_update(crate::tax::TaxSettings {
        signatory: "Durga Patil".into(),
        ..Default::default()
    })
    .unwrap();
    let cut = haircut(&core);
    let shampoo = item(&core, "Shampoo 200ml", 35_000, 1800, Some("3305"));
    let ka = gstin("29AABCA1234B1Z");
    let mut d = b2b(vec![line(cut, 2), line(shampoo, 1)], &ka);
    d.lines[0].discount = Discount::Flat(5_000);
    let saved = save(&core, d).unwrap();
    let r = core.receipt(saved.id).unwrap();
    let b = &r.bill;

    // "Tax Invoice"; supplier legal/trade name, address, GSTIN.
    assert_eq!(b.doc_type, "tax_invoice");
    assert_eq!(r.business.name, "Glow Salon");
    assert_eq!(
        r.business.legal_name.as_deref(),
        Some("Glow Beauty Services LLP")
    );
    assert!(!r.business.address.is_empty());
    assert_eq!(r.business.gstin, Some(own_gstin()));
    // Number: unique, ≤ 16 characters, letters/digits/-/ only; date.
    assert!(b.number.len() <= 16);
    assert!(
        b.number
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'/')
    );
    assert_eq!(b.date, today().iso());
    // Customer name, address and GSTIN (B2B); place of supply with name and code.
    let g = b.gst.as_ref().unwrap();
    assert_eq!(g.buyer_gstin.as_deref(), Some(ka.as_str()));
    assert_eq!(g.buyer_name.as_deref(), Some("Acme Traders Pvt Ltd"));
    assert!(g.buyer_address.is_some());
    assert_eq!(
        (g.pos_code.as_str(), g.pos_name.as_str()),
        ("29", "Karnataka")
    );
    // Per line: description, HSN/SAC, qty, rate, value, discount, taxable, GST rate, IGST.
    for l in &b.lines {
        assert!(!l.name.is_empty());
        assert!(
            l.hsn_sac
                .as_deref()
                .is_some_and(|h| crate::gst::check_hsn(h, 4).is_ok())
        );
        assert!(l.qty >= 1 && l.unit_price_paise > 0);
        assert_eq!(l.gross_paise, l.unit_price_paise * l.qty);
        assert_eq!(l.taxable_paise, l.gross_paise - l.discount_paise);
        assert_eq!(l.gst_rate_bp, 1800);
        assert_eq!((l.cgst_paise, l.sgst_paise), (0, 0));
        assert_eq!(l.igst_paise, l.taxable_paise * 18 / 100);
    }
    assert_eq!(b.lines[0].discount_paise, 5_000);
    // Totals by rate, total tax, round-off, grand total, amount in words.
    let sum_taxable: i64 = r.tax_by_rate.iter().map(|x| x.taxable_paise).sum();
    let sum_igst: i64 = r.tax_by_rate.iter().map(|x| x.igst_paise).sum();
    assert_eq!((sum_taxable, sum_igst), (b.taxable_paise, b.igst_paise));
    assert_eq!(
        b.total_paise,
        b.taxable_paise + b.igst_paise + b.roundoff_paise
    );
    assert_eq!(
        r.amount_in_words,
        crate::gst::rupees_in_words(b.total_paise)
    );
    assert!(r.amount_in_words.starts_with("Rupees ") && r.amount_in_words.ends_with(" Only"));
    // Reverse charge line and authorised signatory.
    assert!(r.show_reverse_charge);
    assert_eq!(r.signatory, "Durga Patil");
}

// ------------------------------------------------------------ Phase 5b acceptance

fn sum_json(v: &Value, key: &str) -> i64 {
    let mut total = 0.0;
    let mut walk = |x: &Value| total += x.get(key).and_then(Value::as_f64).unwrap_or(0.0);
    for b in v["b2b"].as_array().into_iter().flatten() {
        for i in b["inv"].as_array().unwrap() {
            for it in i["itms"].as_array().unwrap() {
                walk(&it["itm_det"]);
            }
        }
    }
    for b in v["b2cl"].as_array().into_iter().flatten() {
        for i in b["inv"].as_array().unwrap() {
            for it in i["itms"].as_array().unwrap() {
                walk(&it["itm_det"]);
            }
        }
    }
    for b in v["b2cs"].as_array().into_iter().flatten() {
        walk(b);
    }
    let mut minus = 0.0;
    for c in v["cdnr"].as_array().into_iter().flatten() {
        for n in c["nt"].as_array().unwrap() {
            for it in n["itms"].as_array().unwrap() {
                minus += it["itm_det"][key].as_f64().unwrap_or(0.0);
            }
        }
    }
    for n in v["cdnur"].as_array().into_iter().flatten() {
        for it in n["itms"].as_array().unwrap() {
            minus += it["itm_det"][key].as_f64().unwrap_or(0.0);
        }
    }
    if key == "txval" {
        for n in v["nil"]["inv"].as_array().into_iter().flatten() {
            total += n["nil_amt"].as_f64().unwrap_or(0.0) + n["expt_amt"].as_f64().unwrap_or(0.0);
        }
    }
    ((total - minus) * 100.0).round() as i64
}

fn all_amounts_have_two_decimals(v: &Value) {
    match v {
        Value::Number(n) => {
            let f = n.as_f64().unwrap();
            assert!(((f * 100.0).round() - f * 100.0).abs() < 1e-6, "{f}");
        }
        Value::Array(a) => a.iter().for_each(all_amounts_have_two_decimals),
        Value::Object(o) => o.values().for_each(all_amounts_have_two_decimals),
        _ => {}
    }
}

#[test]
fn gstr1_month_validates_against_schema_and_matches_register_to_the_paisa() {
    let (_f, core, _s, mgr) = registered();
    let cut = haircut(&core);
    let facial = item(&core, "Gold facial", 1_234_567, 1800, Some("999722")); // odd paise
    let kit = item(&core, "Hair colour kit", 1_500_000, 500, Some("3305"));
    let consult = item(&core, "Skin consultation", 50_000, 0, Some("999312")); // exempt
    let tea = item(&core, "Masala tea", 2_000, 0, Some("0902")); // nil-rated
    let ka = gstin("29AABCA1234B1Z");
    let mh = gstin("27AABCB9876C1Z");

    // B2C intra (x3), with exempt and nil lines.
    save(
        &core,
        draft(vec![line(cut, 1), line(consult, 1), line(tea, 2)]),
    )
    .unwrap();
    save(&core, draft(vec![line(facial, 1), line(kit, 1)])).unwrap();
    let b2cs_cancel = save(&core, draft(vec![line(cut, 3)])).unwrap();
    // B2B inter and intra.
    let b2b_cancel = save(&core, b2b(vec![line(facial, 2), line(kit, 1)], &ka)).unwrap();
    save(&core, b2b(vec![line(cut, 1), line(consult, 1)], &mh)).unwrap();
    save(&core, b2b(vec![line(kit, 3)], &ka)).unwrap();
    // B2C inter-state: large (> ₹1 lakh) and small, by owner's place-of-supply change.
    let pos = |d: &mut BillDraft| {
        d.place_of_supply = Some(PosOverride {
            code: "29".into(),
            reason: "Delivered in Bengaluru".into(),
        })
    };
    let mut large = draft(vec![line(kit, 8)]); // ₹1,20,000 + 5%
    pos(&mut large);
    let b2cl_cancel = save(&core, large.clone()).unwrap();
    save(&core, large).unwrap();
    let mut small = draft(vec![line(cut, 2)]);
    pos(&mut small);
    save(&core, small).unwrap();
    // Credit notes against B2B, B2CL and B2CS bills.
    for id in [b2b_cancel.id, b2cl_cancel.id, b2cs_cancel.id] {
        core.bill_cancel(id, "Returned", PaymentMode::Upi).unwrap();
    }

    let (from, to) = month(today());
    // Managers can see the summary; exports need the owner and a fresh PIN.
    core.login(mgr, MANAGER_PIN).unwrap();
    let s = core.gst_summary(&from, &to).unwrap();
    assert!(
        s.issues.iter().all(|i| i.level != "error"),
        "{:?}",
        s.issues
    );
    assert!(matches!(
        core.gst_export(GstExport::Gstr1Json, &from, &to, None),
        Err(AppError::Forbidden)
    ));
    core.login(owner_id(&core), OWNER_PIN).unwrap();
    assert!(matches!(
        core.gst_export(GstExport::Gstr1Json, &from, &to, None),
        Err(AppError::ReauthRequired)
    ));
    core.reauth(OWNER_PIN).unwrap();

    let file = core
        .gst_export(GstExport::Gstr1Json, &from, &to, None)
        .unwrap();
    let j: Value = serde_json::from_slice(&file.bytes).unwrap();

    // Validates against the bundled schema.
    let schema: Value =
        serde_json::from_str(include_str!("../../config/gstr1.schema.json")).unwrap();
    let v = jsonschema::validator_for(&schema).unwrap();
    let errors: Vec<String> = v
        .iter_errors(&j)
        .map(|e| format!("{} at {}", e, e.instance_path()))
        .collect();
    assert!(errors.is_empty(), "{errors:#?}");
    all_amounts_have_two_decimals(&j);
    assert_eq!(j["gstin"], own_gstin());
    assert_eq!(j["fp"], format!("{:02}{}", today().m, today().y));

    // Every section is there.
    assert_eq!(j["b2b"].as_array().unwrap().len(), 2);
    assert_eq!(j["b2cl"][0]["pos"], "29");
    assert_eq!(j["b2cl"][0]["inv"].as_array().unwrap().len(), 2);
    assert!(
        j["b2cs"]
            .as_array()
            .unwrap()
            .iter()
            .any(|x| x["sply_ty"] == "INTER" && x["pos"] == "29")
    );
    assert_eq!(j["cdnr"][0]["ctin"], ka.as_str());
    assert_eq!(j["cdnur"][0]["typ"], "B2CL");
    let nil = j["nil"]["inv"].as_array().unwrap();
    assert!(nil.iter().any(|n| n["sply_ty"] == "INTRAB2C"
        && n["expt_amt"].as_f64() == Some(500.0)
        && n["nil_amt"].as_f64() == Some(40.0)));
    assert!(
        nil.iter()
            .any(|n| n["sply_ty"] == "INTRAB2B" && n["expt_amt"].as_f64() == Some(500.0))
    );
    assert!(!j["hsn"]["hsn_b2b"].as_array().unwrap().is_empty());
    assert!(!j["hsn"]["hsn_b2c"].as_array().unwrap().is_empty());
    let docs = &j["doc_issue"]["doc_det"];
    assert_eq!(docs[0]["doc_num"], 1);
    assert_eq!(docs[0]["docs"][0]["totnum"], 9);
    assert_eq!(docs[1]["doc_num"], 5);
    assert_eq!(docs[1]["docs"][0]["totnum"], 3);

    // Totals match the sales register to the paisa.
    let reg = s.register_net;
    assert_eq!(sum_json(&j, "txval"), reg.taxable_paise);
    assert_eq!(sum_json(&j, "iamt"), reg.igst_paise);
    assert_eq!(sum_json(&j, "camt"), reg.cgst_paise);
    assert_eq!(sum_json(&j, "samt"), reg.sgst_paise);
    // HSN summary (B2B + B2C) adds up to the same.
    let mut hsn = 0.0;
    for k in ["hsn_b2b", "hsn_b2c"] {
        for h in j["hsn"][k].as_array().unwrap() {
            hsn += h["txval"].as_f64().unwrap();
            if h["hsn_sc"].as_str().unwrap().starts_with("99") {
                assert_eq!(
                    (h["uqc"].as_str(), h["qty"].as_i64()),
                    (Some("NA"), Some(0))
                );
            }
        }
    }
    assert_eq!((hsn * 100.0).round() as i64, reg.taxable_paise);
    // 3B: taxable + nil = everything; IGST/CGST/SGST match.
    let b3 = s.gstr3b.unwrap();
    assert_eq!(
        b3.outward_taxable.taxable_paise + b3.nil_exempt_paise,
        reg.taxable_paise
    );
    assert_eq!(b3.outward_taxable.igst_paise, reg.igst_paise);
    assert_eq!(b3.interstate_unregistered[0].pos_code, "29");

    // The other files.
    let x = core
        .gst_export(GstExport::Gstr1Xlsx, &from, &to, None)
        .unwrap();
    assert!(x.bytes.starts_with(b"PK") && x.file_name.ends_with(".xlsx"));
    let r = core
        .gst_export(GstExport::Registers, &from, &to, None)
        .unwrap();
    assert!(r.bytes.starts_with(b"PK"));
    let pack = core.gst_export(GstExport::Pack, &from, &to, None).unwrap();
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(pack.bytes)).unwrap();
    let names: Vec<String> = z.file_names().map(|n| n.unwrap().into_owned()).collect();
    for want in [
        "GSTR1-",
        "GSTR3B-helper",
        "Sales-register",
        "Credit-note-register",
        "HSN-summary",
        "README.txt",
    ] {
        assert!(
            names.iter().any(|n| n.starts_with(want)),
            "{want} missing: {names:?}"
        );
    }
    let json_name = names.iter().find(|n| n.ends_with(".json")).unwrap().clone();
    let mut packed = String::new();
    std::io::Read::read_to_string(&mut z.by_name(&json_name).unwrap(), &mut packed).unwrap();
    assert_eq!(serde_json::from_str::<Value>(&packed).unwrap(), j);

    // Password-protected pack: unreadable without the password.
    assert!(
        core.gst_export(GstExport::Pack, &from, &to, Some("short"))
            .is_err()
    );
    let locked = core
        .gst_export(GstExport::Pack, &from, &to, Some("ca-pack-2026"))
        .unwrap();
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(locked.bytes)).unwrap();
    assert!(z.by_index(0).is_err());
    assert!(z.by_index_decrypt(0, b"ca-pack-2026").is_ok());

    assert!(audit_has(&core, "gst.exported"));
    let exports: i64 = core.with_conn(|c| {
        c.query_row("SELECT COUNT(*) FROM gst_exports", [], |r| r.get(0))
            .unwrap()
    });
    assert_eq!(exports, 5);
}

// ------------------------------------------------------------ 9.7a #54, #56, #57

#[test]
fn filed_periods_are_locked_and_changed_exports_are_flagged() {
    let (_f, core, _s, _m) = registered();
    let cut = haircut(&core);
    save(&core, draft(vec![line(cut, 1)])).unwrap();
    let (from, to) = month(today());
    let last = month(add(Ymd { d: 1, ..today() }, -1));

    core.reauth(OWNER_PIN).unwrap();
    // The current month can't be marked filed yet.
    assert!(core.gst_mark_filed(&from, &to).is_err());
    core.gst_mark_filed(&last.0, &last.1).unwrap();
    assert!(core.gst_mark_filed(&last.0, &last.1).is_err());
    assert!(audit_has(&core, "gst.period_filed"));
    assert!(core.gst_summary(&last.0, &last.1).unwrap().filed);

    // No bill can be dated inside a filed period, even directly in the DB.
    core.with_conn(|c| {
        let e = c
            .execute(
                "INSERT INTO invoices (number, series, fy, seq, doc_type, user_id, created_at, business_date,
                    prices_include_tax, subtotal_paise, discount_paise, taxable_paise, cgst_paise, sgst_paise,
                    igst_paise, tax_paise, roundoff_paise, total_paise, prev_hash, hash)
                 SELECT 'X/1', 'X', '26', 1, 'tax_invoice', id, 0, ?1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, '', 'pending-x'
                 FROM users LIMIT 1",
                [&last.1],
            )
            .unwrap_err();
        assert!(e.to_string().contains("filed"), "{e}");
        assert!(c.execute("DELETE FROM gst_filings", []).is_err());
    });

    // Export, then the period's bills change: the app warns to export again.
    core.gst_export(GstExport::Gstr1Json, &from, &to, None)
        .unwrap();
    core.with_conn(|c| {
        assert!(
            c.execute("UPDATE gst_exports SET data_hash = ''", [])
                .is_err()
        );
        assert!(c.execute("DELETE FROM gst_exports", []).is_err());
    });
    assert!(
        core.gst_summary(&from, &to)
            .unwrap()
            .issues
            .iter()
            .all(|i| i.kind != "changed")
    );
    save(&core, draft(vec![line(cut, 2)])).unwrap();
    let s = core.gst_summary(&from, &to).unwrap();
    let changed = s
        .issues
        .iter()
        .find(|i| i.kind == "changed")
        .expect("mismatch flagged");
    assert_eq!(changed.level, "warning");
    // Exporting again is allowed and clears the warning.
    core.reauth(OWNER_PIN).unwrap();
    core.gst_export(GstExport::Gstr1Json, &from, &to, None)
        .unwrap();
    assert!(
        core.gst_summary(&from, &to)
            .unwrap()
            .issues
            .iter()
            .all(|i| i.kind != "changed")
    );
}

#[test]
fn composition_bills_have_no_gst_and_turnover_is_reported() {
    let f = Fixture::new();
    let core = f.open();
    setup_owner(&core);
    core.reauth(OWNER_PIN).unwrap();
    enable_upi(&core);
    core.tax_change(&change(GstStatus::Composition, today(), "BOS"))
        .unwrap();
    let cut = haircut(&core);
    let saved = save(&core, draft(vec![line(cut, 2)])).unwrap();
    let r = core.receipt(saved.id).unwrap();
    assert_eq!(r.bill.doc_type, "bill_of_supply");
    assert_eq!(r.business.gst_status, GstStatus::Composition);
    assert_eq!(r.bill.cgst_paise + r.bill.sgst_paise + r.bill.igst_paise, 0);
    assert!(saved.number.starts_with("BOS/"));
    let (from, to) = month(today());
    let s = core.gst_summary(&from, &to).unwrap();
    assert_eq!(s.composition_turnover_paise, Some(r.bill.total_paise));
    assert!(
        core.gst_export(GstExport::Gstr1Json, &from, &to, None)
            .is_err()
    );
}

#[test]
fn bills_made_before_hsn_checks_export_once_the_item_has_a_code() {
    let (_f, core, _s, _m) = registered();
    let cut = haircut(&core);
    let saved = save(&core, draft(vec![line(cut, 1)])).unwrap();
    let spa = item(&core, "Hair Spa", 120_000, 1800, None);
    // A line billed by an older version, before HSN codes were required.
    core.with_conn(|c| {
        c.execute(
            "INSERT INTO invoice_lines (invoice_id, line_no, item_id, name_snapshot, hsn_sac_snapshot, unit_price_paise,
                qty, gross_paise, discount_paise, taxable_paise, gst_rate_bp, cgst_paise, sgst_paise, igst_paise)
             VALUES (?1, 9, ?2, 'Hair Spa', NULL, 100000, 1, 100000, 0, 100000, 1800, 9000, 9000, 0)",
            rusqlite::params![saved.id, spa],
        )
        .unwrap();
    });
    let (from, to) = month(today());
    let hsn = |core: &Core| {
        core.gst_summary(&from, &to)
            .unwrap()
            .issues
            .into_iter()
            .filter(|i| i.kind == "hsn")
            .collect::<Vec<_>>()
    };
    // No code anywhere: a fixable error that says where to fix it.
    let i = hsn(&core);
    assert_eq!(i.len(), 1);
    assert_eq!(i[0].level, "error");
    assert!(i[0].message.contains("Hair Spa") && i[0].message.contains("Catalog"));
    // Code added in Catalog: only a warning; the summary uses that code.
    core.with_conn(|c| {
        c.execute("UPDATE items SET hsn_sac = '999721' WHERE id = ?1", [spa])
            .unwrap()
    });
    let i = hsn(&core);
    assert_eq!(i.len(), 1);
    assert_eq!(i[0].level, "warning");
}
