//! Read variables from a named environment in an envelope database.
//!
//! An envelope can contain multiple named environments, so callers choose
//! which one to read. Process environment loading is also available for
//! single-threaded startup code.

mod command;
mod core;
mod db;
mod editor;
mod ops;
mod subproc;
mod utils;

use std::collections::BTreeMap;
use std::path::Path;

use std::io;

use crate::core::state::{EnvelopeState, detect_at};

#[doc(hidden)]
pub use command::{CommandOutcome, EnvelopeCmd};

/// Internal CLI compatibility entry point.
#[doc(hidden)]
pub async fn print_from_stdin() -> anyhow::Result<()> {
    ops::print_from_stdin().await
}

/// The default envelope filename used by [`variables`].
pub const DEFAULT_FILENAME: &str = ".envelope";

/// Variables selected from an envelope database.
pub type Variables = BTreeMap<String, String>;

/// Reasons a named environment could not be read or applied.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error("envelope file is locked")]
    Locked,
    #[error("environment '{0}' does not exist")]
    EnvironmentNotFound(String),
    #[error("invalid environment variable name: {0:?}")]
    InvalidName(String),
    #[error("environment variable {0:?} contains a NUL byte")]
    InvalidValue(String),
    #[error("failed to read envelope: {0}")]
    Storage(#[source] Box<dyn std::error::Error + Send + Sync>),
}

fn read_error(error: anyhow::Error) -> Error {
    match error.downcast::<io::Error>() {
        Ok(error) => Error::Io(error),
        Err(error) => Error::Storage(error.into()),
    }
}

/// Reads a named environment from [`DEFAULT_FILENAME`] in the current directory.
///
/// This does not modify the process environment. It supports unlocked files;
/// locked files return an error.
pub async fn variables(environment: &str) -> Result<Variables, Error> {
    variables_from_path(DEFAULT_FILENAME, environment).await
}

/// Reads a named environment from the envelope file at `path`.
///
/// This does not modify the process environment. The selected environment
/// must exist, and variable names and values must be valid process environment
/// entries. Locked files return an error.
pub async fn variables_from_path(
    path: impl AsRef<Path>,
    environment: &str,
) -> Result<Variables, Error> {
    let envelope = match detect_at(path.as_ref()).await.map_err(read_error)? {
        EnvelopeState::Unlocked(envelope) => envelope,
        EnvelopeState::Locked(_) => return Err(Error::Locked),
    };

    let db = envelope.db();
    if !db.env_exists(environment).await.map_err(read_error)? {
        return Err(Error::EnvironmentNotFound(environment.into()));
    }

    let entries: Variables = db
        .list_kv_in_env(environment)
        .await
        .map_err(read_error)?
        .into_iter()
        .map(|row| (row.key, row.value))
        .collect();
    validate_variables(&entries)?;
    Ok(entries)
}

/// Adds missing variables to the process environment.
///
/// Existing process variables are preserved. All entries are validated before
/// any changes are made.
///
/// # Safety
///
/// Outside Windows the caller must ensure exclusive access to the process
/// environment, including reads by other threads through C libraries.
/// Use this only in a single-threaded process on those platforms. Even a
/// current-thread runtime can have background SQLite workers.
pub unsafe fn apply_to_process(variables: &Variables) -> Result<(), Error> {
    validate_variables(variables)?;
    for (key, value) in variables {
        if std::env::var_os(key).is_none() {
            // SAFETY: The caller guarantees exclusive access to the process
            // environment on platforms where set_var requires it. All entries
            // were validated above.
            unsafe { std::env::set_var(key, value) };
        }
    }
    Ok(())
}

fn validate_variables(variables: &Variables) -> Result<(), Error> {
    for (key, value) in variables {
        if key.is_empty() || key.contains(['=', '\0']) {
            return Err(Error::InvalidName(key.clone()));
        }
        if value.contains('\0') {
            return Err(Error::InvalidValue(key.clone()));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::fs;

    use sqlx::SqlitePool;
    use tempfile::TempDir;

    use super::*;
    use crate::core::state::UnlockedEnvelope;
    use crate::db::EnvelopeDb;

    #[sqlx::test]
    async fn reads_only_selected_environment(pool: SqlitePool) {
        let envelope = UnlockedEnvelope::from_db(EnvelopeDb::with(pool));
        envelope
            .db()
            .insert("dev", "ENVELOPE_LOAD_DEV", "dev-value")
            .await
            .unwrap();
        envelope
            .db()
            .insert("prod", "ENVELOPE_LOAD_PROD", "prod-value")
            .await
            .unwrap();

        let dir = TempDir::new().unwrap();
        let path = dir.path().join(DEFAULT_FILENAME);
        envelope.store(&path).await.unwrap();

        let selected = variables_from_path(&path, "dev").await.unwrap();

        assert_eq!(selected.get("ENVELOPE_LOAD_DEV").unwrap(), "dev-value");
        assert!(!selected.contains_key("ENVELOPE_LOAD_PROD"));
    }

    #[sqlx::test]
    async fn rejects_invalid_stored_names(pool: SqlitePool) {
        let envelope = UnlockedEnvelope::from_db(EnvelopeDb::with(pool));
        envelope
            .db()
            .insert("dev", "", "from-envelope")
            .await
            .unwrap();

        let dir = TempDir::new().unwrap();
        let path = dir.path().join(DEFAULT_FILENAME);
        envelope.store(&path).await.unwrap();

        let error = variables_from_path(&path, "dev").await.unwrap_err();
        assert!(matches!(error, Error::InvalidName(key) if key.is_empty()));
    }

    #[test]
    fn rejects_invalid_values() {
        let entries = Variables::from([
            ("FIRST".to_owned(), "good".to_owned()),
            ("SECOND".to_owned(), "bad\0value".to_owned()),
        ]);
        let error = validate_variables(&entries).unwrap_err();
        assert!(matches!(error, Error::InvalidValue(key) if key == "SECOND"));
    }

    #[sqlx::test]
    async fn read_rejects_missing_environment(pool: SqlitePool) {
        let envelope = UnlockedEnvelope::from_db(EnvelopeDb::with(pool));
        let dir = TempDir::new().unwrap();
        let path = dir.path().join(DEFAULT_FILENAME);
        envelope.store(&path).await.unwrap();

        let error = variables_from_path(&path, "missing").await.unwrap_err();

        assert!(matches!(error, Error::EnvironmentNotFound(name) if name == "missing"));
    }

    #[tokio::test]
    async fn read_rejects_missing_file() {
        let dir = TempDir::new().unwrap();
        let error = variables_from_path(dir.path().join(DEFAULT_FILENAME), "dev")
            .await
            .unwrap_err();

        assert!(matches!(error, Error::Io(e) if e.kind() == io::ErrorKind::NotFound));
    }

    #[sqlx::test]
    async fn read_rejects_locked_file(pool: SqlitePool) {
        let envelope = UnlockedEnvelope::from_db(EnvelopeDb::with(pool));
        let locked = envelope.lock("password").await.unwrap();
        let dir = TempDir::new().unwrap();
        let path = dir.path().join(DEFAULT_FILENAME);
        fs::write(&path, locked.to_bytes()).unwrap();

        let error = variables_from_path(&path, "dev").await.unwrap_err();

        assert!(matches!(error, Error::Locked));
    }
}
