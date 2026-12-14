use std::process::{Command, ExitStatus};

use anyhow::{Context, Result};
use envelope::Variables;

pub struct ChildProcess<'a> {
    command: &'a str,
    args: &'a [String],
    env: Option<&'a Variables>,
    isolated: bool,
}

impl<'a> ChildProcess<'a> {
    pub fn new(command: &'a str, args: &'a [String]) -> Self {
        Self {
            command,
            args,
            env: None,
            isolated: false,
        }
    }

    pub fn envs(mut self, env: &'a Variables) -> Self {
        self.env = Some(env);
        self
    }

    pub fn isolated(mut self, yes: bool) -> Self {
        self.isolated = yes;
        self
    }

    pub fn run(&self) -> Result<ExitStatus> {
        let mut cmd = Command::new(self.command);

        if self.isolated {
            cmd.env_clear();
            for var in ["PATH", "Path"] {
                if let Some(value) = std::env::var_os(var) {
                    cmd.env(var, value);
                }
            }
        }

        cmd.args(self.args);
        if let Some(env) = self.env {
            cmd.envs(env);
        }

        let mut child = cmd
            .spawn()
            .with_context(|| format!("failed to run '{}'", self.command))?;

        Ok(child.wait()?)
    }
}
