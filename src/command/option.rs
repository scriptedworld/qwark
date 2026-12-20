//! A command's words split into options and operands, against a table that
//! declares what each option means.

use std::collections::BTreeMap;
use std::fmt;

use serde::Deserialize;

use super::{Simple, Word};

/// One option a command declares.
///
/// `-f` is force to rm and file to tar, so the meaning cannot be read off the
/// spelling and is what a rule matches on.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Opt {
    /// What the option does.
    pub means: String,
    /// Whether the rest of the bundle, or the next word, is its value.
    pub takes_value: bool,
    /// What its value denotes: `path`, `text`, `command` or nothing.
    pub kind: String,
}

/// One command's options, keyed by name without the dashes.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Declaration {
    /// Options of one letter.
    pub short: BTreeMap<String, Opt>,
    /// Options with two dashes.
    pub long: BTreeMap<String, Opt>,
    /// What the arguments that are not options denote.
    pub operands: String,
}

/// One option a command was given.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Given {
    /// The word it was written in. Bundled options share one.
    pub ordinal: usize,
    /// The option as written: `-f`, `--force`, `--f`.
    pub spelling: String,
    /// Its declared meaning.
    pub means: String,
    /// Its value, where it takes one.
    pub value: String,
    /// What that value denotes.
    pub kind: String,
}

/// Why a word could not be accounted for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Problem {
    /// No such option is declared. A long one carries its spelling.
    Undeclared(Option<String>),
    /// An abbreviation of more than one option, and those it matches.
    Ambiguous(String, Vec<String>),
    /// An option that takes a value, with none after it.
    MissingValue,
    /// A word holding a substitution.
    Undetermined,
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        const UNDECLARED: &str = "option is not declared for this command";
        match self {
            Self::Undeclared(None) => write!(f, "{UNDECLARED}"),
            Self::Undeclared(Some(name)) => write!(f, "--{name}: {UNDECLARED}"),
            Self::Ambiguous(name, matches) => write!(
                f,
                "--{name} matches {}: abbreviation matches more than one option",
                matches.join(", ")
            ),
            Self::MissingValue => write!(f, "option takes a value and none followed"),
            Self::Undetermined => write!(f, "word is not fixed by its text"),
        }
    }
}

/// One word that could not be accounted for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fault {
    /// Where it is.
    pub ordinal: usize,
    /// The word, or the one option of it, as written.
    pub text: String,
    /// What is wrong with it.
    pub problem: Problem,
}

/// Something a command denotes, and the ordinal it was written at. For an
/// option's value that is the option's own ordinal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Valued {
    /// The ordinal a message should point at.
    pub ordinal: usize,
    /// What it is.
    pub value: String,
}

/// What a command's words came to.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Options {
    /// The options, in order.
    pub given: Vec<Given>,
    /// The arguments that are not options.
    pub operands: Vec<Valued>,
    /// Every word that could not be accounted for.
    pub faults: Vec<Fault>,
    /// What the operands denote.
    pub operand_kind: String,
}

impl Options {
    /// Every value denoting `kind`, whether operand or option's value, in the
    /// order written. A word whose kind was never declared is in none.
    #[must_use]
    pub fn values(&self, kind: &str) -> Vec<Valued> {
        if kind.is_empty() {
            return Vec::new();
        }
        let mut found = Vec::new();
        if self.operand_kind == kind {
            found.extend(self.operands.iter().cloned());
        }
        let given = self.given.iter();
        let valued = given.filter(|g| g.kind == kind && !g.value.is_empty());
        found.extend(valued.map(|g| Valued {
            ordinal: g.ordinal,
            value: g.value.clone(),
        }));
        found.sort_by_key(|v| v.ordinal);
        found
    }

    fn fault(&mut self, ordinal: usize, text: impl Into<String>, problem: Problem) {
        self.faults.push(Fault {
            ordinal,
            text: text.into(),
            problem,
        });
    }
}

