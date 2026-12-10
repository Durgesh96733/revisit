//! Phase 3: bills, numbering, immutability, discounts, loyalty, credit
//! notes, held bills and day end.

use super::*;
use crate::billcalc::Discount;
use crate::billing::{Approver, BillDraft, BillLineInput, PaymentInput, SaveBillInput};
use crate::customers::CustomerInput;
use crate::setup::PaymentMode;

fn item_id(core: &Core, name: &str) -> i64 {
    core.with_conn(|c| {
        c.query_row("SELECT id FROM items WHERE name = ?1", [name], |r| r.get(0))
            .unwrap()
    })
}

fn line(id: i64, qty: i64) -> BillLineInput {
    BillLineInput {
        item_id: id,
        variant: None,
        qty,
        discount: Discount::None,
        staff_id: None,
        use_membership: None,
    }
}

fn draft(core: &Core, customer: Option<i64>) -> BillDraft {
    BillDraft {
        customer_id: customer,
        lines: vec![
            line(item_id(core, "Haircut - Men"), 1),
            line(item_id(core, "Beard Trim"), 2),
        ],
        apply_milestone: None,
        offer_code: None,
        extras: Default::default(),
        buyer: None,
        place_of_supply: None,
    }
}

/// Preview, then pay the whole total in cash.
fn save(core: &Core, d: BillDraft) -> crate::error::AppResult<crate::billing::SavedBill> {
    let p = core.bill_preview(&d)?;
    let total = p.calc.total_paise;
    core.bill_save(&SaveBillInput {
        draft: d,
        payments: vec![PaymentInput {
            mode: PaymentMode::Cash,
            amount_paise: total,
            reference: None,
        }],
        expected_total_paise: total,
        approver: None,
    })
}

fn count(core: &Core, sql: &str) -> i64 {
    core.with_conn(|c| c.query_row(sql, [], |r| r.get(0)).unwrap())
}

fn customer(core: &Core, phone: &str) -> i64 {
    core.customer_create(CustomerInput {
        phone: phone.into(),
        name: "Asha".into(),
        ..Default::default()
    })
    .unwrap()
    .id
}

/// Pretend the customer visited on `n` earlier days.
fn past_visits(core: &Core, cid: i64, n: i64) {
    core.with_conn(|c| {
        for i in 1..=n {
            c.execute(
                "INSERT INTO visits (customer_id, date, source) VALUES (?1, date('now', ?2), 'checkin')",
                rusqlite::params![cid, format!("-{} days", i * 7)],
            )
            .unwrap();
        }
    });
}

#[test]
fn a_bill_is_numbered_totalled_and_sealed() {
    let (_f, core, _, _) = ready();
    let b = save(&core, draft(&core, None)).unwrap();
    // 250 + 2×150 = ₹550, unregistered → bill of supply, no tax.
    assert_eq!(b.total_paise, 55_000);
    let fy = crate::dates::fy_label(crate::dates::ist_date(crate::db::now_unix()), 4);
    assert_eq!(b.number, format!("INV/{fy}/0001"));
    let b2 = save(&core, draft(&core, None)).unwrap();
    assert_eq!(b2.number, format!("INV/{fy}/0002"));
    let d = core.bill_detail(b.id).unwrap();
    assert_eq!(d.doc_type, "bill_of_supply");
    assert_eq!(d.lines.len(), 2);
    assert_eq!(d.payments[0].amount_paise, 55_000);
    let rep = core.with_conn(|c| crate::billing::verify_invoice_chain(c).unwrap());
    assert!(rep.ok && rep.checked == 2);
    assert!(
        core.with_conn(|c| crate::billing::numbering_gaps(c).unwrap())
            .is_empty()
    );
}

#[test]
fn payments_must_match_and_the_total_must_be_what_the_cashier_saw() {
    let (_f, core, _, _) = ready();
    let d = draft(&core, None);
    let pay = |amt| {
        vec![PaymentInput {
            mode: PaymentMode::Cash,
            amount_paise: amt,
            reference: None,
        }]
    };
    let mk = |payments, expected| SaveBillInput {
        draft: d.clone(),
        payments,
        expected_total_paise: expected,
        approver: None,
    };
    assert!(matches!(
        core.bill_save(&mk(pay(50_000), 55_000)),
        Err(AppError::Validation(_))
    ));
    assert!(matches!(
        core.bill_save(&mk(pay(55_000), 50_000)),
        Err(AppError::Validation(_))
    ));
    // Card isn't enabled in the default settings.
    let card = vec![PaymentInput {
        mode: PaymentMode::Card,
        amount_paise: 55_000,
        reference: None,
    }];
    assert!(matches!(
        core.bill_save(&mk(card, 55_000)),
        Err(AppError::Validation(_))
    ));
    // Split payment is fine.
    let split = vec![
        PaymentInput {
            mode: PaymentMode::Cash,
            amount_paise: 5_000,
            reference: None,
        },
        PaymentInput {
            mode: PaymentMode::Upi,
            amount_paise: 50_000,
            reference: Some("UTR123".into()),
        },
    ];
    core.bill_save(&mk(split, 55_000)).unwrap();
    assert_eq!(count(&core, "SELECT count(*) FROM invoices"), 1);
}

