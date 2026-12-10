//! Encrypted SQLite (SQLCipher) access. The database is only ever opened from
//! Rust; the webview has no path to it.

use crate::error::{AppError, AppResult};
use crate::keystore::DbKey;
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use sha2::{Digest, Sha256};
use std::path::Path;
use zeroize::Zeroizing;

pub fn now_unix() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Open (or create) the encrypted database with a raw 256-bit key.
pub fn open_encrypted(path: &Path, key: &DbKey) -> AppResult<Connection> {
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE
            | OpenFlags::SQLITE_OPEN_CREATE
            | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;

    // Refuse to run against a SQLite build without SQLCipher: otherwise
    // `PRAGMA key` is silently ignored and data would be stored in plaintext.
    let cipher: Option<String> = conn
        .query_row("PRAGMA cipher_version", [], |r| r.get(0))
        .optional()?;
    if cipher.as_deref().unwrap_or("").is_empty() {
        return Err(AppError::Internal("sqlcipher not linked".into()));
    }

    // Raw-key form: no passphrase KDF needed because the key is already 256
    // random bits. Hex digits only, so no quoting issues.
    let stmt = Zeroizing::new(format!("PRAGMA key = \"x'{}'\";", hex::encode(&key[..])));
    conn.execute_batch(&stmt)?;

    // A wrong key surfaces on the first real read.
    if conn
        .query_row("SELECT count(*) FROM sqlite_master", [], |r| {
            r.get::<_, i64>(0)
        })
        .is_err()
    {
        return Err(AppError::BadKey);
    }

    conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         PRAGMA synchronous = FULL;
         PRAGMA foreign_keys = ON;
         PRAGMA secure_delete = ON;
         PRAGMA trusted_schema = OFF;
         PRAGMA busy_timeout = 5000;",
    )?;
    Ok(conn)
}

/// Embedded, ordered migrations. Never edit a released migration: the
/// checksum of every applied migration is verified at startup.
pub const MIGRATIONS: &[(i64, &str, &str)] = &[
    (
        1,
        "foundation",
        include_str!("../migrations/0001_foundation.sql"),
    ),
    (2, "catalog", include_str!("../migrations/0002_catalog.sql")),
    (3, "billing", include_str!("../migrations/0003_billing.sql")),
    (
        4,
        "retention",
        include_str!("../migrations/0004_retention.sql"),
    ),
    (5, "modules", include_str!("../migrations/0005_modules.sql")),
    (6, "gst", include_str!("../migrations/0006_gst.sql")),
    (
        7,
        "maintenance",
        include_str!("../migrations/0007_maintenance.sql"),
    ),
];

/// Migrations that rebuild a table must run with foreign keys off (SQLite's
/// documented 12-step procedure); they say so with this marker.
const FK_OFF_MARKER: &str = "-- revisit:foreign-keys-off";

/// Line endings are normalised so a checkout with CRLF (Git on Windows)
/// produces the same checksum as one with LF. Otherwise a release built from
/// a differently configured checkout would refuse to open existing data.
fn checksum(sql: &str) -> String {
    hex::encode(Sha256::digest(sql.replace("\r\n", "\n").as_bytes()))
}

pub fn migrate(conn: &mut Connection) -> AppResult<()> {
    migrate_upto(conn, i64::MAX)
}

pub(crate) fn migrate_upto(conn: &mut Connection, upto: i64) -> AppResult<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS schema_migrations (
            version    INTEGER PRIMARY KEY,
            name       TEXT NOT NULL,
            checksum   TEXT NOT NULL,
            applied_at INTEGER NOT NULL
         ) STRICT;",
    )?;

    let max_known = MIGRATIONS.last().map(|m| m.0).unwrap_or(0);
    let applied: Vec<(i64, String)> = {
        let mut st =
            conn.prepare("SELECT version, checksum FROM schema_migrations ORDER BY version")?;
        st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_, _>>()?
    };
    if applied.iter().any(|(v, _)| *v > max_known) {
        return Err(AppError::SchemaTooNew);
    }
    for (v, sum) in &applied {
        match MIGRATIONS.iter().find(|m| m.0 == *v) {
            Some(m) if checksum(m.2) == *sum => {}
            _ => {
                return Err(AppError::Internal(format!(
                    "migration {v} checksum mismatch"
                )));
            }
        }
    }

    for (version, name, sql) in MIGRATIONS {
        if applied.iter().any(|(v, _)| v == version) || *version > upto {
            continue;
        }
        let fk_off = sql.contains(FK_OFF_MARKER);
        if fk_off {
            conn.execute_batch("PRAGMA foreign_keys = OFF;")?;
        }
        let result = (|| -> AppResult<()> {
            let tx = conn.transaction()?;
            tx.execute_batch(sql)?;
            if fk_off {
                let broken: i64 =
                    tx.query_row("SELECT COUNT(*) FROM pragma_foreign_key_check", [], |r| {
                        r.get(0)
                    })?;
                if broken > 0 {
                    return Err(AppError::Internal(format!(
                        "migration {version} left {broken} broken references"
                    )));
                }
            }
            tx.execute(
                "INSERT INTO schema_migrations (version, name, checksum, applied_at) VALUES (?1, ?2, ?3, ?4)",
                params![version, name, checksum(sql), now_unix()],
            )?;
            tx.commit()?;
            Ok(())
        })();
        if fk_off {
            conn.execute_batch("PRAGMA foreign_keys = ON;")?;
        }
        result?;
    }
    Ok(())
}

pub fn schema_version(conn: &Connection) -> AppResult<i64> {
    Ok(conn.query_row(
        "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
        [],
        |r| r.get(0),
    )?)
}

pub fn get_setting(conn: &Connection, key: &str) -> AppResult<Option<String>> {
    Ok(conn
        .query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| {
            r.get(0)
        })
        .optional()?)
}

pub fn set_setting(conn: &Connection, key: &str, value: &str) -> AppResult<()> {
    conn.execute(
        "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, ?3)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
        params![key, value, now_unix()],
    )?;
    Ok(())
}

pub fn get_secret(conn: &Connection, key: &str) -> AppResult<Option<Zeroizing<Vec<u8>>>> {
    Ok(conn
        .query_row("SELECT value FROM secrets WHERE key = ?1", [key], |r| {
            r.get::<_, Vec<u8>>(0)
        })
        .optional()?
        .map(Zeroizing::new))
}

pub fn put_secret(conn: &Connection, key: &str, value: &[u8]) -> AppResult<()> {
    conn.execute(
        "INSERT INTO secrets (key, value) VALUES (?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![key, value],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn checksum_ignores_line_endings() {
        assert_eq!(super::checksum("a;\nb;\n"), super::checksum("a;\r\nb;\r\n"));
        assert_ne!(super::checksum("a;\n"), super::checksum("b;\n"));
    }
}
