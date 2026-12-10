//! Phase 5: business modules, role limits, reports and exports.

use super::*;
use crate::billcalc::Discount;
use crate::billing::{BillDraft, BillLineInput, PaymentInput, SaveBillInput};
use crate::catalog::{ItemInput, ItemType};
use crate::customers::CustomerInput;
use crate::dates::{self, Ymd};
use crate::modules::{AppointmentInput, BillExtras};
use crate::reports::{ExportFormat, ReportKind};
use crate::setup::PaymentMode;
use rusqlite::params;

fn ready_as(bt: BusinessType) -> (Fixture, Core, i64, i64) {
    let f = Fixture::new();
    let core = Core::open(f.dir.path(), &f.keys, bt).unwrap();
    setup_owner(&core);
    let (s, m) = add_users(&core);
    (f, core, s, m)
}

fn today() -> Ymd {
    dates::ist_date(crate::db::now_unix())
}

fn add(d: Ymd, n: i64) -> Ymd {
    dates::from_days(dates::to_days(d) + n)
}

fn item(core: &Core, name: &str, ty: ItemType, price: i64, f: impl FnOnce(&mut ItemInput)) -> i64 {
    let mut it = sample_item(name, price);
    it.item_type = ty;
    f(&mut it);
    core.catalog_create(it).unwrap().id
}