#[test]
fn a_failed_save_leaves_no_gap_in_numbering() {
    let (_f, core, _, _) = ready();
    save(&core, draft(&core, None)).unwrap();
    // Simulate a crash/failure in the middle of saving the second bill.
    core.with_conn(|c| {
        c.execute_batch("CREATE TEMP TRIGGER boom BEFORE INSERT ON payments BEGIN SELECT RAISE(ABORT, 'power cut'); END;")
            .unwrap()
    });
    assert!(save(&core, draft(&core, None)).is_err());
    assert_eq!(count(&core, "SELECT count(*) FROM invoices"), 1);
    assert_eq!(count(&core, "SELECT count(*) FROM invoice_lines"), 2);
    core.with_conn(|c| c.execute_batch("DROP TRIGGER temp.boom").unwrap());
    let b = save(&core, draft(&core, None)).unwrap();
    assert!(b.number.ends_with("/0002"), "{}", b.number);
    assert!(
        core.with_conn(|c| crate::billing::numbering_gaps(c).unwrap())
            .is_empty()
    );
}

#[test]
fn saved_bills_cannot_be_edited_or_deleted_and_tampering_is_detected() {
    let (_f, core, _, _) = ready();
    let b = save(&core, draft(&core, None)).unwrap();
    core.with_conn(|c| {
        for sql in [
            "UPDATE invoices SET total_paise = 100 WHERE id = 1",
            "UPDATE invoices SET hash = 'x' WHERE id = 1",
            "UPDATE invoices SET status = 'cancelled' WHERE id = 1", // no credit note
            "DELETE FROM invoices WHERE id = 1",
            "UPDATE invoice_lines SET qty = 9",
            "DELETE FROM invoice_lines",
            "UPDATE payments SET amount_paise = 1",
            "DELETE FROM payments",
        ] {
            assert!(c.execute(sql, []).is_err(), "{sql} should fail");
        }
        // Someone with the key drops the protection and edits a line.
        c.execute_batch("DROP TRIGGER invoice_lines_immutable_u; UPDATE invoice_lines SET unit_price_paise = 1, gross_paise = 1 WHERE line_no = 1;")
            .unwrap();
        let r = crate::billing::verify_invoice_chain(c).unwrap();
        assert!(!r.ok);
        assert_eq!(r.broken_at.as_deref(), Some(b.number.as_str()));
    });
}

#[test]
fn staff_discount_above_the_limit_needs_a_manager_pin() {
    let (_f, core, staff, mgr) = ready();
    core.login(staff, STAFF_PIN).unwrap();
    let mut d = draft(&core, None);
    d.lines[0].discount = Discount::Percent(2000); // 20% on ₹250 of ₹550 ≈ 9%
    let p = core.bill_preview(&d).unwrap();
    assert!(!p.needs_approval);
    d.lines[1].discount = Discount::Percent(2000); // 20% of the whole bill
    let p = core.bill_preview(&d).unwrap();
    assert!(p.needs_approval);
    let total = p.calc.total_paise;
    let mk = |approver| SaveBillInput {
        draft: d.clone(),
        payments: vec![PaymentInput {
            mode: PaymentMode::Cash,
            amount_paise: total,
            reference: None,
        }],
        expected_total_paise: total,
        approver,
    };
    assert!(matches!(
        core.bill_save(&mk(None)),
        Err(AppError::Validation(_))
    ));
    let staff_ok = Some(Approver {
        user_id: staff,
        secret: STAFF_PIN.into(),
    });
    assert!(matches!(
        core.bill_save(&mk(staff_ok)),
        Err(AppError::Validation(_))
    ));
    let wrong = Some(Approver {
        user_id: mgr,
        secret: "000000".into(),
    });
    assert!(matches!(
        core.bill_save(&mk(wrong)),
        Err(AppError::InvalidCredentials(_))
    ));
    let good = Some(Approver {
        user_id: mgr,
        secret: MANAGER_PIN.into(),
    });
    let b = core.bill_save(&mk(good)).unwrap();
    let approved: Option<i64> = core.with_conn(|c| {
        c.query_row(
            "SELECT approved_by FROM invoices WHERE id = ?1",
            [b.id],
            |r| r.get(0),
        )
        .unwrap()
    });
    assert_eq!(approved, Some(mgr));
    assert_eq!(
        count(
            &core,
            "SELECT count(*) FROM audit_log WHERE action = 'bill.discount_override'"
        ),
        1
    );
    // The owner has no limit.
    core.login(owner_id(&core), OWNER_PIN).unwrap();
    assert!(!core.bill_preview(&d).unwrap().needs_approval);
}

