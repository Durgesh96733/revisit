//! Choose the key store for this platform.

use revisit_core::keystore::KeyStore;
use std::path::Path;

#[cfg(windows)]
pub fn key_store(data_dir: &Path) -> Box<dyn KeyStore> {
    Box::new(revisit_core::keystore::DpapiKeyStore::new(
        data_dir.join(revisit_core::app::KEY_FILE),
    ))
}

// Windows is the only supported platform. Non-Windows builds exist only so
// developers on macOS/Linux can run the UI; they are refused in release mode.
#[cfg(all(not(windows), not(debug_assertions)))]
compile_error!("Release builds are Windows-only (the DB key is protected with DPAPI).");

#[cfg(all(not(windows), debug_assertions))]
pub fn key_store(data_dir: &Path) -> Box<dyn KeyStore> {
    Box::new(dev::DevFileKeyStore(data_dir.join("revisit.dev-key")))
}

#[cfg(all(not(windows), debug_assertions))]
mod dev {
    use revisit_core::error::{AppError, AppResult};
    use revisit_core::keystore::{DbKey, KeyStore};
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    use std::path::PathBuf;
    use zeroize::Zeroizing;

    /// DEVELOPMENT ONLY: key in a 0600 file. Never compiled into releases.
    pub struct DevFileKeyStore(pub PathBuf);

    impl KeyStore for DevFileKeyStore {
        fn load(&self) -> AppResult<Option<DbKey>> {
            match std::fs::read(&self.0) {
                Ok(b) if b.len() == 32 => {
                    let mut k = Zeroizing::new([0u8; 32]);
                    k.copy_from_slice(&b);
                    Ok(Some(k))
                }
                Ok(_) => Err(AppError::BadKey),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
                Err(e) => Err(e.into()),
            }
        }
        fn store_new(&self, key: &DbKey) -> AppResult<()> {
            let mut f = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&self.0)?;
            f.write_all(&key[..])?;
            Ok(())
        }
        fn delete(&self) -> AppResult<()> {
            let _ = std::fs::remove_file(&self.0);
            Ok(())
        }
    }
}
