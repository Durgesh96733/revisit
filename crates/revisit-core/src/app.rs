//! `Core` is the backend service. Tauri commands are thin wrappers around its
//! methods, so every rule here (roles, lockout, audit) is enforced no matter
//! what the UI does, and can be tested by calling methods directly.

use crate::audit::{self, AuditReport};
use crate::auth;
use crate::business::BusinessType;
use crate::catalog::{self, ImportPreview, Item, ItemInput};
use crate::db;
use crate::error::IndexedErrors;
use crate::error::{AppError, AppResult};
use crate::fsutil::InstanceLock;
use crate::gst;
use crate::keystore::{self, KeyStore};
use crate::roles::{Permission, Role, needs_reauth, role_allows};
use crate::setup::{self, BillingSettings, BusinessDetails, MessagingSettings, SetupDraft};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;
use serde_json::json;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

pub const DB_FILE: &str = "revisit.db";
pub const KEY_FILE: &str = "revisit.key";
const DEFAULT_IDLE_SECS: u64 = 5 * 60;
/// How long a re-entered PIN unlocks sensitive screens. Long enough to add
/// a few staff in one go without being asked again and again.
const REAUTH_WINDOW: Duration = Duration::from_secs(5 * 60);
const PENDING_SETUP_TTL: Duration = Duration::from_secs(30 * 60);

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct SessionInfo {
    pub user_id: i64,
    pub name: String,
    pub role: Role,
}

#[derive(Debug, Clone, Serialize)]
pub struct AppStatus {
    pub business_type: BusinessType,
    pub setup_complete: bool,
    pub session: Option<SessionInfo>,
    pub idle_timeout_secs: u64,
    pub audit_ok: bool,
    /// For the owner's reminder: no backup folder yet, or the last good
    /// backup is older than 3 days.
    pub backup_folder_set: bool,
    pub backup_overdue: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct UserSummary {
    pub id: i64,
    pub name: String,
    pub role: Role,
    pub active: bool,
}

#[derive(Serialize)]
pub struct OwnerSetupChallenge {
    /// Shown once, for the owner to write down / print.
    pub recovery_key: String,
    /// 1-based group number the owner must type back.
    pub confirm_group: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct LoginResult {
    pub session: SessionInfo,
    /// For the owner: lockouts on any account since the owner last signed in.
    pub lockouts_since_last_owner_login: i64,
}

struct Session {
    info: SessionInfo,
    last_activity: Instant,
    elevated_until: Option<Instant>,
}

struct PendingOwner {
    name: String,
    pin_hash: String,
    recovery_key: Zeroizing<String>, // normalised (no dashes)
    confirm_group: usize,            // 0-based
    created: Instant,
}

#[derive(Default)]
pub(crate) struct State {
    session: Option<Session>,
    pending_owner: Option<PendingOwner>,
    /// Monotonic lockouts so moving the Windows clock forward can't end one early.
    mono_lock: HashMap<i64, Instant>,
    recovery_failures: u32,
    recovery_blocked_until: Option<Instant>,
}

pub struct Core {
    business_type: BusinessType,
    conn: Mutex<Connection>,
    state: Mutex<State>,
    idle_secs: AtomicU64,
    startup_audit: AuditReport,
    data_dir: PathBuf,
    /// Kept to re-open the database after a restore.
    key: keystore::DbKey,
    _lock: InstanceLock,
}

fn clean_name(name: &str) -> AppResult<String> {
    let n = name.trim();
    if n.is_empty() || n.chars().count() > 60 || n.chars().any(crate::text::hidden) {
        return Err(AppError::validation("Enter a name of 1 to 60 characters."));
    }
    Ok(n.to_string())
}

impl Core {
    /// Open the data directory for a business type, creating it on first run.
    pub fn open(
        data_dir: &Path,
        keys: &dyn KeyStore,
        business_type: BusinessType,
    ) -> AppResult<Self> {
        let lock = InstanceLock::acquire(data_dir)?;
        let db_path = data_dir.join(DB_FILE);
        let key = match (db_path.exists(), keys.load()?) {
            (true, Some(k)) | (false, Some(k)) => k,
            // Never silently create a new key for existing data.
            (true, None) => return Err(AppError::KeyMissing),
            (false, None) => {
                let k = keystore::generate_key()?;
                keys.store_new(&k)?;
                k
            }
        };
        let mut conn = db::open_encrypted(&db_path, &key)?;
        // A damaged file is found before anything is written to it.
        let check: String = conn
            .query_row("PRAGMA quick_check", [], |r| r.get(0))
            .map_err(|_| AppError::DbCorrupt)?;
        if check != "ok" {
            return Err(AppError::DbCorrupt);
        }
        // Back up before any upgrade of existing data (spec 9.5 #36).
        let version = db::schema_version(&conn).unwrap_or(0);
        let latest = db::MIGRATIONS.last().map_or(0, |m| m.0);
        if version > 0 && version < latest {
            crate::backup::before_upgrade(&mut conn, data_dir, business_type)?;
        }
        db::migrate(&mut conn)?;

        match db::get_setting(&conn, "business_type")? {
            None => {
                let tx = conn.transaction()?;
                db::set_setting(&tx, "business_type", business_type.as_str())?;
                audit::append(
                    &tx,
                    None,
                    "app.initialised",
                    "app",
                    "",
                    json!({"business_type": business_type.as_str()}),
                )?;
                tx.commit()?;
            }
            Some(s) if s == business_type.as_str() => {}
            Some(_) => return Err(AppError::BusinessTypeMismatch),
        }
        // A random id for this shop's data, carried in its backups, so a
        // restore can tell "an older copy of this shop" from someone else's.
        if db::get_setting(&conn, "shop_id")?.is_none() {
            let id = hex::encode(crate::auth::random_bytes::<16>()?);
            db::set_setting(&conn, "shop_id", &id)?;
        }

        let idle = db::get_setting(&conn, "idle_timeout_secs")?
            .and_then(|s| s.parse().ok())
            .unwrap_or(DEFAULT_IDLE_SECS);
        let startup_audit = audit::verify(&conn)?;

        Ok(Self {
            business_type,
            conn: Mutex::new(conn),
            state: Mutex::new(State::default()),
            idle_secs: AtomicU64::new(idle),
            startup_audit,
            data_dir: data_dir.to_path_buf(),
            key,
            _lock: lock,
        })
    }