/// Splits a command's arguments into options and operands, reporting every
/// fault and not only the first. Nothing where the command is not declared.
#[must_use]
pub fn decompose(simple: &Simple, table: &BTreeMap<String, Declaration>) -> Option<Options> {
    let declared = table.get(simple.name())?;
    let mut out = Options {
        operand_kind: declared.operands.clone(),
        ..Options::default()
    };
    let mut ended = false;
    let mut ordinal = 1;
    while let Some(word) = simple.words.get(ordinal) {
        match word.value.as_deref() {
            None => out.fault(ordinal, &word.text, Problem::Undetermined),
            Some("--") if !ended => ended = true,
            Some(value) if !ended && value.starts_with('-') && value != "-" => {
                let next = simple.words.get(ordinal + 1);
                if out.take(declared, ordinal, value, next) {
                    ordinal += 1;
                }
            }
            Some(value) => out.operands.push(Valued {
                ordinal,
                value: value.to_owned(),
            }),
        }
        ordinal += 1;
    }
    Some(out)
}

impl Options {
    /// Records one option word, and says whether it took the next word too.
    fn take(&mut self, all: &Declaration, at: usize, value: &str, next: Option<&Word>) -> bool {
        match value.strip_prefix("--") {
            Some(long) => self.take_long(all, at, long, next),
            None => self.take_short(all, at, &value[1..], next),
        }
    }

    fn take_long(&mut self, all: &Declaration, at: usize, text: &str, next: Option<&Word>) -> bool {
        let (written, inline) = match text.split_once('=') {
            Some((written, inline)) => (written, Some(inline)),
            None => (text, None),
        };
        let option = match resolve_long(&all.long, written) {
            Ok(option) => option,
            Err(problem) => {
                self.fault(at, format!("--{text}"), problem);
                return false;
            }
        };
        let mut given = Given {
            ordinal: at,
            spelling: format!("--{written}"),
            means: option.means.clone(),
            value: inline.unwrap_or_default().to_owned(),
            kind: option.kind.clone(),
        };
        let wants = option.takes_value && inline.is_none();
        if wants {
            let Some(value) = self.value(at, &format!("--{text}"), next) else {
                return false;
            };
            given.value = value;
        }
        self.given.push(given);
        wants
    }

    /// Walks a bundle. There is no `-f` word in `rm -rf`.
    fn take_short(
        &mut self,
        all: &Declaration,
        at: usize,
        bundle: &str,
        next: Option<&Word>,
    ) -> bool {
        for (place, letter) in bundle.char_indices() {
            let spelling = format!("-{letter}");
            let Some(option) = all.short.get(&spelling[1..]) else {
                self.fault(at, spelling, Problem::Undeclared(None));
                continue;
            };
            let rest = &bundle[place + letter.len_utf8()..];
            let mut given = Given {
                ordinal: at,
                spelling,
                means: option.means.clone(),
                value: String::new(),
                kind: option.kind.clone(),
            };
            if !option.takes_value {
                self.given.push(given);
                continue;
            }
            if !rest.is_empty() {
                rest.clone_into(&mut given.value);
                self.given.push(given);
                return false;
            }
            let Some(value) = self.value(at, &given.spelling, next) else {
                return false;
            };
            given.value = value;
            self.given.push(given);
            return true;
        }
        false
    }

    /// The word after an option that requires one.
    fn value(&mut self, at: usize, spelling: &str, next: Option<&Word>) -> Option<String> {
        let Some(next) = next else {
            self.fault(at, spelling, Problem::MissingValue);
            return None;
        };
        if next.value.is_none() {
            self.fault(at + 1, &next.text, Problem::Undetermined);
        }
        next.value.clone()
    }
}

/// The declared option a long form names. An exact name wins, and otherwise
/// any abbreviation that matches one option alone, as getopt reads it.
fn resolve_long<'a>(
    declared: &'a BTreeMap<String, Opt>,
    written: &str,
) -> Result<&'a Opt, Problem> {
    if let Some(option) = declared.get(written) {
        return Ok(option);
    }
    let matched: Vec<_> = declared
        .iter()
        .filter(|(name, _)| name.starts_with(written))
        .collect();
    match matched.as_slice() {
        [] => Err(Problem::Undeclared(Some(written.to_owned()))),
        [(_, option)] => Ok(option),
        many => {
            let names = many.iter().map(|(name, _)| (*name).clone()).collect();
            Err(Problem::Ambiguous(written.to_owned(), names))
        }
    }
}
