//! Phase 1 security tests. Each test names the SECURITY.md item it covers.

use crate::app::{Core, DB_FILE};
use crate::auth;
use crate::business::BusinessType;
use crate::error::AppError;
use crate::keystore::{KeyStore, MemoryKeyStore};
use crate::roles::Role;
use rusqlite::Connection;
use tempfile::TempDir;

const OWNER_PIN: &str = "583920";
const STAFF_PIN: &str = "418273";
const MANAGER_PIN: &str = "905164";

struct Fixture {
    dir: TempDir,
    keys: MemoryKeyStore,
}

impl Fixture {
    fn new() -> Self {
        Self {
            dir: TempDir::new().unwrap(),
            keys: MemoryKeyStore::default(),
        }
    }
    fn open(&self) -> Core {
        Core::open(self.dir.path(), &self.keys, BusinessType::Salon).unwrap()
    }
}

/// Fully set-up app with owner signed in. Returns (core, recovery key).
fn setup_owner(core: &Core) -> String {
    let ch = core
        .begin_owner_setup("Test Owner Durga", OWNER_PIN)
        .unwrap();
    let norm = auth::normalize_recovery_key(&ch.recovery_key).unwrap();
    let group = auth::recovery_group(&norm, ch.confirm_group - 1).to_string();
    core.complete_owner_setup(&group).unwrap();
    ch.recovery_key
}

fn add_users(core: &Core) -> (i64, i64) {
    core.reauth(OWNER_PIN).unwrap();
    let staff = core.create_user("Staff A", Role::Staff, STAFF_PIN).unwrap();
    let mgr = core
        .create_user("Manager B", Role::Manager, MANAGER_PIN)
        .unwrap();
    (staff.id, mgr.id)
}

fn owner_id(core: &Core) -> i64 {
    core.login_users()
        .unwrap()
        .iter()
        .find(|u| u.role == Role::Owner)
        .unwrap()
        .id
}

// ------------------------------------------------------------ 9.3 #17: data at rest

#[test]
fn db_file_is_unreadable_without_key() {
    let f = Fixture::new();
    {
        let core = f.open();
        setup_owner(&core);
    }
    let path = f.dir.path().join(DB_FILE);
    let bytes = std::fs::read(&path).unwrap();
    assert!(
        !bytes.starts_with(b"SQLite format 3"),
        "plaintext SQLite header found"
    );
    let needle = b"Test Owner Durga";
    assert!(
        !bytes.windows(needle.len()).any(|w| w == needle),
        "plaintext data found in DB file"
    );

    // Opening without a key fails.
    let c = Connection::open(&path).unwrap();
    assert!(
        c.query_row("SELECT count(*) FROM sqlite_master", [], |r| r
            .get::<_, i64>(0))
            .is_err()
    );

    // Opening with a different key fails with BadKey.
    let wrong = crate::keystore::generate_key().unwrap();
    assert!(matches!(
        crate::db::open_encrypted(&path, &wrong),
        Err(AppError::BadKey)
    ));

    // And the right key works.
    let k = f.keys.load().unwrap().unwrap();
    assert!(crate::db::open_encrypted(&path, &k).is_ok());
}

#[test]
fn existing_db_without_key_is_not_silently_recreated() {
    let f = Fixture::new();
    drop(f.open());
    f.keys.delete().unwrap();
    assert!(matches!(
        Core::open(f.dir.path(), &f.keys, BusinessType::Salon),
        Err(AppError::KeyMissing)
    ));
}

// ------------------------------------------------------------ section 2: fixed business type

#[test]
fn business_type_mismatch_refuses_to_open() {
    let f = Fixture::new();
    drop(f.open());
    let r = Core::open(f.dir.path(), &f.keys, BusinessType::Gym);
    assert!(matches!(r, Err(AppError::BusinessTypeMismatch)));
}

// ------------------------------------------------------------ 9.4 #32: single instance

#[test]
fn second_instance_is_refused() {
    let f = Fixture::new();
    let _a = f.open();
    let b = Core::open(f.dir.path(), &f.keys, BusinessType::Salon);
    assert!(matches!(b, Err(AppError::AlreadyRunning)));
}

// ------------------------------------------------------------ 9.5 #36: migrations

#[test]
fn migrations_are_idempotent_and_refuse_newer_schema() {
    let f = Fixture::new();
    drop(f.open());
    drop(f.open()); // re-running is a no-op
    let k = f.keys.load().unwrap().unwrap();
    let c = crate::db::open_encrypted(&f.dir.path().join(DB_FILE), &k).unwrap();
    c.execute(
        "INSERT INTO schema_migrations VALUES (999, 'future', 'x', 0)",
        [],
    )
    .unwrap();
    drop(c);
    assert!(matches!(
        Core::open(f.dir.path(), &f.keys, BusinessType::Salon),
        Err(AppError::SchemaTooNew)
    ));
}

