//! Phase 7: fuzzing every place where outside text or bytes enter the app
//! (spec Phase 7, 9.4 #28). A panic here would close the app at the counter
//! (release builds abort on panic), so "no panic" is the first property;
//! each test also checks that whatever is *accepted* is safe.
//!
//! Runs in CI with the default number of cases. For a longer local run:
//!   PROPTEST_CASES=20000 cargo test -p revisit-core fuzz

use crate::backup;
use crate::catalog;
use crate::customers::{self, CustomerInput};
use crate::dates::Ymd;
use crate::gst;
use crate::messaging::{self, MessageKind, Values};
use crate::setup;
use proptest::prelude::*;

/// Text an attacker would try: formulas, markup, control and bidi
/// characters, huge numbers, separators, emoji, mixed scripts.
fn hostile() -> impl Strategy<Value = String> {
    let pieces = prop::sample::select(vec![
        "=",
        "+",
        "-",
        "@",
        "\t",
        "\r",
        "\n",
        "\0",
        "\"",
        "'",
        ",",
        ";",
        "|",
        "%",
        "{",
        "}",
        "{name}",
        "{offer}",
        "<img src=x onerror=alert(1)>",
        "<script>",
        "javascript:",
        "https://evil.example/x",
        "www.evil.in",
        "*bold*",
        "_it_",
        "~s~",
        "```",
        "\u{202E}",
        "\u{200B}",
        "\u{FEFF}",
        "₹",
        "Rs.",
        "1,00,000",
        "99999999999999999999",
        "0",
        "-1",
        "1e9",
        "0.001",
        "NaN",
        "Ω",
        "🙂",
        "क",
        "ß",
        "İ",
        " ",
        "  ",
        "GST",
        "27AAPFU0939F1ZV",
        "+919876543210",
        "9876543210",
        "2026-02-30",
        "2026-12-11",
        "x'00'",
        "'; DROP TABLE items;--",
    ]);
    prop_oneof![
        3 => prop::collection::vec(pieces, 0..12).prop_map(|v| v.concat()),
        2 => any::<String>(),
        1 => "[ -~]{0,64}",
    ]
}

fn kind() -> impl Strategy<Value = MessageKind> {
    prop::sample::select(vec![
        MessageKind::Winback,
        MessageKind::Birthday,
        MessageKind::Anniversary,
        MessageKind::Report,
        MessageKind::Renewal,
        MessageKind::Appointment,
        MessageKind::Followup,
        MessageKind::Alteration,
    ])
}

fn formula_start(s: &str) -> bool {
    catalog::looks_like_formula(s)
}

