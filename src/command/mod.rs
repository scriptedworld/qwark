//! A simple command as a rule talks about it: words addressed by ordinal.

mod index;
mod option;

pub use index::{Index, IndexError};
pub use option::{Declaration, Fault, Given, Opt, Options, Problem, Valued, decompose};

use crate::shell::{Kind, Node, Parsed};

/// One word of a simple command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Word {
    /// The source as written, quoting and all.
    pub text: String,
    /// What the shell will pass, where the text alone fixes it. A word holding
    /// any substitution has none, and it is never guessed at.
    pub value: Option<String>,
    /// Whether it carried a backslash escape outside quotes. A leading escape
    /// suppresses alias expansion, so `ls` and `\ls` run different programs.
    pub escaped: bool,
}

/// One simple command: its name at ordinal 0 and its arguments from 1.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Simple {
    /// The words, each at its ordinal. There is always at least one.
    pub words: Vec<Word>,
    /// The line it starts on.
    pub line: usize,
    /// The byte column it starts at.
    pub col: usize,
}

impl Simple {
    /// The command name, or nothing where its text does not fix it.
    #[must_use]
    pub fn name(&self) -> &str {
        let first = self.words.first().and_then(|w| w.value.as_deref());
        first.unwrap_or_default()
    }

    /// The highest ordinal, which a negative index counts back from.
    #[must_use]
    pub fn last(&self) -> usize {
        self.words.len().saturating_sub(1)
    }
}

/// Every simple command in the tree, in source order.
///
/// A bare assignment is not one: it names no command, so it has no ordinal 0.
#[must_use]
pub fn simples(parsed: &Parsed) -> Vec<Simple> {
    let mut found = Vec::new();
    parsed.file.walk(&mut |node, _| {
        if node.kind != Kind::CallExpr {
            return;
        }
        let words = node.children.iter().filter(|c| c.kind == Kind::Word);
        let words: Vec<_> = words.map(|w| word(parsed, w)).collect();
        if !words.is_empty() {
            let (line, col) = parsed.position(node.start);
            found.push(Simple { words, line, col });
        }
    });
    found
}

fn word(parsed: &Parsed, node: &Node) -> Word {
    let literals = node.children.iter().filter(|p| p.kind == Kind::Lit);
    Word {
        text: parsed.text(node).to_owned(),
        value: value_of(node),
        escaped: literals.into_iter().any(|lit| unescape(&lit.value).1),
    }
}

/// The value a word will carry, where the text alone fixes it.
fn value_of(word: &Node) -> Option<String> {
    let mut built = String::new();
    for part in &word.children {
        match part.kind {
            Kind::Lit => built.push_str(&unescape(&part.value).0),
            // $'…' processes escapes, so its value is not its text.
            Kind::SglQuoted if !part.marks.dollar => built.push_str(&part.value),
            Kind::DblQuoted => built.push_str(&quoted(&part.children)?),
            _ => return None,
        }
    }
    Some(built)
}

/// The value of a double-quoted run, where nothing in it is expanded.
fn quoted(parts: &[Node]) -> Option<String> {
    let literal = |part: &Node| part.kind == Kind::Lit;
    let values = parts.iter().map(|part| unescape_quoted(&part.value));
    parts.iter().all(literal).then(|| values.collect())
}

/// Resolves the backslash escapes of unquoted text, and says whether there
/// were any. `rm /home/user/.cl\aude/x` reaches `.claude`, and a comparison
/// against the unresolved text does not see it.
fn unescape(raw: &str) -> (String, bool) {
    let mut built = String::with_capacity(raw.len());
    let mut escaped = false;
    let mut chars = raw.chars();
    while let Some(c) = chars.next() {
        match (c, chars.clone().next()) {
            ('\\', Some(next)) => {
                escaped = true;
                chars.next();
                built.extend((next != '\n').then_some(next));
            }
            _ => built.push(c),
        }
    }
    (built, escaped)
}

/// Resolves the escapes a double-quoted run permits: `"a\$b"` is `a$b`, and
/// `"a\qb"` keeps its backslash.
fn unescape_quoted(raw: &str) -> String {
    let mut built = String::with_capacity(raw.len());
    let mut chars = raw.chars();
    while let Some(c) = chars.next() {
        match (c, chars.clone().next()) {
            ('\\', Some(next)) if "$`\"\\\n".contains(next) => {
                chars.next();
                built.extend((next != '\n').then_some(next));
            }
            _ => built.push(c),
        }
    }
    built
}
