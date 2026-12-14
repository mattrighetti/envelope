use anyhow::{Context, Result};
use clap::Parser;
use envelope::management::variables_from_db;

use super::CommandOutcome;
use crate::db::EnvelopeDb;
use crate::subproc::ChildProcess;

#[derive(Parser)]
pub struct Cmd {
    /// Environment to use
    env: String,

    /// Do not inherit variables from the parent shell
    #[arg(short, long)]
    isolated: bool,

    /// Command and arguments to run
    #[arg(trailing_var_arg = true, allow_hyphen_values = true, required = true)]
    args: Vec<String>,
}

impl Cmd {
    pub async fn run(&self, db: &EnvelopeDb) -> Result<CommandOutcome> {
        let vars = variables_from_db(db, &self.env).await?;
        let (command, remaining_args) = self.args.split_first().context("no command provided")?;

        let status = ChildProcess::new(command, remaining_args)
            .envs(&vars)
            .isolated(self.isolated)
            .run()
            .context("failed to run command")?;

        if !status.success() {
            return Ok(CommandOutcome::ChildFailure { status });
        }

        Ok(CommandOutcome::Success)
    }
}

#[cfg(test)]
mod tests {
    use sqlx::SqlitePool;

    use super::*;

    #[sqlx::test(migrator = "envelope::management::MIGRATOR")]
    async fn invalid_variables_are_rejected_before_spawn(pool: SqlitePool) {
        let db = EnvelopeDb::with(pool);
        db.insert("test", "BAD=KEY", "value").await.unwrap();
        let cmd = Cmd {
            env: "test".into(),
            isolated: false,
            args: vec!["never-spawn-this-command".into()],
        };

        let Err(error) = cmd.run(&db).await else {
            panic!("invalid variable should prevent running the command");
        };
        assert!(matches!(
            error.downcast_ref::<envelope::Error>(),
            Some(envelope::Error::InvalidName(key)) if key == "BAD=KEY"
        ));
    }

    #[sqlx::test(migrator = "envelope::management::MIGRATOR")]
    async fn child_failure_returns_control_to_the_caller(pool: SqlitePool) {
        let db = EnvelopeDb::with(pool);
        db.insert("test", "KEY", "value").await.unwrap();
        let cmd = Cmd {
            env: "test".into(),
            isolated: false,
            args: vec!["sh".into(), "-c".into(), "exit 7".into()],
        };

        let result = cmd.run(&db).await;

        let outcome = result.expect("spawning the child should succeed");
        let CommandOutcome::ChildFailure { status } = outcome else {
            panic!("child failure should be returned as an outcome");
        };
        assert_eq!(status.code(), Some(7));
    }
}