proptest! {
    #![proptest_config(ProptestConfig { failure_persistence: None, ..ProptestConfig::default() })]

    // ------------------------------------------------------------ CSV import

    #[test]
    fn csv_import_never_panics_and_accepts_only_clean_rows(
        rows in prop::collection::vec(
            prop::collection::vec(hostile(), 0..9),
            0..25,
        ),
        sep in prop::sample::select(vec![",", "\t", ";"]),
        header in any::<bool>(),
        allow_free in any::<bool>(),
    ) {
        let mut text = String::new();
        if header {
            text.push_str(&catalog::CSV_COLUMNS.join(sep));
            text.push('\n');
        }
        for r in &rows {
            text.push_str(&r.join(sep));
            text.push('\n');
        }
        if let Ok(p) = catalog::parse_import(&text, 1800, allow_free, &[]) {
            for it in &p.valid {
                // Everything accepted passes the same check as a typed-in item.
                prop_assert!(catalog::validate_item(it, allow_free).is_ok());
                prop_assert!(!formula_start(&it.name) && !formula_start(&it.category));
                prop_assert!(it.price_paise >= 0);
                prop_assert!(!it.name.chars().any(char::is_control));
                prop_assert!(it.price_paise > 0 || (it.is_free && allow_free));
            }
            prop_assert!(p.valid.len() + p.errors.len() <= p.total_rows.max(1));
        }
    }

    #[test]
    fn csv_import_survives_arbitrary_bytes(bytes in prop::collection::vec(any::<u8>(), 0..2048)) {
        let text = String::from_utf8_lossy(&bytes);
        let _ = catalog::parse_import(&text, 500, false, &["Tea".to_string()]);
    }

    #[test]
    fn money_and_percent_parsers_are_exact_or_refuse(s in hostile()) {
        if let Some(p) = catalog::parse_rupees(&s) {
            prop_assert!((0..100_000_000_000).contains(&p));
        }
        if let Some(bp) = catalog::parse_percent_bp(&s) {
            prop_assert!((0..100_000).contains(&bp));
        }
    }

    #[test]
    fn whole_rupee_amounts_round_trip(r in 0i64..1_000_000_000, p in 0i64..100) {
        let s = format!("₹{r}.{p:02}");
        prop_assert_eq!(catalog::parse_rupees(&s), Some(r * 100 + p));
    }

    // ------------------------------------------------------------ typed fields

    #[test]
    fn phone_numbers_are_valid_indian_mobiles_or_refused(s in hostile()) {
        if let Some(p) = setup::normalize_in_mobile(&s) {
            let b = p.as_bytes();
            prop_assert_eq!(b.len(), 13);
            prop_assert!(p.starts_with("+91") && matches!(b[3], b'6'..=b'9'));
            prop_assert!(b[1..].iter().all(u8::is_ascii_digit));
            // Normalising twice changes nothing.
            prop_assert_eq!(setup::normalize_in_mobile(&p), Some(p.clone()));
        }
        let _ = setup::normalize_in_phone(&s);
    }

    #[test]
    fn gstin_check_accepts_only_well_formed_numbers(s in hostile()) {
        if let Ok(g) = gst::validate_gstin(&s) {
            prop_assert_eq!(g.len(), 15);
            prop_assert!(g.bytes().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit()));
            prop_assert!(gst::state(&g[0..2]).is_some());
            prop_assert_eq!(gst::validate_gstin(&g), Ok(g.clone()));
        }
    }

    #[test]
    fn hsn_codes_are_digits_only(s in hostile(), min in 4usize..9) {
        if gst::check_hsn(&s, min).is_ok() {
            prop_assert!(!s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()));
        }
        let _ = gst::is_sac(&s);
    }

    #[test]
    fn amount_in_words_never_panics(p in any::<i64>()) {
        let w = gst::rupees_in_words(p);
        prop_assert!(!w.is_empty());
    }

    #[test]
    fn dates_parse_only_real_days(s in hostile()) {
        if let Some(d) = Ymd::parse(&s) {
            prop_assert_eq!(d.iso(), s);
        }
    }

    #[test]
    fn pin_and_recovery_key_inputs_never_panic(s in hostile(), min in 4usize..7) {
        let _ = crate::auth::check_new_secret(&s, min);
        if let Some(k) = crate::auth::normalize_recovery_key(&s) {
            prop_assert!(k.chars().all(|c| c.is_ascii_alphanumeric()));
        }
        let _ = crate::auth::normalize_symbols(&s);
    }

    #[test]
    fn customer_details_are_validated_without_panics(
        phone in hostile(), name in hostile(),
        dd in prop::option::of(0u32..40), dm in prop::option::of(0u32..15), dy in prop::option::of(-5i64..3000),
        ad in prop::option::of(0u32..40), am in prop::option::of(0u32..15),
    ) {
        let input = CustomerInput {
            phone, name, dob_day: dd, dob_month: dm, dob_year: dy,
            anniversary_day: ad, anniversary_month: am, marketing_consent: true,
        };
        let today = Ymd { y: 2026, m: 12, d: 11 };
        if let Ok(v) = customers::validate(&input, today) {
            prop_assert!(setup::normalize_in_mobile(&v.phone).is_some());
            prop_assert!(!v.name.trim().is_empty() && !v.name.chars().any(char::is_control));
            prop_assert!(!formula_start(&v.name));
        }
    }

    #[test]
    fn business_details_are_validated_without_panics(
        name in hostile(), address in hostile(), phone in hostile(), prefix in hostile(),
        gstin in prop::option::of(hostile()), state in hostile(), fy in any::<u8>(),
    ) {
        let b = setup::BusinessDetails {
            name, address, phone, invoice_prefix: prefix,
            gst_status: setup::GstStatus::Regular, gstin, legal_name: None,
            state_code: state, fy_start_month: fy,
        };
        if let Ok(v) = setup::validate_business(&b) {
            prop_assert!(v.invoice_prefix.len() <= 4);
            if let Some(g) = v.gstin.as_deref() {
                prop_assert!(gst::validate_gstin(g).is_ok());
            }
        }
    }

    // ------------------------------------------------------------ messages

    #[test]
    fn message_values_cannot_smuggle_lines_links_or_placeholders(
        v in hostile(), max in 1usize..200,
    ) {
        let c = messaging::clean_value(&v, max);
        prop_assert!(c.chars().count() <= max);
        prop_assert!(!c.chars().any(|ch| ch.is_control()));
        let forbidden = ['*', '_', '~', '`', '{', '}', '<', '>'];
        prop_assert!(!c.contains(forbidden), "formatting kept: {}", c);
        prop_assert!(!c.to_lowercase().contains("http"));
    }

    #[test]
    fn templates_and_rendering_never_panic(t in hostile(), k in kind(), name in hostile(), offer in hostile()) {
        let _ = messaging::validate_template(&t, k);
        let vals = Values { name: &name, business: "Glow Salon", offer: &offer, expiry: "31 Dec" };
        let out = messaging::render("Hi {name}, {offer} at {business}", &vals, true);
        // Exactly the template's own lines plus the opt-out line: values never add lines.
        prop_assert_eq!(out.matches('\n').count(), 2);
        let _ = messaging::render(&t, &vals, false);
    }

    #[test]
    fn only_whatsapp_links_to_valid_numbers_are_ever_allowed(s in hostile(), text in hostile()) {
        if messaging::is_allowed_link(&s) {
            prop_assert!(s.starts_with("https://wa.me/91"));
        }
        if let Some(l) = messaging::wa_link(&s, Some(&text)) {
            prop_assert!(messaging::is_allowed_link(&l), "{}", l);
        }
        let _ = messaging::valid_template_name(&s);
        let _ = messaging::valid_meta_id(&s);
        let _ = messaging::valid_lang(&s);
    }

    // ------------------------------------------------------------ files

    #[test]
    fn backup_reader_refuses_garbage_without_panicking(bytes in prop::collection::vec(any::<u8>(), 0..512), magic in any::<bool>()) {
        let mut f = bytes;
        if magic {
            let mut m = backup::MAGIC.to_vec();
            m.extend_from_slice(&f);
            f = m;
        }
        prop_assert!(backup::read_header(&f).is_err() || magic);
    }

    #[test]
    fn logo_upload_survives_arbitrary_bytes(bytes in prop::collection::vec(any::<u8>(), 0..4096), png in any::<bool>()) {
        let mut f = bytes;
        if png {
            let mut m = b"\x89PNG\r\n\x1a\n".to_vec();
            m.extend_from_slice(&f);
            f = m;
        }
        if let Ok(out) = setup::process_logo(&f) {
            prop_assert!(out.starts_with(b"\x89PNG\r\n\x1a\n"));
        }
    }
}

