//! The record of what was decided, one JSON object to a line.
//!
//! A failure to record never changes a verdict. Refusing when the log cannot
//! be written would turn a full disk into a way of stopping every command. It
//! is the permissive direction, and a known hole: whoever can fill the disk can
//! stop the record.

use std::fs::{DirBuilder, File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use jiff::Zoned;
use serde::Serialize;

use crate::reach::clean;
use crate::text::json_escapes;

/// One decision. A field with nothing in it is left out, so a reader can tell
/// "no agent" from an agent with an empty name.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Entry {
    /// When, with the offset it was local to.
    pub at: String,
    /// The digest of the rule set that judged it.
    pub rule_set: String,
    /// What the hook answered.
    pub decision: String,
    /// The verdict's own action.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub action: String,
    /// The tool called.
    pub tool: String,
    /// The command judged.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub command: String,
    /// The rules behind the verdict.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub rules: Vec<String>,
    /// The agent type asking.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub agent: String,
    /// Where the call was made from.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub cwd: String,
    /// The session asking.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub session: String,
}

/// The time now as a record writes it: to the nanosecond, trailing zeros gone,
/// and `Z` for no offset.
#[must_use]
pub fn now() -> String {
    written(&Zoned::now())
}

fn written(at: &Zoned) -> String {
    let moment = at.strftime("%Y-%m-%dT%H:%M:%S%.f").to_string();
    if at.offset().is_zero() {
        return moment + "Z";
    }
    format!("{moment}{}", at.strftime("%:z"))
}

/// Where the log is when nothing says otherwise: under the user's state
/// directory and apart from the rules, which are policy where this is history.
#[must_use]
pub fn default_path() -> PathBuf {
    let set = |name| std::env::var_os(name).filter(|v| !v.is_empty());
    let state = set("XDG_STATE_HOME").map_or_else(
        || PathBuf::from(set("HOME").unwrap_or_default()).join(".local/state"),
        PathBuf::from,
    );
    state.join("qwark/decisions.jsonl")
}

/// Opens the log for adding to, making its directory if there is none. Both are
/// the running user's alone, and nothing already in the log is touched.
///
/// # Errors
///
/// When either cannot be done.
pub fn open(path: &Path) -> io::Result<File> {
    let path = clean(path);
    if let Some(directory) = path.parent() {
        let mut builder = DirBuilder::new();
        builder.recursive(true).mode(0o700).create(directory)?;
    }
    OpenOptions::new()
        .append(true)
        .create(true)
        .mode(0o600)
        .open(path)
}

/// Adds one entry, in one write, so that one cut short spoils its own line and
/// no other.
///
/// # Errors
///
/// When it cannot be written.
pub fn record(entry: &Entry, to: &mut dyn Write) -> io::Result<()> {
    let line = json_escapes(&serde_json::to_string(entry)?) + "\n";
    to.write_all(line.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::written;

    // COVERS FR-4.8 | edge
    #[test]
    fn a_time_is_written_as_the_log_has_always_had_it() {
        for (given, want) in [
            (
                "2026-12-20T03:44:42.263084434-08:00[-08:00]",
                "2026-12-20T03:44:42.263084434-08:00",
            ),
            (
                "2026-12-20T03:44:42.5+05:30[+05:30]",
                "2026-12-20T03:44:42.5+05:30",
            ),
            ("2026-12-20T03:44:42+00:00[+00:00]", "2026-12-20T03:44:42Z"),
        ] {
            let at = given.parse().expect("a time");
            assert_eq!(written(&at), want);
        }
    }
}
