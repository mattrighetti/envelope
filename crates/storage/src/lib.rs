//! Shared storage implementation for the envelope binary and library.

pub mod db;
pub mod file;

/// Name of the database in the current directory.
pub const DEFAULT_FILENAME: &str = ".envelope";

/// Schema used for initialization and database tests across the workspace.
#[cfg(any(feature = "management", test))]
pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("./migrations");
