//! Encrypted backups (spec 5.8, 9.3 #18–19, 9.5 #34–36).
//!
//! A backup is the whole database, encrypted with a key derived from the
//! owner's **Recovery Key** (Argon2id) — not this computer's key — so it can
//! be restored on a new PC. The plaintext copy only ever exists in memory.
//!
//! File format (version 1):
//!   magic   8 bytes  "RVSTBKP1"
//!   len     4 bytes  little-endian length of the header
//!   header  JSON     business type, schema version, salt, nonce, …
//!   body    XChaCha20-Poly1305(database bytes), with magic+header as AAD
//! Any change to the header or body makes decryption fail.

use crate::app::Core;
use crate::audit;
use crate::auth;
use crate::dates;
use crate::db::{self, now_unix};
use crate::error::{AppError, AppResult};
use crate::roles::Permission;
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::path::{Path, PathBuf};
use zeroize::Zeroizing;

pub const MAGIC: &[u8; 8] = b"RVSTBKP1";
pub const EXTENSION: &str = "rvbk";
/// Daily backups kept in the owner's folder.
pub const KEEP_IN_FOLDER: usize = 30;
/// Automatic copies kept in the app's own folder (before upgrades).
pub const KEEP_LOCAL: usize = 5;
/// Warn when the last good backup is older than this.
pub const OVERDUE_DAYS: i64 = 3;
pub const MAX_BACKUP_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const MAX_HEADER: usize = 4096;
pub const LOCAL_DIR: &str = "backups";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Header {
    pub format: u32,
    pub business_type: String,
    pub schema_version: i64,
    pub app_version: String,
    pub created_at: i64,
    pub kdf: String,
    pub salt: String,
    pub nonce: String,
    /// Why it was made: "manual", "daily", "before-upgrade", "before-update".
    pub reason: String,
}

/// What a backup holds, shown before restoring.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupSummary {
    pub created_at: i64,
    pub created_date: String,
    pub schema_version: i64,
    pub app_version: String,
    pub business_name: String,
    pub bills: i64,
    pub customers: i64,
    pub last_bill_date: Option<String>,
    /// Bills on this computer that the backup doesn't have. Restoring
    /// removes them from the app (their numbers are not reused).
    pub bills_only_here: i64,
    /// The backup is from this shop's own history (same first record).
    pub same_shop: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct BackupSettings {
    pub folder: Option<String>,
    /// Tax records must be kept this long (years). Revisit never deletes
    /// bills; this drives reminders (uninstall, docs).
    #[serde(default = "default_years")]
    pub retention_years: u32,
}

fn default_years() -> u32 {
    8
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupStatus {
    pub folder: Option<String>,
    pub last_ok_at: Option<i64>,
    pub last_error: Option<String>,
    pub overdue: bool,
    pub retention_years: u32,
}

fn settings(conn: &Connection) -> AppResult<BackupSettings> {
    Ok(db::get_setting(conn, "backup")?
        .and_then(|j| serde_json::from_str(&j).ok())
        .unwrap_or(BackupSettings {
            folder: None,
            retention_years: default_years(),
        }))
}

pub fn status(conn: &Connection) -> AppResult<BackupStatus> {
    let s = settings(conn)?;
    let last_ok_at: Option<i64> =
        db::get_setting(conn, "backup_last_ok_at")?.and_then(|v| v.parse().ok());
    let last_error = db::get_setting(conn, "backup_last_error")?.filter(|e| !e.is_empty());
    let overdue = match last_ok_at {
        None => true,
        Some(t) => now_unix() - t > OVERDUE_DAYS * 86_400,
    };
    Ok(BackupStatus {
        folder: s.folder,
        last_ok_at,
        last_error,
        overdue,
        retention_years: s.retention_years,
    })
}

// ---------------------------------------------------------------- encode / decode

/// The database as plain SQLite bytes, in memory only.
fn snapshot(conn: &mut Connection) -> AppResult<Zeroizing<Vec<u8>>> {
    conn.execute_batch("ATTACH DATABASE ':memory:' AS rvbk_plain KEY '';")?;
    let result = (|| -> AppResult<Zeroizing<Vec<u8>>> {
        conn.execute_batch("SELECT sqlcipher_export('rvbk_plain');")?;
        let v: i64 = conn.query_row("PRAGMA main.user_version", [], |r| r.get(0))?;
        conn.execute_batch(&format!("PRAGMA rvbk_plain.user_version = {v};"))?;
        let data = conn.serialize("rvbk_plain")?;
        Ok(Zeroizing::new(data.to_vec()))
    })();
    let _ = conn.execute_batch("DETACH DATABASE rvbk_plain;");
    result
}

pub fn encode(
    plain: &[u8],
    key: &[u8; 32],
    salt: &[u8],
    business_type: &str,
    schema_version: i64,
    reason: &str,
) -> AppResult<Vec<u8>> {
    let nonce = auth::random_bytes::<24>()?;
    let header = Header {
        format: 1,
        business_type: business_type.into(),
        schema_version,
        app_version: env!("CARGO_PKG_VERSION").into(),
        created_at: now_unix(),
        kdf: "argon2id-v1".into(),
        salt: hex::encode(salt),
        nonce: hex::encode(nonce),
        reason: reason.into(),
    };
    let hjson = serde_json::to_vec(&header).expect("json");
    let mut aad = MAGIC.to_vec();
    aad.extend_from_slice(&hjson);
    let cipher = XChaCha20Poly1305::new(key.into());
    let body = cipher
        .encrypt(
            &XNonce::from(nonce),
            Payload {
                msg: plain,
                aad: &aad,
            },
        )
        .map_err(|_| AppError::Internal("encrypt".into()))?;
    let mut out = Vec::with_capacity(12 + hjson.len() + body.len());
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&(hjson.len() as u32).to_le_bytes());
    out.extend_from_slice(&hjson);
    out.extend_from_slice(&body);
    Ok(out)
}

