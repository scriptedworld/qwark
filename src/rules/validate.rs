//! A rule as it is evaluated, made from a rule as it was written.
//!
//! A clause that can never hold reads exactly like one that is working, so
//! everything that would make one is refused here and not met at a command.

use std::collections::BTreeMap;
use std::path::Path;

use super::Action;
use super::compare::{Comparison, Reading};
use super::load::{LoadError, Problem, resolve_links};
use super::shape::{RawClause, RawGroup, RawRule};
use crate::command::Index;
use crate::shell::{known_flag, known_node};
use crate::text::quote;

/// A named set of values, all compared one way.
#[derive(Debug, Clone)]
pub struct Group {
    /// The members as written, home directories aside.
    pub members: Vec<String>,
    /// Whether a member matches anywhere in a value, as paths have to.
    pub partial: bool,
    resolved: Vec<String>,
}

impl Group {
    pub(super) fn checked(name: &str, raw: RawGroup) -> Result<Self, LoadError> {
        if raw.members.is_empty() {
            return Err(LoadError::new(Problem::EmptyGroup, name));
        }
        if !matches!(raw.compares.as_str(), "" | "value" | "partial") {
            let detail = format!("group {name}: {}", quote(&raw.compares));
            return Err(LoadError::new(Problem::GroupMatch, detail));
        }
        Ok(Self {
            resolved: resolve_links(&raw.members),
            members: raw.members,
            partial: raw.compares == "partial",
        })
    }

    /// Whether a value satisfies any member, as written or as resolved.
    #[must_use]
    pub fn has(&self, value: &str) -> bool {
        let mut members = self.members.iter().chain(&self.resolved);
        if self.partial {
            return members.any(|m| !m.is_empty() && value.contains(m.as_str()));
        }
        members.any(|m| m == value)
    }
}

/// A decision and the clauses that say whether it applies.
#[derive(Debug, Clone)]
pub struct Rule {
    /// Its name, unique across the set.
    pub id: String,
    /// What it does.
    pub action: Action,
    /// Why, for whoever reads the verdict.
    pub reason: String,
    /// Whether one clause is enough, where otherwise all are needed.
    pub any: bool,
    /// The tag it sets or clears.
    pub tag: String,
    /// How many commands that tag lasts.
    pub ttl: i64,
    /// What has to hold.
    pub clauses: Vec<Clause>,
}

/// What part of a command, or of the call, a clause looks at.
#[derive(Debug, Clone)]
pub enum Selector {
    /// A node of any of these types.
    Nodes(Vec<String>),
    /// A statement with any of these flags.
    Flags(Vec<String>),
    /// Any of these operators.
    Ops(Vec<String>),
    /// A named fact.
    Fact(String),
    /// A tag that is live.
    Tag(String),
    /// The agent the call came from, empty for the main session.
    Agent(String),
    /// A directory the call was made from or from within.
    Cwd(String),
    /// An option with this declared meaning.
    Option(String),
    /// Every word declared to denote this.
    Kind(String),
    /// The words at these ordinals, or every argument.
    Words(Option<Index>),
}

/// One condition.
#[derive(Debug, Clone)]
pub struct Clause {
    /// What it looks at.
    pub selector: Selector,
    /// What it compares that against, where it compares it at all.
    pub test: Option<Test>,
    /// Which reading of a word it compares.
    pub reading: Reading,
    /// Whether it holds when what it names is not there.
    pub absent: bool,
}

/// What a clause compares against.
#[derive(Debug, Clone)]
pub enum Test {
    /// The members of a group.
    Group(String),
    /// The clause's own value, partial or pattern.
    Inline(Comparison),
}

impl Rule {
    pub(super) fn checked(
        raw: RawRule,
        groups: &BTreeMap<String, Group>,
    ) -> Result<Self, LoadError> {
        let id = raw.id;
        let wrong = |problem, detail: &str| Err(LoadError::new(problem, detail));
        let stated = |text: &str| format!("rule {id}: {text}");

        let Some(action) = Action::named(&raw.action) else {
            return wrong(Problem::UnknownAction, &stated(&quote(&raw.action)));
        };
        if !action.decides() && raw.tag.is_empty() {
            return wrong(Problem::TagMissing, &format!("rule {id}"));
        }
        if raw.clause.is_empty() {
            return wrong(Problem::NoClauses, &format!("rule {id}"));
        }
        if !matches!(raw.combines.as_str(), "" | "all" | "any") {
            return wrong(Problem::UnknownMatch, &stated(&quote(&raw.combines)));
        }
        let any = raw.combines == "any";
        if any && action.widens() {
            return wrong(Problem::AnyWidens, &stated(action.name()));
        }
        let clauses = raw.clause.into_iter().enumerate();
        let clauses = clauses.map(|(at, clause)| Clause::checked(&id, at, clause, groups));
        Ok(Self {
            clauses: clauses.collect::<Result<_, _>>()?,
            id,
            action,
            reason: raw.reason,
            any,
            tag: raw.tag,
            ttl: raw.ttl,
        })
    }
}