    pub(crate) fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    pub(crate) fn db_key(&self) -> &keystore::DbKey {
        &self.key
    }

    /// Replace the open database file with `staging` (already encrypted with
    /// this computer's key). The old file is kept as `rollback`. Everyone is
    /// signed out. If anything fails, the old file is put back.
    pub(crate) fn swap_database(
        &self,
        db_path: &Path,
        staging: &Path,
        rollback: &Path,
    ) -> AppResult<()> {
        let mut conn = self.conn();
        let _ = conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
        let old = std::mem::replace(&mut *conn, crate::backup::placeholder()?);
        drop(old);
        let side = |ext: &str| PathBuf::from(format!("{}{ext}", db_path.to_string_lossy()));
        std::fs::rename(db_path, rollback)?;
        for ext in ["-wal", "-shm"] {
            let _ = std::fs::rename(
                side(ext),
                PathBuf::from(format!("{}{ext}", rollback.to_string_lossy())),
            );
        }
        let opened = (|| -> AppResult<Connection> {
            std::fs::rename(staging, db_path)?;
            let mut c = db::open_encrypted(db_path, &self.key)?;
            db::migrate(&mut c)?;
            if db::get_setting(&c, "business_type")?.as_deref() != Some(self.business_type.as_str())
            {
                return Err(AppError::BusinessTypeMismatch);
            }
            Ok(c)
        })();
        match opened {
            Ok(c) => {
                let idle = db::get_setting(&c, "idle_timeout_secs")?
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(DEFAULT_IDLE_SECS);
                self.idle_secs.store(idle, Ordering::Relaxed);
                *conn = c;
                drop(conn);
                let mut st = self.st();
                st.session = None;
                st.pending_owner = None;
                Ok(())
            }
            Err(e) => {
                let _ = std::fs::remove_file(db_path);
                std::fs::rename(rollback, db_path)?;
                *conn = db::open_encrypted(db_path, &self.key)?;
                Err(e)
            }
        }
    }

    pub(crate) fn check_recovery_lock(&self) -> AppResult<()> {
        let st = self.st();
        if let Some(t) = st.recovery_blocked_until
            && Instant::now() < t
        {
            return Err(AppError::LockedOut((t - Instant::now()).as_secs().max(1)));
        }
        Ok(())
    }

    pub(crate) fn recovery_failed(&self) {
        let mut st = self.st();
        st.recovery_failures += 1;
        let lock = auth::lockout_secs(st.recovery_failures as i64 + 2); // 3 free tries
        if lock > 0 {
            st.recovery_blocked_until = Some(Instant::now() + Duration::from_secs(lock as u64));
        }
        drop(st);
        let _ = audit::append(
            &self.conn(),
            None,
            "auth.recovery_failed",
            "user",
            "",
            json!({}),
        );
    }

    pub(crate) fn recovery_succeeded(&self) {
        let mut st = self.st();
        st.recovery_failures = 0;
        st.recovery_blocked_until = None;
    }

