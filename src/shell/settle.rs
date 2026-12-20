//! Running the grammar until it reads the command the way Bash does.
//!
//! tree-sitter-bash takes `time`, `coproc` and `[` for something other than
//! Bash does, and hangs the rest of a here-document's line off the
//! here-document. Each is put right in the text and not in the tree: the piece
//! is replaced by as many bytes of something the grammar reads correctly, what
//! stood there is remembered, and the text is read again. Offsets never move,
//! so every node still points into the command as written.

use std::ops::ControlFlow;
use std::time::{Duration, Instant};

use tree_sitter::{ParseOptions, ParseState, Parser, Tree};

use super::node::Kind;
use super::source::{Read, Stop, begins_word, blank, line_end};

/// The parser's node, as this module and its siblings call it.
pub(super) type Ts<'t> = tree_sitter::Node<'t>;

/// How long one command may take to read, every pass together.
const TIME_LIMIT: Duration = Duration::from_secs(2);

/// How deep a tree may nest. What reads the tree recurses, and a stack that
/// runs out kills the process in a way nothing in it can answer for.
const DEPTH_LIMIT: usize = 150;

/// How many times a command may be read again. Each pass settles one line of
/// here-documents or every keyword in sight, so a real command needs few.
const PASS_LIMIT: usize = 64;

/// How deep one command may be read inside another's here-document.
const FRAGMENT_LIMIT: usize = 8;

/// What is left of the limits on one command.
#[derive(Debug, Clone, Copy)]
pub(super) struct Limits {
    deadline: Instant,
    fragments: usize,
}

impl Limits {
    pub fn start() -> Self {
        Self {
            deadline: Instant::now() + TIME_LIMIT,
            fragments: FRAGMENT_LIMIT,
        }
    }

    /// The limits for a piece read on its own.
    pub fn within(self, at: usize) -> Read<Self> {
        let fragments = self.fragments.checked_sub(1);
        let fragments = fragments.ok_or_else(|| Stop::new(at, "nested too deeply to judge"))?;
        Ok(Self { fragments, ..self })
    }
}

/// A `time` or `coproc` that was blanked, for the statement after it to claim.
#[derive(Debug)]
pub(super) struct Prefix {
    pub kind: Kind,
    pub start: usize,
    pub end: usize,
    /// The name of a coprocess, where it was given one.
    pub name: Option<(usize, usize)>,
    pub claimed: bool,
}

/// A here-document that was made to look like `< word`.
#[derive(Debug)]
pub(super) struct Heredoc {
    pub at: usize,
    pub op: &'static str,
    pub body: usize,
    /// Where the line holding the delimiter begins and ends.
    pub last: (usize, usize),
    /// Whether the delimiter was quoted, so that nothing in the body expands.
    pub quoted: bool,
    pub claimed: bool,
}

/// A command, the text the grammar was given for it, and what was replaced.
#[derive(Debug)]
pub(super) struct Settled<'a> {
    pub src: &'a str,
    pub text: String,
    pub prefixes: Vec<Prefix>,
    /// Each `[` made to look like a command word, and whether it was one.
    pub brackets: Vec<(usize, bool)>,
    pub heredocs: Vec<Heredoc>,
}

/// Reads `src`, replacing and reading again until nothing is left to replace.
pub(super) fn settle(src: &str, limits: Limits) -> Read<(Settled<'_>, Tree)> {
    let mut settled = Settled {
        src,
        text: src.to_owned(),
        prefixes: Vec::new(),
        brackets: Vec::new(),
        heredocs: Vec::new(),
    };
    for _ in 0..PASS_LIMIT {
        let tree = grammar(&settled.text, limits)?;
        let found = find(&tree, &settled.text)?;
        if found.is_empty() {
            return Ok((settled, tree));
        }
        settled.replace(found)?;
    }
    Err(Stop::new(0, "read too many times without settling"))
}

