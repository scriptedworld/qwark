//! Rule files, and the verdict they come to on a command.

mod compare;
mod evaluate;
mod load;
mod policy;
mod shape;
mod subject;
mod validate;

pub use compare::{Comparison, Form, MatchError, Reading};
pub use evaluate::{Context, Finding, Outcome, TagChange};
pub use load::{LoadError, Problem, Set};
pub use policy::{ShellError, ShellPolicy};
pub use validate::{Clause, Group, Rule, Selector};

use std::fmt;

/// What a rule does when its clauses hold.
///
/// Where several rules apply the highest precedence wins: block over allow
/// over ask over deny. A block is a refusal nothing lifts; a deny is one that
/// any matching allow or ask lifts. The order rules are read in never matters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Action {
    /// Refuses, whatever else matched.
    Block,
    /// Permits, lifting every ask and deny.
    Allow,
    /// Hands the command to a person, lifting every deny.
    Ask,
    /// Refuses, unless something narrower permits.
    Deny,
    /// Attaches a name for later rules, and decides nothing.
    Tag,
    /// Clears one, and decides nothing.
    Untag,
}

impl Action {
    /// Every action, in the order a report lists them.
    pub const ALL: [Self; 6] = [
        Self::Block,
        Self::Allow,
        Self::Ask,
        Self::Deny,
        Self::Tag,
        Self::Untag,
    ];

    /// The action a rule file names, where there is one.
    #[must_use]
    pub fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|a| a.name() == name)
    }

    /// The name as a rule file spells it.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Block => "block",
            Self::Allow => "allow",
            Self::Ask => "ask",
            Self::Deny => "deny",
            Self::Tag => "tag",
            Self::Untag => "untag",
        }
    }

    /// Where it stands among the deciding actions, 0 for one that decides
    /// nothing.
    #[must_use]
    pub const fn precedence(self) -> u8 {
        match self {
            Self::Block => 4,
            Self::Allow => 3,
            Self::Ask => 2,
            Self::Deny => 1,
            Self::Tag | Self::Untag => 0,
        }
    }

    /// Whether it produces a verdict.
    #[must_use]
    pub const fn decides(self) -> bool {
        self.precedence() > 0
    }

    /// Whether a verdict of it stops the command.
    #[must_use]
    pub const fn refuses(self) -> bool {
        matches!(self, Self::Block | Self::Deny)
    }

    /// Whether it makes more commands run when it applies, so that a clause
    /// written too broadly permits too much.
    #[must_use]
    pub const fn widens(self) -> bool {
        matches!(self, Self::Allow | Self::Untag)
    }
}

impl fmt::Display for Action {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(self.name())
    }
}
