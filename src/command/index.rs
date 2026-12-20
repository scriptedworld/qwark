//! Which words of a command a clause is about.

use std::collections::BTreeSet;
use std::fmt;

use crate::text::quote;

/// The range separator, spelled so because an endpoint may be negative and
/// `-3--1` cannot be read at a glance.
const RANGE: &str = "..";

/// What an open start stands for. Arguments start at 1: ordinal 0 is the
/// command, and it is reached only by naming it.
const FIRST: i64 = 1;

/// What an open end stands for: the last word, whatever the count.
const LAST: i64 = -1;

/// Why an index could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IndexError {
    /// A term with nothing in it.
    Empty,
    /// A term that is not a whole number.
    Ordinal(String),
    /// A range with more than two ends.
    Range(String),
    /// `..`, which means what stating no index means.
    Unbounded(String),
}

impl fmt::Display for IndexError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => write!(f, "index selects nothing"),
            Self::Ordinal(text) => {
                write!(f, "{}: ordinal is not a whole number", quote(text))
            }
            Self::Range(text) => {
                write!(f, "{}: range wants exactly two endpoints", quote(text))
            }
            Self::Unbounded(text) => write!(
                f,
                "{}: a range with neither end is the same as no index; remove the index",
                quote(text)
            ),
        }
    }
}

impl std::error::Error for IndexError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Term {
    One(i64),
    Range(i64, i64),
}

/// A comma-separated list of ordinals and `..` ranges, such as `1,3..5,-1`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Index {
    terms: Vec<Term>,
}

impl Index {
    /// Reads an index.
    ///
    /// # Errors
    ///
    /// When any term of it cannot be read.
    pub fn parse(spec: &str) -> Result<Self, IndexError> {
        let terms = spec.split(',').map(|field| term(field.trim()));
        Ok(Self {
            terms: terms.collect::<Result<_, _>>()?,
        })
    }

    /// The ordinals it names in a command whose highest is `last`, ascending
    /// and once each. One outside the command names nothing, and so does a
    /// range that resolves backwards.
    #[must_use]
    pub fn select(&self, last: usize) -> Vec<usize> {
        let mut chosen = BTreeSet::new();
        for term in &self.terms {
            match *term {
                Term::One(at) => chosen.extend(resolve(at, last)),
                Term::Range(from, to) => {
                    let ends = resolve(from, last).zip(resolve(to, last));
                    chosen.extend(ends.into_iter().flat_map(|(from, to)| from..=to));
                }
            }
        }
        chosen.into_iter().collect()
    }
}

fn term(field: &str) -> Result<Term, IndexError> {
    if field.is_empty() {
        return Err(IndexError::Empty);
    }
    let Some((from, to)) = field.split_once(RANGE) else {
        return ordinal(field).map(Term::One);
    };
    if to.contains(RANGE) {
        return Err(IndexError::Range(field.to_owned()));
    }
    let (from, to) = (from.trim(), to.trim());
    if from.is_empty() && to.is_empty() {
        return Err(IndexError::Unbounded(field.to_owned()));
    }
    Ok(Term::Range(end(from, FIRST)?, end(to, LAST)?))
}

fn end(text: &str, when_open: i64) -> Result<i64, IndexError> {
    if text.is_empty() {
        return Ok(when_open);
    }
    ordinal(text)
}

fn ordinal(text: &str) -> Result<i64, IndexError> {
    text.parse()
        .map_err(|_| IndexError::Ordinal(text.to_owned()))
}

fn resolve(ordinal: i64, last: usize) -> Option<usize> {
    let last = i64::try_from(last).ok()?;
    let at = if ordinal < 0 {
        last.checked_add(1)?.checked_add(ordinal)?
    } else {
        ordinal
    };
    usize::try_from(at)
        .ok()
        .filter(|_| (0..=last).contains(&at))
}
