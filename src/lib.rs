//! Load variables from an envelope database into the current process.
//!
//! The library entry point intentionally mirrors the small, convenient part
//! of the `dotenv` API. An envelope can contain multiple named environments,
//! so the caller chooses which environment to load.

mod command;
mod core;
mod db;
mod editor;
mod ops;
mod subproc;
mod utils;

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

/// The default envelope filename used by [`load`].
pub const DEFAULT_FILENAME: &str = ".envelope";

/// Loads variables from `DEFAULT_FILENAME` in the current directory.
///
/// The selected environment must exist. Existing process variables with the
/// same names are preserved, matching the usual dotenv loading model.
///
/// This first API supports unlocked envelope files. Locked files can be
/// supported by a separate password-taking API without making this simple
/// entry point prompt or read from a terminal.
pub async fn load(environment: &str) -> Result<()> {
    load_from_path(crate::core::envelope_path()?, environment).await
}

/// Loads variables from an envelope file at `path`.
pub async fn load_from_path(path: impl AsRef<Path>, environment: &str) -> Result<()> {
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

    for variable in db.list_kv_in_env(environment).await? {
        if std::env::var_os(&variable.key).is_some() {
            continue;
        }

        // SAFETY: This function intentionally follows dotenv-style process
        // environment loading. Callers must load configuration before
        // starting threads that access the process environment.
        unsafe { std::env::set_var(variable.key, variable.value) };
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
    async fn load_sets_variables_from_selected_environment(pool: SqlitePool) {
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

        load_from_path(&path, "dev").await.unwrap();

        assert_eq!(std::env::var("ENVELOPE_LOAD_DEV").unwrap(), "dev-value");
        assert!(std::env::var("ENVELOPE_LOAD_PROD").is_err());

        // Avoid leaking test variables into other tests or the test process.
        unsafe {
            std::env::remove_var("ENVELOPE_LOAD_DEV");
        }
    }

    #[sqlx::test]
    async fn load_preserves_existing_variables(pool: SqlitePool) {
        let envelope = UnlockedEnvelope::from_db(EnvelopeDb::with(pool));
        envelope
            .db()
            .insert("dev", "ENVELOPE_LOAD_EXISTING", "from-envelope")
            .await
            .unwrap();

        let dir = TempDir::new().unwrap();
        let path = dir.path().join(DEFAULT_FILENAME);
        envelope.store(&path).await.unwrap();

        unsafe {
            std::env::set_var("ENVELOPE_LOAD_EXISTING", "from-process");
        }

        load_from_path(&path, "dev").await.unwrap();

        assert_eq!(
            std::env::var("ENVELOPE_LOAD_EXISTING").unwrap(),
            "from-process"
        );

        unsafe {
            std::env::remove_var("ENVELOPE_LOAD_EXISTING");
        }
    }

    #[sqlx::test]
    async fn load_rejects_missing_environment(pool: SqlitePool) {
        let envelope = UnlockedEnvelope::from_db(EnvelopeDb::with(pool));
        let dir = TempDir::new().unwrap();
        let path = dir.path().join(DEFAULT_FILENAME);
        envelope.store(&path).await.unwrap();

        let error = load_from_path(&path, "missing").await.unwrap_err();

        assert!(error.to_string().contains("does not exist"));
    }

    #[tokio::test]
    async fn load_rejects_missing_file() {
        let dir = TempDir::new().unwrap();
        let error = load_from_path(dir.path().join(DEFAULT_FILENAME), "dev")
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

        let error = load_from_path(&path, "dev").await.unwrap_err();

        assert!(error.to_string().contains("file is locked"));
    }
}
