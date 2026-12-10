//! Errors returned to the UI.
//!
//! `Display` text is safe to show to a user: it never contains SQL, file paths,
//! keys, PINs or personal data. Internal details are kept only in the
//! `Internal` variant's payload, which is never serialised to the UI.

use serde::{Serialize, Serializer, ser::SerializeStruct};

#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error("Please sign in first.")]
    NotAuthenticated,
    #[error("You don't have permission to do that.")]
    Forbidden,
    #[error("That PIN is not correct.")]
    InvalidCredentials,
    #[error("Too many wrong attempts. Try again in {0} seconds.")]
    LockedOut(u64),
    #[error("{0}")]
    Validation(String),
    #[error("Setup has already been completed.")]
    AlreadySetUp,
    #[error("Setup has not been completed yet.")]
    NotSetUp,
    #[error("The data file could not be unlocked on this computer.")]
    BadKey,
    #[error(
        "The data key for this computer is missing. Restore from a backup using your Recovery Key."
    )]
    KeyMissing,
    #[error(
        "This data belongs to a different business type and cannot be opened by this installer."
    )]
    BusinessTypeMismatch,
    #[error("This data was created by a newer version of Revisit. Please update the app.")]
    SchemaTooNew,
    #[error("Another copy of Revisit is already running.")]
    AlreadyRunning,
    #[error("Please re-enter your PIN to continue.")]
    ReauthRequired,
    #[error("Something went wrong. Please try again.")]
    Internal(String),
}

impl AppError {
    pub fn code(&self) -> &'static str {
        match self {
            AppError::NotAuthenticated => "not_authenticated",
            AppError::Forbidden => "forbidden",
            AppError::InvalidCredentials => "invalid_credentials",
            AppError::LockedOut(_) => "locked_out",
            AppError::Validation(_) => "validation",
            AppError::AlreadySetUp => "already_set_up",
            AppError::NotSetUp => "not_set_up",
            AppError::BadKey => "bad_key",
            AppError::KeyMissing => "key_missing",
            AppError::BusinessTypeMismatch => "business_type_mismatch",
            AppError::SchemaTooNew => "schema_too_new",
            AppError::AlreadyRunning => "already_running",
            AppError::ReauthRequired => "reauth_required",
            AppError::Internal(_) => "internal",
        }
    }

    pub fn validation(msg: impl Into<String>) -> Self {
        AppError::Validation(msg.into())
    }
}

impl From<rusqlite::Error> for AppError {
    fn from(e: rusqlite::Error) -> Self {
        AppError::Internal(format!("db: {e}"))
    }
}

impl From<std::io::Error> for AppError {
    fn from(e: std::io::Error) -> Self {
        AppError::Internal(format!("io: {}", e.kind()))
    }
}

/// Serialised as `{ code, message }`. `Internal` details are never sent.
impl Serialize for AppError {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut st = s.serialize_struct("AppError", 2)?;
        st.serialize_field("code", self.code())?;
        st.serialize_field("message", &self.to_string())?;
        st.end()
    }
}

pub type AppResult<T> = Result<T, AppError>;
