//! A Bash command string as a syntax tree, and the questions asked of it.
//!
//! This is the only module that knows the command is text. tree-sitter-bash
//! reads it, and what comes back is mapped onto qwark's own vocabulary or
//! refused: tree-sitter returns a tree for anything, so a tree proves nothing
//! until every byte of the command is accounted for.

mod build;
mod expand;
mod facts;
mod inspect;
mod node;
mod settle;
mod simple;
mod source;
mod vocabulary;

pub use facts::{Facts, Finding};
pub use inspect::outline;
pub use node::{Kind, Marks, Node};
pub use vocabulary::{known_flag, known_node};

/// A command and the tree it produced.
#[derive(Debug)]
pub struct Parsed {
    /// The command as written. Node positions are byte offsets into it.
    pub src: String,
    /// The root of the tree, a `File`.
    pub file: Node,
}

/// A command that could not be read, which is a verdict in its own right.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    /// The command as written.
    pub src: String,
    /// What was wrong.
    pub message: String,
    /// The line reading stopped at, from 1.
    pub line: usize,
    /// The byte column reading stopped at, from 1.
    pub col: usize,
    /// Whether the command ends mid-construct, as a truncated one does.
    pub incomplete: bool,
}

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (line, col, message) = (self.line, self.col, &self.message);
        write!(f, "line {line} col {col}: {line}:{col}: {message}")
    }
}

impl std::error::Error for ParseError {}

/// Reads one command string as Bash.
///
/// # Errors
///
/// When the command is not Bash, or holds anything the mapping does not model.
pub fn parse(src: &str) -> Result<Parsed, ParseError> {
    let read = build::file(src, settle::Limits::start());
    let file = read.map_err(|stop| {
        let (line, col) = position(src, stop.at);
        ParseError {
            src: src.to_owned(),
            incomplete: stop.incomplete || source::cut_short(src),
            message: stop.message,
            line,
            col,
        }
    })?;
    Ok(Parsed {
        src: src.to_owned(),
        file,
    })
}

impl Parsed {
    /// The source of a node as written, or nothing where the node belongs to
    /// another command.
    #[must_use]
    pub fn text(&self, node: &Node) -> &str {
        self.src.get(node.start..node.end).unwrap_or_default()
    }

    /// The line and byte column of an offset, both from 1.
    #[must_use]
    pub fn position(&self, offset: usize) -> (usize, usize) {
        position(&self.src, offset)
    }

    /// Every property the command establishes.
    #[must_use]
    pub fn facts(&self) -> Facts {
        Facts::gather(self)
    }
}

fn position(src: &str, offset: usize) -> (usize, usize) {
    let before = &src.as_bytes()[..offset.min(src.len())];
    let newlines = before.iter().filter(|b| **b == b'\n').count();
    let line_start = before
        .iter()
        .rposition(|b| *b == b'\n')
        .map_or(0, |i| i + 1);
    (newlines + 1, before.len() - line_start + 1)
}

/// Source on one line, capped so a long here-document cannot push a report off
/// the screen. The cap is in bytes, and each byte of a character it cuts is
/// marked as one that cannot be shown.
#[must_use]
pub fn one_line(src: &str) -> String {
    const MAXIMUM: usize = 64;
    let flat = src.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.len() <= MAXIMUM {
        return flat;
    }
    let cut = MAXIMUM - 1;
    let whole = flat.floor_char_boundary(cut);
    let broken = "\u{fffd}".repeat(cut - whole);
    format!("{}{broken}…", &flat[..whole])
}
