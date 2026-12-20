//! Whether a clause holds of one command.

use std::collections::BTreeMap;
use std::path::Path;

use super::evaluate::Context;
use super::validate::{Clause, Group, Rule, Selector, Test};
use crate::command::{Index, Options, Simple};
use crate::reach::{Radius, clean, resolve};
use crate::shell::Facts;

/// One command in every form a clause can ask about. Everything was derived
/// once, so a clause is a lookup.
pub(super) struct Subject<'a> {
    pub facts: &'a Facts,
    pub simple: &'a Simple,
    pub options: &'a Options,
    pub context: &'a Context,
    pub groups: &'a BTreeMap<String, Group>,
}

impl Subject<'_> {
    /// What set a rule off, where its clauses hold as it combines them.
    pub fn satisfies(&self, rule: &Rule) -> Option<String> {
        if rule.any {
            return rule.clauses.iter().find_map(|clause| self.holds(clause));
        }
        let mut cause = String::new();
        for clause in &rule.clauses {
            let text = self.holds(clause)?;
            if cause.is_empty() {
                cause = text;
            }
        }
        Some(cause)
    }

    /// The text that satisfied a clause. One that is inverted holds when what
    /// it names is not there, and then has nothing to quote.
    fn holds(&self, clause: &Clause) -> Option<String> {
        let found = self.evaluate(clause);
        if clause.absent {
            return found.is_none().then(String::new);
        }
        found
    }

    /// What the clause names, before any inversion. One that cannot be
    /// answered does not hold: counting it as held would let an allow rule
    /// permit what qwark does not understand.
    fn evaluate(&self, clause: &Clause) -> Option<String> {
        let first = |names: &[String], found: &dyn Fn(&str) -> Option<String>| {
            names.iter().find_map(|name| found(name))
        };
        let facts = self.facts;
        match &clause.selector {
            Selector::Nodes(names) => first(names, &|n| facts.node(n).map(str::to_owned)),
            Selector::Flags(names) => first(names, &|n| facts.flag(n).map(str::to_owned)),
            Selector::Ops(names) => first(names, &|n| facts.op(n).map(str::to_owned)),
            Selector::Fact(name) => facts.first(name).map(|f| f.text.clone()),
            Selector::Tag(name) => self.context.tags.contains(name).then(|| name.clone()),
            Selector::Agent(name) => self.agent_is(name),
            Selector::Cwd(dir) => self.called_from(dir),
            Selector::Option(means) => self.option(clause, means),
            Selector::Kind(kind) => self.kind(clause, kind),
            Selector::Words(index) => self.words(clause, index.as_ref()),
        }
    }

    /// An agent type is a name a dispatcher assigned, so it is compared whole.
    /// The empty one is the main session, which is a role and not a gap.
    fn agent_is(&self, name: &str) -> Option<String> {
        let cause = if name.is_empty() {
            "(main session)"
        } else {
            name
        };
        (self.context.agent == name).then(|| cause.to_owned())
    }

    fn called_from(&self, dir: &str) -> Option<String> {
        let cwd = &self.context.cwd;
        if cwd.is_empty() {
            return None;
        }
        let inside = Radius::new(dir).and_then(|radius| radius.contains(cwd, cwd));
        inside.is_ok_and(|inside| inside).then(|| dir.to_owned())
    }

    fn option(&self, clause: &Clause, means: &str) -> Option<String> {
        let mut given = self.options.given.iter().filter(|g| g.means == means);
        let Some(test) = &clause.test else {
            return given.next().map(|g| g.spelling.clone());
        };
        let found = given.find(|g| self.test(test, &g.value))?;
        Some(format!("{} {}", found.spelling, found.value))
    }

    /// Tests every word declared to denote `kind`. A path is tested as written
    /// and as resolved, so neither a link nor the file behind it slips past a
    /// member naming the other.
    fn kind(&self, clause: &Clause, kind: &str) -> Option<String> {
        self.options.values(kind).into_iter().find_map(|valued| {
            let word = valued.value;
            let Some(test) = &clause.test else {
                return Some(word);
            };
            if self.test(test, &word) {
                return Some(word);
            }
            let landed = (kind == "path").then(|| self.lands(&word))?;
            (landed != word && self.test(test, &landed)).then(|| format!("{word} -> {landed}"))
        })
    }

    /// Where a path word lands. A relative one with no directory to join it to
    /// is left as written.
    fn lands(&self, word: &str) -> String {
        if !Path::new(word).is_absolute() && self.context.cwd.is_empty() {
            return word.to_owned();
        }
        let full = Path::new(&self.context.cwd).join(word);
        resolve(&clean(&full)).to_string_lossy().into_owned()
    }

    /// Tests the words at the ordinals named, or every argument where none is.
    fn words(&self, clause: &Clause, index: Option<&Index>) -> Option<String> {
        let last = self.simple.last();
        let ordinals = index.map_or_else(|| (1..=last).collect(), |index| index.select(last));
        let words = ordinals.iter().filter_map(|at| self.simple.words.get(*at));
        let mut readings = words.filter_map(|word| clause.reading.of(word));
        let found = match &clause.test {
            None => readings.next(),
            Some(test) => readings.find(|text| self.test(test, text)),
        };
        found.map(str::to_owned)
    }

    fn test(&self, test: &Test, value: &str) -> bool {
        match test {
            Test::Group(name) => self.groups.get(name).is_some_and(|g| g.has(value)),
            Test::Inline(comparison) => comparison.matches(value),
        }
    }
}
