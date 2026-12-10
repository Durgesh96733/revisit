//! Phase 6: encrypted backups and restore (spec 5.8, 9.3 #18–19, 9.5 #34, #36).

use super::*;
use crate::backup::{self, MAGIC};
use crate::billcalc::Discount;
use crate::billing::{BillDraft, BillLineInput, PaymentInput, SaveBillInput};
use crate::setup::PaymentMode;

fn bill(core: &Core) {
    let id: i64 = core.with_conn(|c| {
        c.query_row(
            "SELECT id FROM items WHERE name = 'Haircut - Men'",
            [],
            |r| r.get(0),
        )
        .unwrap()
    });
    let d = BillDraft {
        customer_id: None,
        lines: vec![BillLineInput {
            item_id: id,
            variant: None,
            qty: 1,
            discount: Discount::None,
            staff_id: None,
            use_membership: None,
        }],
        apply_milestone: None,
        offer_code: None,
        extras: Default::default(),
        buyer: None,
        place_of_supply: None,
    };
    let total = core.bill_preview(&d).unwrap().calc.total_paise;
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
    .unwrap();
}

fn count(core: &Core, sql: &str) -> i64 {
    core.with_conn(|c| c.query_row(sql, [], |r| r.get(0)).unwrap())
}

/// A set-up shop with two bills and a backup folder. Returns the recovery key.
fn shop(f: &Fixture, folder: &std::path::Path) -> (Core, String) {
    let core = f.open();
    let rk = setup_owner(&core);
    bill(&core);
    bill(&core);
    core.reauth(OWNER_PIN).unwrap();
    core.backup_set_folder(folder.to_str().unwrap()).unwrap();
    (core, rk)
}

fn backups_in(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut v: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "rvbk"))
        .collect();
    v.sort();
    v
}

#[test]
fn restore_on_a_new_computer_with_the_recovery_key() {
    let folder = TempDir::new().unwrap();
    let a = Fixture::new();
    let (core, rk) = shop(&a, folder.path());
    assert!(core.backup_status().unwrap().overdue);
    let name = core.backup_now().unwrap();
    assert!(
        name.starts_with("Revisit-Salon-backup-") && name.ends_with(".rvbk"),
        "{name}"
    );
    assert!(!core.backup_status().unwrap().overdue);
    let file = std::fs::read(folder.path().join(&name)).unwrap();
    // Encrypted: no SQLite header, no names in the clear.
    assert!(file.starts_with(MAGIC));
    assert!(!file.windows(15).any(|w| w == b"SQLite format 3"));
    assert!(!file.windows(16).any(|w| w == b"Test Owner Durga"));
    drop(core);

    // A clean computer: new data folder, new machine key, nothing set up.
    let b = Fixture::new();
    let fresh = b.open();
    let sum = fresh.backup_inspect(&file, &rk).unwrap();
    assert_eq!(sum.bills, 2);
    assert_eq!(sum.business_name, "Glow Salon");
    fresh.backup_restore(&file, &rk).unwrap();
    assert!(fresh.status().unwrap().setup_complete);
    fresh.login(owner_id(&fresh), OWNER_PIN).unwrap();
    assert_eq!(count(&fresh, "SELECT COUNT(*) FROM invoices"), 2);
    assert!(fresh.verify_invoices().unwrap().ok);
    drop(fresh);
    // Re-encrypted with the new computer's key; it still opens after restart.
    let again = b.open();
    again.login(owner_id(&again), OWNER_PIN).unwrap();
    assert_eq!(count(&again, "SELECT COUNT(*) FROM invoices"), 2);
}