proptest! {
    // Each case derives a key with Argon2id (deliberately slow), so fewer cases.
    #![proptest_config(ProptestConfig { cases: 12, failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    fn any_change_to_a_backup_file_is_refused(pos in any::<prop::sample::Index>(), bit in 0u8..8, cut in any::<bool>()) {
        let key = crate::auth::generate_recovery_key().unwrap();
        let key = key.as_str();
        let salt = crate::auth::random_bytes::<16>().unwrap();
        let k = crate::auth::derive_key(&crate::auth::normalize_recovery_key(key).unwrap(), &salt).unwrap();
        let good = backup::encode(b"SQLite format 3\0 pretend database", &k, &salt, "salon", 7, "manual").unwrap();
        prop_assert!(backup::decode(&good, key).is_ok());
        let mut bad = good.clone();
        let i = pos.index(bad.len());
        if cut {
            bad.truncate(i);
        } else {
            bad[i] ^= 1 << bit;
        }
        prop_assert!(backup::decode(&bad, key).is_err());
    }
}

#[test]
fn hostile_rows_found_by_fuzzing_stay_fixed() {
    // Regression inputs: multibyte text at the cut-off, formulas after a BOM,
    // quotes and separators inside cells, absurd numbers.
    let text = "\u{feff}name,type,price\n=1+1,product,10\n\"Tea, masala\",product,\"1,00,000\"\nक्ष्य🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂,product,5\nCoffee,product,99999999999999999999\n";
    let p = catalog::parse_import(text, 500, false, &[]).unwrap();
    assert!(p.valid.iter().all(|i| !formula_start(&i.name)));
    assert!(p.valid.iter().any(|i| i.name == "Tea, masala"));
    assert!(p.errors.len() >= 3, "{:?}", p.errors);
    assert!(!gst::rupees_in_words(i64::MIN).is_empty());
    assert_eq!(gst::rupees_in_words(100), "Rupees One Only");
}