fn not_a_backup() -> AppError {
    AppError::validation("This isn't a Revisit backup file (or it's incomplete).")
}

/// Read the header without decrypting.
pub fn read_header(file: &[u8]) -> AppResult<(Header, &[u8], &[u8])> {
    if file.len() < 12 || &file[..8] != MAGIC {
        return Err(not_a_backup());
    }
    let n = u32::from_le_bytes(file[8..12].try_into().expect("4 bytes")) as usize;
    if n == 0 || n > MAX_HEADER || file.len() < 12 + n + 16 {
        return Err(not_a_backup());
    }
    let hbytes = &file[12..12 + n];
    let h: Header = serde_json::from_slice(hbytes).map_err(|_| not_a_backup())?;
    if h.format != 1 || h.kdf != "argon2id-v1" {
        return Err(AppError::validation(
            "This backup was made by a newer version of Revisit. Update Revisit first.",
        ));
    }
    Ok((h, hbytes, &file[12 + n..]))
}

/// Decrypt with the Recovery Key. A wrong key and a damaged file look the
/// same (the authentication tag fails), so the message covers both.
pub fn decode(file: &[u8], recovery_key: &str) -> AppResult<(Header, Zeroizing<Vec<u8>>)> {
    let (h, hbytes, body) = read_header(file)?;
    let salt = hex::decode(&h.salt).map_err(|_| not_a_backup())?;
    let nonce: [u8; 24] = hex::decode(&h.nonce)
        .ok()
        .and_then(|n| n.try_into().ok())
        .ok_or_else(not_a_backup)?;
    if salt.len() != 16 {
        return Err(not_a_backup());
    }
    let norm = auth::normalize_recovery_key(recovery_key).ok_or_else(|| {
        AppError::validation("A Recovery Key has 24 letters and digits. Check what you typed.")
    })?;
    let key = auth::derive_key(&norm, &salt)?;
    let mut aad = MAGIC.to_vec();
    aad.extend_from_slice(hbytes);
    let cipher = XChaCha20Poly1305::new((&*key).into());
    let plain = cipher
        .decrypt(
            &XNonce::from(nonce),
            Payload {
                msg: body,
                aad: &aad,
            },
        )
        .map_err(|_| {
            AppError::validation(
                "Couldn't open this backup: the Recovery Key is wrong, or the file is damaged.",
            )
        })?;
    Ok((h, Zeroizing::new(plain)))
}

/// Load decrypted bytes into a private in-memory database and check it.
fn open_plain(plain: Zeroizing<Vec<u8>>, business_type: &str) -> AppResult<Connection> {
    let mut c = Connection::open_in_memory()?;
    let n = plain.len();
    c.deserialize_read_exact("main", std::io::Cursor::new(plain.to_vec()), n, false)
        .map_err(|_| not_a_backup())?;
    drop(plain);
    let ok: String = c
        .query_row("PRAGMA integrity_check", [], |r| r.get(0))
        .map_err(|_| not_a_backup())?;
    if ok != "ok" {
        return Err(AppError::validation(
            "This backup's data is damaged. Try an older backup.",
        ));
    }
    match db::get_setting(&c, "business_type")? {
        Some(b) if b == business_type => {}
        Some(_) => {
            return Err(AppError::validation(
                "This backup is from a different Revisit (another business type). Use the matching installer.",
            ));
        }
        None => return Err(not_a_backup()),
    }
    let max_known = db::MIGRATIONS.last().map_or(0, |m| m.0);
    if db::schema_version(&c)? > max_known {
        return Err(AppError::validation(
            "This backup was made by a newer version of Revisit. Update Revisit first.",
        ));
    }
    if db::get_setting(&c, "setup_complete")?.as_deref() != Some("1") {
        return Err(AppError::validation(
            "This backup is from before setup was finished, so there's nothing to restore.",
        ));
    }
    Ok(c)
}