#[test]
fn loyalty_reward_is_offered_on_the_milestone_and_used_once() {
    let (_f, core, _, _) = ready();
    let cid = customer(&core, "9876543210");
    past_visits(&core, cid, 4); // today is the 5th visit: salon default 5% (max ₹100)
    let p = core.bill_preview(&draft(&core, Some(cid))).unwrap();
    let offer = p.loyalty_offer.expect("5th visit reward");
    assert_eq!(offer.visit, 5);
    assert_eq!(offer.amount_paise, 2_750);
    let mut d = draft(&core, Some(cid));
    d.apply_milestone = Some(5);
    let p = core.bill_preview(&d).unwrap();
    assert_eq!(p.calc.total_paise, 52_300); // 550 − 27.50 = 522.50 → ₹523 (half up)
    assert!(!p.needs_approval, "earned rewards never need a PIN");
    let b = save(&core, d.clone()).unwrap();

    // Same day again: still the 5th visit, reward already used.
    let s = core.customer_lookup("98765 43210").unwrap().unwrap();
    assert_eq!((s.visit_number, s.visited_today), (5, true));
    assert!(
        core.bill_preview(&draft(&core, Some(cid)))
            .unwrap()
            .loyalty_offer
            .is_none()
    );
    assert!(matches!(
        core.bill_preview(&d),
        Err(AppError::Validation(_))
    ));
    save(&core, draft(&core, Some(cid))).unwrap();
    assert_eq!(
        count(
            &core,
            "SELECT count(*) FROM visits WHERE source = 'invoice'"
        ),
        1
    );

    // Cancelling the bill that used the reward gives it back.
    core.reauth(OWNER_PIN).unwrap();
    core.bill_cancel(b.id, "Wrong customer", PaymentMode::Cash)
        .unwrap();
    assert_eq!(
        count(
            &core,
            "SELECT count(*) FROM loyalty_redemptions WHERE voided = 0"
        ),
        0
    );
    assert!(
        core.bill_preview(&draft(&core, Some(cid)))
            .unwrap()
            .loyalty_offer
            .is_some()
    );
    // The second bill still counts today's visit.
    assert_eq!(
        count(
            &core,
            "SELECT count(*) FROM visits WHERE source = 'invoice'"
        ),
        1
    );
}

#[test]
fn a_second_redemption_is_impossible_even_directly() {
    let (_f, core, _, _) = ready();
    let cid = customer(&core, "9876543211");
    past_visits(&core, cid, 4);
    let mut d = draft(&core, Some(cid));
    d.apply_milestone = Some(5);
    let b = save(&core, d).unwrap();
    let uid = owner_id(&core);
    core.with_conn(|c| {
        assert!(
            c.execute(
                "INSERT INTO loyalty_redemptions (customer_id, milestone, invoice_id, amount_paise, user_id, created_at) VALUES (?1, 5, ?2, 1, ?3, 0)",
                rusqlite::params![cid, b.id, uid],
            )
            .is_err()
        );
    });
}

#[test]
fn cancel_issues_a_credit_note_and_only_managers_can_do_it() {
    let (_f, core, staff, _) = ready();
    let b = save(&core, draft(&core, None)).unwrap();
    core.login(staff, STAFF_PIN).unwrap();
    assert!(matches!(
        core.bill_cancel(b.id, "mistake", PaymentMode::Cash),
        Err(AppError::Forbidden)
    ));
    core.login(owner_id(&core), OWNER_PIN).unwrap();
    assert!(matches!(
        core.bill_cancel(b.id, "x", PaymentMode::Cash),
        Err(AppError::Validation(_))
    ));
    let cn = core
        .bill_cancel(b.id, "Customer changed mind", PaymentMode::Cash)
        .unwrap();
    assert!(cn.number.starts_with("CN/"), "{}", cn.number);
    assert_eq!(cn.total_paise, 55_000);
    assert!(matches!(
        core.bill_cancel(b.id, "again", PaymentMode::Cash),
        Err(AppError::Validation(_))
    ));
    assert!(matches!(
        core.bill_cancel(cn.id, "cancel the CN", PaymentMode::Cash),
        Err(AppError::Validation(_))
    ));
    let d = core.bill_detail(b.id).unwrap();
    assert_eq!(d.status, "cancelled");
    assert_eq!(d.cancelled_by_number.as_deref(), Some(cn.number.as_str()));
    assert!(
        core.with_conn(|c| crate::billing::verify_invoice_chain(c).unwrap())
            .ok
    );
    let today = crate::dates::ist_date(crate::db::now_unix()).iso();
    let r = core.day_report(&today).unwrap();
    assert_eq!(
        (r.sales_paise, r.refunds_paise, r.net_sales_paise),
        (55_000, 55_000, 0)
    );
    assert_eq!((r.cash_in_paise, r.cash_refunds_paise), (55_000, 55_000));
}

