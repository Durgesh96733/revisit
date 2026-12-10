//! Append-only, hash-chained audit log.
//!
//! Each row's hash covers every field plus the previous row's hash, using an
//! unambiguous length-prefixed encoding. `audit_head` records the latest
//! id/hash so that removing rows from the end of the chain is detectable.
//!
//! Never put personal data (names, phone numbers, message text) or secrets in
//! `details`. Refer to entities by id.

use crate::db::now_unix;
use crate::error::{AppError, AppResult};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;
use sha2::{Digest, Sha256};

pub const GENESIS: &str = "0000000000000000000000000000000000000000000000000000000000000000";

/// Keys that must never appear in audit details (personal data / secrets).
const FORBIDDEN_DETAIL_KEYS: &[&str] = &[
    "phone",
    "name",
    "pin",
    "password",
    "passphrase",
    "token",
    "recovery_key",
    "key",
    "message",
    "text",
    "dob",
    "birthday",
    "notes",
];

#[allow(clippy::too_many_arguments)]
fn compute_hash(
    id: i64,
    at: i64,
    user_id: Option<i64>,
    action: &str,
    entity: &str,
    entity_id: &str,
    details: &str,
    prev: &str,
) -> String {
    let mut h = Sha256::new();
    let mut field = |b: &[u8]| {
        h.update((b.len() as u64).to_be_bytes());
        h.update(b);
    };
    field(b"revisit-audit-v1");
    field(&id.to_be_bytes());
    field(&at.to_be_bytes());
    match user_id {
        Some(u) => field(&u.to_be_bytes()),
        None => field(b""),
    }
    field(action.as_bytes());
    field(entity.as_bytes());
    field(entity_id.as_bytes());
    field(details.as_bytes());
    field(prev.as_bytes());
    hex::encode(h.finalize())
}

/// Append an entry. Call inside the same transaction as the change it records.
pub fn append(
    conn: &Connection,
    user_id: Option<i64>,
    action: &str,
    entity: &str,
    entity_id: &str,
    details: serde_json::Value,
) -> AppResult<i64> {
    if let Some(obj) = details.as_object() {
        if let Some(k) = obj
            .keys()
            .find(|k| FORBIDDEN_DETAIL_KEYS.contains(&k.as_str()))
        {
            return Err(AppError::Internal(format!(
                "audit detail key not allowed: {k}"
            )));
        }
    } else if !details.is_null() {
        return Err(AppError::Internal("audit details must be an object".into()));
    }
    let details = if details.is_null() {
        "{}".to_string()
    } else {
        details.to_string()
    };

    let head: Option<(i64, String)> = conn
        .query_row(
            "SELECT last_id, last_hash FROM audit_head WHERE id = 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let (prev_id, prev_hash) = head.unwrap_or((0, GENESIS.to_string()));
    let id = prev_id + 1;
    let at = now_unix();
    let hash = compute_hash(
        id, at, user_id, action, entity, entity_id, &details, &prev_hash,
    );

    conn.execute(
        "INSERT INTO audit_log (id, at, user_id, action, entity, entity_id, details_json, prev_hash, hash)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![id, at, user_id, action, entity, entity_id, details, prev_hash, hash],
    )?;
    conn.execute(
        "INSERT INTO audit_head (id, last_id, last_hash) VALUES (1, ?1, ?2)
         ON CONFLICT(id) DO UPDATE SET last_id = excluded.last_id, last_hash = excluded.last_hash",
        params![id, hash],
    )?;
    Ok(id)
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct AuditReport {
    pub ok: bool,
    pub entries_checked: i64,
    /// First id at which the chain is broken, if any.
    pub broken_at: Option<i64>,
    pub reason: Option<String>,
}

pub fn verify(conn: &Connection) -> AppResult<AuditReport> {
    let mut st = conn.prepare(
        "SELECT id, at, user_id, action, entity, entity_id, details_json, prev_hash, hash
         FROM audit_log ORDER BY id",
    )?;
    let mut rows = st.query([])?;
    let mut expected_id = 1i64;
    let mut prev = GENESIS.to_string();
    let mut count = 0i64;
    let fail = |id: i64, count: i64, why: &str| AuditReport {
        ok: false,
        entries_checked: count,
        broken_at: Some(id),
        reason: Some(why.to_string()),
    };
    while let Some(r) = rows.next()? {
        let id: i64 = r.get(0)?;
        let at: i64 = r.get(1)?;
        let user_id: Option<i64> = r.get(2)?;
        let action: String = r.get(3)?;
        let entity: String = r.get(4)?;
        let entity_id: String = r.get(5)?;
        let details: String = r.get(6)?;
        let prev_hash: String = r.get(7)?;
        let hash: String = r.get(8)?;
        if id != expected_id {
            return Ok(fail(expected_id, count, "missing entry"));
        }
        if prev_hash != prev {
            return Ok(fail(id, count, "chain link mismatch"));
        }
        if compute_hash(
            id, at, user_id, &action, &entity, &entity_id, &details, &prev_hash,
        ) != hash
        {
            return Ok(fail(id, count, "entry was modified"));
        }
        prev = hash;
        expected_id += 1;
        count += 1;
    }
    let head: Option<(i64, String)> = conn
        .query_row(
            "SELECT last_id, last_hash FROM audit_head WHERE id = 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    match head {
        None if count == 0 => {}
        Some((last_id, last_hash)) if last_id == count && last_hash == prev => {}
        _ => return Ok(fail(expected_id, count, "entries removed from the end")),
    }
    Ok(AuditReport {
        ok: true,
        entries_checked: count,
        broken_at: None,
        reason: None,
    })
}