fn summary(c: &Connection, h: &Header) -> AppResult<BackupSummary> {
    let biz: Option<String> = db::get_setting(c, "business")?;
    let name = biz
        .and_then(|j| serde_json::from_str::<serde_json::Value>(&j).ok())
        .and_then(|v| v["name"].as_str().map(str::to_string))
        .unwrap_or_default();
    let d = dates::ist_date(h.created_at);
    Ok(BackupSummary {
        created_at: h.created_at,
        created_date: format!(
            "{:02}/{:02}/{} {}",
            d.d,
            d.m,
            d.y,
            dates::ist_time(h.created_at)
        ),
        schema_version: h.schema_version,
        app_version: h.app_version.clone(),
        business_name: name,
        bills: c.query_row("SELECT COUNT(*) FROM invoices", [], |r| r.get(0))?,
        customers: c.query_row(
            "SELECT COUNT(*) FROM customers WHERE erased_at IS NULL",
            [],
            |r| r.get(0),
        )?,
        last_bill_date: c.query_row("SELECT MAX(business_date) FROM invoices", [], |r| r.get(0))?,
        bills_only_here: 0,
        same_shop: false,
    })
}

fn title(business_type: &str) -> String {
    let mut c = business_type.chars();
    c.next()
        .map_or(String::new(), |f| f.to_uppercase().chain(c).collect())
}

/// `Revisit-Salon-backup-2026-12-10-1830-45.rvbk` (IST), `-auto` for copies
/// made before an upgrade or update.
fn file_name(business_type: &str, reason: &str) -> String {
    let now = now_unix();
    let d = dates::ist_date(now);
    let hm = dates::ist_time(now).replace(':', "");
    let suffix = if reason == "daily" || reason == "manual" {
        ""
    } else {
        "-auto"
    };
    format!(
        "Revisit-{}-backup-{}-{:02}-{:02}-{hm}-{:02}{suffix}.{EXTENSION}",
        title(business_type),
        d.y,
        d.m,
        d.d,
        now % 60
    )
}