    pub(crate) fn conn(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(|p| p.into_inner())
    }
    pub(crate) fn st(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn idle(&self) -> Duration {
        Duration::from_secs(self.idle_secs.load(Ordering::Relaxed))
    }

    fn expire_if_idle(&self, st: &mut State) {
        if let Some(s) = &st.session
            && s.last_activity.elapsed() >= self.idle()
        {
            st.session = None;
        }
    }

    fn setup_complete_inner(conn: &Connection) -> AppResult<bool> {
        let flag = db::get_setting(conn, "setup_complete")?.as_deref() == Some("1");
        let owner: i64 = conn.query_row(
            "SELECT count(*) FROM users WHERE role = 'owner' AND active = 1",
            [],
            |r| r.get(0),
        )?;
        Ok(flag && owner == 1)
    }

    /// Check the current session may perform `perm`. Denials are audited.
    pub fn require(&self, perm: Permission) -> AppResult<SessionInfo> {
        let mut st = self.st();
        self.expire_if_idle(&mut st);
        let Some(s) = st.session.as_mut() else {
            return Err(AppError::NotAuthenticated);
        };
        if !role_allows(s.info.role, perm) {
            let uid = s.info.user_id;
            drop(st);
            let conn = self.conn();
            audit::append(
                &conn,
                Some(uid),
                "auth.denied",
                "permission",
                &format!("{perm:?}"),
                json!({}),
            )?;
            return Err(AppError::Forbidden);
        }
        // The account may have been deactivated since sign-in.
        let still_active: bool = self
            .conn()
            .query_row(
                "SELECT active = 1 FROM users WHERE id = ?1",
                [s.info.user_id],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or(false);
        if !still_active {
            st.session = None;
            return Err(AppError::NotAuthenticated);
        }
        if needs_reauth(perm) && !s.elevated_until.is_some_and(|t| Instant::now() < t) {
            return Err(AppError::ReauthRequired);
        }
        s.last_activity = Instant::now();
        Ok(s.info.clone())
    }

    // ------------------------------------------------------------ status

    pub fn business_type(&self) -> BusinessType {
        self.business_type
    }

    pub fn status(&self) -> AppResult<AppStatus> {
        let (setup_complete, backup) = {
            let conn = self.conn();
            (
                Self::setup_complete_inner(&conn)?,
                crate::backup::status(&conn)?,
            )
        };
        let mut st = self.st();
        self.expire_if_idle(&mut st);
        Ok(AppStatus {
            backup_folder_set: backup.folder.is_some(),
            backup_overdue: backup.overdue,
            business_type: self.business_type,
            setup_complete,
            session: st.session.as_ref().map(|s| s.info.clone()),
            idle_timeout_secs: self.idle().as_secs(),
            audit_ok: self.startup_audit.ok,
        })
    }

    /// Activity ping from the UI (keyboard/mouse). Does not revive an expired session.
    pub fn heartbeat(&self) -> bool {
        let mut st = self.st();
        self.expire_if_idle(&mut st);
        match st.session.as_mut() {
            Some(s) => {
                s.last_activity = Instant::now();
                true
            }
            None => false,
        }
    }

    /// Users shown on the lock screen picker (no secrets).
    pub fn login_users(&self) -> AppResult<Vec<UserSummary>> {
        let conn = self.conn();
        if !Self::setup_complete_inner(&conn)? {
            return Ok(vec![]);
        }
        let mut stmt = conn.prepare(
            "SELECT id, name, role, active FROM users WHERE active = 1
             ORDER BY CASE role WHEN 'owner' THEN 0 WHEN 'manager' THEN 1 ELSE 2 END, name",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(UserSummary {
                id: r.get(0)?,
                name: r.get(1)?,
                role: Role::parse(&r.get::<_, String>(2)?).unwrap_or(Role::Staff),
                active: r.get::<_, i64>(3)? == 1,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    // ------------------------------------------------------------ first-run owner setup

    /// Step 5 of the wizard, part 1: validate the owner's PIN and generate a
    /// recovery key. Nothing is written until `complete_owner_setup`.
    pub fn begin_owner_setup(&self, name: &str, secret: &str) -> AppResult<OwnerSetupChallenge> {
        if Self::setup_complete_inner(&self.conn())? {
            return Err(AppError::AlreadySetUp);
        }
        if let Some(first) = setup::draft_missing(&setup::load_draft(&self.conn())?)
            .into_iter()
            .next()
        {
            return Err(AppError::Validation(first));
        }
        let name = clean_name(name)?;
        auth::check_new_secret(secret, auth::MIN_PIN_PRIVILEGED).map_err(AppError::Validation)?;
        let pin_hash = auth::hash_secret(secret)?;
        let display = auth::generate_recovery_key()?;
        let normalized = auth::normalize_recovery_key(&display)
            .ok_or_else(|| AppError::Internal("rk".into()))?;
        let confirm_group = (auth::random_bytes::<1>()?[0] as usize) % auth::RECOVERY_GROUPS;
        self.st().pending_owner = Some(PendingOwner {
            name,
            pin_hash,
            recovery_key: normalized,
            confirm_group,
            created: Instant::now(),
        });
        Ok(OwnerSetupChallenge {
            recovery_key: display.to_string(),
            confirm_group: confirm_group + 1,
        })
    }

    pub fn cancel_owner_setup(&self) {
        self.st().pending_owner = None;
    }

    /// Part 2: the owner types back the requested group; then everything is
    /// committed in one transaction and the owner is signed in.
    pub fn complete_owner_setup(&self, typed_group: &str) -> AppResult<SessionInfo> {
        let mut st = self.st();
        let pending = st.pending_owner.as_ref().ok_or(AppError::NotSetUp)?;
        if pending.created.elapsed() > PENDING_SETUP_TTL {
            st.pending_owner = None;
            return Err(AppError::validation(
                "Setup timed out. Please create your PIN again.",
            ));
        }
        let typed = auth::normalize_symbols(typed_group).unwrap_or_default();
        let expected = auth::recovery_group(&pending.recovery_key, pending.confirm_group);
        if !auth::ct_eq(&typed, expected) {
            return Err(AppError::validation(format!(
                "That doesn't match group {} of your Recovery Key. Check what you wrote down.",
                pending.confirm_group + 1
            )));
        }
        let pending = st.pending_owner.as_ref().expect("checked above");

        let backup_salt = auth::random_bytes::<16>()?;
        let backup_key = auth::derive_key(&pending.recovery_key, &backup_salt)?;
        let verifier = auth::hash_secret(&pending.recovery_key)?;

        let mut conn = self.conn();
        if Self::setup_complete_inner(&conn)? {
            return Err(AppError::AlreadySetUp);
        }
        let tx = conn.transaction()?;
        let now = db::now_unix();
        tx.execute(
            "INSERT INTO users (name, role, pin_hash, created_at, updated_at) VALUES (?1, 'owner', ?2, ?3, ?3)",
            params![pending.name, pending.pin_hash, now],
        )?;
        let uid = tx.last_insert_rowid();
        db::put_secret(&tx, "recovery_verifier", verifier.as_bytes())?;
        db::put_secret(&tx, "backup_key_salt", &backup_salt)?;
        db::put_secret(&tx, "backup_key", &backup_key[..])?;
        let item_count = setup::apply_draft(&tx)?;
        db::set_setting(&tx, "setup_complete", "1")?;
        db::set_setting(&tx, "setup_completed_at", &now.to_string())?;
        audit::append(
            &tx,
            Some(uid),
            "setup.owner_created",
            "user",
            &uid.to_string(),
            json!({}),
        )?;
        let head = audit::append(
            &tx,
            Some(uid),
            "setup.completed",
            "app",
            "",
            json!({"items": item_count}),
        )?;
        db::set_setting(&tx, "owner_seen_audit_id", &head.to_string())?;
        tx.commit()?;
        drop(conn);

        let info = SessionInfo {
            user_id: uid,
            name: pending.name.clone(),
            role: Role::Owner,
        };
        st.pending_owner = None;
        st.session = Some(Session {
            info: info.clone(),
            last_activity: Instant::now(),
            elevated_until: None,
        });
        Ok(info)
    }

    // ------------------------------------------------------------ sign in / out

    /// Check a user's PIN with lockout accounting and auditing. Does not
    /// touch the session. Returns the user's name and role on success.
    pub(crate) fn verify_user_secret(
        &self,
        st: &mut State,
        user_id: i64,
        secret: &str,
    ) -> AppResult<(String, Role)> {
        if let Some(t) = st.mono_lock.get(&user_id)
            && Instant::now() < *t
        {
            return Err(AppError::LockedOut((*t - Instant::now()).as_secs().max(1)));
        }
        let conn = self.conn();
        if !Self::setup_complete_inner(&conn)? {
            return Err(AppError::NotSetUp);
        }
        let row: Option<(String, String, String, i64, Option<i64>)> = conn
            .query_row(
                "SELECT name, role, pin_hash, failed_attempts, locked_until FROM users WHERE id = ?1 AND active = 1",
                [user_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .optional()?;
        let Some((name, role, pin_hash, failed, locked_until)) = row else {
            auth::dummy_verify(secret);
            return Err(AppError::InvalidCredentials(None));
        };
        let now = db::now_unix();
        if let Some(until) = locked_until
            && until > now
        {
            return Err(AppError::LockedOut((until - now) as u64));
        }
        if !auth::verify_secret(secret, &pin_hash) {
            let failed = failed + 1;
            let lock = auth::lockout_secs(failed);
            let tx = conn.unchecked_transaction()?;
            tx.execute(
                "UPDATE users SET failed_attempts = ?1, locked_until = ?2, updated_at = ?3 WHERE id = ?4",
                params![failed, (lock > 0).then_some(now + lock), now, user_id],
            )?;
            audit::append(
                &tx,
                Some(user_id),
                "auth.failed",
                "user",
                &user_id.to_string(),
                json!({"attempt": failed}),
            )?;
            if lock > 0 {
                audit::append(
                    &tx,
                    Some(user_id),
                    "auth.lockout",
                    "user",
                    &user_id.to_string(),
                    json!({"seconds": lock}),
                )?;
            }
            tx.commit()?;
            if lock > 0 {
                st.mono_lock
                    .insert(user_id, Instant::now() + Duration::from_secs(lock as u64));
                return Err(AppError::LockedOut(lock as u64));
            }
            // Tell people when they're close to a lock, so it isn't a surprise.
            let left = auth::MAX_FREE_ATTEMPTS - failed;
            return Err(AppError::InvalidCredentials((left <= 2).then_some(left)));
        }
        if failed > 0 || locked_until.is_some() {
            conn.execute(
                "UPDATE users SET failed_attempts = 0, locked_until = NULL, updated_at = ?1 WHERE id = ?2",
                params![now, user_id],
            )?;
        }
        st.mono_lock.remove(&user_id);
        let role = Role::parse(&role).ok_or_else(|| AppError::Internal("bad role".into()))?;
        Ok((name, role))
    }

    pub fn login(&self, user_id: i64, secret: &str) -> AppResult<LoginResult> {
        let mut st = self.st();
        // Clear any previous user's session first (no state carries over on switch).
        st.session = None;
        let (name, role) = self.verify_user_secret(&mut st, user_id, secret)?;

        let conn = self.conn();
        let tx = conn.unchecked_transaction()?;
        let login_id = audit::append(
            &tx,
            Some(user_id),
            "auth.login",
            "user",
            &user_id.to_string(),
            json!({}),
        )?;
        let mut lockouts = 0;
        if role == Role::Owner {
            let seen: i64 = db::get_setting(&tx, "owner_seen_audit_id")?
                .and_then(|s| s.parse().ok())
                .unwrap_or(0);
            lockouts = tx.query_row(
                "SELECT count(*) FROM audit_log WHERE action = 'auth.lockout' AND id > ?1",
                [seen],
                |r| r.get(0),
            )?;
            db::set_setting(&tx, "owner_seen_audit_id", &login_id.to_string())?;
        }
        tx.commit()?;

        let info = SessionInfo {
            user_id,
            name,
            role,
        };
        st.session = Some(Session {
            info: info.clone(),
            last_activity: Instant::now(),
            elevated_until: None,
        });
        Ok(LoginResult {
            session: info,
            lockouts_since_last_owner_login: lockouts,
        })
    }

    /// Sign out / lock the counter. Clears all in-memory session state.
    pub fn logout(&self) {
        let mut st = self.st();
        if let Some(s) = st.session.take() {
            drop(st);
            let conn = self.conn();
            let _ = audit::append(
                &conn,
                Some(s.info.user_id),
                "auth.logout",
                "user",
                &s.info.user_id.to_string(),
                json!({}),
            );
        }
    }

    /// Sign everyone out at once: Windows was locked, or the computer slept.
    pub fn lock_now(&self, reason: &str) {
        let taken = self.st().session.take();
        if let Some(s) = taken {
            let _ = audit::append(
                &self.conn(),
                Some(s.info.user_id),
                "auth.locked",
                "user",
                &s.info.user_id.to_string(),
                json!({"reason": reason}),
            );
        }
    }

    /// Re-enter the current user's PIN before a sensitive screen. A typo
    /// just returns an error (with tries left); only an actual lockout ends
    /// the session.
    pub fn reauth(&self, secret: &str) -> AppResult<()> {
        let mut st = self.st();
        self.expire_if_idle(&mut st);
        let uid = st
            .session
            .as_ref()
            .ok_or(AppError::NotAuthenticated)?
            .info
            .user_id;
        match self.verify_user_secret(&mut st, uid, secret) {
            Ok(_) => {
                if let Some(s) = st.session.as_mut() {
                    s.elevated_until = Some(Instant::now() + REAUTH_WINDOW);
                    s.last_activity = Instant::now();
                }
                drop(st);
                audit::append(
                    &self.conn(),
                    Some(uid),
                    "auth.reauth",
                    "user",
                    &uid.to_string(),
                    json!({}),
                )?;
                Ok(())
            }
            Err(e @ AppError::LockedOut(_)) => {
                st.session = None;
                Err(e)
            }
            Err(e) => Err(e),
        }
    }

    // ------------------------------------------------------------ recovery

    /// Reset the owner's PIN using the Recovery Key (no other way exists).
    pub fn reset_owner_secret(&self, recovery_key: &str, new_secret: &str) -> AppResult<()> {
        self.check_recovery_lock()?;
        auth::check_new_secret(new_secret, auth::MIN_PIN_PRIVILEGED)
            .map_err(AppError::Validation)?;
        let conn = self.conn();
        let verifier = db::get_secret(&conn, "recovery_verifier")?.ok_or(AppError::NotSetUp)?;
        let verifier = String::from_utf8(verifier.to_vec())
            .map_err(|_| AppError::Internal("verifier".into()))?;
        let ok = auth::normalize_recovery_key(recovery_key)
            .is_some_and(|n| auth::verify_secret(&n, &verifier));
        if !ok {
            drop(conn);
            self.recovery_failed();
            return Err(AppError::validation("That Recovery Key is not correct."));
        }
        let new_hash = auth::hash_secret(new_secret)?;
        let now = db::now_unix();
        let tx = conn.unchecked_transaction()?;
        let uid: i64 = tx.query_row(
            "SELECT id FROM users WHERE role = 'owner' AND active = 1",
            [],
            |r| r.get(0),
        )?;
        tx.execute(
            "UPDATE users SET pin_hash = ?1, failed_attempts = 0, locked_until = NULL, updated_at = ?2 WHERE id = ?3",
            params![new_hash, now, uid],
        )?;
        audit::append(
            &tx,
            Some(uid),
            "auth.owner_pin_reset_by_recovery_key",
            "user",
            &uid.to_string(),
            json!({}),
        )?;
        tx.commit()?;
        drop(conn);
        let mut st = self.st();
        st.recovery_failures = 0;
        st.recovery_blocked_until = None;
        st.mono_lock.remove(&uid);
        st.session = None;
        Ok(())
    }

    // ------------------------------------------------------------ users (owner)

    pub fn list_users(&self) -> AppResult<Vec<UserSummary>> {
        self.require(Permission::ManageUsers)?;
        let conn = self.conn();
        let mut stmt = conn.prepare("SELECT id, name, role, active FROM users ORDER BY id")?;
        let rows = stmt.query_map([], |r| {
            Ok(UserSummary {
                id: r.get(0)?,
                name: r.get(1)?,
                role: Role::parse(&r.get::<_, String>(2)?).unwrap_or(Role::Staff),
                active: r.get::<_, i64>(3)? == 1,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn create_user(&self, name: &str, role: Role, secret: &str) -> AppResult<UserSummary> {
        let me = self.require(Permission::ManageUsers)?;
        if role == Role::Owner {
            return Err(AppError::validation("There can only be one owner."));
        }
        let name = clean_name(name)?;
        let min = if role == Role::Staff {
            auth::MIN_PIN_STAFF
        } else {
            auth::MIN_PIN_PRIVILEGED
        };
        auth::check_new_secret(secret, min).map_err(AppError::Validation)?;
        let hash = auth::hash_secret(secret)?;
        let conn = self.conn();
        let tx = conn.unchecked_transaction()?;
        let now = db::now_unix();
        tx.execute(
            "INSERT INTO users (name, role, pin_hash, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?4)",
            params![name, role.as_str(), hash, now],
        )?;
        let id = tx.last_insert_rowid();
        audit::append(
            &tx,
            Some(me.user_id),
            "user.created",
            "user",
            &id.to_string(),
            json!({"role": role.as_str()}),
        )?;
        tx.commit()?;
        Ok(UserSummary {
            id,
            name,
            role,
            active: true,
        })
    }

    pub fn set_user_active(&self, user_id: i64, active: bool) -> AppResult<()> {
        let me = self.require(Permission::ManageUsers)?;
        let conn = self.conn();
        let role: Option<String> = conn
            .query_row("SELECT role FROM users WHERE id = ?1", [user_id], |r| {
                r.get(0)
            })
            .optional()?;
        match role.as_deref() {
            None => return Err(AppError::validation("User not found.")),
            Some("owner") => {
                return Err(AppError::validation(
                    "The owner account can't be deactivated.",
                ));
            }
            _ => {}
        }
        let tx = conn.unchecked_transaction()?;
        tx.execute(
            "UPDATE users SET active = ?1, updated_at = ?2 WHERE id = ?3",
            params![active as i64, db::now_unix(), user_id],
        )?;
        audit::append(
            &tx,
            Some(me.user_id),
            "user.active_changed",
            "user",
            &user_id.to_string(),
            json!({"active": active}),
        )?;
        tx.commit()?;
        Ok(())
    }

    // ------------------------------------------------------------ security settings (owner)

    pub fn set_idle_timeout(&self, secs: u64) -> AppResult<()> {
        let me = self.require(Permission::ManageSecurity)?;
        if !(60..=3600).contains(&secs) {
            return Err(AppError::validation(
                "Auto-lock must be between 1 and 60 minutes.",
            ));
        }
        let conn = self.conn();
        let tx = conn.unchecked_transaction()?;
        db::set_setting(&tx, "idle_timeout_secs", &secs.to_string())?;
        audit::append(
            &tx,
            Some(me.user_id),
            "settings.idle_timeout",
            "settings",
            "",
            json!({"secs": secs}),
        )?;
        tx.commit()?;
        self.idle_secs.store(secs, Ordering::Relaxed);
        Ok(())
    }

    pub fn verify_audit_log(&self) -> AppResult<AuditReport> {
        self.require(Permission::ViewAuditLog)?;
        audit::verify(&self.conn())
    }

    // ------------------------------------------------------------ first-run wizard (steps 1–4)

    fn require_not_set_up(&self, conn: &Connection) -> AppResult<()> {
        if Self::setup_complete_inner(conn)? {
            Err(AppError::AlreadySetUp)
        } else {
            Ok(())
        }
    }

    pub fn setup_draft(&self) -> AppResult<(SetupDraft, Option<String>)> {
        let conn = self.conn();
        self.require_not_set_up(&conn)?;
        Ok((
            setup::load_draft(&conn)?,
            setup::asset_data_url(&conn, "draft_logo")?,
        ))
    }

    /// Step 1. Validates every item; saves only if all are valid.
    pub fn setup_save_items(&self, items: Vec<ItemInput>) -> AppResult<()> {
        let conn = self.conn();
        self.require_not_set_up(&conn)?;
        if items.is_empty() {
            return Err(AppError::validation(
                "Add at least one product or service to continue.",
            ));
        }
        if items.len() > catalog::MAX_IMPORT_ROWS {
            return Err(AppError::validation(
                "That's too many items for setup. Add the rest from the Catalog later.",
            ));
        }
        let mut out = Vec::with_capacity(items.len());
        let mut errs = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for (index, it) in items.iter().enumerate() {
            match catalog::validate_item(it, true) {
                Ok(v) if seen.insert(catalog::name_key(&v.name)) => out.push(v),
                Ok(_) => errs.push(IndexedErrors {
                    index,
                    errors: vec![catalog::FieldError {
                        field: "name",
                        message: "This name is used twice.".into(),
                    }],
                }),
                Err(errors) => errs.push(IndexedErrors { index, errors }),
            }
        }
        if !errs.is_empty() {
            return Err(AppError::ItemFields(errs));
        }
        let mut d = setup::load_draft(&conn)?;
        d.items = out;
        setup::store_draft(&conn, &d)
    }

    pub fn setup_save_business(&self, b: BusinessDetails) -> AppResult<BusinessDetails> {
        let conn = self.conn();
        self.require_not_set_up(&conn)?;
        let v = setup::validate_business(&b).map_err(AppError::Fields)?;
        let mut d = setup::load_draft(&conn)?;
        d.business = Some(v.clone());
        setup::store_draft(&conn, &d)?;
        Ok(v)
    }

    pub fn setup_save_billing(&self, b: BillingSettings) -> AppResult<BillingSettings> {
        let conn = self.conn();
        self.require_not_set_up(&conn)?;
        let v = setup::validate_billing(&b).map_err(AppError::Fields)?;
        let mut d = setup::load_draft(&conn)?;
        d.billing = Some(v.clone());
        setup::store_draft(&conn, &d)?;
        Ok(v)
    }

    pub fn setup_save_messaging(&self, m: MessagingSettings) -> AppResult<MessagingSettings> {
        let conn = self.conn();
        self.require_not_set_up(&conn)?;
        let v = setup::validate_messaging(&m).map_err(AppError::Fields)?;
        let mut d = setup::load_draft(&conn)?;
        d.messaging = Some(v.clone());
        setup::store_draft(&conn, &d)?;
        Ok(v)
    }

    /// Parse pasted rows or a CSV file's text during setup. Names already in
    /// the wizard list count as duplicates.
    pub fn setup_parse_import(
        &self,
        text: &str,
        current_names: &[String],
        default_gst_bp: i64,
    ) -> AppResult<ImportPreview> {
        self.require_not_set_up(&self.conn())?;
        let gst = match gst::check_rate(default_gst_bp) {
            gst::RateCheck::Invalid => 0,
            _ => default_gst_bp,
        };
        catalog::parse_import(text, gst, true, current_names)
    }

    pub fn setup_set_logo(&self, bytes: &[u8]) -> AppResult<String> {
        let png = setup::process_logo(bytes)?;
        let conn = self.conn();
        self.require_not_set_up(&conn)?;
        setup::store_asset(&conn, "draft_logo", &png)?;
        Ok(setup::asset_data_url(&conn, "draft_logo")?.expect("just stored"))
    }

    pub fn setup_clear_logo(&self) -> AppResult<()> {
        let conn = self.conn();
        self.require_not_set_up(&conn)?;
        conn.execute("DELETE FROM assets WHERE key = 'draft_logo'", [])?;
        Ok(())
    }

    // ------------------------------------------------------------ catalog

    pub fn catalog_list(&self, include_inactive: bool) -> AppResult<Vec<Item>> {
        let me = self.require(Permission::Billing)?;
        let inactive = include_inactive && role_allows(me.role, Permission::EditCatalog);
        catalog::list(&self.conn(), inactive)
    }

    pub fn catalog_create(&self, input: ItemInput) -> AppResult<Item> {
        let me = self.require(Permission::EditCatalog)?;
        let v = catalog::validate_item(&input, me.role == Role::Owner).map_err(AppError::Fields)?;
        let conn = self.conn();
        let tx = conn.unchecked_transaction()?;
        let id = catalog::insert(&tx, &v)?;
        audit::append(
            &tx,
            Some(me.user_id),
            "item.created",
            "item",
            &id.to_string(),
            json!({"price_paise": v.price_paise, "gst_rate_bp": v.gst_rate_bp}),
        )?;
        tx.commit()?;
        catalog::get(&conn, id)?.ok_or_else(|| AppError::Internal("item vanished".into()))
    }

    pub fn catalog_update(&self, id: i64, input: ItemInput) -> AppResult<Item> {
        let me = self.require(Permission::EditCatalog)?;
        let v = catalog::validate_item(&input, me.role == Role::Owner).map_err(AppError::Fields)?;
        let conn = self.conn();
        let old =
            catalog::get(&conn, id)?.ok_or_else(|| AppError::validation("Item not found."))?;
        if old.input.is_free && me.role != Role::Owner {
            return Err(AppError::validation(
                "Only the owner can change an item marked free.",
            ));
        }
        let tx = conn.unchecked_transaction()?;
        catalog::update(&tx, id, &v)?;
        let mut details = serde_json::Map::new();
        if old.input.price_paise != v.price_paise {
            details.insert("price_paise_old".into(), old.input.price_paise.into());
            details.insert("price_paise_new".into(), v.price_paise.into());
        }
        if old.input.gst_rate_bp != v.gst_rate_bp {
            details.insert("gst_rate_bp_old".into(), old.input.gst_rate_bp.into());
            details.insert("gst_rate_bp_new".into(), v.gst_rate_bp.into());
        }
        if old.input.is_free != v.is_free {
            details.insert("is_free".into(), v.is_free.into());
        }
        let action = if details.contains_key("price_paise_new") {
            "item.price_changed"
        } else {
            "item.updated"
        };
        audit::append(
            &tx,
            Some(me.user_id),
            action,
            "item",
            &id.to_string(),
            serde_json::Value::Object(details),
        )?;
        tx.commit()?;
        catalog::get(&conn, id)?.ok_or_else(|| AppError::Internal("item vanished".into()))
    }

    pub fn catalog_set_active(&self, id: i64, active: bool) -> AppResult<()> {
        let me = self.require(Permission::EditCatalog)?;
        let conn = self.conn();
        let tx = conn.unchecked_transaction()?;
        let r = tx.execute(
            "UPDATE items SET active = ?1, updated_at = ?2 WHERE id = ?3",
            params![active as i64, db::now_unix(), id],
        );
        match r {
            Ok(0) => return Err(AppError::validation("Item not found.")),
            Ok(_) => {}
            Err(rusqlite::Error::SqliteFailure(e, _))
                if e.code == rusqlite::ErrorCode::ConstraintViolation =>
            {
                return Err(AppError::validation(
                    "Another active item already has this name. Rename one first.",
                ));
            }
            Err(e) => return Err(e.into()),
        }
        audit::append(
            &tx,
            Some(me.user_id),
            "item.active_changed",
            "item",
            &id.to_string(),
            json!({"active": active}),
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn catalog_parse_import(
        &self,
        text: &str,
        default_gst_bp: i64,
    ) -> AppResult<ImportPreview> {
        let me = self.require(Permission::EditCatalog)?;
        let gst = match gst::check_rate(default_gst_bp) {
            gst::RateCheck::Invalid => 0,
            _ => default_gst_bp,
        };
        let names = catalog::active_names(&self.conn())?;
        catalog::parse_import(text, gst, me.role == Role::Owner, &names)
    }

    /// Add previewed rows. Re-validated here; all-or-nothing.
    pub fn catalog_import(&self, items: Vec<ItemInput>) -> AppResult<usize> {
        let me = self.require(Permission::EditCatalog)?;
        if items.is_empty() || items.len() > catalog::MAX_IMPORT_ROWS {
            return Err(AppError::validation("Nothing to import."));
        }
        let mut valid = Vec::new();
        let mut errs = Vec::new();
        for (index, it) in items.iter().enumerate() {
            match catalog::validate_item(it, me.role == Role::Owner) {
                Ok(v) => valid.push(v),
                Err(errors) => errs.push(IndexedErrors { index, errors }),
            }
        }
        if !errs.is_empty() {
            return Err(AppError::ItemFields(errs));
        }
        let conn = self.conn();
        let tx = conn.unchecked_transaction()?;
        for v in &valid {
            catalog::insert(&tx, v)?;
        }
        audit::append(
            &tx,
            Some(me.user_id),
            "catalog.imported",
            "item",
            "",
            json!({"count": valid.len()}),
        )?;
        tx.commit()?;
        Ok(valid.len())
    }

    pub fn business_details(&self) -> AppResult<Option<BusinessDetails>> {
        self.require(Permission::Billing)?;
        Ok(db::get_setting(&self.conn(), "business")?.and_then(|j| serde_json::from_str(&j).ok()))
    }

    /// For tests only: raw connection access.
    #[cfg(test)]
    pub(crate) fn with_conn<T>(&self, f: impl FnOnce(&Connection) -> T) -> T {
        f(&self.conn())
    }

    #[cfg(test)]
    pub(crate) fn force_idle_secs(&self, secs: u64) {
        self.idle_secs.store(secs, Ordering::Relaxed);
    }
}
