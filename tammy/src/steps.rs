//! Running another windup: Tammy starts it as its own program (loose coupling: she never does
//! its job herself). Its stderr goes straight through; its stdout too, and is also kept when
//! Tammy needs to read it.
use crate::config::Step;
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Command, Stdio};

/// What a step left behind.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Ran {
    /// Its exit code (1 when it was stopped by a signal).
    pub code: i32,
    /// Its stdout, when it was kept.
    pub stdout: String,
}

/// Why a step could not run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StartError {
    /// The program was not found.
    Missing(String),
    /// It was found but did not start.
    Failed(String),
}

/// Runs one step. A test can stand in for the real programs.
pub trait Runner {
    /// Runs `step` (named `name`) with `args`; `keep` asks for its stdout back.
    fn run(
        &mut self,
        name: &str,
        step: &Step,
        args: &[String],
        keep: bool,
    ) -> Result<Ran, StartError>;
}

/// The real thing: separate processes.
pub struct Processes;

/// A bare program name is looked for beside Tammy first (an install keeps the windups
/// together), then on PATH.
pub fn resolve(command: &str) -> PathBuf {
    if !command.contains('/')
        && let Some(beside) = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.join(command)))
            .filter(|p| p.is_file())
    {
        return beside;
    }
    PathBuf::from(command)
}

impl Runner for Processes {
    fn run(
        &mut self,
        _name: &str,
        step: &Step,
        args: &[String],
        keep: bool,
    ) -> Result<Ran, StartError> {
        let mut cmd = Command::new(resolve(&step.command));
        cmd.args(&step.args).args(args).stdin(Stdio::null());
        if keep {
            cmd.stdout(Stdio::piped());
        }
        let mut child = cmd.spawn().map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                StartError::Missing(step.command.clone())
            } else {
                StartError::Failed(format!("{}: {e}", step.command))
            }
        })?;
        let mut stdout = String::new();
        if let Some(out) = child.stdout.take() {
            // Shown as it comes (line by line, so memory stays small for a long run) and kept.
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                println!("{line}");
                stdout.push_str(&line);
                stdout.push('\n');
            }
        }
        let status = child
            .wait()
            .map_err(|e| StartError::Failed(format!("{}: {e}", step.command)))?;
        Ok(Ran {
            code: status.code().unwrap_or(1),
            stdout,
        })
    }
}
