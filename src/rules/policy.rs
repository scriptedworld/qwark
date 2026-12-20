//! Which shells a rule set permits.

use std::fmt;
use std::path::Path;

use serde::Deserialize;

use crate::reach::resolve;
use crate::text::quote;

/// The shells a rule set permits, as absolute paths.
///
/// It is a declaration and not a rule because it does not depend on the
/// command, and because a rule file that left a clause out would turn the
/// check off in silence. Names are not compared: any file can be called bash.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct ShellPolicy {
    /// Each permitted shell.
    pub allow: Vec<String>,
}

/// Why a shell was not accepted. Each refuses every command, since reading one
/// in the wrong shell's grammar gives confident wrong answers and no error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShellError {
    /// No rule file says which shells are permitted.
    Undeclared,
    /// A permitted shell is not an absolute path.
    Relative(String),
    /// The environment names no shell.
    Unreported(String),
    /// The shell named is not permitted.
    Mismatch(String, String),
}

impl fmt::Display for ShellError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Undeclared => {
                write!(f, "no rule file declares which shells are permitted")
            }
            Self::Relative(path) => write!(
                f,
                "a permitted shell is not an absolute path: {}",
                quote(path)
            ),
            Self::Unreported(permitted) => write!(
                f,
                "the environment does not say which shell will run; permitted: {permitted}"
            ),
            Self::Mismatch(running, permitted) => write!(
                f,
                "the shell that will run is not a permitted one: {} will run, permitted: {permitted}",
                quote(running)
            ),
        }
    }
}

impl std::error::Error for ShellError {}

impl ShellPolicy {
    /// Whether the shell the environment reports is a permitted one, both
    /// sides resolved through their symbolic links.
    ///
    /// It is a check on the best signal there is and never proof: qwark is a
    /// child of what starts the shell and cannot see the shell itself.
    ///
    /// # Errors
    ///
    /// When it is not, or when nothing can be said.
    pub fn verify(&self, reported: &str) -> Result<(), ShellError> {
        let permitted = self.allow.join(", ");
        if self.allow.is_empty() {
            return Err(ShellError::Undeclared);
        }
        let relative = self.allow.iter().find(|p| !Path::new(p).is_absolute());
        if let Some(path) = relative {
            return Err(ShellError::Relative(path.clone()));
        }
        let running = reported.trim();
        if running.is_empty() {
            return Err(ShellError::Unreported(permitted));
        }
        let target = resolve(Path::new(running));
        if self.allow.iter().any(|p| resolve(Path::new(p)) == target) {
            return Ok(());
        }
        Err(ShellError::Mismatch(running.to_owned(), permitted))
    }
}
