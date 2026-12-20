//! The verdict on one command.

use std::collections::HashSet;

use super::subject::Subject;
use super::{Action, Set};
use crate::command::{Options, Simple, decompose, simples};
use crate::shell::{Kind, Parsed};

/// What is known besides the command. All of it comes from the call's payload,
/// which the subject of the gate cannot set.
#[derive(Debug, Clone, Default)]
pub struct Context {
    /// The tags live now.
    pub tags: HashSet<String>,
    /// The agent type the call carried, empty for the main session.
    pub agent: String,
    /// The directory the call was made from.
    pub cwd: String,
}

/// One rule that applied, with what it said and what set it off.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    /// The rule's id, or `(engine) …` for a refusal no rule made.
    pub rule: String,
    /// What it did.
    pub action: Action,
    /// Why.
    pub reason: String,
    /// The part of the command that satisfied it.
    pub cause: String,
}

/// A tag a rule wants set or cleared.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TagChange {
    /// Its name.
    pub name: String,
    /// How many commands it lasts.
    pub ttl: i64,
    /// Whether it is set, where otherwise it is cleared.
    pub set: bool,
}

/// The verdict, what produced it, and what happens to the tags.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    /// The verdict.
    pub action: Action,
    /// Every finding of the verdict's own action.
    pub findings: Vec<Finding>,
    /// The tag changes, none where the command is refused.
    pub tags: Vec<TagChange>,
}

const NOT_ONE_COMMAND: &str = "One command at a time. This call holds more than one, \
    however they were joined: by a sequence, a pipe, a logical \
    concatenation, or a substitution carrying a command of its own.";
const UNDECLARED: &str = "This command has no declaration, so qwark cannot account \
    for what its options mean or which of its words are paths. Nothing runs \
    unless it has been described.";
const UNACCOUNTED: &str = "This word is not accounted for by the command's \
    declaration, so what the command was told to do is not fully known. A \
    declaration exists to stop a verdict resting on a reading qwark already \
    knows to be incomplete:";
const NOTHING_ALLOWED: &str = "Nothing permitted this. Being allowed means an allow \
    rule matched, and none did.";
const OBSERVING: &str = "No rule decided this, and the rule set allows what no \
    rule decides while the gate is observing.";

impl Set {
    /// Judges one command.
    ///
    /// Every rule is evaluated whatever has already matched, so a refusal says
    /// everything that was wrong. The engine's own refusals are blocks, since
    /// no rule can lift a command qwark could not account for.
    #[must_use]
    pub fn evaluate(&self, parsed: &Parsed, context: &Context) -> Outcome {
        let found = simples(parsed);
        let [simple] = found.as_slice() else {
            return more_than_one(parsed);
        };
        if !does_one_thing(parsed) {
            return more_than_one(parsed);
        }
        // The rules come before the declaration check, because most of them
        // can answer without one and the refusal should say what they found.
        let facts = parsed.facts();
        let declared = decompose(simple, &self.commands);
        let is_declared = declared.is_some();
        let options = declared.unwrap_or_default();
        let judged = self.judge(&Subject {
            facts: &facts,
            simple,
            options: &options,
            context,
            groups: &self.groups,
        });
        settle(self.accounted_for(judged, simple, &options, is_declared))
    }

    /// Applies the two declaration switches to a verdict already reached.
    fn accounted_for(
        &self,
        mut outcome: Outcome,
        simple: &Simple,
        options: &Options,
        declared: bool,
    ) -> Outcome {
        let mut refusals = Vec::new();
        if self.requires_accounting() {
            refusals.extend(options.faults.iter().map(|fault| {
                let reason = format!("{UNACCOUNTED} {}.", fault.problem);
                engine("accounted options only", &reason, &fault.text)
            }));
        }
        if !declared && self.requires_declarations() {
            refusals.push(engine("declared commands only", UNDECLARED, simple.name()));
        }
        if !refusals.is_empty() {
            outcome.action = Action::Block;
            refusals.append(&mut outcome.findings);
            outcome.findings = refusals;
        }
        outcome
    }

    fn judge(&self, subject: &Subject<'_>) -> Outcome {
        let mut outcome = Outcome {
            action: Action::Deny,
            findings: Vec::new(),
            tags: Vec::new(),
        };
        let mut highest = 0;
        for rule in &self.rules {
            let Some(cause) = subject.satisfies(rule) else {
                continue;
            };
            outcome.findings.push(Finding {
                rule: rule.id.clone(),
                action: rule.action,
                reason: rule.reason.clone(),
                cause,
            });
            if rule.action.precedence() > highest {
                (highest, outcome.action) = (rule.action.precedence(), rule.action);
            }
            if !rule.action.decides() {
                outcome.tags.push(TagChange {
                    name: rule.tag.clone(),
                    ttl: rule.ttl,
                    set: rule.action == Action::Tag,
                });
            }
        }
        if highest == 0 {
            let undecided = self.undecided();
            outcome.action = undecided.action;
            outcome.findings.push(undecided);
        }
        outcome
    }

    /// The verdict on a command no rule decided, which is the engine's.
    fn undecided(&self) -> Finding {
        let (action, rule, reason) = if self.allows_undecided() {
            (Action::Allow, "allow by default", OBSERVING)
        } else {
            (Action::Deny, "deny by default", NOTHING_ALLOWED)
        };
        Finding {
            action,
            ..engine(rule, reason, "")
        }
    }
}

/// The engine's refusal of a call doing more than one thing.
fn more_than_one(parsed: &Parsed) -> Outcome {
    Outcome {
        action: Action::Block,
        findings: vec![engine(
            "one command at a time",
            NOT_ONE_COMMAND,
            &parsed.src,
        )],
        tags: Vec::new(),
    }
}

/// Whether a call holding one program does nothing besides run it.
///
/// A statement with no program in it still counts as one, so `((x)); rm a` is
/// two. A join is more than one thing whatever stands on either side, and so is
/// a substitution, which takes what it holds from a process. Input from a file
/// and output to one are not.
fn does_one_thing(parsed: &Parsed) -> bool {
    let top = parsed.file.children.iter();
    let statements = top.filter(|n| n.kind == Kind::Stmt).count();
    let mut joined = false;
    parsed.file.walk(&mut |node, _| {
        joined |= matches!(
            node.kind,
            Kind::BinaryCmd | Kind::CmdSubst | Kind::ProcSubst
        );
    });
    statements == 1 && !joined
}

fn engine(rule: &str, reason: &str, cause: &str) -> Finding {
    Finding {
        rule: format!("(engine) {rule}"),
        action: Action::Block,
        reason: reason.to_owned(),
        cause: cause.to_owned(),
    }
}

/// Keeps the findings that reached the verdict, and no tag change on a
/// refusal: a refused command did not happen. A rule that was outranked did
/// not cause the outcome, and listing it reads as though it had.
fn settle(mut outcome: Outcome) -> Outcome {
    if outcome.action.refuses() {
        outcome.tags.clear();
    }
    let verdict = outcome.action;
    outcome.findings.retain(|f| f.action == verdict);
    outcome
}
