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
    #[error("{}", invalid_pin_message(*.0))]
    InvalidCredentials(Option<i64>),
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
    #[error("Your data file is damaged. Restore your latest backup with your Recovery Key.")]
    DbCorrupt,
    #[error("Another copy of Revisit is already running.")]
    AlreadyRunning,
    #[error("Please re-enter your PIN to continue.")]
    ReauthRequired,
    #[error("Please fix the highlighted fields.")]
    Fields(Vec<crate::catalog::FieldError>),
    #[error("Some items need fixing (see each row).")]
    ItemFields(Vec<IndexedErrors>),
    #[error("Something went wrong. Please try again.")]
    Internal(String),
}

/// Field errors for one entry of a list the user submitted (0-based index).
#[derive(Debug, Clone, serde::Serialize)]
pub struct IndexedErrors {
    pub index: usize,
    pub errors: Vec<crate::catalog::FieldError>,
}

impl AppError {
    pub fn code(&self) -> &'static str {
        match self {
            AppError::NotAuthenticated => "not_authenticated",
            AppError::Forbidden => "forbidden",
            AppError::InvalidCredentials(_) => "invalid_credentials",
            AppError::LockedOut(_) => "locked_out",
            AppError::Validation(_) => "validation",
            AppError::AlreadySetUp => "already_set_up",
            AppError::NotSetUp => "not_set_up",
            AppError::BadKey => "bad_key",
            AppError::KeyMissing => "key_missing",
            AppError::DbCorrupt => "db_corrupt",
            AppError::BusinessTypeMismatch => "business_type_mismatch",
            AppError::SchemaTooNew => "schema_too_new",
            AppError::AlreadyRunning => "already_running",
            AppError::ReauthRequired => "reauth_required",
            AppError::Fields(_) => "fields",
            AppError::ItemFields(_) => "item_fields",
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

/// Serialised as `{ code, message, fields?, items? }`. `Internal` details are never sent.
impl Serialize for AppError {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut st = s.serialize_struct("AppError", 4)?;
        st.serialize_field("code", self.code())?;
        st.serialize_field("message", &self.to_string())?;
        match self {
            AppError::Fields(f) => st.serialize_field("fields", f)?,
            AppError::ItemFields(i) => st.serialize_field("items", i)?,
            _ => {}
        }
        st.end()
    }
}

pub type AppResult<T> = Result<T, AppError>;

fn invalid_pin_message(left: Option<i64>) -> String {
    match left {
        Some(1) => {
            "That PIN is not correct. 1 more wrong try will lock this account for 30 seconds."
                .into()
        }
        Some(n) if n > 1 => format!(
            "That PIN is not correct. {n} more wrong tries will lock this account for 30 seconds."
        ),
        _ => "That PIN is not correct.".into(),
    }
}