// ------------------------------------------------------------ 9.5 #35: audit log

#[test]
fn audit_log_is_append_only() {
    let f = Fixture::new();
    let core = f.open();
    setup_owner(&core);
    core.with_conn(|c| {
        assert!(
            c.execute("UPDATE audit_log SET action = 'x' WHERE id = 1", [])
                .is_err()
        );
        assert!(c.execute("DELETE FROM audit_log WHERE id = 1", []).is_err());
    });
    assert!(core.verify_audit_log().unwrap().ok);
}

#[test]
fn audit_tampering_is_detected() {
    let f = Fixture::new();
    let core = f.open();
    setup_owner(&core);
    core.logout();
    core.login(owner_id(&core), OWNER_PIN).unwrap();
    // An attacker with the DB key drops the triggers and edits a row.
    core.with_conn(|c| {
        c.execute_batch("DROP TRIGGER audit_no_update;").unwrap();
        c.execute(
            "UPDATE audit_log SET details_json = '{\"x\":1}' WHERE id = 2",
            [],
        )
        .unwrap();
    });
    let r = core.with_conn(|c| crate::audit::verify(c).unwrap());
    assert!(!r.ok);
    assert_eq!(r.broken_at, Some(2));
}

#[test]
fn audit_tail_truncation_is_detected() {
    let f = Fixture::new();
    let core = f.open();
    setup_owner(&core);
    core.logout();
    core.with_conn(|c| {
        c.execute_batch("DROP TRIGGER audit_no_delete;").unwrap();
        c.execute(
            "DELETE FROM audit_log WHERE id = (SELECT max(id) FROM audit_log)",
            [],
        )
        .unwrap();
    });
    assert!(!core.with_conn(|c| crate::audit::verify(c).unwrap()).ok);
}

#[test]
fn audit_rejects_personal_data_keys() {
    let f = Fixture::new();
    let core = f.open();
    core.with_conn(|c| {
        let r = crate::audit::append(
            c,
            None,
            "t",
            "",
            "",
            serde_json::json!({"phone": "+919999999999"}),
        );
        assert!(r.is_err());
    });
}

// ------------------------------------------------------------ section 4 step 5: owner setup

#[test]
fn owner_setup_requires_recovery_confirmation_and_is_one_shot() {
    let f = Fixture::new();
    let core = f.open();
    assert!(!core.status().unwrap().setup_complete);
    let ch = core.begin_owner_setup("Owner", OWNER_PIN).unwrap();
    assert_eq!(ch.recovery_key.len(), 29);
    // Nothing is live before confirmation.
    assert!(!core.status().unwrap().setup_complete);
    assert!(core.login_users().unwrap().is_empty());
    assert!(matches!(
        core.complete_owner_setup("ZZZZ"),
        Err(AppError::Validation(_))
    ));
    let norm = auth::normalize_recovery_key(&ch.recovery_key).unwrap();
    let g = auth::recovery_group(&norm, ch.confirm_group - 1).to_lowercase();
    let s = core.complete_owner_setup(&g).unwrap(); // case-insensitive
    assert_eq!(s.role, Role::Owner);
    assert!(core.status().unwrap().setup_complete);
    assert!(matches!(
        core.begin_owner_setup("Evil", "739104"),
        Err(AppError::AlreadySetUp)
    ));
}

#[test]
fn weak_owner_pin_is_rejected_at_setup() {
    let f = Fixture::new();
    let core = f.open();
    for weak in [
        "123456", "000000", "111111", "121212", "150890", "12345", "abc",
    ] {
        assert!(
            matches!(
                core.begin_owner_setup("Owner", weak),
                Err(AppError::Validation(_))
            ),
            "{weak}"
        );
    }
}

// ------------------------------------------------------------ 9.2 #14: role checks in backend

#[test]
fn staff_session_is_denied_privileged_commands() {
    let f = Fixture::new();
    let core = f.open();
    setup_owner(&core);
    let (staff, _) = add_users(&core);
    core.login(staff, STAFF_PIN).unwrap();
    assert!(matches!(
        core.create_user("X", Role::Staff, "739104"),
        Err(AppError::Forbidden)
    ));
    assert!(matches!(core.list_users(), Err(AppError::Forbidden)));
    assert!(matches!(
        core.set_user_active(1, false),
        Err(AppError::Forbidden)
    ));
    assert!(matches!(
        core.set_idle_timeout(600),
        Err(AppError::Forbidden)
    ));
    assert!(matches!(core.verify_audit_log(), Err(AppError::Forbidden)));
    // Even after re-entering their own PIN.
    core.reauth(STAFF_PIN).unwrap();
    assert!(matches!(
        core.create_user("X", Role::Staff, "739104"),
        Err(AppError::Forbidden)
    ));
    // Denials are audited.
    let denied: i64 = core.with_conn(|c| {
        c.query_row(
            "SELECT count(*) FROM audit_log WHERE action = 'auth.denied'",
            [],
            |r| r.get(0),
        )
        .unwrap()
    });
    assert!(denied >= 6);
}