/// Write atomically: a temporary file in the same folder, then rename.
fn write_atomic(dir: &Path, name: &str, bytes: &[u8]) -> AppResult<PathBuf> {
    use std::io::Write;
    let fin = dir.join(name);
    let tmp = dir.join(format!(".{name}.part"));
    {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    std::fs::rename(&tmp, &fin)?;
    Ok(fin)
}

/// Keep the newest `keep` backups of this business type in `dir`.
fn prune(dir: &Path, business_type: &str, keep: usize) -> AppResult<()> {
    let prefix = format!("Revisit-{}", title(business_type));
    let mut files: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(dir)?
        .filter_map(Result::ok)
        .filter(|e| {
            let n = e.file_name().to_string_lossy().to_string();
            n.starts_with(&format!("{prefix}-backup-")) && n.ends_with(&format!(".{EXTENSION}"))
        })
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    files.sort_by_key(|f| std::cmp::Reverse(f.0));
    for (_, p) in files.into_iter().skip(keep) {
        let _ = std::fs::remove_file(p);
    }
    Ok(())
}

/// A writable folder chosen in the OS dialog.
pub fn check_folder(path: &str) -> AppResult<PathBuf> {
    let p = Path::new(path);
    if !p.is_absolute() {
        return Err(AppError::validation("Choose a folder."));
    }
    let p = p
        .canonicalize()
        .map_err(|_| AppError::validation("That folder can't be found."))?;
    if !p.is_dir() {
        return Err(AppError::validation("Choose a folder."));
    }
    let probe = p.join(".revisit-write-test");
    std::fs::write(&probe, b"ok").map_err(|_| {
        AppError::validation("Revisit can't save files in that folder. Choose another.")
    })?;
    let _ = std::fs::remove_file(&probe);
    Ok(p)
}

/// The data folder's database couldn't be opened (key gone, file damaged):
/// move it aside so a fresh one can be created and a backup restored into
/// it. Nothing is deleted.
pub fn set_aside_unreadable(data_dir: &Path) -> AppResult<Option<PathBuf>> {
    let db_path = data_dir.join(crate::app::DB_FILE);
    if !db_path.exists() {
        return Ok(None);
    }
    let stamp = now_unix();
    let dest = data_dir.join(format!("{}.unreadable-{stamp}", crate::app::DB_FILE));
    std::fs::rename(&db_path, &dest)?;
    for ext in ["-wal", "-shm"] {
        let side = data_dir.join(format!("{}{ext}", crate::app::DB_FILE));
        if side.exists() {
            std::fs::rename(
                &side,
                data_dir.join(format!("{}{ext}.unreadable-{stamp}", crate::app::DB_FILE)),
            )?;
        }
    }
    Ok(Some(dest))
}

// ---------------------------------------------------------------- Core

impl Core {
    /// Encrypt the current database with the backup key.
    fn make_backup(&self, conn: &mut Connection, reason: &str) -> AppResult<Vec<u8>> {
        let key = db::get_secret(conn, "backup_key")?
            .ok_or_else(|| AppError::validation("Finish setup before making backups."))?;
        let salt = db::get_secret(conn, "backup_key_salt")?.ok_or(AppError::NotSetUp)?;
        let key: [u8; 32] = key[..]
            .try_into()
            .map_err(|_| AppError::Internal("backup key".into()))?;
        let key = Zeroizing::new(key);
        let schema = db::schema_version(conn)?;
        let plain = snapshot(conn)?;
        encode(
            &plain,
            &key,
            &salt,
            self.business_type().as_str(),
            schema,
            reason,
        )
    }

    fn record(&self, conn: &Connection, ok: bool, err: &str) -> AppResult<()> {
        if ok {
            db::set_setting(conn, "backup_last_ok_at", &now_unix().to_string())?;
            db::set_setting(conn, "backup_last_error", "")?;
        } else {
            db::set_setting(conn, "backup_last_error", err)?;
        }
        Ok(())
    }

    fn backup_to_folder(&self, conn: &mut Connection, reason: &str) -> AppResult<String> {
        let s = settings(conn)?;
        let folder = s.folder.ok_or_else(|| {
            AppError::validation("Choose a backup folder first (Settings → Backups).")
        })?;
        let dir = PathBuf::from(&folder);
        let bytes = self.make_backup(conn, reason)?;
        let name = file_name(self.business_type().as_str(), reason);
        match write_atomic(&dir, &name, &bytes) {
            Ok(_) => {
                self.record(conn, true, "")?;
                prune(&dir, self.business_type().as_str(), KEEP_IN_FOLDER)?;
                audit::append(
                    conn,
                    None,
                    "backup.created",
                    "backup",
                    reason,
                    json!({"bytes": bytes.len()}),
                )?;
                Ok(name)
            }
            Err(_) => {
                let msg =
                    "Couldn't save the backup in your backup folder. Is the USB drive plugged in?";
                self.record(conn, false, msg)?;
                Err(AppError::validation(msg))
            }
        }
    }

    pub fn backup_status(&self) -> AppResult<BackupStatus> {
        self.require(Permission::Billing)?;
        status(&self.conn())
    }

    /// Choose where backups go (a path from the OS folder dialog only).
    pub fn backup_set_folder(&self, path: &str) -> AppResult<BackupStatus> {
        let me = self.require(Permission::ManageBackups)?;
        let dir = check_folder(path)?;
        let conn = self.conn();
        let mut s = settings(&conn)?;
        s.folder = Some(dir.to_string_lossy().to_string());
        db::set_setting(&conn, "backup", &serde_json::to_string(&s).expect("json"))?;
        audit::append(
            &conn,
            Some(me.user_id),
            "backup.folder_set",
            "settings",
            "backup",
            json!({}),
        )?;
        status(&conn)
    }

    pub fn backup_set_retention(&self, years: u32) -> AppResult<BackupStatus> {
        let me = self.require(Permission::ManageBackups)?;
        if !(6..=20).contains(&years) {
            return Err(AppError::validation("Choose between 6 and 20 years."));
        }
        let conn = self.conn();
        let mut s = settings(&conn)?;
        s.retention_years = years;
        db::set_setting(&conn, "backup", &serde_json::to_string(&s).expect("json"))?;
        audit::append(
            &conn,
            Some(me.user_id),
            "backup.retention_set",
            "settings",
            "backup",
            json!({"years": years}),
        )?;
        status(&conn)
    }

    /// "Back up now".
    pub fn backup_now(&self) -> AppResult<String> {
        self.require(Permission::ManageBackups)?;
        let mut conn = self.conn();
        self.backup_to_folder(&mut conn, "manual")
    }

    /// Daily automatic backup (no sign-in needed): once a day, if a folder
    /// is set. Returns whether one was made.
    pub fn backup_auto(&self) -> AppResult<bool> {
        let mut conn = self.conn();
        if db::get_setting(&conn, "setup_complete")?.as_deref() != Some("1") {
            return Ok(false);
        }
        let s = settings(&conn)?;
        if s.folder.is_none() {
            return Ok(false);
        }
        let today = dates::ist_date(now_unix());
        let last: Option<i64> =
            db::get_setting(&conn, "backup_last_ok_at")?.and_then(|v| v.parse().ok());
        if last.is_some_and(|t| dates::ist_date(t) == today) {
            return Ok(false);
        }
        self.backup_to_folder(&mut conn, "daily").map(|_| true)
    }

    /// Before installing an update: to the backup folder if set, otherwise
    /// to the app's own folder.
    pub fn backup_before_update(&self) -> AppResult<()> {
        let mut conn = self.conn();
        if db::get_setting(&conn, "setup_complete")?.as_deref() != Some("1") {
            return Ok(());
        }
        if settings(&conn)?.folder.is_some()
            && self.backup_to_folder(&mut conn, "before-update").is_ok()
        {
            return Ok(());
        }
        let bytes = self.make_backup(&mut conn, "before-update")?;
        let dir = self.data_dir().join(LOCAL_DIR);
        std::fs::create_dir_all(&dir)?;
        write_atomic(
            &dir,
            &file_name(self.business_type().as_str(), "before-update"),
            &bytes,
        )?;
        prune(&dir, self.business_type().as_str(), KEEP_LOCAL)?;
        Ok(())
    }

    /// For the shell: may a restore start now? (Checked before any dialog.)
    pub fn restore_check(&self) -> AppResult<()> {
        self.restore_allowed()
    }

    /// Restoring is allowed before setup (new computer) or by the owner
    /// with a fresh PIN.
    fn restore_allowed(&self) -> AppResult<()> {
        let complete = db::get_setting(&self.conn(), "setup_complete")?.as_deref() == Some("1");
        if complete {
            self.require(Permission::ManageBackups)?;
        }
        Ok(())
    }

    fn recovery_attempt(
        &self,
        r: AppResult<(Header, Zeroizing<Vec<u8>>)>,
    ) -> AppResult<(Header, Zeroizing<Vec<u8>>)> {
        self.check_recovery_lock()?;
        match r {
            Ok(v) => {
                self.recovery_succeeded();
                Ok(v)
            }
            Err(e) => {
                if e.to_string().contains("Recovery Key is wrong") {
                    self.recovery_failed();
                }
                Err(e)
            }
        }
    }

    /// Open a backup file and say what's in it, without changing anything.
    pub fn backup_inspect(&self, file: &[u8], recovery_key: &str) -> AppResult<BackupSummary> {
        self.restore_allowed()?;
        let (h, plain) = self.recovery_attempt(decode(file, recovery_key))?;
        let c = open_plain(plain, self.business_type().as_str())?;
        let mut sum = summary(&c, &h)?;
        let carry = carry_from(&self.conn(), &c)?;
        sum.bills_only_here = carry.bills_only_here;
        sum.same_shop = carry.same_shop;
        Ok(sum)
    }

    /// Replace this computer's data with a backup. The current database is
    /// kept beside it as a rollback copy. Everyone is signed out.
    pub fn backup_restore(&self, file: &[u8], recovery_key: &str) -> AppResult<BackupSummary> {
        self.restore_allowed()?;
        let (h, plain) = self.recovery_attempt(decode(file, recovery_key))?;
        let plain_conn = open_plain(plain, self.business_type().as_str())?;
        let mut sum = summary(&plain_conn, &h)?;
        let carry = carry_from(&self.conn(), &plain_conn)?;
        sum.bills_only_here = carry.bills_only_here;
        sum.same_shop = carry.same_shop;
        let carried = apply_carry(&plain_conn, &carry)?;
        let data_dir = self.data_dir().to_path_buf();
        let db_path = data_dir.join(crate::app::DB_FILE);
        let staging = data_dir.join(format!("{}.restoring", crate::app::DB_FILE));
        let _ = std::fs::remove_file(&staging);
        // Re-encrypt into a new file with this computer's key.
        {
            let key_hex = Zeroizing::new(format!("x'{}'", hex::encode(&self.db_key()[..])));
            plain_conn.execute(
                "ATTACH DATABASE ?1 AS rvbk_enc KEY ?2",
                params![staging.to_string_lossy(), key_hex.as_str()],
            )?;
            plain_conn.execute_batch("SELECT sqlcipher_export('rvbk_enc');")?;
            let v: i64 = plain_conn.query_row("PRAGMA main.user_version", [], |r| r.get(0))?;
            plain_conn.execute_batch(&format!(
                "PRAGMA rvbk_enc.user_version = {v}; DETACH DATABASE rvbk_enc;"
            ))?;
        }
        drop(plain_conn);
        let rollback = data_dir.join(format!(
            "{}.before-restore-{}",
            crate::app::DB_FILE,
            now_unix()
        ));
        self.swap_database(&db_path, &staging, &rollback)?;
        let conn = self.conn();
        audit::append(
            &conn,
            None,
            "backup.restored",
            "backup",
            "",
            json!({
                "backup_created_at": h.created_at,
                "schema": h.schema_version,
                "same_shop": carry.same_shop,
                "bills_removed": carry.bills_only_here,
                "counters_kept": carried.counters,
                "filed_periods_kept": carried.filings,
                "erasures_kept": carried.erased,
                "opt_outs_kept": carried.opted_out,
            }),
        )?;
        drop(conn);
        Ok(sum)
    }
}

// ---------------------------------------------------------------- restore carry-over

/// Facts from the data being replaced that must not go back in time when an
/// older backup is restored (Phase 7 review): bill numbers already given
/// out, the clock high-water mark, filed GST periods, erased customers and
/// opt-outs. Without this, restoring last week's backup would reuse bill
/// numbers, reopen filed periods, allow backdated bills, bring back an
/// erased customer's details and resume messages to someone who said stop.
#[derive(Debug, Default)]
struct Carry {
    same_shop: bool,
    bills_only_here: i64,
    counters: Vec<(String, String, i64)>,
    clock: Option<i64>,
    filings: Vec<(String, String, i64)>,
    erased: Vec<i64>,
    opted_out: Vec<(String, i64)>,
}

/// What was carried over, for the activity log (counts only).
#[derive(Debug, Default, Clone, Copy)]
struct Carried {
    counters: usize,
    filings: usize,
    erased: usize,
    opted_out: usize,
}

fn first_record(c: &Connection) -> AppResult<Option<String>> {
    use rusqlite::OptionalExtension;
    Ok(
        c.query_row("SELECT hash FROM audit_log ORDER BY id LIMIT 1", [], |r| {
            r.get(0)
        })
        .optional()?,
    )
}

fn rows<T: rusqlite::types::FromSql, U: rusqlite::types::FromSql, V: rusqlite::types::FromSql>(
    c: &Connection,
    sql: &str,
) -> AppResult<Vec<(T, U, V)>> {
    let mut st = c.prepare(sql)?;
    let v = st
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<Result<_, _>>()?;
    Ok(v)
}

fn carry_from(current: &Connection, backup: &Connection) -> AppResult<Carry> {
    // Same shop: same random shop id. Backups made before shop ids existed
    // fall back to the first activity-log record.
    let same_shop = match (
        db::get_setting(current, "shop_id")?,
        db::get_setting(backup, "shop_id")?,
    ) {
        (Some(a), Some(b)) => a == b,
        _ => {
            let mine = first_record(current)?;
            mine.is_some() && mine == first_record(backup)?
        }
    };
    let backup_max: i64 =
        backup.query_row("SELECT COALESCE(MAX(id), 0) FROM invoices", [], |r| {
            r.get(0)
        })?;
    let bills_only_here: i64 = if same_shop {
        current.query_row(
            "SELECT COUNT(*) FROM invoices WHERE id > ?1",
            [backup_max],
            |r| r.get(0),
        )?
    } else {
        current.query_row("SELECT COUNT(*) FROM invoices", [], |r| r.get(0))?
    };
    let clock = current.query_row("SELECT MAX(last_seen) FROM clock_guard", [], |r| r.get(0))?;
    let opted_out = {
        let mut st = current.prepare(
            "SELECT phone_e164, opted_out_at FROM customers
             WHERE phone_e164 IS NOT NULL AND opted_out_at IS NOT NULL AND marketing_consent = 0",
        )?;
        st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_, _>>()?
    };
    if !same_shop {
        return Ok(Carry {
            same_shop,
            bills_only_here,
            clock,
            opted_out,
            ..Carry::default()
        });
    }
    let erased = {
        let mut st = current.prepare("SELECT id FROM customers WHERE erased_at IS NOT NULL")?;
        st.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?
    };
    Ok(Carry {
        same_shop,
        bills_only_here,
        counters: rows(current, "SELECT series, fy, last FROM invoice_counters")?,
        clock,
        filings: rows(
            current,
            "SELECT from_date, to_date, filed_at FROM gst_filings",
        )?,
        erased,
        opted_out,
    })
}

fn apply_carry(c: &Connection, carry: &Carry) -> AppResult<Carried> {
    let now = now_unix();
    let mut done = Carried::default();
    let tx = c.unchecked_transaction()?;
    for (series, fy, last) in &carry.counters {
        done.counters += tx.execute(
            "INSERT INTO invoice_counters (series, fy, last) VALUES (?1, ?2, ?3)
             ON CONFLICT (series, fy) DO UPDATE SET last = excluded.last WHERE excluded.last > last",
            params![series, fy, last],
        )?;
    }
    if let Some(t) = carry.clock {
        tx.execute(
            "INSERT INTO clock_guard (id, last_seen) VALUES (1, ?1)
             ON CONFLICT (id) DO UPDATE SET last_seen = max(last_seen, excluded.last_seen)",
            [t],
        )?;
    }
    let owner: Option<i64> = {
        use rusqlite::OptionalExtension;
        tx.query_row("SELECT id FROM users WHERE role = 'owner'", [], |r| {
            r.get(0)
        })
        .optional()?
    };
    if let Some(owner) = owner {
        for (from, to, at) in &carry.filings {
            done.filings += tx.execute(
                "INSERT OR IGNORE INTO gst_filings (from_date, to_date, filed_by, filed_at) VALUES (?1, ?2, ?3, ?4)",
                params![from, to, owner, at],
            )?;
        }
    }
    for id in &carry.erased {
        let live: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM customers WHERE id = ?1 AND erased_at IS NULL)",
            [id],
            |r| r.get(0),
        )?;
        if live {
            crate::crm::erase_rows(&tx, *id, None, now)?;
            done.erased += 1;
        }
    }
    for (phone, _at) in &carry.opted_out {
        let id: Option<i64> = {
            use rusqlite::OptionalExtension;
            tx.query_row(
                "SELECT id FROM customers WHERE phone_e164 = ?1 AND erased_at IS NULL
                   AND (marketing_consent = 1 OR opted_out_at IS NULL)",
                [phone],
                |r| r.get(0),
            )
            .optional()?
        };
        if let Some(id) = id {
            crate::crm::opt_out_rows(&tx, id, None, now)?;
            done.opted_out += 1;
        }
    }
    tx.commit()?;
    Ok(done)
}

