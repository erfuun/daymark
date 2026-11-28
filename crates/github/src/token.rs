//! Token discovery through the `gh` CLI. The token lives in memory only.

use std::fmt;
use std::io;
use std::process::{Command, Output};

use secrecy::SecretString;

use crate::GhError;

/// Runs external programs. Abstracted so tests never spawn `gh`.
pub trait CommandRunner: Send + Sync {
    /// Runs `program` with `args` and captures its output.
    fn run(&self, program: &str, args: &[&str]) -> io::Result<Output>;
}

/// Runs real processes, without flashing a console window on Windows.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemRunner;

impl CommandRunner for SystemRunner {
    fn run(&self, program: &str, args: &[&str]) -> io::Result<Output> {
        let mut cmd = Command::new(program);
        cmd.args(args);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            // CREATE_NO_WINDOW
            cmd.creation_flags(0x0800_0000);
        }
        cmd.output()
    }
}

/// A GitHub access token. `Debug` never prints the value.
pub struct Token(SecretString);

impl Token {
    pub(crate) fn secret(&self) -> SecretString {
        self.0.clone()
    }
}

impl fmt::Debug for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Token(***)")
    }
}

/// Asks `gh auth token` for the current token.
///
/// A missing `gh` is [`GhError::GhMissing`]; a non-zero exit or empty output is
/// [`GhError::NotLoggedIn`].
pub fn discover_token(r: &dyn CommandRunner) -> Result<Token, GhError> {
    let out = match r.run("gh", &["auth", "token", "--hostname", "github.com"]) {
        Ok(out) => out,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Err(GhError::GhMissing),
        Err(e) => {
            return Err(GhError::Network(format!(
                "could not run gh ({:?})",
                e.kind()
            )))
        }
    };
    if !out.status.success() {
        return Err(GhError::NotLoggedIn);
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let token = text.trim();
    if token.is_empty() {
        return Err(GhError::NotLoggedIn);
    }
    Ok(Token(SecretString::from(token.to_string())))
}