#[test]
fn manager_cannot_manage_users_or_security() {
    let f = Fixture::new();
    let core = f.open();
    setup_owner(&core);
    let (_, mgr) = add_users(&core);
    core.login(mgr, MANAGER_PIN).unwrap();
    core.reauth(MANAGER_PIN).unwrap();
    assert!(matches!(
        core.create_user("X", Role::Staff, "739104"),
        Err(AppError::Forbidden)
    ));
    assert!(matches!(
        core.set_idle_timeout(600),
        Err(AppError::Forbidden)
    ));
}

#[test]
fn signed_out_calls_are_rejected() {
    let f = Fixture::new();
    let core = f.open();
    setup_owner(&core);
    core.logout();
    assert!(matches!(core.list_users(), Err(AppError::NotAuthenticated)));
}

#[test]
fn owner_needs_fresh_pin_for_sensitive_actions_and_cannot_create_second_owner() {
    let f = Fixture::new();
    let core = f.open();
    setup_owner(&core);
    assert!(matches!(
        core.create_user("X", Role::Staff, "739104"),
        Err(AppError::ReauthRequired)
    ));
    core.reauth(OWNER_PIN).unwrap();
    assert!(matches!(
        core.create_user("X", Role::Owner, "739104"),
        Err(AppError::Validation(_))
    ));
    assert!(matches!(
        core.set_user_active(owner_id(&core), false),
        Err(AppError::Validation(_))
    ));
}

// ------------------------------------------------------------ 9.2 #12: brute force

#[test]
fn lockout_after_five_failures_and_owner_is_told() {
    let f = Fixture::new();
    let core = f.open();
    setup_owner(&core);
    let (staff, _) = add_users(&core);
    core.logout();
    for _ in 0..4 {
        assert!(matches!(
            core.login(staff, "000001"),
            Err(AppError::InvalidCredentials)
        ));
    }
    assert!(matches!(
        core.login(staff, "000001"),
        Err(AppError::LockedOut(30))
    ));
    // Correct PIN is still refused while locked.
    assert!(matches!(
        core.login(staff, STAFF_PIN),
        Err(AppError::LockedOut(_))
    ));
    let r = core.login(owner_id(&core), OWNER_PIN).unwrap();
    assert_eq!(r.lockouts_since_last_owner_login, 1);
    core.logout();
    let r = core.login(owner_id(&core), OWNER_PIN).unwrap();
    assert_eq!(r.lockouts_since_last_owner_login, 0);
}

#[test]
fn lockout_schedule() {
    assert_eq!(auth::lockout_secs(4), 0);
    assert_eq!(auth::lockout_secs(5), 30);
    assert_eq!(auth::lockout_secs(6), 60);
    assert_eq!(auth::lockout_secs(9), 480);
    assert_eq!(auth::lockout_secs(50), 3600);
}

#[test]
fn unknown_or_inactive_user_cannot_sign_in() {
    let f = Fixture::new();
    let core = f.open();
    setup_owner(&core);
    let (staff, _) = add_users(&core);
    core.reauth(OWNER_PIN).unwrap();
    core.set_user_active(staff, false).unwrap();
    assert!(matches!(
        core.login(staff, STAFF_PIN),
        Err(AppError::InvalidCredentials)
    ));
    assert!(matches!(
        core.login(9999, STAFF_PIN),
        Err(AppError::InvalidCredentials)
    ));
}

#[test]
fn deactivated_user_loses_their_open_session() {
    let f = Fixture::new();
    let core = f.open();
    setup_owner(&core);
    let (staff, _) = add_users(&core);
    core.login(staff, STAFF_PIN).unwrap();
    assert!(core.require(crate::roles::Permission::Billing).is_ok());
    core.with_conn(|c| {
        c.execute("UPDATE users SET active = 0 WHERE id = ?1", [staff])
            .unwrap()
    });
    assert!(matches!(
        core.require(crate::roles::Permission::Billing),
        Err(AppError::NotAuthenticated)
    ));
    assert!(core.status().unwrap().session.is_none());
}

// ------------------------------------------------------------ 9.2 #15/#16: idle lock, user switch

#[test]
fn idle_session_expires() {
    let f = Fixture::new();
    let core = f.open();
    setup_owner(&core);
    core.force_idle_secs(0);
    assert!(core.status().unwrap().session.is_none());
    assert!(matches!(core.list_users(), Err(AppError::NotAuthenticated)));
}