// ---------------------------------------------------------------- compare with a backup

/// Records that can never change once written, and columns that may
/// legitimately change (a bill's status goes from final to cancelled).
const COMPARED: &[(&str, &[&str], &str)] = &[
    ("audit_log", &[], "Activity log entry"),
    ("invoices", &["status"], "Bill"),
    ("invoice_lines", &[], "Bill line"),
    ("payments", &[], "Payment"),
    ("invoice_gst", &[], "GST details of a bill"),
    ("invoice_extras", &[], "Bill details"),
    ("consent_events", &[], "Consent record"),
    ("day_closings", &[], "Day-end closing"),
    ("stock_movements", &[], "Stock record"),
    ("gst_filings", &[], "Filed GST period"),
    ("gst_exports", &[], "GST export record"),
];
const MAX_PROBLEMS: usize = 20;

/// Result of checking this computer's records against an older backup.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CompareReport {
    pub created_date: String,
    pub same_shop: bool,
    pub records_checked: i64,
    pub changed: i64,
    pub missing: i64,
    /// Plain descriptions, at most 20.
    pub problems: Vec<String>,
    pub ok: bool,
}

fn quote_ident(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\"\""))
}

fn columns(c: &Connection, table: &str) -> AppResult<Vec<String>> {
    let mut st = c.prepare(&format!("PRAGMA table_info({})", quote_ident(table)))?;
    let v = st
        .query_map([], |r| r.get::<_, String>(1))?
        .collect::<Result<_, _>>()?;
    Ok(v)
}

