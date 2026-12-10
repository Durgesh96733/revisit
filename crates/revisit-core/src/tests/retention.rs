//! Phase 4: retention engine, offers, consent, the message queue (assisted
//! and Cloud API) and erasure.

use super::*;
use crate::billcalc::Discount;
use crate::billing::{BillDraft, BillLineInput, PaymentInput, SaveBillInput};
use crate::crm::CustomerFilter;
use crate::customers::CustomerInput;
use crate::dates::{self, Ymd};
use crate::messaging::{CloudRequest, CloudResponse, CloudTransport};
use crate::retention::{self, CloudSetup, MemorySecretStore, SecretStore, Status};
use crate::setup::{MessagingMode, MessagingSettings, PaymentMode};
use rusqlite::params;
use std::sync::Mutex;

fn d(s: &str) -> Ymd {
    Ymd::parse(s).unwrap()
}

fn add(day: Ymd, n: i64) -> Ymd {
    dates::from_days(dates::to_days(day) + n)
}

fn new_customer(
    core: &Core,
    phone: &str,
    name: &str,
    consent: bool,
    dob: Option<(u32, u32)>,
) -> i64 {
    core.customer_create(CustomerInput {
        phone: phone.into(),
        name: name.into(),
        marketing_consent: consent,
        dob_day: dob.map(|x| x.0),
        dob_month: dob.map(|x| x.1),
        ..Default::default()
    })
    .unwrap()
    .id
}

fn visit(core: &Core, cid: i64, day: Ymd) {
    core.with_conn(|c| {
        c.execute(
            "INSERT INTO visits (customer_id, date, source) VALUES (?1, ?2, 'checkin') ON CONFLICT DO NOTHING",
            params![cid, day.iso()],
        )
        .unwrap()
    });
}

fn plan(core: &Core, day: Ymd) -> retention::PlanResult {
    core.with_conn(|c| retention::plan(core, c, day).unwrap())
}