#[test]
fn switching_user_drops_previous_session_and_elevation() {
    let f = Fixture::new();
    let core = f.open();
    setup_owner(&core);
    let (staff, _) = add_users(&core); // owner is elevated here
    core.login(staff, STAFF_PIN).unwrap();
    assert_eq!(core.status().unwrap().session.unwrap().role, Role::Staff);
    // A failed switch leaves nobody signed in.
    let _ = core.login(owner_id(&core), "000001");
    assert!(core.status().unwrap().session.is_none());
    core.login(owner_id(&core), OWNER_PIN).unwrap();
    assert!(matches!(
        core.create_user("Y", Role::Staff, "739104"),
        Err(AppError::ReauthRequired)
    ));
}

// ------------------------------------------------------------ 9.2 #13: recovery key, no backdoor

#[test]
fn owner_pin_reset_only_with_recovery_key() {
    let f = Fixture::new();
    let core = f.open();
    let rk = setup_owner(&core);
    let oid = owner_id(&core);
    core.logout();
    let bad = "0000-0000-0000-0000-0000-0000";
    assert!(core.reset_owner_secret(bad, "739104").is_err());
    assert!(core.reset_owner_secret(&rk, "123456").is_err()); // weak new PIN
    core.reset_owner_secret(&rk.to_lowercase().replace('-', " "), "739104")
        .unwrap();
    assert!(core.login(oid, OWNER_PIN).is_err());
    assert!(core.login(oid, "739104").is_ok());
}

#[test]
fn recovery_attempts_are_rate_limited() {
    let f = Fixture::new();
    let core = f.open();
    let rk = setup_owner(&core);
    let bad = "0000-0000-0000-0000-0000-0000";
    for _ in 0..3 {
        assert!(matches!(
            core.reset_owner_secret(bad, "739104"),
            Err(AppError::Validation(_))
        ));
    }
    assert!(matches!(
        core.reset_owner_secret(&rk, "739104"),
        Err(AppError::LockedOut(_))
    ));
}

#[test]
fn backup_key_is_derived_from_recovery_key() {
    let f = Fixture::new();
    let core = f.open();
    let rk = setup_owner(&core);
    core.with_conn(|c| {
        let salt = crate::db::get_secret(c, "backup_key_salt")
            .unwrap()
            .unwrap();
        let stored = crate::db::get_secret(c, "backup_key").unwrap().unwrap();
        let norm = auth::normalize_recovery_key(&rk).unwrap();
        let derived = auth::derive_key(&norm, &salt).unwrap();
        assert_eq!(&stored[..], &derived[..]);
    });
}

// ------------------------------------------------------------ 9.2 #11: PIN policy

#[test]
fn pin_policy() {
    let bad = [
        "123456",
        "654321",
        "000000",
        "999999",
        "121212",
        "123123",
        "456789",
        "890123",
        "543210",
        "12345678",
        "150890",
        "251299",
        "19901990",
        "15081990",
        "19900815",
        "12345",
        "1234567890123",
        "password123",
        "aaaaaaaaaaaa",
        "short",
        " 583920",
    ];
    for p in bad {
        assert!(auth::check_new_secret(p).is_err(), "should reject {p:?}");
    }
    let good = [
        "583920",
        "418273",
        "73910482",
        "correct horse battery",
        "Chai@Counter#7",
    ];
    for p in good {
        assert!(auth::check_new_secret(p).is_ok(), "should accept {p:?}");
    }
}

#[test]
fn hashes_are_salted_argon2id() {
    let a = auth::hash_secret("583920").unwrap();
    let b = auth::hash_secret("583920").unwrap();
    assert!(a.starts_with("$argon2id$"));
    assert_ne!(a, b);
    assert!(auth::verify_secret("583920", &a));
    assert!(!auth::verify_secret("583921", &a));
    assert!(!auth::verify_secret("583920", "garbage"));
}

#[test]
fn recovery_key_format() {
    let k = auth::generate_recovery_key().unwrap();
    assert_eq!(k.len(), 29);
    assert_eq!(k.matches('-').count(), 5);
    assert!(auth::normalize_recovery_key(&k).is_some());
    assert_ne!(*k, *auth::generate_recovery_key().unwrap());
    assert!(auth::normalize_recovery_key("not a key").is_none());
    assert_eq!(auth::normalize_symbols("o1-iL").unwrap().as_str(), "0111");
}

// ------------------------------------------------------------ 9.3 #21: errors don't leak internals

#[test]
fn internal_errors_are_not_shown_to_ui() {
    let e = AppError::Internal("db: no such table secrets at C:\\Users\\x".into());
    let v = serde_json::to_value(&e).unwrap();
    assert_eq!(v["code"], "internal");
    assert!(!v["message"].as_str().unwrap().contains("secrets"));
}
