//! The WhatsApp Cloud API access token lives in Windows Credential Manager
//! (per Windows user), never in the database, logs or backups.

#[cfg(windows)]
mod win {
    use crate::error::{AppError, AppResult};
    use crate::retention::SecretStore;
    use windows_sys::Win32::Foundation::{ERROR_NOT_FOUND, GetLastError};
    use windows_sys::Win32::Security::Credentials::{
        CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredDeleteW, CredFree,
        CredReadW, CredWriteW,
    };
    use zeroize::Zeroizing;

    pub struct CredentialManagerStore {
        target: Vec<u16>,
    }

    impl CredentialManagerStore {
        /// `app_id` is the installer's identifier, e.g. `in.revisit.salon`.
        pub fn new(app_id: &str) -> Self {
            let t = format!("Revisit/{app_id}/whatsapp-cloud-token");
            Self {
                target: t.encode_utf16().chain(std::iter::once(0)).collect(),
            }
        }
    }

    impl SecretStore for CredentialManagerStore {
        fn get(&self) -> AppResult<Option<Zeroizing<String>>> {
            let mut p: *mut CREDENTIALW = std::ptr::null_mut();
            // SAFETY: valid NUL-terminated target; `p` receives a buffer we free.
            let ok = unsafe { CredReadW(self.target.as_ptr(), CRED_TYPE_GENERIC, 0, &mut p) };
            if ok == 0 {
                // SAFETY: plain FFI call.
                let e = unsafe { GetLastError() };
                return if e == ERROR_NOT_FOUND {
                    Ok(None)
                } else {
                    Err(AppError::Internal("credential read failed".into()))
                };
            }
            // SAFETY: CredReadW succeeded, so `p` points at a valid CREDENTIALW.
            let out = unsafe {
                let c = &*p;
                let bytes =
                    std::slice::from_raw_parts(c.CredentialBlob, c.CredentialBlobSize as usize);
                let s = Zeroizing::new(String::from_utf8_lossy(bytes).into_owned());
                CredFree(p as *const _);
                s
            };
            Ok(Some(out))
        }

        fn set(&self, token: &str) -> AppResult<()> {
            let mut blob = Zeroizing::new(token.as_bytes().to_vec());
            let user: Vec<u16> = "revisit".encode_utf16().chain(std::iter::once(0)).collect();
            // SAFETY: zeroed is a valid CREDENTIALW; we set the fields we use.
            let mut c: CREDENTIALW = unsafe { std::mem::zeroed() };
            c.Type = CRED_TYPE_GENERIC;
            c.TargetName = self.target.as_ptr() as *mut u16;
            c.CredentialBlobSize = blob.len() as u32;
            c.CredentialBlob = blob.as_mut_ptr();
            c.Persist = CRED_PERSIST_LOCAL_MACHINE;
            c.UserName = user.as_ptr() as *mut u16;
            // SAFETY: all pointers are valid for the duration of the call.
            let ok = unsafe { CredWriteW(&c, 0) };
            if ok == 0 {
                Err(AppError::Internal("credential write failed".into()))
            } else {
                Ok(())
            }
        }

        fn delete(&self) -> AppResult<()> {
            // SAFETY: valid NUL-terminated target.
            let ok = unsafe { CredDeleteW(self.target.as_ptr(), CRED_TYPE_GENERIC, 0) };
            // SAFETY: plain FFI call.
            if ok == 0 && unsafe { GetLastError() } != ERROR_NOT_FOUND {
                return Err(AppError::Internal("credential delete failed".into()));
            }
            Ok(())
        }
    }
}

#[cfg(windows)]
pub use win::CredentialManagerStore;

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use crate::retention::SecretStore;

    #[test]
    fn credential_manager_round_trip() {
        let s = CredentialManagerStore::new("in.revisit.test-ci");
        s.delete().unwrap();
        assert!(s.get().unwrap().is_none());
        s.set("EAAGtoken123").unwrap();
        assert_eq!(s.get().unwrap().unwrap().as_str(), "EAAGtoken123");
        s.delete().unwrap();
        assert!(s.get().unwrap().is_none());
    }
}