fn grammar(text: &str, limits: Limits) -> Read<Tree> {
    let mut parser = Parser::new();
    let language = tree_sitter_bash::LANGUAGE.into();
    let loaded = parser.set_language(&language);
    loaded.map_err(|why| Stop::new(0, format!("the grammar will not load: {why}")))?;

    let mut in_time = |_: &ParseState| {
        if Instant::now() > limits.deadline {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        }
    };
    let options = ParseOptions::new().progress_callback(&mut in_time);
    let mut bytes = |at: usize, _| text.as_bytes().get(at..).unwrap_or_default();
    let tree = parser.parse_with_options(&mut bytes, None, Some(options));
    tree.ok_or_else(|| Stop::new(0, "took too long to read"))
}

#[derive(Default)]
struct Found {
    heredocs: Vec<(usize, &'static str)>,
    prefixes: Vec<Prefix>,
    brackets: Vec<usize>,
    /// Text the grammar passed over, and how much of it.
    dropped: Vec<(usize, usize)>,
}

impl Found {
    fn is_empty(&self) -> bool {
        self.heredocs.is_empty()
            && self.prefixes.is_empty()
            && self.brackets.is_empty()
            && self.dropped.is_empty()
    }
}

/// Everything in a tree the grammar reads otherwise than Bash does.
fn find(tree: &Tree, text: &str) -> Read<Found> {
    let mut found = Found::default();
    let mut covered = 0;
    every_node(tree, |node| {
        if node.child_count() == 0 || checks_itself(node.kind()) {
            found
                .dropped
                .extend(dropped_word(text, covered, node.start_byte()));
            covered = node.end_byte().max(covered);
        }
        match node.kind() {
            "<<" if under(node, "heredoc_redirect") => {
                found.heredocs.push((node.start_byte(), "<<"));
            }
            "<<-" if under(node, "heredoc_redirect") => {
                found.heredocs.push((node.start_byte(), "<<-"));
            }
            "command" => found.prefixes.extend(prefix(node, text)),
            "[" if under(node, "test_command") => found.brackets.push(node.start_byte()),
            _ => {}
        }
        Ok(())
    })?;
    found
        .dropped
        .extend(dropped_word(text, covered, text.len()));
    found.heredocs.sort_unstable();
    Ok(found)
}

/// Text between two nodes that is part of the command and is in neither.
///
/// The grammar takes an escaped blank for the space between two words, and it
/// leaves the `-` of `python3 - 2>f` out of its tree altogether. Neither is
/// marked as an error, so only looking at what no node covers finds them.
fn dropped_word(text: &str, from: usize, to: usize) -> Option<(usize, usize)> {
    let gap = text.as_bytes().get(from..to)?;
    let escaped = |w: &[u8]| w == b"\\ " || w == b"\\\t";
    let found = gap.windows(2).position(escaped).map(|at| (at, 2));
    let dash = || Some((gap.iter().position(|b| *b == b'-')?, 1));
    let (at, length) = found.or_else(dash)?;
    blank(text, from, from + at, true).then_some((from + at, length))
}

/// Whether a token stands in the construct it begins, or in an error the
/// grammar made of one. A token replaced for a construct that was not there is
/// claimed by nothing, and the command is refused for it.
fn under(node: Ts<'_>, construct: &str) -> bool {
    let parent = node.parent();
    parent.is_some_and(|p| p.kind() == construct || p.is_error())
}

/// Calls `visit` with every node, parents first, refusing a tree too deep to
/// recurse over. It does not recurse itself.
pub(super) fn every_node(tree: &Tree, mut visit: impl FnMut(Ts<'_>) -> Read<()>) -> Read<()> {
    let mut cursor = tree.walk();
    loop {
        let node = cursor.node();
        if cursor.depth() as usize > DEPTH_LIMIT {
            return Err(Stop::new(node.start_byte(), "nested too deeply to judge"));
        }
        visit(node)?;
        if cursor.goto_first_child() {
            continue;
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                return Ok(());
            }
        }
    }
}

/// The keyword a command begins with, where the grammar took it for the
/// command and something follows for it to govern.
fn prefix(command: Ts<'_>, text: &str) -> Option<Prefix> {
    let name = command.child(0).filter(|c| c.kind() == "command_name")?;
    name.child(0).filter(|c| c.kind() == "word")?;
    let next = command.child(1)?;
    if next.kind() == "herestring_redirect" {
        return None;
    }
    let of = |node: Ts<'_>| text.get(node.byte_range()).unwrap_or_default();
    let mut prefix = Prefix {
        kind: Kind::TimeClause,
        start: name.start_byte(),
        end: name.end_byte(),
        name: None,
        claimed: false,
    };
    match of(name) {
        "time" if of(next) == "-p" => prefix.end = next.end_byte(),
        "time" => {}
        "coproc" => {
            prefix.kind = Kind::CoprocClause;
            if command.child(2).is_some_and(|c| opens_compound(of(c))) {
                prefix.end = next.end_byte();
                prefix.name = Some((next.start_byte(), next.end_byte()));
            }
        }
        _ => return None,
    }
    Some(prefix)
}

fn opens_compound(word: &str) -> bool {
    ["{", "if", "while", "until", "for", "case", "select"].contains(&word)
}

impl Settled<'_> {
    /// Replaces the first line of here-documents, or else everything else.
    /// A here-document goes first and alone, since until its body is out of
    /// the way whatever was found after it may be part of the body.
    fn replace(&mut self, found: Found) -> Read<()> {
        if !found.heredocs.is_empty() {
            return self.replace_heredocs(&found.heredocs);
        }
        for prefix in found.prefixes {
            self.blank_out(prefix.start, prefix.end);
            self.prefixes.push(prefix);
        }
        for at in found.brackets {
            self.text.replace_range(at..=at, "x");
            self.brackets.push((at, false));
        }
        for (at, length) in found.dropped {
            self.text
                .replace_range(at..at + length, &"x".repeat(length));
        }
        Ok(())
    }