/// rowid → SHA-256 of the listed columns, for every row of a table.
fn digests(
    c: &Connection,
    table: &str,
    cols: &[String],
) -> AppResult<std::collections::HashMap<i64, [u8; 32]>> {
    use rusqlite::types::ValueRef;
    use sha2::{Digest, Sha256};
    let list = cols
        .iter()
        .map(|c| quote_ident(c))
        .collect::<Vec<_>>()
        .join(", ");
    let mut st = c.prepare(&format!("SELECT rowid, {list} FROM {}", quote_ident(table)))?;
    let mut rows = st.query([])?;
    let mut out = std::collections::HashMap::new();
    while let Some(r) = rows.next()? {
        let id: i64 = r.get(0)?;
        let mut h = Sha256::new();
        for i in 0..cols.len() {
            match r.get_ref(i + 1)? {
                ValueRef::Null => h.update([0u8]),
                ValueRef::Integer(v) => {
                    h.update([1u8]);
                    h.update(v.to_le_bytes());
                }
                ValueRef::Real(v) => {
                    h.update([2u8]);
                    h.update(v.to_le_bytes());
                }
                ValueRef::Text(t) => {
                    h.update([3u8]);
                    h.update((t.len() as u64).to_le_bytes());
                    h.update(t);
                }
                ValueRef::Blob(b) => {
                    h.update([4u8]);
                    h.update((b.len() as u64).to_le_bytes());
                    h.update(b);
                }
            }
        }
        out.insert(id, h.finalize().into());
    }
    Ok(out)
}