#[test]
fn billing_stops_if_the_clock_goes_back() {
    let (_f, core, _, _) = ready();
    save(&core, draft(&core, None)).unwrap();
    core.with_conn(|c| {
        c.execute("UPDATE clock_guard SET last_seen = last_seen + 3600", [])
            .unwrap()
    });
    match save(&core, draft(&core, None)) {
        Err(AppError::Validation(m)) => assert!(m.contains("date or time is wrong"), "{m}"),
        other => panic!("{other:?}"),
    }
    // A small drift (under 5 minutes) is tolerated.
    core.with_conn(|c| {
        c.execute(
            "UPDATE clock_guard SET last_seen = last_seen - 3600 + 120",
            [],
        )
        .unwrap()
    });
    save(&core, draft(&core, None)).unwrap();
}

#[test]
fn walk_in_bills_can_be_turned_off() {
    let (_f, core, _, _) = ready();
    core.reauth(OWNER_PIN).unwrap();
    let s = crate::setup::BillingSettings {
        allow_walkin: false,
        ..Default::default()
    };
    core.billing_settings_update(s).unwrap();
    assert!(matches!(
        core.bill_preview(&draft(&core, None)),
        Err(AppError::Validation(_))
    ));
    let cid = customer(&core, "9876543212");
    save(&core, draft(&core, Some(cid))).unwrap();
}

#[test]
fn inactive_items_and_unknown_staff_are_refused() {
    let (_f, core, _, _) = ready();
    let id = item_id(&core, "Beard Trim");
    core.catalog_set_active(id, false).unwrap();
    assert!(matches!(
        core.bill_preview(&draft(&core, None)),
        Err(AppError::Validation(_))
    ));
    let mut d = BillDraft {
        customer_id: None,
        lines: vec![line(item_id(&core, "Haircut - Men"), 1)],
        apply_milestone: None,
        offer_code: None,
        extras: Default::default(),
        buyer: None,
        place_of_supply: None,
    };
    d.lines[0].staff_id = Some(999);
    assert!(matches!(
        core.bill_preview(&d),
        Err(AppError::Validation(_))
    ));
    d.lines[0].qty = 0;
    d.lines[0].staff_id = None;
    assert!(core.bill_preview(&d).is_err());
}

#[test]
fn held_bills_and_day_close() {
    let (_f, core, _, _) = ready();
    let id = core
        .bill_park("Table 4", serde_json::json!({"lines": [1, 2]}))
        .unwrap();
    assert_eq!(core.parked_list().unwrap().len(), 1);
    assert_eq!(core.parked_take(id).unwrap()["lines"][1], 2);
    assert!(core.parked_list().unwrap().is_empty());
    assert!(core.parked_take(id).is_err());

    save(&core, draft(&core, None)).unwrap();
    let today = crate::dates::ist_date(crate::db::now_unix()).iso();
    let r = core
        .day_close(&today, 100_000, 150_000, "short ₹50")
        .unwrap();
    let c = r.closing.unwrap();
    assert_eq!((c.expected_paise, c.difference_paise), (155_000, -5_000));
    assert!(core.day_close(&today, 0, 0, "").is_err());
    assert!(core.day_close("2999-01-01", 0, 0, "").is_err());
}

#[test]
fn staff_see_only_todays_bills() {
    let (_f, core, staff, _) = ready();
    save(&core, draft(&core, None)).unwrap();
    core.login(staff, STAFF_PIN).unwrap();
    assert_eq!(core.bills_for_day(None).unwrap().len(), 1);
    assert!(matches!(
        core.bills_for_day(Some("2020-01-01")),
        Err(AppError::Forbidden)
    ));
    assert!(matches!(
        core.day_report("2020-01-01"),
        Err(AppError::Forbidden)
    ));
}
