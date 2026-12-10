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
        summary(&c, &h)
    }

    /// Replace this computer's data with a backup. The current database is
    /// kept beside it as a rollback copy. Everyone is signed out.
    pub fn backup_restore(&self, file: &[u8], recovery_key: &str) -> AppResult<BackupSummary> {
        self.restore_allowed()?;
        let (h, plain) = self.recovery_attempt(decode(file, recovery_key))?;
        let plain_conn = open_plain(plain, self.business_type().as_str())?;
        let sum = summary(&plain_conn, &h)?;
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
            json!({"backup_created_at": h.created_at, "schema": h.schema_version}),
        )?;
        drop(conn);
        Ok(sum)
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
