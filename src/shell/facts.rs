//! Named properties of a command, gathered in one walk of its tree.
//!
//! Facts are hierarchical: a `$(…)` records both `substitution` and
//! `substitution.command`, so a rule forbids a family by naming the parent or
//! one member by naming the child.

use std::collections::{BTreeSet, HashMap};

use super::node::{Kind, Node};
use super::{Parsed, one_line};

/// One node that established a fact, with enough of the source to name it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    /// The fact.
    pub fact: &'static str,
    /// The line it starts on, from 1.
    pub line: usize,
    /// The byte column it starts at, from 1.
    pub col: usize,
    /// Its source on one line.
    pub text: String,
}

/// Every property of one command.
///
/// Beside the facts it holds the three vocabularies a clause can name: node
/// types, operators and statement flags, each with the source text of its first
/// occurrence, so a message quotes what set a rule off.
#[derive(Debug, Default)]
pub struct Facts {
    findings: Vec<Finding>,
    nodes: HashMap<&'static str, String>,
    ops: HashMap<String, String>,
    flags: HashMap<&'static str, String>,
}

impl Facts {
    /// Walks the tree once and reports everything it establishes.
    #[must_use]
    pub fn gather(parsed: &Parsed) -> Self {
        let mut facts = Self::default();
        let statements = |n: &&Node| n.kind == Kind::Stmt;
        if parsed.file.children.iter().filter(statements).count() > 1 {
            facts.record(parsed, &parsed.file, &["sequence"]);
        }
        parsed.file.walk(&mut |node, _| {
            facts.remember(parsed, node);
            facts.record(parsed, node, established(node));
            if node.kind == Kind::Stmt {
                facts.record_flags(parsed, node);
            }
        });
        facts
    }

    /// Whether any node established the fact.
    #[must_use]
    pub fn has(&self, fact: &str) -> bool {
        self.first(fact).is_some()
    }

    /// How many nodes established the fact.
    #[must_use]
    pub fn count(&self, fact: &str) -> usize {
        self.findings.iter().filter(|f| f.fact == fact).count()
    }

    /// The earliest node that established the fact.
    #[must_use]
    pub fn first(&self, fact: &str) -> Option<&Finding> {
        self.findings.iter().find(|f| f.fact == fact)
    }

    /// Every finding, in source order.
    #[must_use]
    pub fn all(&self) -> &[Finding] {
        &self.findings
    }

    /// The distinct facts established, sorted.
    #[must_use]
    pub fn names(&self) -> BTreeSet<&'static str> {
        self.findings.iter().map(|f| f.fact).collect()
    }

    /// The source of the first node of this type, where there is one.
    #[must_use]
    pub fn node(&self, name: &str) -> Option<&str> {
        self.nodes.get(name).map(String::as_str)
    }

    /// The source the operator first appeared in, where it appears.
    #[must_use]
    pub fn op(&self, op: &str) -> Option<&str> {
        self.ops.get(op).map(String::as_str)
    }

    /// The first statement carrying this flag, where one does.
    #[must_use]
    pub fn flag(&self, name: &str) -> Option<&str> {
        self.flags.get(name).map(String::as_str)
    }

    fn record(&mut self, parsed: &Parsed, node: &Node, facts: &[&'static str]) {
        if facts.is_empty() {
            return;
        }
        let (line, col) = parsed.position(node.start);
        let text = one_line(parsed.text(node));
        self.findings.extend(facts.iter().map(|&fact| Finding {
            fact,
            line,
            col,
            text: text.clone(),
        }));
    }

    fn record_flags(&mut self, parsed: &Parsed, node: &Node) {
        let set = [
            (node.marks.background, "Background", "background"),
            (node.marks.negated, "Negated", "negation"),
        ];
        for (_, flag, fact) in set.into_iter().filter(|(is_set, ..)| *is_set) {
            self.record(parsed, node, &[fact]);
            self.flags
                .entry(flag)
                .or_insert_with(|| one_line(parsed.text(node)));
        }
    }

    fn remember(&mut self, parsed: &Parsed, node: &Node) {
        let text = || one_line(parsed.text(node));
        self.nodes.entry(node.kind.name()).or_insert_with(text);
        if !node.op.is_empty() && !self.ops.contains_key(&node.op) {
            self.ops.insert(node.op.clone(), text());
        }
    }
}

/// The facts a node establishes by what it is. A statement's flags are apart,
/// since they are the statement's and not its kind's.
fn established(node: &Node) -> &'static [&'static str] {
    match node.kind {
        Kind::Redirect => redirect(&node.op),
        Kind::BinaryCmd if node.op.starts_with("||") || node.op == "&&" => &["logical"],
        Kind::BinaryCmd => &["pipe"],
        Kind::Subshell => &["subshell"],
        Kind::Block => &["block"],
        Kind::CmdSubst => &["substitution", "substitution.command"],
        Kind::ProcSubst => &["substitution", "substitution.process"],
        Kind::ParamExp => &["substitution", "substitution.parameter"],
        Kind::ArithmExp => &["substitution", "substitution.arithmetic"],
        Kind::ExtGlob => &["glob", "glob.extended"],
        Kind::Word if holds_wildcard(node) => &["glob"],
        Kind::Assign => &["assignment"],
        Kind::FuncDecl => &["function"],
        Kind::ForClause | Kind::WhileClause => &["loop"],
        Kind::IfClause | Kind::CaseClause | Kind::TestClause => &["conditional"],
        Kind::TimeClause => &["time"],
        Kind::CoprocClause => &["coproc"],
        Kind::DeclClause => &["declaration"],
        Kind::ArithmCmd | Kind::LetClause => &["arithmetic"],
        _ => &[],
    }
}

fn redirect(op: &str) -> &'static [&'static str] {
    match op {
        ">>" | "&>>" => &["redirect", "redirect.append"],
        "<" | "<>" => &["redirect", "redirect.input"],
        "<&" | ">&" => &["redirect", "redirect.dup"],
        "<<" | "<<-" | "<<<" => &["redirect", "redirect.heredoc"],
        _ => &["redirect", "redirect.truncate"],
    }
}

/// Whether the shell would expand a wildcard in this word. Only the word's own
/// literal parts count: the `*` in `grep "*"` is an argument and not a glob.
fn holds_wildcard(word: &Node) -> bool {
    let literals = word.children.iter().filter(|p| p.kind == Kind::Lit);
    literals.into_iter().any(|lit| has_wildcard(&lit.value))
}

fn has_wildcard(text: &str) -> bool {
    let mut bytes = text.bytes();
    while let Some(byte) = bytes.next() {
        match byte {
            b'\\' => {
                bytes.next();
            }
            b'*' | b'?' | b'[' => return true,
            _ => {}
        }
    }
    false
}
