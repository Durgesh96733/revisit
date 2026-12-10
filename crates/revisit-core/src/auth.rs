//! PIN / passphrase policy, Argon2id hashing, recovery keys and lockout maths.

use crate::error::{AppError, AppResult};
use argon2::password_hash::phc::PasswordHash;
use argon2::password_hash::{PasswordHasher, PasswordVerifier};
use argon2::{Algorithm, Argon2, Params, Version};
use subtle::ConstantTimeEq;
use zeroize::Zeroizing;

// ---------------------------------------------------------------- hashing

/// Production Argon2id cost: 64 MiB, 3 passes, 1 lane (above OWASP minimums,
/// ~0.3-0.7 s on a low-end shop PC). Tests use a cheap profile so the suite
/// stays fast; verification always uses the parameters stored in the hash.
#[cfg(not(test))]
fn params() -> Params {
    Params::new(64 * 1024, 3, 1, Some(32)).expect("valid argon2 params")
}
#[cfg(test)]
fn params() -> Params {
    Params::new(256, 1, 1, Some(32)).expect("valid argon2 params")
}

fn argon() -> Argon2<'static> {
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params())
}

/// Hash a secret into a PHC string with a fresh random salt.
pub fn hash_secret(secret: &str) -> AppResult<String> {
    argon()
        .hash_password(secret.as_bytes())
        .map(|h| h.to_string())
        .map_err(|_| AppError::Internal("hash failed".into()))
}

/// Constant-time verification against a stored PHC string.
pub fn verify_secret(secret: &str, phc: &str) -> bool {
    match PasswordHash::new(phc) {
        Ok(parsed) => Argon2::default()
            .verify_password(secret.as_bytes(), &parsed)
            .is_ok(),
        Err(_) => false,
    }
}

/// A valid hash of a random value, used to spend the same time when a user
/// id is unknown, so timing doesn't reveal which accounts exist.
pub fn dummy_verify(secret: &str) {
    static DUMMY: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    let phc = DUMMY.get_or_init(|| hash_secret("revisit-dummy-value").unwrap_or_default());
    let _ = verify_secret(secret, phc);
}

/// Derive a 32-byte key from a secret (used for the backup key).
pub fn derive_key(secret: &str, salt: &[u8]) -> AppResult<Zeroizing<[u8; 32]>> {
    let mut out = Zeroizing::new([0u8; 32]);
    argon()
        .hash_password_into(secret.as_bytes(), salt, &mut out[..])
        .map_err(|_| AppError::Internal("kdf failed".into()))?;
    Ok(out)
}

pub fn random_bytes<const N: usize>() -> AppResult<[u8; N]> {
    let mut b = [0u8; N];
    getrandom::fill(&mut b).map_err(|_| AppError::Internal("rng".into()))?;
    Ok(b)
}

// ---------------------------------------------------------------- PIN policy

const COMMON: &[&str] = &[
    "123456",
    "654321",
    "000000",
    "111111",
    "121212",
    "123123",
    "112233",
    "123321",
    "696969",
    "159753",
    "147258",
    "258369",
    "789456",
    "456789",
    "987654",
    "102030",
    "202020",
    "101010",
    "131313",
    "777777",
    "999999",
    "888888",
    "555555",
    "666666",
    "222222",
    "333333",
    "444444",
    "123654",
    "147852",
    "741852",
    "963852",
    "159357",
    "112358",
    "314159",
    "142857",
    "100200",
    "000123",
    "123000",
    "007007",
    "786786",
    "12345678",
    "87654321",
    "11223344",
    "12341234",
    "11111111",
    "00000000",
    "12121212",
    "98765432",
    // passphrase-style
    "password",
    "password1",
    "password123",
    "qwertyuiop",
    "iloveyou",
    "welcome123",
    "admin12345",
    "letmein123",
    "1234567890",
    "qwerty1234",
    "abcdefghij",
    "changeme123",
];

fn all_same(d: &[u8]) -> bool {
    d.windows(2).all(|w| w[0] == w[1])
}

fn sequential(d: &[u8]) -> bool {
    // Ascending or descending runs, allowing wrap-around (e.g. 890123).
    let up = d.windows(2).all(|w| (w[0] - b'0' + 1) % 10 == w[1] - b'0');
    let down = d.windows(2).all(|w| (w[1] - b'0' + 1) % 10 == w[0] - b'0');
    up || down
}

/// Short repeated pattern like 121212, 123123, 12341234.
fn repeated_block(d: &[u8]) -> bool {
    (1..=d.len() / 2).any(|n| d.len().is_multiple_of(n) && d.chunks(n).all(|c| c == &d[..n]))
}

fn num(d: &[u8]) -> u32 {
    d.iter().fold(0, |a, c| a * 10 + (c - b'0') as u32)
}

fn valid_dm(day: u32, month: u32) -> bool {
    (1..=12).contains(&month) && (1..=31).contains(&day)
}

/// Looks like a date or year (birth dates/years are easy to guess).
fn date_like(d: &[u8]) -> bool {
    match d.len() {
        6 => {
            let (a, b, c) = (num(&d[0..2]), num(&d[2..4]), num(&d[4..6]));
            valid_dm(a, b) || valid_dm(b, a) || valid_dm(c, b) // DDMMYY, MMDDYY, YYMMDD
        }
        8 => {
            let year_ok = |y: u32| (1930..=2035).contains(&y);
            let (dd, mm, yyyy) = (num(&d[0..2]), num(&d[2..4]), num(&d[4..8]));
            let (y2, m2, d2) = (num(&d[0..4]), num(&d[4..6]), num(&d[6..8]));
            (year_ok(yyyy) && (valid_dm(dd, mm) || valid_dm(mm, dd)))
                || (year_ok(y2) && valid_dm(d2, m2))
                || (year_ok(num(&d[0..4])) && year_ok(num(&d[4..8])))
        }
        _ => false,
    }
}

