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

use anyhow::{Context, Result, bail};

use crate::core::state::{EnvelopeState, detect_at};

#[doc(hidden)]
pub use command::{CommandOutcome, EnvelopeCmd};

/// Internal CLI compatibility entry point.
#[doc(hidden)]
pub async fn print_from_stdin() -> Result<()> {
    ops::print_from_stdin().await
}

/// The default envelope filename used by [`variables`].
pub const DEFAULT_FILENAME: &str = ".envelope";

/// Variables selected from an envelope database.
pub type Variables = BTreeMap<String, String>;

/// Reads a named environment from `DEFAULT_FILENAME` in the current directory.
///
/// This does not modify the process environment. It supports unlocked files;
/// locked files return an error.
pub async fn variables(environment: &str) -> Result<Variables> {
    variables_from_path(crate::core::envelope_path()?, environment).await
}

/// Reads a named environment from the envelope file at `path`.
///
/// This does not modify the process environment. The selected environment
/// must exist, and variable names and values must be valid process environment
/// entries. Locked files return an error.
pub async fn variables_from_path(path: impl AsRef<Path>, environment: &str) -> Result<Variables> {
    let path = path.as_ref();
    let path = if path.is_absolute() {
        path.to_owned()
    } else {
        std::env::current_dir()
            .context("failed to get current directory")?
            .join(path)
    };

    if !path.is_file() {
        bail!("envelope file not found: {}", path.display());
    }

    let state = detect_at(&path).await?;
    let envelope = match state {
        EnvelopeState::Unlocked(envelope) => envelope,
        EnvelopeState::Locked(_) => {
            bail!("envelope file is locked; unlock it before loading environment variables")
        }
    };

    let db = envelope.db();
    if !db.env_exists(environment).await? {
        bail!("environment '{environment}' does not exist");
    }

    let entries: Variables = db
        .list_kv_in_env(environment)
        .await?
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
/// On Unix, call this only when no other threads can read or write the process
/// environment, including through C libraries. Loading before starting other
/// threads is the usual way to meet this requirement. This restriction does
/// not apply on Windows.
pub unsafe fn apply_to_process(variables: &Variables) -> Result<()> {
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

/// Loads a named environment from `DEFAULT_FILENAME` into the process.
///
/// The selected environment must exist. Existing process variables with the
/// same names are preserved, matching the usual dotenv loading model.
///
/// # Safety
///
/// On Unix, no other threads may read or write the process environment while
/// this future is polled. See [`apply_to_process`] for details.
pub async unsafe fn load(environment: &str) -> Result<()> {
    let entries = variables(environment).await?;
    // SAFETY: The caller upholds the process environment requirement.
    unsafe { apply_to_process(&entries) }
}

/// Loads a named environment from the envelope file at `path` into the process.
///
/// Existing process variables are preserved.
///
/// # Safety
///
/// On Unix, no other threads may read or write the process environment while
/// this future is polled. See [`apply_to_process`] for details.
pub async unsafe fn load_from_path(path: impl AsRef<Path>, environment: &str) -> Result<()> {
    let entries = variables_from_path(path, environment).await?;
    // SAFETY: The caller upholds the process environment requirement.
    unsafe { apply_to_process(&entries) }
}

fn validate_variables(variables: &Variables) -> Result<()> {
    for (key, value) in variables {
        if key.is_empty() || key.contains(['=', '\0']) {
            bail!("invalid environment variable name: {key:?}");
        }
        if value.contains('\0') {
            bail!("environment variable {key:?} contains a NUL byte");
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
        assert!(
            error
                .to_string()
                .contains("invalid environment variable name")
        );
    }

    #[test]
    fn rejects_invalid_values() {
        let entries = Variables::from([
            ("FIRST".to_owned(), "good".to_owned()),
            ("SECOND".to_owned(), "bad\0value".to_owned()),
        ]);
        let error = validate_variables(&entries).unwrap_err();
        assert!(error.to_string().contains("SECOND"));
    }

    #[sqlx::test]
    async fn load_rejects_missing_environment(pool: SqlitePool) {
        let envelope = UnlockedEnvelope::from_db(EnvelopeDb::with(pool));
        let dir = TempDir::new().unwrap();
        let path = dir.path().join(DEFAULT_FILENAME);
        envelope.store(&path).await.unwrap();

        let error = variables_from_path(&path, "missing").await.unwrap_err();

        assert!(error.to_string().contains("does not exist"));
    }

    #[tokio::test]
    async fn load_rejects_missing_file() {
        let dir = TempDir::new().unwrap();
        let error = variables_from_path(dir.path().join(DEFAULT_FILENAME), "dev")
            .await
            .unwrap_err();

        assert!(error.to_string().contains("file not found"));
    }

    #[sqlx::test]
    async fn load_rejects_locked_file(pool: SqlitePool) {
        let envelope = UnlockedEnvelope::from_db(EnvelopeDb::with(pool));
        let locked = envelope.lock("password").await.unwrap();
        let dir = TempDir::new().unwrap();
        let path = dir.path().join(DEFAULT_FILENAME);
        fs::write(&path, locked.to_bytes()).unwrap();

        let error = variables_from_path(&path, "dev").await.unwrap_err();

        assert!(error.to_string().contains("file is locked"));
    }
}