#[test]
fn wrong_damaged_or_foreign_backups_are_refused() {
    let folder = TempDir::new().unwrap();
    let a = Fixture::new();
    let (core, rk) = shop(&a, folder.path());
    let file = std::fs::read(folder.path().join(core.backup_now().unwrap())).unwrap();

    let b = Fixture::new();
    let fresh = b.open();
    let err = |r: crate::error::AppResult<backup::BackupSummary>| r.unwrap_err().to_string();
    // Wrong Recovery Key (well-formed).
    let mut wrong = auth::normalize_recovery_key(&rk)
        .unwrap()
        .to_string()
        .into_bytes();
    wrong[0] = if wrong[0] == b'A' { b'B' } else { b'A' };
    assert!(
        err(fresh.backup_inspect(&file, std::str::from_utf8(&wrong).unwrap())).contains("wrong")
    );
    assert!(err(fresh.backup_inspect(&file, "not a key")).contains("24"));
    // Tampered body, tampered header, truncated, not a backup at all.
    let mut t = file.clone();
    let last = t.len() - 100;
    t[last] ^= 1;
    assert!(fresh.backup_inspect(&t, &rk).is_err());
    let mut h = file.clone();
    h[20] ^= 1;
    assert!(fresh.backup_inspect(&h, &rk).is_err());
    assert!(fresh.backup_inspect(&file[..file.len() / 2], &rk).is_err());
    assert!(fresh.backup_inspect(b"PK\x03\x04 hello", &rk).is_err());
    // Another business type's installer can't restore it.
    let c = Fixture::new();
    let cafe = Core::open(c.dir.path(), &c.keys, BusinessType::Cafe).unwrap();
    assert!(err(cafe.backup_inspect(&file, &rk)).contains("different"));
    // Nothing was changed by any of this.
    assert!(!fresh.status().unwrap().setup_complete);
}

#[test]
fn daily_backups_run_once_a_day_and_keep_the_last_30() {
    let folder = TempDir::new().unwrap();
    let a = Fixture::new();
    let core = a.open();
    setup_owner(&core);
    // No folder chosen yet: nothing happens, status says overdue.
    assert!(!core.backup_auto().unwrap());
    core.reauth(OWNER_PIN).unwrap();
    core.backup_set_folder(folder.path().to_str().unwrap())
        .unwrap();
    // 35 older backups of this shop, plus another shop's and an unrelated file.
    for i in 0..35 {
        let p = folder
            .path()
            .join(format!("Revisit-Salon-backup-2025-01-01-12{i:02}-00.rvbk"));
        std::fs::write(&p, b"old").unwrap();
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(86_400 * (40 - i));
        std::fs::File::options()
            .write(true)
            .open(&p)
            .unwrap()
            .set_modified(old)
            .unwrap();
    }
    std::fs::write(
        folder
            .path()
            .join("Revisit-Cafe-backup-2025-01-01-1200-00.rvbk"),
        b"x",
    )
    .unwrap();
    std::fs::write(folder.path().join("notes.txt"), b"mine").unwrap();
    assert!(core.backup_auto().unwrap());
    assert!(!core.backup_auto().unwrap()); // already done today
    let salon = backups_in(folder.path())
        .into_iter()
        .filter(|p| {
            p.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("Revisit-Salon")
        })
        .count();
    assert_eq!(salon, backup::KEEP_IN_FOLDER);
    assert!(
        folder
            .path()
            .join("Revisit-Cafe-backup-2025-01-01-1200-00.rvbk")
            .exists()
    );
    assert!(folder.path().join("notes.txt").exists());
    // A folder that disappears (USB drive removed) is reported, not hidden.
    drop(folder);
    core.reauth(OWNER_PIN).unwrap();
    assert!(core.backup_now().is_err());
    assert!(core.backup_status().unwrap().last_error.is_some());
}