/// Shortest PIN for owners and managers (they approve discounts and change
/// settings). Staff may use 4 digits: quick to type at a busy counter, and
/// lockouts make guessing impractical.
pub const MIN_PIN_PRIVILEGED: usize = 6;
pub const MIN_PIN_STAFF: usize = 4;

const COMMON4: &[&str] = &[
    "1234", "4321", "0000", "1111", "1212", "1122", "1313", "1004", "2000", "2580", "6969", "1010",
    "7777", "0852", "1478", "3698", "9876", "1357", "2468", "5683", "0007", "1230", "0123",
];

/// Validate a new PIN (`min_digits`–12 digits) or passphrase (10–128 chars).
/// Returns a plain-language reason when rejected.
pub fn check_new_secret(secret: &str, min_digits: usize) -> Result<(), String> {
    let s = secret;
    if s.trim() != s {
        return Err("Remove spaces at the start or end.".into());
    }
    let lower = s.to_lowercase();
    if COMMON.contains(&lower.as_str()) || COMMON4.contains(&lower.as_str()) {
        return Err(
            "That is one of the most common PINs/passwords. Choose something less obvious.".into(),
        );
    }
    if s.bytes().all(|b| b.is_ascii_digit()) {
        let d = s.as_bytes();
        if !(min_digits..=12).contains(&d.len()) {
            return Err(format!("A PIN must be {min_digits} to 12 digits."));
        }
        if all_same(d) || sequential(d) || repeated_block(d) {
            return Err("Avoid repeated or sequential digits like 1111 or 1234.".into());
        }
        if d.len() == 4 && (1940..=2035).contains(&num(d)) {
            return Err("Avoid years (like a birth year). They are easy to guess.".into());
        }
        if date_like(d) {
            return Err("Avoid dates and years (like a birthday). They are easy to guess.".into());
        }
        return Ok(());
    }
    let n = s.chars().count();
    if !(10..=128).contains(&n) {
        return Err(format!(
            "A passphrase must be 10 to 128 characters (or use a {min_digits}–12 digit PIN)."
        ));
    }
    if s.chars().any(crate::text::hidden) {
        return Err("The passphrase contains characters that aren't allowed.".into());
    }
    let first = s.chars().next().unwrap_or(' ');
    if s.chars().all(|c| c == first) {
        return Err("Avoid repeating one character.".into());
    }
    Ok(())
}

// ---------------------------------------------------------------- lockout

pub const MAX_FREE_ATTEMPTS: i64 = 5;

/// Lockout duration after `failed` consecutive failures: none for the first
/// four, then 30 s doubling each time, capped at 1 hour.
pub fn lockout_secs(failed: i64) -> i64 {
    if failed < MAX_FREE_ATTEMPTS {
        return 0;
    }
    let exp = (failed - MAX_FREE_ATTEMPTS).min(7) as u32;
    (30i64 << exp).min(3600)
}

// ---------------------------------------------------------------- recovery key

/// Crockford base32 (no I, L, O, U) to avoid misreading when written down.
const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
pub const RECOVERY_GROUPS: usize = 6;
pub const RECOVERY_GROUP_LEN: usize = 4;

/// 24 random symbols = 120 bits, shown as `XXXX-XXXX-XXXX-XXXX-XXXX-XXXX`.
pub fn generate_recovery_key() -> AppResult<Zeroizing<String>> {
    let bytes = Zeroizing::new(random_bytes::<24>()?);
    let mut s = Zeroizing::new(String::with_capacity(29));
    for (i, b) in bytes.iter().enumerate() {
        if i > 0 && i % RECOVERY_GROUP_LEN == 0 {
            s.push('-');
        }
        s.push(ALPHABET[(b & 31) as usize] as char); // 256 % 32 == 0: unbiased
    }
    Ok(s)
}

/// Map typed recovery-key characters to canonical symbols: uppercase,
/// separators removed, look-alikes (I/L -> 1, O -> 0) mapped. None if any
/// other character is present.
pub fn normalize_symbols(input: &str) -> Option<Zeroizing<String>> {
    let mut out = Zeroizing::new(String::with_capacity(24));
    for c in input.chars() {
        let c = match c.to_ascii_uppercase() {
            '-' | ' ' => continue,
            'I' | 'L' => '1',
            'O' => '0',
            c => c,
        };
        if !c.is_ascii() || !ALPHABET.contains(&(c as u8)) {
            return None;
        }
        out.push(c);
    }
    Some(out)
}

/// Canonical 24-symbol form of a full recovery key, or None if malformed.
pub fn normalize_recovery_key(input: &str) -> Option<Zeroizing<String>> {
    normalize_symbols(input).filter(|s| s.len() == RECOVERY_GROUPS * RECOVERY_GROUP_LEN)
}

/// The `group` (0-based) of a normalised key.
pub fn recovery_group(normalized: &str, group: usize) -> &str {
    &normalized[group * RECOVERY_GROUP_LEN..(group + 1) * RECOVERY_GROUP_LEN]
}

pub fn ct_eq(a: &str, b: &str) -> bool {
    a.len() == b.len() && bool::from(a.as_bytes().ct_eq(b.as_bytes()))
}