/// Every unchangeable record in the backup must still be here, unchanged.
/// This catches someone who rewrote history directly in the database and
/// recomputed the hash chains (which the in-app chain check can't see).
fn compare(current: &Connection, backup: &Connection) -> AppResult<(i64, i64, i64, Vec<String>)> {
    let (mut checked, mut changed, mut missing) = (0i64, 0i64, 0i64);
    let mut problems = Vec::new();
    for (table, skip, label) in COMPARED {
        let cols: Vec<String> = columns(backup, table)?
            .into_iter()
            .filter(|c| !skip.contains(&c.as_str()))
            .collect();
        if cols.is_empty() {
            continue;
        }
        let here_cols = columns(current, table)?;
        if cols.iter().any(|c| !here_cols.contains(c)) {
            return Err(AppError::validation(
                "This backup's records can't be compared with this version of Revisit.",
            ));
        }
        let old = digests(backup, table, &cols)?;
        let now = digests(current, table, &cols)?;
        let mut ids: Vec<&i64> = old.keys().collect();
        ids.sort();
        for id in ids {
            checked += 1;
            let what = match now.get(id) {
                Some(d) if d == &old[id] => continue,
                Some(_) => {
                    changed += 1;
                    "was changed"
                }
                None => {
                    missing += 1;
                    "is missing"
                }
            };
            if problems.len() < MAX_PROBLEMS {
                let name = if *table == "invoices" {
                    backup
                        .query_row("SELECT number FROM invoices WHERE rowid = ?1", [id], |r| {
                            r.get::<_, String>(0)
                        })
                        .unwrap_or_else(|_| format!("#{id}"))
                } else {
                    format!("#{id}")
                };
                problems.push(format!("{label} {name} {what}."));
            }
        }
    }
    Ok((checked, changed, missing, problems))
}

