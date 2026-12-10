//! Storage for the device database key.
//!
//! On Windows the 32-byte SQLCipher key is protected with DPAPI
//! (`CryptProtectData`, scoped to the current Windows user) and the protected
//! blob is written next to the database. The plaintext key never touches disk.

use crate::error::{AppError, AppResult};
use std::sync::Mutex;
use zeroize::Zeroizing;

pub type DbKey = Zeroizing<[u8; 32]>;

pub trait KeyStore: Send + Sync {
    /// Load the existing key, or `None` if no key has been stored.
    fn load(&self) -> AppResult<Option<DbKey>>;
    /// Store a newly generated key. Must fail if a key already exists.
    fn store_new(&self, key: &DbKey) -> AppResult<()>;
    /// Remove the stored key (uninstall with "delete my data").
    fn delete(&self) -> AppResult<()>;
}

pub fn generate_key() -> AppResult<DbKey> {
    let mut k = Zeroizing::new([0u8; 32]);
    getrandom::fill(&mut k[..]).map_err(|_| AppError::Internal("rng".into()))?;
    Ok(k)
}

/// In-memory key store for tests.
#[derive(Default)]
pub struct MemoryKeyStore(Mutex<Option<[u8; 32]>>);

impl KeyStore for MemoryKeyStore {
    fn load(&self) -> AppResult<Option<DbKey>> {
        Ok(self.0.lock().expect("poisoned").map(Zeroizing::new))
    }
    fn store_new(&self, key: &DbKey) -> AppResult<()> {
        let mut g = self.0.lock().expect("poisoned");
        if g.is_some() {
            return Err(AppError::Internal("key exists".into()));
        }
        *g = Some(**key);
        Ok(())
    }
    fn delete(&self) -> AppResult<()> {
        *self.0.lock().expect("poisoned") = None;
        Ok(())
    }
}

#[cfg(windows)]
pub use dpapi::DpapiKeyStore;

#[cfg(windows)]
mod dpapi {
    use super::*;
    use std::path::PathBuf;
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
    };

    /// Extra entropy so other apps running as the same user can't simply call
    /// CryptUnprotectData on our blob without also knowing this value.
    const ENTROPY: &[u8] = b"revisit/db-key/v1";

    pub struct DpapiKeyStore {
        path: PathBuf,
    }

    impl DpapiKeyStore {
        pub fn new(path: PathBuf) -> Self {
            Self { path }
        }
    }

    fn blob(data: &[u8]) -> CRYPT_INTEGER_BLOB {
        CRYPT_INTEGER_BLOB {
            cbData: data.len() as u32,
            pbData: data.as_ptr() as *mut u8,
        }
    }

    fn take(out: CRYPT_INTEGER_BLOB) -> Zeroizing<Vec<u8>> {
        // SAFETY: DPAPI allocated `cbData` bytes at `pbData` with LocalAlloc.
        let v = unsafe { std::slice::from_raw_parts(out.pbData, out.cbData as usize) }.to_vec();
        unsafe {
            std::ptr::write_bytes(out.pbData, 0, out.cbData as usize);
            LocalFree(out.pbData as _);
        }
        Zeroizing::new(v)
    }

    impl KeyStore for DpapiKeyStore {
        fn load(&self) -> AppResult<Option<DbKey>> {
            let protected = match std::fs::read(&self.path) {
                Ok(b) => b,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
                Err(e) => return Err(e.into()),
            };
            let input = blob(&protected);
            let entropy = blob(ENTROPY);
            let mut out = CRYPT_INTEGER_BLOB {
                cbData: 0,
                pbData: std::ptr::null_mut(),
            };
            // SAFETY: all pointers are valid for the duration of the call.
            let ok = unsafe {
                CryptUnprotectData(
                    &input,
                    std::ptr::null_mut(),
                    &entropy,
                    std::ptr::null(),
                    std::ptr::null(),
                    CRYPTPROTECT_UI_FORBIDDEN,
                    &mut out,
                )
            };
            if ok == 0 {
                return Err(AppError::BadKey);
            }
            let plain = take(out);
            if plain.len() != 32 {
                return Err(AppError::BadKey);
            }
            let mut k = Zeroizing::new([0u8; 32]);
            k.copy_from_slice(&plain);
            Ok(Some(k))
        }

        fn store_new(&self, key: &DbKey) -> AppResult<()> {
            if self.path.exists() {
                return Err(AppError::Internal("key exists".into()));
            }
            let input = blob(&key[..]);
            let entropy = blob(ENTROPY);
            let mut out = CRYPT_INTEGER_BLOB {
                cbData: 0,
                pbData: std::ptr::null_mut(),
            };
            // SAFETY: all pointers are valid for the duration of the call.
            let ok = unsafe {
                CryptProtectData(
                    &input,
                    std::ptr::null(),
                    &entropy,
                    std::ptr::null(),
                    std::ptr::null(),
                    CRYPTPROTECT_UI_FORBIDDEN,
                    &mut out,
                )
            };
            if ok == 0 {
                return Err(AppError::Internal("dpapi protect failed".into()));
            }
            let protected = take(out);
            crate::fsutil::write_new_file_atomic(&self.path, &protected)
        }

        fn delete(&self) -> AppResult<()> {
            match std::fs::remove_file(&self.path) {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(e) => Err(e.into()),
            }
        }
    }
}

#[cfg(all(test, windows))]
mod windows_tests {
    use super::*;

    #[test]
    fn dpapi_roundtrip_and_tamper_detection() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("k");
        let ks = DpapiKeyStore::new(path.clone());
        assert!(ks.load().unwrap().is_none());
        let key = generate_key().unwrap();
        ks.store_new(&key).unwrap();
        assert_eq!(*ks.load().unwrap().unwrap(), *key);
        // The file on disk is not the raw key.
        let blob = std::fs::read(&path).unwrap();
        assert!(!blob.windows(32).any(|w| w == &key[..]));
        // Refuses to overwrite an existing key.
        assert!(ks.store_new(&generate_key().unwrap()).is_err());
        // A tampered blob is rejected.
        let mut bad = blob.clone();
        let n = bad.len() - 5;
        bad[n] ^= 0xFF;
        std::fs::write(&path, bad).unwrap();
        assert!(matches!(ks.load(), Err(AppError::BadKey)));
    }
}
