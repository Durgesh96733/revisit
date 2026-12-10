//! Revisit backend core: encrypted storage, authentication, roles and the
//! audit log. Pure Rust with no UI dependency so it can be tested on any OS.

#![forbid(unsafe_op_in_unsafe_fn)]

pub mod app;
pub mod audit;
pub mod auth;
pub mod backup;
pub mod billcalc;
pub mod billing;
pub mod business;
pub mod catalog;
pub mod credstore;
pub mod crm;
pub mod customers;
pub mod dates;
pub mod db;
pub mod error;
pub mod fsutil;
pub mod gst;
pub mod gstr;
pub mod keystore;
pub mod messaging;
pub mod modules;
pub mod profiles;
pub mod receipt;
pub mod reports;
pub mod retention;
pub mod roles;
pub mod setup;
pub mod tax;
pub mod text;

pub use app::Core;
pub use business::BusinessType;
pub use error::{AppError, AppResult};
pub use roles::{Permission, Role};

#[cfg(test)]
mod tests;