impl Core {
    /// Check this computer's bills and activity log against an older
    /// backup (owner, fresh PIN, Recovery Key). Changes nothing.
    pub fn backup_compare(&self, file: &[u8], recovery_key: &str) -> AppResult<CompareReport> {
        let me = self.require(Permission::ManageBackups)?;
        let (h, plain) = self.recovery_attempt(decode(file, recovery_key))?;
        let b = open_plain(plain, self.business_type().as_str())?;
        let sum = summary(&b, &h)?;
        let conn = self.conn();
        let carry = carry_from(&conn, &b)?;
        let (records_checked, changed, missing, problems) = compare(&conn, &b)?;
        let ok = carry.same_shop && changed == 0 && missing == 0;
        audit::append(
            &conn,
            Some(me.user_id),
            "backup.compared",
            "backup",
            "",
            json!({"backup_created_at": h.created_at, "checked": records_checked, "changed": changed, "missing": missing, "same_shop": carry.same_shop}),
        )?;
        Ok(CompareReport {
            created_date: sum.created_date,
            same_shop: carry.same_shop,
            records_checked,
            changed,
            missing,
            problems,
            ok,
        })
    }
}

/// A connection that refers to nothing on disk (used while files move).
pub(crate) fn placeholder() -> AppResult<Connection> {
    Ok(Connection::open_in_memory()?)
}

/// Before upgrading an existing database (new app version): an encrypted
/// copy in the app's own folder. Skipped before setup (nothing to keep).
pub(crate) fn before_upgrade(
    conn: &mut Connection,
    data_dir: &Path,
    business_type: crate::BusinessType,
) -> AppResult<()> {
    let (Some(key), Some(salt)) = (
        db::get_secret(conn, "backup_key")?,
        db::get_secret(conn, "backup_key_salt")?,
    ) else {
        return Ok(());
    };
    let key: [u8; 32] = key[..]
        .try_into()
        .map_err(|_| AppError::Internal("backup key".into()))?;
    let key = Zeroizing::new(key);
    let schema = db::schema_version(conn)?;
    let plain = snapshot(conn)?;
    let bytes = encode(
        &plain,
        &key,
        &salt,
        business_type.as_str(),
        schema,
        "before-upgrade",
    )?;
    let dir = data_dir.join(LOCAL_DIR);
    std::fs::create_dir_all(&dir)?;
    write_atomic(
        &dir,
        &file_name(business_type.as_str(), "before-upgrade"),
        &bytes,
    )?;
    prune(&dir, business_type.as_str(), KEEP_LOCAL)
}