impl Clause {
    fn checked(
        id: &str,
        at: usize,
        raw: RawClause,
        groups: &BTreeMap<String, Group>,
    ) -> Result<Self, LoadError> {
        let place = format!("rule {id}, clause {at}");
        let within = |why: String| LoadError::new(Problem::Clause, format!("{place}: {why}"));

        let compares = raw.value.is_some() || raw.partial.is_some() || raw.pattern.is_some();
        if !(selects(&raw) || compares || !raw.group.is_empty()) {
            return Err(LoadError::new(Problem::ClauseEmpty, place));
        }
        if !raw.group.is_empty() && !groups.contains_key(&raw.group) {
            let detail = format!("rule {id} names {}", quote(&raw.group));
            return Err(LoadError::new(Problem::UnknownGroup, detail));
        }
        let test = if !raw.group.is_empty() {
            Some(Test::Group(raw.group.clone()))
        } else if compares {
            let (value, partial) = (raw.value.as_deref(), raw.partial.as_deref());
            let stated = Comparison::stated(value, partial, raw.pattern.as_deref());
            Some(Test::Inline(stated.map_err(|why| within(why.to_string()))?))
        } else {
            None
        };
        let reading = Reading::named(&raw.reading);
        let reading =
            reading.ok_or_else(|| within(format!("{}: not a reading", quote(&raw.reading))))?;
        let index = match raw.index.as_str() {
            "" => None,
            spec => Some(
                Index::parse(spec)
                    .map_err(|why| within(format!("index {}: {why}", quote(spec))))?,
            ),
        };
        check_names(&raw, &place)?;
        Ok(Self {
            absent: raw.absent,
            selector: selector(raw, index),
            test,
            reading,
        })
    }
}

/// Whether a clause names part of the command to look at, as opposed to saying
/// what to look for.
fn selects(raw: &RawClause) -> bool {
    let lists = [&raw.nodes, &raw.flags, &raw.ops];
    let names = [
        &raw.fact,
        &raw.index,
        &raw.option,
        &raw.kind,
        &raw.tag,
        &raw.cwd,
    ];
    raw.agent.is_some()
        || lists.iter().any(|list| !list.is_empty())
        || names.iter().any(|name| !name.is_empty())
}

fn check_names(raw: &RawClause, place: &str) -> Result<(), LoadError> {
    let wrong = |problem, name: &str| {
        let detail = format!("{place}: {}", quote(name));
        Err(LoadError::new(problem, detail))
    };
    if !raw.cwd.is_empty() && !Path::new(&raw.cwd).is_absolute() {
        return wrong(Problem::RelativeCwd, &raw.cwd);
    }
    if let Some(name) = raw.nodes.iter().find(|name| !known_node(name)) {
        return wrong(Problem::UnknownNode, name);
    }
    if let Some(name) = raw.flags.iter().find(|name| !known_flag(name)) {
        return wrong(Problem::UnknownFlag, name);
    }
    Ok(())
}

/// The one thing a clause looks at. A clause names at most one, and where a
/// file names several the first in this order is the one that counts.
fn selector(raw: RawClause, index: Option<Index>) -> Selector {
    if !raw.nodes.is_empty() {
        return Selector::Nodes(raw.nodes);
    }
    if !raw.flags.is_empty() {
        return Selector::Flags(raw.flags);
    }
    if !raw.ops.is_empty() {
        return Selector::Ops(raw.ops);
    }
    if !raw.fact.is_empty() {
        return Selector::Fact(raw.fact);
    }
    if !raw.tag.is_empty() {
        return Selector::Tag(raw.tag);
    }
    if let Some(agent) = raw.agent {
        return Selector::Agent(agent);
    }
    if !raw.cwd.is_empty() {
        return Selector::Cwd(raw.cwd);
    }
    if !raw.option.is_empty() {
        return Selector::Option(raw.option);
    }
    if !raw.kind.is_empty() {
        return Selector::Kind(raw.kind);
    }
    Selector::Words(index)
}