/// Send every queued message for `day` at noon (as if staff pressed Send).
fn send_all(core: &Core, day: Ymd, user: i64) -> usize {
    core.with_conn(|c| {
        let ids: Vec<i64> = c
            .prepare("SELECT id FROM messages WHERE status = 'queued' AND due_on = ?1")
            .unwrap()
            .query_map([day.iso()], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        for id in &ids {
            c.execute(
                "UPDATE messages SET status = 'opened', mode = 'assisted' WHERE id = ?1",
                [id],
            )
            .unwrap();
            retention::mark_sent(c, *id, dates::ist_midnight(day) + 12 * 3600, user).unwrap();
        }
        ids.len()
    })
}

fn messages_for(core: &Core, cid: i64) -> Vec<(String, String, String)> {
    core.with_conn(|c| {
        c.prepare("SELECT kind, status, due_on FROM messages WHERE customer_id = ?1 ORDER BY id")
            .unwrap()
            .query_map([cid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    })
}

fn status_of(core: &Core, cid: i64, day: Ymd) -> Status {
    core.with_conn(|c| {
        let s = retention::retention_settings(core, c).unwrap();
        let v: Vec<Ymd> = c
            .prepare("SELECT date FROM visits WHERE customer_id = ?1 AND date <= ?2 ORDER BY date")
            .unwrap()
            .query_map(params![cid, day.iso()], |r| r.get::<_, String>(0))
            .unwrap()
            .map(|x| Ymd::parse(&x.unwrap()).unwrap())
            .collect();
        let last = v.last().unwrap().iso();
        let lapsed = c
            .query_row(
                "SELECT 1 FROM lapse_episodes WHERE customer_id = ?1 AND last_visit = ?2 AND outcome = 'lapsed' AND closed_on <= ?3",
                params![cid, last, day.iso()],
                |_| Ok(()),
            )
            .is_ok();
        retention::compute(&v, day, &s, lapsed).status
    })
}

/// Acceptance: a simulated 6-month history gives the right lists, and no
/// message ever goes to a customer without consent or who opted out.
#[test]
fn six_month_simulation() {
    let (_f, core, _, _) = ready();
    let owner = owner_id(&core);
    // Salon defaults: regular = 3 visits in 120 days, win-back at 45 days
    // (or 1.5 × usual gap), 15% off for 14 days, 2 nudges 30 days apart,
    // lapsed 30 days after the second.
    let start = d("2026-09-01");
    let steady = new_customer(&core, "9800000001", "Steady", true, None); // every 14 days, forever
    let leaver = new_customer(&core, "9800000002", "Leaver", true, None); // every 20 days, stops after day 60
    let returner = new_customer(&core, "9800000003", "Returner", true, None); // stops, comes back after 1st nudge
    let silent = new_customer(&core, "9800000004", "Silent", false, Some((15, 11))); // no consent, stops
    let optout = new_customer(&core, "9800000005", "Optout", true, None); // stops, opts out after 1st nudge
    let bday = new_customer(&core, "9800000006", "Bday", true, Some((29, 2))); // Feb 29 birthday
    let once = new_customer(&core, "9800000007", "Once", true, None); // one visit only

    let mut first_nudge_leaver = None;
    for i in 0..=210 {
        let day = add(start, i);
        if i % 14 == 0 {
            visit(&core, steady, day);
        }
        if i % 20 == 0 && i <= 60 {
            visit(&core, leaver, day);
        }
        if (i % 20 == 0 && i <= 60) || i == 120 {
            visit(&core, returner, day);
        }
        if i % 20 == 0 && i <= 40 {
            visit(&core, silent, day);
            visit(&core, optout, day);
        }
        if i % 30 == 0 && i <= 90 {
            visit(&core, bday, day);
        }
        if i == 0 {
            visit(&core, once, day);
        }
        if day == d("2026-12-15") {
            core.customer_set_consent(optout, false).unwrap();
        }
        plan(&core, day);
        if first_nudge_leaver.is_none()
            && messages_for(&core, leaver).iter().any(|m| m.0 == "winback")
        {
            first_nudge_leaver = Some(day);
        }
        send_all(&core, day, owner);
    }

    // Steady customer: never nudged, still active.
    assert!(
        messages_for(&core, steady).is_empty(),
        "{:?}",
        messages_for(&core, steady)
    );
    assert!(matches!(
        status_of(&core, steady, add(start, 210)),
        Status::Active | Status::AtRisk
    ));

    // Leaver: last visit day 60 (Oct 31), usual gap 20 → at risk after
    // Nov 20, overdue at 45 days (Dec 15), 2nd nudge 30 days later (Jan 14),
    // lapsed 30 days after that (Feb 13). Exactly two win-backs.
    assert_eq!(status_of(&core, leaver, d("2026-11-20")), Status::Active);
    assert_eq!(status_of(&core, leaver, d("2026-11-21")), Status::AtRisk);
    assert_eq!(first_nudge_leaver, Some(d("2026-12-15")));
    let m = messages_for(&core, leaver);
    assert_eq!(
        m,
        vec![
            ("winback".into(), "sent".into(), "2026-12-15".into()),
            ("winback".into(), "sent".into(), "2027-01-14".into()),
        ]
    );
    assert_eq!(status_of(&core, leaver, d("2027-02-12")), Status::Overdue);
    assert_eq!(status_of(&core, leaver, d("2027-02-13")), Status::Lapsed);

    // Returner came back after the first nudge: one win-back, episode closed as returned.
    // (Later they drift away again, which starts a new absence.)
    let m = messages_for(&core, returner);
    assert_eq!(
        m.iter()
            .filter(|x| x.0 == "winback" && x.2.as_str() < "2026-12-30")
            .count(),
        1,
        "{m:?}"
    );
    let outcome: String = core.with_conn(|c| {
        c.query_row(
            "SELECT outcome FROM lapse_episodes WHERE customer_id = ?1 ORDER BY id LIMIT 1",
            [returner],
            |r| r.get(0),
        )
        .unwrap()
    });
    assert_eq!(outcome, "returned");

    // No consent: never messaged (not even the birthday), but still tracked.
    assert!(messages_for(&core, silent).is_empty());
    assert_eq!(status_of(&core, silent, add(start, 210)), Status::Lapsed);

    // Opted out after the first nudge: nothing after that.
    let m = messages_for(&core, optout);
    assert_eq!(m.iter().filter(|x| x.1 == "sent").count(), 1, "{m:?}");
    assert!(m.iter().all(|x| x.1 != "queued"));

    // Feb 29 birthday → greeted on Feb 28 2027, exactly once.
    let m = messages_for(&core, bday);
    let b: Vec<_> = m.iter().filter(|x| x.0 == "birthday").collect();
    assert_eq!(b.len(), 1, "{m:?}");
    assert_eq!(b[0].2, "2027-02-28");

    // One-visit customer: nudged when overdue like anyone else.
    assert!(messages_for(&core, once).iter().any(|x| x.0 == "winback"));

    // Global rule: no marketing message to anyone without consent, ever.
    let bad: i64 = core.with_conn(|c| {
        c.query_row(
            "SELECT COUNT(*) FROM messages m JOIN customers c ON c.id = m.customer_id
             WHERE m.category = 'marketing' AND m.status IN ('sent', 'opened', 'queued')
               AND NOT EXISTS (SELECT 1 FROM consent_events e WHERE e.customer_id = c.id AND e.consent = 1)",
            [],
            |r| r.get(0),
        )
        .unwrap()
    });
    assert_eq!(bad, 0);
    // And nothing was sent to the opted-out customer after they opted out.
    let after: i64 = core.with_conn(|c| {
        c.query_row(
            "SELECT COUNT(*) FROM messages WHERE customer_id = ?1 AND status = 'sent' AND sent_at >= ?2",
            params![optout, dates::ist_midnight(d("2026-12-15"))],
            |r| r.get(0),
        )
        .unwrap()
    });
    assert_eq!(after, 0);
    // At most one win-back per customer per 30 days.
    let close: i64 = core.with_conn(|c| {
        c.query_row(
            "SELECT COUNT(*) FROM messages a JOIN messages b ON a.customer_id = b.customer_id AND a.id < b.id
             WHERE a.kind = 'winback' AND b.kind = 'winback' AND a.status = 'sent' AND b.status = 'sent'
               AND b.sent_at - a.sent_at < 30 * 86400",
            [],
            |r| r.get(0),
        )
        .unwrap()
    });
    assert_eq!(close, 0);
}

#[test]
fn the_database_refuses_marketing_without_consent() {
    let (_f, core, _, _) = ready();
    let c = new_customer(&core, "9811111111", "NoConsent", false, None);
    core.with_conn(|conn| {
        let r = conn.execute(
            "INSERT INTO messages (customer_id, to_e164, kind, category, body, due_on, created_at)
             VALUES (?1, '+919811111111', 'winback', 'marketing', 'hi', '2026-12-10', 0)",
            [c],
        );
        assert!(r.is_err(), "trigger must block");
        // A sent message can't be edited or deleted.
    });
    let y = new_customer(&core, "9811111112", "Yes", true, None);
    core.with_conn(|conn| {
        conn.execute(
            "INSERT INTO messages (customer_id, to_e164, kind, category, body, due_on, created_at, status)
             VALUES (?1, '+919811111112', 'winback', 'marketing', 'hi', '2026-12-10', 0, 'queued')",
            [y],
        )
        .unwrap();
    });
    core.customer_set_consent(y, false).unwrap();
    core.with_conn(|conn| {
        let st: String = conn
            .query_row(
                "SELECT status FROM messages WHERE customer_id = ?1",
                [y],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(st, "cancelled");
        assert!(
            conn.execute(
                "UPDATE messages SET status = 'sent' WHERE customer_id = ?1",
                [y]
            )
            .is_err()
        );
        assert!(conn.execute("DELETE FROM messages", []).is_err());
    });
}

/// A 1-minute quiet window two hours from now, so "now" is never quiet.
fn open_hours() -> MessagingSettings {
    let now_min = ((crate::db::now_unix() + dates::IST_OFFSET_SECS).rem_euclid(86_400) / 60) as u16;
    MessagingSettings {
        quiet_start_min: (now_min + 120) % 1440,
        quiet_end_min: (now_min + 121) % 1440,
        ..Default::default()
    }
}

fn no_quiet_hours(core: &Core) {
    core.reauth(OWNER_PIN).unwrap();
    core.messaging_settings_update(open_hours()).unwrap();
}

/// Customer who is overdue today (last visit 60 days ago).
fn overdue_customer(core: &Core, phone: &str, consent: bool) -> i64 {
    let today = dates::ist_date(crate::db::now_unix());
    let c = new_customer(core, phone, "Priya", consent, None);
    for k in [100, 80, 60] {
        visit(core, c, add(today, -k));
    }
    c
}

#[test]
fn assisted_send_flow_and_rules() {
    let (_f, core, staff, _) = ready();
    no_quiet_hours(&core);
    let c = overdue_customer(&core, "9822222222", true);
    let _x = overdue_customer(&core, "9822222223", false);
    core.login(staff, STAFF_PIN).unwrap();
    let q = core.messages_queue().unwrap();
    assert_eq!(q.items.len(), 1, "only the consenting customer is queued");
    let item = &q.items[0];
    assert_eq!(item.customer_id, Some(c));
    assert!(
        item.body.contains("Priya")
            && item.body.contains("15% off")
            && item.body.ends_with("Reply STOP to stop offers.")
    );
    // Must open WhatsApp before marking sent.
    assert!(core.message_mark(item.id, true).is_err());
    let link = core.message_open(item.id).unwrap();
    assert!(
        link.starts_with("https://wa.me/919822222222?text=Hi%20Priya"),
        "{link}"
    );
    assert!(crate::messaging::is_allowed_link(&link));
    core.message_mark(item.id, true).unwrap();
    assert!(core.message_mark(item.id, false).is_err(), "sent is final");
    // Planning again the same day adds nothing.
    assert!(
        core.messages_queue()
            .unwrap()
            .items
            .iter()
            .all(|i| i.status == "sent")
    );
    // The offer is waiting at the counter for this customer only.
    let nudges: i64 = core.with_conn(|x| {
        x.query_row(
            "SELECT nudges FROM lapse_episodes WHERE customer_id = ?1",
            [c],
            |r| r.get(0),
        )
        .unwrap()
    });
    assert_eq!(nudges, 1);
}

#[test]
fn quiet_hours_and_daily_cap_are_enforced_in_the_backend() {
    let (_f, core, _, _) = ready();
    core.reauth(OWNER_PIN).unwrap();
    // Quiet from 1 minute ago until 2 hours from now.
    let now_min = ((crate::db::now_unix() + dates::IST_OFFSET_SECS).rem_euclid(86_400) / 60) as u16;
    core.messaging_settings_update(MessagingSettings {
        quiet_start_min: (now_min + 1439) % 1440,
        quiet_end_min: (now_min + 120) % 1440,
        ..Default::default()
    })
    .unwrap();
    overdue_customer(&core, "9833333331", true);
    let q = core.messages_queue().unwrap();
    assert!(q.quiet_now);
    let r = core.message_open(q.items[0].id);
    assert!(matches!(r, Err(AppError::Validation(m)) if m.contains("quiet hours")));
    // Daily cap of 1.
    no_quiet_hours(&core);
    let mut s = core.retention_settings_get().unwrap();
    s.daily_cap = 1;
    core.retention_settings_update(s).unwrap();
    overdue_customer(&core, "9833333332", true);
    let q = core.messages_queue().unwrap();
    let queued: Vec<_> = q.items.iter().filter(|i| i.status == "queued").collect();
    assert_eq!(queued.len(), 1, "planner stops at the cap");
    let id = queued[0].id;
    core.message_open(id).unwrap();
    core.message_mark(id, true).unwrap();
    // Force a second queued message and try to open it: refused by the cap.
    let other = core.with_conn(|c| {
        c.query_row(
            "SELECT id FROM customers WHERE phone_e164 = '+919833333332'",
            [],
            |r| r.get::<_, i64>(0),
        )
        .unwrap()
    });
    let other_msg = core.with_conn(|c| {
        c.execute(
            "INSERT INTO messages (customer_id, to_e164, kind, category, body, due_on, created_at)
             VALUES (?1, '+919833333332', 'birthday', 'marketing', 'hi', ?2, 0)",
            params![other, dates::ist_date(crate::db::now_unix()).iso()],
        )
        .unwrap();
        c.last_insert_rowid()
    });
    let r = core.message_open(other_msg);
    assert!(
        matches!(r, Err(AppError::Validation(m)) if m.contains("limit")),
        "cap"
    );
}

#[test]
fn winback_offer_is_single_use_and_customer_bound() {
    let (_f, core, _, _) = ready();
    no_quiet_hours(&core);
    let c = overdue_customer(&core, "9844444444", true);
    let other = new_customer(&core, "9844444445", "Other", true, None);
    let q = core.messages_queue().unwrap();
    core.message_open(q.items[0].id).unwrap();
    core.message_mark(q.items[0].id, true).unwrap();
    let item = core.with_conn(|x| {
        x.query_row(
            "SELECT id FROM items WHERE name = 'Haircut - Men'",
            [],
            |r| r.get::<_, i64>(0),
        )
        .unwrap()
    });
    let draft = |cust: i64, code: Option<String>| BillDraft {
        customer_id: Some(cust),
        lines: vec![BillLineInput {
            item_id: item,
            variant: None,
            qty: 2,
            discount: Discount::None,
            staff_id: None,
            use_membership: None,
        }],
        apply_milestone: None,
        offer_code: code,
        extras: Default::default(),
        buyer: None,
        place_of_supply: None,
    };
    let p = core.bill_preview(&draft(c, None)).unwrap();
    assert_eq!(p.offers_available.len(), 1);
    let code = p.offers_available[0].code.clone();
    assert_eq!(p.offers_available[0].amount_paise, 7_500); // 15% of ₹500
    // Not for someone else.
    assert!(
        core.bill_preview(&draft(other, Some(code.clone())))
            .is_err()
    );
    let p = core
        .bill_preview(&draft(c, Some(code.to_lowercase())))
        .unwrap();
    assert_eq!(p.offer_applied_paise, 7_500);
    assert!(!p.needs_approval);
    let total = p.calc.total_paise;
    let save = |code: Option<String>, total| {
        core.bill_save(&SaveBillInput {
            draft: draft(c, code),
            payments: vec![PaymentInput {
                mode: PaymentMode::Cash,
                amount_paise: total,
                reference: None,
            }],
            expected_total_paise: total,
            approver: None,
        })
    };
    let b = save(Some(code.clone()), total).unwrap();
    assert!(save(Some(code.clone()), total).is_err(), "used once");
    let detail = core.bill_detail(b.id).unwrap();
    assert_eq!(detail.offer_paise, 7_500);
    assert!(detail.offer_label.unwrap().contains(&code));
    // Revenue recovered counts this customer.
    let r = core.weekly_report().unwrap();
    assert_eq!((r.nudges_sent, r.came_back), (1, 1));
    assert_eq!(r.revenue_recovered_paise, total);
    // Cancelling the bill gives the offer back.
    core.bill_cancel(b.id, "Wrong items", PaymentMode::Cash)
        .unwrap();
    assert_eq!(
        core.bill_preview(&draft(c, None))
            .unwrap()
            .offers_available
            .len(),
        1
    );
}

#[derive(Default)]
struct FakeMeta {
    calls: Mutex<Vec<(String, Option<serde_json::Value>)>>,
    answers: Mutex<Vec<(u16, &'static str)>>,
}

impl CloudTransport for FakeMeta {
    fn call(&self, req: &CloudRequest) -> Result<CloudResponse, String> {
        self.calls
            .lock()
            .unwrap()
            .push((req.path.clone(), req.body.clone()));
        let mut a = self.answers.lock().unwrap();
        // (No request details in the message: they include account ids.)
        assert!(!a.is_empty(), "unexpected extra call to Meta");
        let (status, body) = a.remove(0);
        Ok(CloudResponse {
            status,
            body: body.into(),
        })
    }
}

#[test]
fn cloud_api_mode() {
    let (_f, core, _, _) = ready();
    no_quiet_hours(&core);
    let secrets = MemorySecretStore::default();
    let meta = FakeMeta::default();
    let token = "EAAGtestTOKENabc123XYZ";
    // Can't switch to automatic before connecting.
    assert!(
        core.messaging_settings_update(MessagingSettings {
            mode: MessagingMode::Automatic,
            ..open_hours()
        })
        .is_err()
    );
    let setup = |tok: &str| CloudSetup {
        phone_number_id: "1234567890".into(),
        waba_id: "9876543210".into(),
        language: "en".into(),
        template_winback: "winback_offer".into(),
        template_birthday: "birthday_wish".into(),
        template_anniversary: String::new(),
        template_report: String::new(),
        template_reminder: String::new(),
        token: tok.into(),
    };
    meta.answers
        .lock()
        .unwrap()
        .push((401, r#"{"error":{"code":190}}"#));
    assert!(core.cloud_connect(setup(token), &meta, &secrets).is_err());
    assert!(
        secrets.get().unwrap().is_none(),
        "rejected token isn't stored"
    );
    meta.answers
        .lock()
        .unwrap()
        .push((200, r#"{"display_phone_number":"+91 98220 12345"}"#));
    let cfg = core.cloud_connect(setup(token), &meta, &secrets).unwrap();
    assert_eq!(cfg.token_hint, "3XYZ");
    assert_eq!(
        meta.calls.lock().unwrap()[1].0,
        "1234567890?fields=display_phone_number"
    );
    core.messaging_settings_update(MessagingSettings {
        mode: MessagingMode::Automatic,
        ..open_hours()
    })
    .unwrap();
    // The token is nowhere in the database.
    let leaked: i64 = core.with_conn(|c| {
        c.query_row(
            "SELECT (SELECT COUNT(*) FROM settings WHERE value LIKE '%' || ?1 || '%') + (SELECT COUNT(*) FROM audit_log WHERE details_json LIKE '%' || ?1 || '%')",
            [token],
            |r| r.get(0),
        )
        .unwrap()
    });
    assert_eq!(leaked, 0);

    let a = overdue_customer(&core, "9855555551", true);
    let b = overdue_customer(&core, "9855555552", true);
    let c = overdue_customer(&core, "9855555553", true);
    let _no = overdue_customer(&core, "9855555554", false);
    meta.calls.lock().unwrap().clear();
    meta.answers.lock().unwrap().extend([
        (200, r#"{"messages":[{"id":"wamid.A"}]}"#),
        (400, r#"{"error":{"code":131026}}"#),
        (429, "{}"),
    ]);
    let s = core.messages_send_due(&meta, &secrets).unwrap();
    assert_eq!((s.sent, s.failed, s.retry_later), (1, 1, 1));
    let calls = meta.calls.lock().unwrap().clone();
    assert_eq!(
        calls.len(),
        3,
        "never called for the customer without consent"
    );
    let body = calls[0].1.clone().unwrap();
    assert_eq!(body["template"]["name"], "winback_offer");
    assert_eq!(body["to"], "919855555551");
    let st = |id: i64| {
        core.with_conn(|x| {
            x.query_row(
                "SELECT status FROM messages WHERE customer_id = ?1",
                [id],
                |r| r.get::<_, String>(0),
            )
            .unwrap()
        })
    };
    assert_eq!(
        (st(a).as_str(), st(b).as_str(), st(c).as_str()),
        ("sent", "failed", "queued")
    );
    // The retry waits (back-off), so sending again now does nothing.
    let s = core.messages_send_due(&meta, &secrets).unwrap();
    assert_eq!(s.sent + s.failed + s.retry_later, 0);
    // An expired token pauses sending until the owner fixes it.
    core.with_conn(|x| {
        x.execute(
            "UPDATE messages SET next_try_at = NULL WHERE customer_id = ?1",
            [c],
        )
        .unwrap()
    });
    meta.answers
        .lock()
        .unwrap()
        .push((401, r#"{"error":{"code":190}}"#));
    let s = core.messages_send_due(&meta, &secrets).unwrap();
    assert!(s.stopped.unwrap().contains("token"));
    assert!(core.messages_send_due(&meta, &secrets).is_err(), "paused");
    assert_eq!(st(c), "queued");
}

#[test]
fn erase_customer_keeps_tax_records_but_no_personal_data() {
    let (_f, core, staff, _) = ready();
    no_quiet_hours(&core);
    let c = overdue_customer(&core, "9866666666", true);
    let q = core.messages_queue().unwrap();
    core.message_open(q.items[0].id).unwrap();
    core.message_mark(q.items[0].id, true).unwrap();
    // Staff can't erase.
    core.login(staff, STAFF_PIN).unwrap();
    assert!(matches!(core.customer_erase(c), Err(AppError::Forbidden)));
    core.login(owner_id(&core), OWNER_PIN).unwrap();
    assert!(matches!(
        core.customer_erase(c),
        Err(AppError::ReauthRequired)
    ));
    core.reauth(OWNER_PIN).unwrap();
    core.customer_erase(c).unwrap();
    core.with_conn(|x| {
        let (name, phone): (String, Option<String>) =
            x.query_row("SELECT name, phone_e164 FROM customers WHERE id = ?1", [c], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!((name.as_str(), phone), (format!("Erased customer #{c}").as_str(), None));
        let bodies: i64 = x
            .query_row("SELECT COUNT(*) FROM messages WHERE customer_id = ?1 AND (body <> '(erased)' OR to_e164 IS NOT NULL)", [c], |r| r.get(0))
            .unwrap();
        assert_eq!(bodies, 0);
    });
    assert!(core.customer_lookup("9866666666").unwrap().is_none());
    assert!(
        core.customers_list(CustomerFilter::All, "")
            .unwrap()
            .iter()
            .all(|r| r.id != c)
    );
    // The number can be used again by a new customer.
    new_customer(&core, "9866666666", "New person", false, None);
}

#[test]
fn customer_list_filters_and_profile() {
    let (_f, core, staff, _) = ready();
    let c = overdue_customer(&core, "9877777777", true);
    let r = core.customers_list(CustomerFilter::Overdue, "").unwrap();
    assert_eq!(r.len(), 1);
    assert_eq!(r[0].status, Status::Overdue);
    assert!(
        core.customers_list(CustomerFilter::All, "77777")
            .unwrap()
            .len()
            == 1
    );
    assert!(
        core.customers_list(CustomerFilter::All, "pri")
            .unwrap()
            .len()
            == 1
    );
    assert!(
        core.customers_list(CustomerFilter::Lapsed, "")
            .unwrap()
            .is_empty()
    );
    let p = core.customer_profile(c).unwrap();
    assert_eq!(p.timeline.len(), 3);
    assert_eq!(p.consent_history.len(), 1);
    assert_eq!(p.consent_history[0].text_version.as_deref(), Some("v1"));
    // Staff can opt a customer out in one click.
    core.login(staff, STAFF_PIN).unwrap();
    core.customer_set_consent(c, false).unwrap();
    let p = core.customer_profile(c).unwrap();
    assert!(!p.consent && p.opted_out);
    assert_eq!(p.consent_history[0].source, "opt_out");
}

#[test]
fn checkin_is_only_for_gyms() {
    let (_f, core, _, _) = ready();
    new_customer(&core, "9888888888", "Member", false, None);
    assert!(matches!(
        core.customer_checkin("9888888888"),
        Err(AppError::Forbidden)
    ));
}

#[test]
fn birthday_offer_only_once_a_year_even_if_the_date_is_edited() {
    let (_f, core, _, _) = ready();
    let mut s = core.with_conn(|c| retention::retention_settings(&core, c).unwrap());
    s.birthday.offer = Some(retention::OfferTemplate {
        label: "A free hair spa".into(),
        reward: crate::billing::Reward {
            kind: crate::billing::RewardKind::FreeItem,
            value_bp: 0,
            value_paise: 0,
            max_paise: 120_000,
        },
        validity_days: 14,
    });
    core.reauth(OWNER_PIN).unwrap();
    core.retention_settings_update(s).unwrap();
    let c = new_customer(&core, "9899999999", "Bina", true, Some((10, 3)));
    plan(&core, d("2027-03-10"));
    // Customer "changes" their birthday to next week.
    core.customer_update(
        c,
        crate::crm::CustomerEdit {
            name: "Bina".into(),
            dob_day: Some(17),
            dob_month: Some(3),
            dob_year: None,
            anniversary_day: None,
            anniversary_month: None,
            notes: String::new(),
        },
    )
    .unwrap();
    plan(&core, d("2027-03-17"));
    let m = messages_for(&core, c);
    assert_eq!(m.iter().filter(|x| x.0 == "birthday").count(), 1, "{m:?}");
    let offers: i64 = core.with_conn(|x| {
        x.query_row(
            "SELECT COUNT(*) FROM offers WHERE customer_id = ?1",
            [c],
            |r| r.get(0),
        )
        .unwrap()
    });
    assert_eq!(offers, 1);
}

#[test]
fn clinic_rules() {
    let f = Fixture::new();
    let core = Core::open(f.dir.path(), &f.keys, BusinessType::Clinic).unwrap();
    let s = core.with_conn(|c| retention::retention_settings(&core, c).unwrap());
    assert!(!s.winback_enabled && s.overdue_days.is_none() && s.winback_offer.is_none());
}

#[test]
fn upgrading_from_phase_3_keeps_customers_and_their_links() {
    let mut conn = rusqlite::Connection::open_in_memory().unwrap();
    conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
    crate::db::migrate_upto(&mut conn, 3).unwrap();
    conn.execute_batch(
        "INSERT INTO consent_texts VALUES ('v1', 'text');
         INSERT INTO customers (id, phone_e164, name, marketing_consent, consent_text_version, consent_at, created_at, updated_at)
           VALUES (7, '+919811122233', 'Old', 1, 'v1', 100, 1, 1), (8, '+919811122234', 'NoConsent', 0, NULL, NULL, 1, 1);
         INSERT INTO visits (customer_id, date, source) VALUES (7, '2026-12-01', 'checkin');",
    )
    .unwrap();
    crate::db::migrate(&mut conn).unwrap();
    let fk: i64 = conn
        .query_row("SELECT COUNT(*) FROM pragma_foreign_key_check", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(fk, 0);
    let on: i64 = conn
        .query_row("PRAGMA foreign_keys", [], |r| r.get(0))
        .unwrap();
    assert_eq!(on, 1, "foreign keys back on");
    let n: i64 = conn
        .query_row("SELECT COUNT(*) FROM customers", [], |r| r.get(0))
        .unwrap();
    assert_eq!(n, 2);
    let ev: (i64, String) = conn
        .query_row("SELECT customer_id, source FROM consent_events", [], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .unwrap();
    assert_eq!(ev, (7, "counter".into()));
    // Visits still point at the customer, and the reference is enforced.
    assert!(
        conn.execute(
            "INSERT INTO visits (customer_id, date, source) VALUES (99, '2026-12-02', 'checkin')",
            []
        )
        .is_err()
    );
}