#[test]
fn only_the_owner_with_a_fresh_pin_manages_backups_on_a_set_up_shop() {
    let folder = TempDir::new().unwrap();
    let a = Fixture::new();
    let (core, rk) = shop(&a, folder.path());
    let file = std::fs::read(folder.path().join(core.backup_now().unwrap())).unwrap();
    let (staff, mgr) = add_users(&core);
    for (id, pin) in [(staff, STAFF_PIN), (mgr, MANAGER_PIN)] {
        core.login(id, pin).unwrap();
        assert!(matches!(core.backup_now(), Err(AppError::Forbidden)));
        assert!(matches!(
            core.backup_restore(&file, &rk),
            Err(AppError::Forbidden)
        ));
        assert!(matches!(
            core.backup_set_folder("/tmp"),
            Err(AppError::Forbidden)
        ));
    }
    core.login(owner_id(&core), OWNER_PIN).unwrap();
    assert!(matches!(
        core.backup_restore(&file, &rk),
        Err(AppError::ReauthRequired)
    ));
    assert!(backup::check_folder("relative/path").is_err());

    // Restore over existing data: a rollback copy is kept, everyone signed out.
    core.reauth(OWNER_PIN).unwrap();
    bill(&core); // made after the backup: goes away with the restore
    core.backup_restore(&file, &rk).unwrap();
    assert!(matches!(core.backup_now(), Err(AppError::NotAuthenticated)));
    core.login(owner_id(&core), OWNER_PIN).unwrap();
    assert_eq!(count(&core, "SELECT COUNT(*) FROM invoices"), 2);
    let kept = std::fs::read_dir(a.dir.path())
        .unwrap()
        .filter_map(Result::ok)
        .any(|e| e.file_name().to_string_lossy().contains(".before-restore-"));
    assert!(kept);
    assert!(
        count(
            &core,
            "SELECT COUNT(*) FROM audit_log WHERE action = 'backup.restored'"
        ) == 1
    );
}

#[test]
fn damaged_database_or_lost_key_can_be_recovered_from_a_backup() {
    let folder = TempDir::new().unwrap();
    let a = Fixture::new();
    let (core, rk) = shop(&a, folder.path());
    let file = std::fs::read(folder.path().join(core.backup_now().unwrap())).unwrap();
    drop(core);

    // Damage the database file in the middle.
    let db = a.dir.path().join(DB_FILE);
    let mut bytes = std::fs::read(&db).unwrap();
    let len = bytes.len();
    for b in &mut bytes[len / 2..len / 2 + 64] {
        *b ^= 0xA5;
    }
    std::fs::write(&db, &bytes).unwrap();
    let r = Core::open(a.dir.path(), &a.keys, BusinessType::Salon);
    assert!(
        matches!(r, Err(AppError::DbCorrupt) | Err(AppError::BadKey)),
        "{:?}",
        r.err()
    );

    // The app moves the damaged file aside (nothing deleted) and restores.
    let moved = backup::set_aside_unreadable(a.dir.path()).unwrap().unwrap();
    assert!(moved.exists());
    let core = a.open();
    core.backup_restore(&file, &rk).unwrap();
    core.login(owner_id(&core), OWNER_PIN).unwrap();
    assert_eq!(count(&core, "SELECT COUNT(*) FROM invoices"), 2);
    drop(core);

    // Lost machine key (e.g. Windows reinstalled): same way back.
    let lost = MemoryKeyStore::default();
    assert!(matches!(
        Core::open(a.dir.path(), &lost, BusinessType::Salon),
        Err(AppError::KeyMissing)
    ));
    backup::set_aside_unreadable(a.dir.path()).unwrap();
    let core = Core::open(a.dir.path(), &lost, BusinessType::Salon).unwrap();
    core.backup_restore(&file, &rk).unwrap();
    core.login(owner_id(&core), OWNER_PIN).unwrap();
    assert_eq!(count(&core, "SELECT COUNT(*) FROM invoices"), 2);
}

#[test]
fn a_copy_is_made_before_upgrading_and_it_opens_with_the_recovery_key() {
    let a = Fixture::new();
    let core = a.open();
    let rk = setup_owner(&core);
    bill(&core);
    core.with_conn(|c| {
        let mut c2 = crate::db::open_encrypted(
            &a.dir.path().join(DB_FILE),
            &a.keys.load().unwrap().unwrap(),
        )
        .unwrap();
        let _ = c;
        backup::before_upgrade(&mut c2, a.dir.path(), BusinessType::Salon).unwrap();
    });
    let local = backups_in(&a.dir.path().join(backup::LOCAL_DIR));
    assert_eq!(local.len(), 1);
    assert!(local[0].to_string_lossy().ends_with("-auto.rvbk"));
    let file = std::fs::read(&local[0]).unwrap();
    let (h, _) = backup::decode(&file, &rk).unwrap();
    assert_eq!(h.reason, "before-upgrade");
    assert_eq!(h.business_type, "salon");
}

