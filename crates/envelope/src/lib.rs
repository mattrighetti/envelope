//! Read variables from a named environment in an Envelope database.
//!
//! [`variables()`] reads `.envelope` in the current directory. Use
//! [`variables_from_path`] to select a different file. Both return a map
//! without changing the process environment.
//!
//! ```no_run
//! # async fn run() -> Result<(), Box<dyn std::error::Error>> {
//! let vars = envelope::variables("dev").await?;
//! std::process::Command::new("my-server").envs(&vars).status()?;
//! # Ok(())
//! # }
//! ```

mod variables;

pub use envelope_storage::DEFAULT_FILENAME;
pub use variables::{Error, Variables, apply_to_process, variables, variables_from_path};

/// Lower-level access for tools that manage databases, including the Envelope CLI.
#[cfg(feature = "management")]
pub mod management {
    pub use envelope_storage::{MIGRATOR, db, file};

    pub use crate::variables::variables_from_db;
}