fn customer(core: &Core, phone: &str, consent: bool) -> i64 {
    core.customer_create(CustomerInput {
        phone: phone.into(),
        name: "Kiran".into(),
        marketing_consent: consent,
        ..Default::default()
    })
    .unwrap()
    .id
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

fn draft(customer_id: Option<i64>, lines: Vec<BillLineInput>) -> BillDraft {
    BillDraft {
        customer_id,
        lines,
        apply_milestone: None,
        offer_code: None,
        extras: BillExtras::default(),
        buyer: None,
        place_of_supply: None,
    }
}

fn save(core: &Core, d: BillDraft) -> crate::error::AppResult<crate::billing::SavedBill> {
    let p = core.bill_preview(&d)?;
    let total = p.calc.total_paise;
    core.bill_save(&SaveBillInput {
        draft: d,
        payments: if total > 0 {
            vec![PaymentInput {
                mode: PaymentMode::Cash,
                amount_paise: total,
                reference: None,
            }]
        } else {
            vec![]
        },
        expected_total_paise: total,
        approver: None,
    })
}

#[test]
fn gym_membership_checkins_freeze_renewal_and_cancel() {
    let (_f, core, _, _) = ready_as(BusinessType::Gym);
    let plan = item(
        &core,
        "Monthly 3-visit",
        ItemType::Membership,
        150_000,
        |i| {
            i.validity_days = Some(30);
            i.sessions = Some(3);
        },
    );
    let c = customer(&core, "9700000001", false);
    // A membership needs a customer.
    assert!(
        core.bill_preview(&draft(None, vec![line(plan, 1)]))
            .is_err()
    );
    assert!(
        core.bill_preview(&draft(Some(c), vec![line(plan, 2)]))
            .is_err()
    );
    let b = save(&core, draft(Some(c), vec![line(plan, 1)])).unwrap();
    let m = &core.memberships_for(c).unwrap()[0];
    assert_eq!(
        (m.start_on.as_str(), m.sessions_left, m.usable),
        (today().iso().as_str(), Some(3), true)
    );
    assert_eq!(m.end_on, add(today(), 29).iso());

    // Check in: one session a day.
    core.customer_checkin("9700000001").unwrap();
    core.customer_checkin("9700000001").unwrap();
    assert_eq!(core.memberships_for(c).unwrap()[0].sessions_left, Some(2));

    // Pause: check-in refused until unpaused (manager or owner only).
    core.membership_freeze(m.id, true).unwrap();
    assert!(
        matches!(core.customer_checkin("9700000001"), Err(AppError::Validation(x)) if x.contains("paused"))
    );
    core.membership_freeze(m.id, false).unwrap();

    // Renewing starts the day after the current one ends.
    save(&core, draft(Some(c), vec![line(plan, 1)])).unwrap();
    let ms = core.memberships_for(c).unwrap();
    assert_eq!(ms[1].start_on, add(today(), 30).iso());

    // Renewal reminder 7 days before the (latest) end, even without marketing consent.
    let end = Ymd::parse(&ms[1].end_on).unwrap();
    core.with_conn(|x| crate::retention::plan(&core, x, add(end, -7)).unwrap());
    let (kind, cat, body): (String, String, String) = core.with_conn(|x| {
        x.query_row(
            "SELECT kind, category, body FROM messages WHERE customer_id = ?1",
            [c],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap()
    });
    assert_eq!((kind.as_str(), cat.as_str()), ("renewal", "transactional"));
    assert!(
        body.contains("Monthly 3-visit ends on") && !body.contains("STOP") && !body.contains('%')
    );
    // Only the later membership gets a reminder (the first is followed by a renewal).
    core.with_conn(|x| crate::retention::plan(&core, x, add(today(), 22)).unwrap());
    let n: i64 = core.with_conn(|x| {
        x.query_row(
            "SELECT COUNT(*) FROM messages WHERE kind = 'renewal'",
            [],
            |r| r.get(0),
        )
        .unwrap()
    });
    assert_eq!(n, 1);

    // Cancelling the first bill cancels that membership.
    core.reauth(OWNER_PIN).unwrap();
    core.bill_cancel(b.id, "Refund requested", PaymentMode::Cash)
        .unwrap();
    assert_eq!(core.memberships_for(c).unwrap().len(), 1);
    // Today the remaining (renewal) membership hasn't started, so no check-in.
    assert!(
        matches!(core.customer_checkin("9700000001"), Err(AppError::Validation(x)) if x.contains("ended"))
    );
}

#[test]
fn salon_package_sessions_and_appointments() {
    let (_f, core, _, _) = ready();
    let haircut = core.with_conn(|x| {
        x.query_row(
            "SELECT id FROM items WHERE name = 'Haircut - Men'",
            [],
            |r| r.get::<_, i64>(0),
        )
        .unwrap()
    });
    let pack = item(
        &core,
        "2 Haircuts pack",
        ItemType::Membership,
        40_000,
        |i| {
            i.validity_days = Some(90);
            i.sessions = Some(2);
            i.covers_item_id = Some(haircut);
        },
    );
    let c = customer(&core, "9600000001", true);
    let other = customer(&core, "9600000002", true);
    save(&core, draft(Some(c), vec![line(pack, 1)])).unwrap();
    let mid = core.memberships_for(c).unwrap()[0].id;
    let mut l = line(haircut, 1);
    l.use_membership = Some(mid);
    let p = core.bill_preview(&draft(Some(c), vec![l.clone()])).unwrap();
    assert_eq!(p.calc.total_paise, 0);
    assert!(p.lines[0].name.contains("from 2 Haircuts pack"));
    assert!(
        core.bill_preview(&draft(Some(other), vec![l.clone()]))
            .is_err(),
        "not someone else's"
    );
    let mut two = l.clone();
    two.qty = 3;
    assert!(
        core.bill_preview(&draft(Some(c), vec![two])).is_err(),
        "only 2 left"
    );
    let mut disc = l.clone();
    disc.discount = Discount::Percent(1000);
    assert!(core.bill_preview(&draft(Some(c), vec![disc])).is_err());
    let used = save(&core, draft(Some(c), vec![l.clone()])).unwrap();
    assert_eq!(core.memberships_for(c).unwrap()[0].sessions_left, Some(1));
    // Cancelling the bill gives the session back.
    core.reauth(OWNER_PIN).unwrap();
    core.bill_cancel(used.id, "Wrong customer", PaymentMode::Cash)
        .unwrap();
    assert_eq!(core.memberships_for(c).unwrap()[0].sessions_left, Some(2));

    // Appointments: no double booking of the same staff member.
    let owner = owner_id(&core);
    let day = add(today(), 2);
    let a = |start: i64| AppointmentInput {
        customer_id: c,
        item_id: Some(haircut),
        staff_id: Some(owner),
        date: day.iso(),
        start_min: start,
        duration_min: Some(30),
    };
    let id = core.appointment_book(a(11 * 60)).unwrap();
    assert!(core.appointment_book(a(11 * 60 + 15)).is_err());
    core.appointment_book(a(11 * 60 + 30)).unwrap();
    assert!(
        core.appointment_book(AppointmentInput {
            date: add(today(), -1).iso(),
            ..a(600)
        })
        .is_err()
    );
    assert_eq!(core.appointments_for_day(&day.iso()).unwrap().len(), 2);
    // Reminder the day before; cancelling the appointment cancels it.
    core.with_conn(|x| crate::retention::plan(&core, x, add(day, -1)).unwrap());
    let n: i64 = core.with_conn(|x| {
        x.query_row(
            "SELECT COUNT(*) FROM messages WHERE kind = 'appointment' AND status = 'queued'",
            [],
            |r| r.get(0),
        )
        .unwrap()
    });
    assert_eq!(n, 2);
    core.appointment_set_status(id, "cancelled").unwrap();
    let n: i64 = core.with_conn(|x| {
        x.query_row(
            "SELECT COUNT(*) FROM messages WHERE kind = 'appointment' AND status = 'queued'",
            [],
            |r| r.get(0),
        )
        .unwrap()
    });
    assert_eq!(n, 1);
}

#[test]
fn boutique_stock_tokens_and_alterations() {
    let (_f, core, staff, _) = ready_as(BusinessType::Boutique);
    let kurta = item(&core, "Kurta", ItemType::Product, 99_900, |i| {
        i.stock = Some(2);
        i.low_stock_at = Some(1);
    });
    let c = customer(&core, "9500000001", false);
    assert!(
        matches!(core.bill_preview(&draft(None, vec![line(kurta, 3)])), Err(AppError::Validation(m)) if m.contains("Only 2"))
    );
    let b = save(&core, draft(Some(c), vec![line(kurta, 2)])).unwrap();
    let s = core.stock_list().unwrap();
    assert_eq!((s[0].stock, s[0].low), (0, true));
    assert!(
        matches!(core.bill_preview(&draft(None, vec![line(kurta, 1)])), Err(AppError::Validation(m)) if m.contains("out of stock"))
    );
    // Editing the item's price doesn't overwrite the stock count.
    let mut it = core
        .catalog_list(false)
        .unwrap()
        .into_iter()
        .find(|i| i.id == kurta)
        .unwrap()
        .input;
    it.price_paise = 109_900;
    it.stock = Some(50);
    core.catalog_update(kurta, it).unwrap();
    assert_eq!(core.stock_list().unwrap()[0].stock, 0);
    // A return (credit note) puts it back.
    core.reauth(OWNER_PIN).unwrap();
    core.bill_cancel(b.id, "Exchange", PaymentMode::Cash)
        .unwrap();
    assert_eq!(core.stock_list().unwrap()[0].stock, 2);
    // Adjusting needs a reason, and staff can't.
    assert!(core.stock_adjust(kurta, None, 5, "").is_err());
    core.stock_adjust(kurta, None, 5, "Counted the shelf")
        .unwrap();
    let net: i64 = core.with_conn(|x| {
        x.query_row(
            "SELECT SUM(change) FROM stock_movements WHERE item_id = ?1",
            [kurta],
            |r| r.get(0),
        )
        .unwrap()
    });
    assert_eq!(net, 3, "-2 sold, +2 returned, +3 adjusted (2 → 5)");
    // Table tokens are a café thing.
    let mut d = draft(Some(c), vec![line(kurta, 1)]);
    d.extras.table_token = Some("T4".into());
    assert!(matches!(core.bill_preview(&d), Err(AppError::Forbidden)));
    // Alteration ready date → reminder that day.
    let mut d = draft(Some(c), vec![line(kurta, 1)]);
    d.extras.alteration_due = Some(add(today(), 3).iso());
    let b = save(&core, d).unwrap();
    assert_eq!(
        core.bill_detail(b.id).unwrap().extras.alteration_due,
        Some(add(today(), 3).iso())
    );
    core.with_conn(|x| crate::retention::plan(&core, x, add(today(), 3)).unwrap());
    let body: String = core.with_conn(|x| {
        x.query_row(
            "SELECT body FROM messages WHERE kind = 'alteration'",
            [],
            |r| r.get(0),
        )
        .unwrap()
    });
    assert!(body.contains("ready for pickup"));
    core.login(staff, STAFF_PIN).unwrap();
    assert!(matches!(
        core.stock_adjust(kurta, None, 9, "because"),
        Err(AppError::Forbidden)
    ));
}

#[test]
fn clinic_follow_up_reminder_has_no_health_details() {
    let (_f, core, _, _) = ready_as(BusinessType::Clinic);
    let consult = item(&core, "Consultation", ItemType::Service, 50_000, |i| {
        i.gst_rate_bp = 0
    });
    let c = customer(&core, "9400000001", false);
    let mut d = draft(None, vec![line(consult, 1)]);
    d.extras.follow_up_on = Some(add(today(), 14).iso());
    assert!(core.bill_preview(&d).is_err(), "needs the patient's number");
    d.customer_id = Some(c);
    d.extras.follow_up_on = Some(today().iso());
    assert!(core.bill_preview(&d).is_err(), "must be in the future");
    d.extras.follow_up_on = Some(add(today(), 14).iso());
    save(&core, d).unwrap();
    core.with_conn(|x| crate::retention::plan(&core, x, add(today(), 14)).unwrap());
    let (body, cat): (String, String) = core.with_conn(|x| {
        x.query_row(
            "SELECT body, category FROM messages WHERE kind = 'followup'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap()
    });
    assert_eq!(
        body,
        "Your follow-up visit at Glow Salon is due.".replace(
            "Glow Salon",
            &core.business_details().unwrap().unwrap().name
        )
    );
    assert_eq!(cat, "transactional");
    // Opted-out patients get nothing.
    core.customer_set_consent(c, false).unwrap();
    let mut d2 = draft(Some(c), vec![line(consult, 1)]);
    d2.extras.follow_up_on = Some(add(today(), 20).iso());
    save(&core, d2).unwrap();
    core.with_conn(|x| crate::retention::plan(&core, x, add(today(), 20)).unwrap());
    let n: i64 = core.with_conn(|x| {
        x.query_row(
            "SELECT COUNT(*) FROM messages WHERE kind = 'followup'",
            [],
            |r| r.get(0),
        )
        .unwrap()
    });
    assert_eq!(n, 1);
}

#[test]
fn staff_limits_birthday_changes_and_new_customer_rate() {
    let (_f, core, staff, _) = ready();
    let c = core
        .customer_create(CustomerInput {
            phone: "9300000000".into(),
            name: "Asha".into(),
            dob_day: Some(5),
            dob_month: Some(6),
            ..Default::default()
        })
        .unwrap()
        .id;
    core.login(staff, STAFF_PIN).unwrap();
    let edit = |d: u32| crate::crm::CustomerEdit {
        name: "Asha".into(),
        dob_day: Some(d),
        dob_month: Some(6),
        dob_year: None,
        anniversary_day: None,
        anniversary_month: None,
        notes: String::new(),
    };
    assert!(
        core.customer_update(c, edit(5)).is_ok(),
        "unchanged is fine"
    );
    assert!(
        core.customer_update(c, edit(6)).is_err(),
        "staff can't change a saved birthday"
    );
    for i in 0..crate::customers::STAFF_DAILY_NEW_CUSTOMERS {
        customer(&core, &format!("93000{:05}", i + 1), false);
    }
    assert!(
        core.customer_create(CustomerInput {
            phone: "9399999999".into(),
            name: "X".into(),
            ..Default::default()
        })
        .is_err()
    );
    core.login(owner_id(&core), OWNER_PIN).unwrap();
    core.customer_update(c, edit(6)).unwrap();
    let n: i64 = core.with_conn(|x| {
        x.query_row(
            "SELECT COUNT(*) FROM audit_log WHERE action = 'customer.dob_changed'",
            [],
            |r| r.get(0),
        )
        .unwrap()
    });
    assert_eq!(n, 1);
    // Staff can't see reports, only their own day.
    core.login(staff, STAFF_PIN).unwrap();
    assert!(matches!(
        core.report(ReportKind::SalesByDay, &today().iso(), &today().iso()),
        Err(AppError::Forbidden)
    ));
    assert!(core.my_day().is_ok());
}

#[test]
fn reports_and_safe_exports() {
    let (_f, core, _, mgr) = ready();
    let haircut = core.with_conn(|x| {
        x.query_row(
            "SELECT id FROM items WHERE name = 'Haircut - Men'",
            [],
            |r| r.get::<_, i64>(0),
        )
        .unwrap()
    });
    let c = core.customer_create(CustomerInput {
        phone: "9200000001".into(),
        name: "=cmd|' /C calc'!A0".into(),
        ..Default::default()
    });
    // Names that look like formulas are refused at entry anyway…
    assert!(c.is_err());
    let c = core
        .customer_create(CustomerInput {
            phone: "9200000001".into(),
            name: "- Ravi".into(),
            ..Default::default()
        })
        .unwrap()
        .id;
    let b = save(&core, draft(Some(c), vec![line(haircut, 2)])).unwrap();
    core.reauth(OWNER_PIN).unwrap();
    core.bill_cancel(b.id, "Mistake", PaymentMode::Cash)
        .unwrap();
    save(&core, draft(Some(c), vec![line(haircut, 1)])).unwrap();
    let t = today().iso();
    let r = core.report(ReportKind::SalesByDay, &t, &t).unwrap();
    // 2 bills (the cancelled one still counts as issued) and net = one haircut.
    assert_eq!(r.rows[0][1], crate::reports::Cell::Int(2));
    assert_eq!(r.rows[0][5], crate::reports::Cell::Int(25_000));
    assert!(
        core.report(ReportKind::SalesByDay, "2024-01-01", &t)
            .is_err(),
        "over a year"
    );
    // Customer list: owner, PIN re-entry, logged; managers can't.
    core.login(mgr, MANAGER_PIN).unwrap();
    assert!(matches!(
        core.report_export(ReportKind::CustomerList, &t, &t, ExportFormat::Csv),
        Err(AppError::Forbidden)
    ));
    assert!(
        core.report_export(ReportKind::SalesByItem, &t, &t, ExportFormat::Xlsx)
            .is_ok()
    );
    core.login(owner_id(&core), OWNER_PIN).unwrap();
    assert!(matches!(
        core.report_export(ReportKind::CustomerList, &t, &t, ExportFormat::Csv),
        Err(AppError::ReauthRequired)
    ));
    core.reauth(OWNER_PIN).unwrap();
    let f = core
        .report_export(ReportKind::CustomerList, &t, &t, ExportFormat::Csv)
        .unwrap();
    let csv = String::from_utf8(f.bytes).unwrap();
    assert!(csv.contains("'- Ravi,'+919200000001"), "{csv}");
    let logged: i64 = core.with_conn(|x| {
        x.query_row(
            "SELECT COUNT(*) FROM audit_log WHERE action = 'report.exported'",
            [],
            |r| r.get(0),
        )
        .unwrap()
    });
    assert_eq!(logged, 2);
    let d = core.dashboard().unwrap();
    assert_eq!((d.bills, d.sales_paise), (2, 25_000));
}

#[test]
fn offers_and_loyalty_dont_stack_unless_allowed() {
    let (_f, core, _, _) = ready();
    let haircut = core.with_conn(|x| {
        x.query_row(
            "SELECT id FROM items WHERE name = 'Haircut - Men'",
            [],
            |r| r.get::<_, i64>(0),
        )
        .unwrap()
    });
    let c = customer(&core, "9100000001", true);
    core.with_conn(|x| {
        for k in 1..=4 {
            x.execute("INSERT INTO visits (customer_id, date, source) VALUES (?1, date('now', ?2), 'checkin')", params![c, format!("-{} days", k * 5)]).unwrap();
        }
        x.execute(
            "INSERT INTO offers (code, customer_id, kind, reward_json, label, valid_from, valid_to, created_at)
             VALUES ('WTEST01', ?1, 'winback', '{\"kind\":\"flat\",\"valuePaise\":5000,\"maxPaise\":5000}', '₹50 off', date('now', '-1 day'), date('now', '+5 day'), 0)",
            [c],
        )
        .unwrap();
    });
    let mut d = draft(Some(c), vec![line(haircut, 1)]);
    d.apply_milestone = Some(5);
    d.offer_code = Some("WTEST01".into());
    assert!(
        matches!(core.bill_preview(&d), Err(AppError::Validation(m)) if m.contains("not both"))
    );
    core.reauth(OWNER_PIN).unwrap();
    let s = crate::setup::BillingSettings {
        allow_offer_stacking: true,
        ..Default::default()
    };
    core.billing_settings_update(s).unwrap();
    assert!(core.bill_preview(&d).is_ok());
}