// ------------------------------------------------------------ merge customers (spec 5.2)

#[test]
fn owner_merges_duplicate_customers_without_touching_bills() {
    let a = Fixture::new();
    let core = a.open();
    setup_owner(&core);
    let (staff, mgr) = add_users(&core);
    let mk = |phone: &str, name: &str| {
        core.customer_create(crate::customers::CustomerInput {
            phone: phone.into(),
            name: name.into(),
            dob_day: if phone.ends_with('2') { Some(12) } else { None },
            dob_month: if phone.ends_with('2') { Some(8) } else { None },
            ..Default::default()
        })
        .unwrap()
        .id
    };
    let keep = mk("9876500001", "Priya Shah");
    let dup = mk("9876500002", "priya  shah");
    // Bills on both records.
    for cid in [keep, dup] {
        let id: i64 = core.with_conn(|c| {
            c.query_row("SELECT id FROM items LIMIT 1", [], |r| r.get(0))
                .unwrap()
        });
        let d = BillDraft {
            customer_id: Some(cid),
            lines: vec![BillLineInput {
                item_id: id,
                variant: None,
                qty: 1,
                discount: Discount::None,
                staff_id: None,
                use_membership: None,
            }],
            apply_milestone: None,
            offer_code: None,
            extras: Default::default(),
            buyer: None,
            place_of_supply: None,
        };
        let total = core.bill_preview(&d).unwrap().calc.total_paise;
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
        .unwrap();
    }
    core.with_conn(|c| {
        c.execute(
            "UPDATE visits SET date = date(date, '-7 days') WHERE customer_id = ?1",
            [dup],
        )
        .unwrap()
    });

    // Owner only, with a fresh PIN.
    for (id, pin) in [(staff, STAFF_PIN), (mgr, MANAGER_PIN)] {
        core.login(id, pin).unwrap();
        assert!(matches!(
            core.customer_merge(keep, dup),
            Err(AppError::Forbidden)
        ));
    }
    core.login(owner_id(&core), OWNER_PIN).unwrap();
    assert!(matches!(
        core.customer_duplicates(),
        Err(AppError::ReauthRequired)
    ));
    core.reauth(OWNER_PIN).unwrap();
    let pairs = core.customer_duplicates().unwrap();
    assert_eq!(pairs.len(), 1);
    assert_eq!((pairs[0].a.id, pairs[0].b.id), (keep, dup));
    assert!(core.customer_merge(keep, keep).is_err());

    let s = core.customer_merge(keep, dup).unwrap();
    assert_eq!((s.past_visits, s.visited_today), (1, true)); // both visits now on Priya
    assert_eq!(s.total_spend_paise, Some(50_000)); // both bills count
    // Bills untouched and still verify; the old number finds Priya.
    assert_eq!(
        count(
            &core,
            &format!("SELECT COUNT(*) FROM invoices WHERE customer_id = {dup}")
        ),
        1
    );
    assert!(core.verify_invoices().unwrap().ok);
    assert_eq!(
        core.customer_lookup("9876500002").unwrap().unwrap().id,
        keep
    );
    // Birthday filled in from the duplicate; the duplicate holds no personal data.
    let (d, m): (Option<i64>, Option<i64>) = core.with_conn(|c| {
        c.query_row(
            "SELECT dob_day, dob_month FROM customers WHERE id = ?1",
            [keep],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap()
    });
    assert_eq!((d, m), (Some(12), Some(8)));
    let (name, phone): (String, Option<String>) = core.with_conn(|c| {
        c.query_row(
            "SELECT name, phone_e164 FROM customers WHERE id = ?1",
            [dup],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap()
    });
    assert!(name.starts_with("Merged into") && phone.is_none());
    assert!(core.customer_duplicates().unwrap().is_empty());
    assert!(core.customer_merge(keep, dup).is_err()); // already merged
    assert_eq!(
        count(
            &core,
            "SELECT COUNT(*) FROM audit_log WHERE action = 'customer.merged'"
        ),
        1
    );
}