    /// Replaces a range with spaces, keeping its newlines.
    fn blank_out(&mut self, from: usize, to: usize) {
        let blanks: String = self.text.as_bytes()[from..to]
            .iter()
            .map(|b| if *b == b'\n' { '\n' } else { ' ' })
            .collect();
        self.text.replace_range(from..to, &blanks);
    }

    fn replace_heredocs(&mut self, ops: &[(usize, &'static str)]) -> Read<()> {
        let first = ops[0].0;
        let unclosed = |at| Stop::truncated(at, "unclosed here-document");
        let line = line_end(&self.text, first).ok_or_else(|| unclosed(first))?;
        let mut body = line + 1;
        for &(at, op) in ops.iter().take_while(|(at, _)| *at < line) {
            let delimiter = delimiter(&self.text, at + op.len())?;
            let strip = op == "<<-";
            let last = closing_line(&self.text, body, &delimiter, strip)?;
            let last = last.ok_or_else(|| unclosed(at))?;
            self.blank_out(body, last.1);
            self.text.replace_range(at..=at, "<");
            self.blank_out(at + 1, at + op.len());
            self.heredocs.push(Heredoc {
                at,
                op,
                body,
                last,
                quoted: delimiter.quoted,
                claimed: false,
            });
            body = (last.1 + 1).min(self.text.len());
        }
        Ok(())
    }
}

struct Delimiter {
    value: String,
    quoted: bool,
}

/// The word after a here-document operator, unquoted as the shell unquotes it.
fn delimiter(text: &str, from: usize) -> Read<Delimiter> {
    let rest = text[from..].trim_start_matches([' ', '\t']);
    let mut found = Delimiter {
        value: String::new(),
        quoted: false,
    };
    let mut chars = rest.chars();
    let mut quote = None;
    while let Some(c) = chars.next() {
        match (quote, c) {
            (Some(q), _) if c == q => quote = None,
            (None, '\'' | '"') => (quote, found.quoted) = (Some(c), true),
            (None | Some('"'), '$' | '`') => {
                return Err(Stop::new(from, "expansion in a here-document delimiter"));
            }
            (None, '\\') => {
                found.quoted = true;
                found.value.extend(chars.next());
            }
            (Some('"'), '\\') => {
                return Err(Stop::new(
                    from,
                    "escape in a quoted here-document delimiter",
                ));
            }
            (None, _) if c.is_whitespace() || "|&;<>()".contains(c) => break,
            _ => found.value.push(c),
        }
    }
    if quote.is_some() || found.value.is_empty() {
        return Err(Stop::new(from, "here-document with no delimiter"));
    }
    Ok(found)
}

/// The first line at or after `from` that is the delimiter and nothing else.
///
/// In an unquoted body the shell joins a continued line to the next before it
/// looks. Where that could make a delimiter, or unmake one, the body is refused:
/// what follows it would otherwise be taken for text, or text for what follows.
fn closing_line(
    text: &str,
    from: usize,
    delimiter: &Delimiter,
    strip: bool,
) -> Read<Option<(usize, usize)>> {
    let mut start = from;
    // The lines continued so far, as the shell would have joined them.
    let mut joined: Option<String> = None;
    for line in text.get(from..).unwrap_or_default().split('\n') {
        let bare = if strip {
            line.trim_start_matches('\t')
        } else {
            line
        };
        let slashes = line.bytes().rev().take_while(|b| *b == b'\\').count();
        let continued = !delimiter.quoted && slashes % 2 == 1;
        let (whole, is_joined) = match joined.take() {
            Some(before) => (before + bare, true),
            None => (bare.to_owned(), false),
        };
        let closes = bare == delimiter.value || whole == delimiter.value;
        if closes && is_joined {
            return Err(Stop::new(start, "a here-document ended by a joined line"));
        }
        if closes {
            return Ok(Some((start, start + line.len())));
        }
        if continued {
            joined = Some(whole[..whole.len() - 1].to_owned());
        }
        start += line.len() + 1;
    }
    Ok(None)
}

/// Refuses a tree with anything in it the grammar was unsure of, and text no
/// node covers.
pub(super) fn accounted(tree: &Tree, settled: &Settled<'_>) -> Read<()> {
    let text = &settled.text;
    let mut covered = 0;
    every_node(tree, |node| {
        if node.is_error() || node.is_missing() {
            return Err(unsure(node, text));
        }
        if node.child_count() > 0 && !checks_itself(node.kind()) {
            return Ok(());
        }
        let (start, end) = (node.start_byte(), node.end_byte());
        if start < covered {
            return Ok(());
        }
        if !blank(text, covered, start, true) {
            return Err(Stop::new(covered, "text left over"));
        }
        if node.kind() == "comment" && !begins_word(text.as_bytes(), start) {
            return Err(Stop::new(start, "`#` inside a word read as a comment"));
        }
        covered = end.max(covered);
        Ok(())
    })?;
    if tree.root_node().has_error() {
        return Err(Stop::new(0, "not valid Bash"));
    }
    if !blank(text, covered, text.len(), true) {
        return Err(Stop::new(covered, "text left over"));
    }
    Ok(())
}

/// Whether what reads this kind of node checks every byte of it.
fn checks_itself(kind: &str) -> bool {
    matches!(kind, "string" | "expansion" | "translated_string")
}

fn unsure(node: Ts<'_>, text: &str) -> Stop {
    let covered = text.get(node.byte_range()).unwrap_or_default();
    let at = node.start_byte() + (covered.len() - covered.trim_start().len());
    if node.is_missing() {
        return Stop::new(at, format!("not valid Bash: `{}` is missing", node.kind()));
    }
    let near: String = covered.trim().chars().take(24).collect();
    if near.is_empty() {
        return Stop::new(at, "not valid Bash");
    }
    Stop::new(at, format!("not valid Bash near `{near}`"))
}