/// Hostile text through the app's own commands, signed in as the owner with
/// a fresh PIN (the widest access). Nothing may crash or reach the database
/// as an internal error, and both hash chains must still verify.
#[test]
fn hostile_text_through_every_text_command_is_refused_cleanly() {
    use crate::crm::{CustomerEdit, CustomerFilter};
    use crate::error::AppError;
    use crate::reports::ReportKind;
    let f = super::Fixture::new();
    let core = f.open();
    super::setup_owner(&core);
    core.reauth(super::OWNER_PIN).unwrap();
    let huge = "क".repeat(200_000);
    let mut inputs: Vec<String> = [
        "",
        " ",
        "\0",
        "=HYPERLINK(\"http://x\")",
        "<img src=x onerror=alert(1)>",
        "'; DROP TABLE invoices;--",
        "\u{202E}gnp.exe",
        "{name}{offer}",
        "2026-02-30",
        "2026-13-01",
        "9999-12-31",
        "0000-00-00",
        "-1",
        "+919876543210",
        "98765 43210",
        "%00",
        "../../../etc/passwd",
        "C:\\Windows\\System32",
        "\\\\server\\share",
        "🙂🙂🙂",
        "null",
        "[]",
        "{}",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    inputs.push(huge.clone());
    let clean = |r: Result<(), AppError>, what: &str, s: &str| {
        if let Err(AppError::Internal(e)) = r {
            panic!(
                "{what}({:?}) gave an internal error: {e}",
                s.chars().take(40).collect::<String>()
            );
        }
    };
    let kinds = [
        ReportKind::SalesByDay,
        ReportKind::Discounts,
        ReportKind::CustomerList,
        ReportKind::HsnSummary,
    ];
    for s in &inputs {
        clean(core.customer_lookup(s).map(drop), "customer_lookup", s);
        clean(
            core.customers_list(CustomerFilter::All, s).map(drop),
            "customers_list",
            s,
        );
        clean(core.bills_for_day(Some(s)).map(drop), "bills_for_day", s);
        clean(core.day_report(s).map(drop), "day_report", s);
        clean(core.gst_summary(s, s).map(drop), "gst_summary", s);
        clean(core.gst_mark_filed(s, s), "gst_mark_filed", s);
        for k in kinds {
            clean(core.report(k, s, "2026-12-11").map(drop), "report", s);
        }
        clean(
            core.appointments_for_day(s).map(drop),
            "appointments_for_day",
            s,
        );
        clean(
            core.appointment_set_status(1, s),
            "appointment_set_status",
            s,
        );
        clean(core.backup_set_folder(s).map(drop), "backup_set_folder", s);
        clean(
            core.bill_park(s, serde_json::json!({"note": s})).map(drop),
            "bill_park",
            s,
        );
        clean(
            core.customer_create(CustomerInput {
                phone: s.clone(),
                name: s.clone(),
                dob_day: None,
                dob_month: None,
                dob_year: None,
                anniversary_day: None,
                anniversary_month: None,
                marketing_consent: false,
            })
            .map(drop),
            "customer_create",
            s,
        );
        let mut it = super::sample_item("x", 100);
        it.name = s.clone();
        it.category = s.clone();
        it.hsn_sac = Some(s.clone());
        clean(core.catalog_create(it).map(drop), "catalog_create", s);
        clean(
            core.create_user(s, crate::roles::Role::Staff, s).map(drop),
            "create_user",
            s,
        );
    }
    // A real customer edited with hostile notes and name.
    let c = core
        .customer_create(CustomerInput {
            phone: "9123456780".into(),
            name: "Asha".into(),
            dob_day: None,
            dob_month: None,
            dob_year: None,
            anniversary_day: None,
            anniversary_month: None,
            marketing_consent: false,
        })
        .unwrap();
    for s in &inputs {
        let e: CustomerEdit =
            serde_json::from_value(serde_json::json!({"name": s, "notes": s})).unwrap();
        clean(core.customer_update(c.id, e), "customer_update", s);
    }
    // Parked bills are capped, so a huge one is refused, not stored.
    assert!(
        core.bill_park("big", serde_json::json!({"x": huge}))
            .is_err()
    );
    assert!(core.verify_audit_log().unwrap().ok);
    assert!(core.verify_invoices().unwrap().ok);
}

#[test]
fn invisible_characters_cannot_make_lookalike_names() {
    let f = super::Fixture::new();
    let core = f.open();
    super::setup_owner(&core);
    core.reauth(super::OWNER_PIN).unwrap();
    for name in ["Tea\u{202E}gnp", "Te\u{200B}a", "\u{FEFF}Tea"] {
        assert!(
            core.catalog_create(super::sample_item(name, 100)).is_err(),
            "{name:?}"
        );
    }
    assert!(
        core.create_user("Ravi\u{202E}", crate::roles::Role::Staff, "418273")
            .is_err()
    );
    let c = |name: &str, phone: &str| {
        core.customer_create(CustomerInput {
            phone: phone.into(),
            name: name.into(),
            dob_day: None,
            dob_month: None,
            dob_year: None,
            anniversary_day: None,
            anniversary_month: None,
            marketing_consent: false,
        })
    };
    assert!(c("As\u{2066}ha", "9123456781").is_err());
    // Indian scripts with joiners are fine.
    assert!(c("शक्\u{200D}ति", "9123456782").is_ok());
    assert!(
        core.catalog_create(super::sample_item("मसाला चाय", 100))
            .is_ok()
    );
    // A joiner doesn't make a second "same" item.
    assert!(
        core.catalog_create(super::sample_item("मसाला\u{200D} चाय", 100))
            .is_err()
    );
}
