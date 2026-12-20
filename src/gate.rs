//! A rule set and a proposed call, joined into a decision.

use std::fmt::Write as _;

use crate::hook::{BASH, Decision, Request};
use crate::rules::{Action, Context, Outcome, Set};
use crate::shell::parse;
use crate::text::{flat, quote};

/// An answer with what produced it.
///
/// The hook says deny for a block and for a deny alike, and they are different
/// facts: an allow could lift the deny. So the action is kept beside it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Judgement {
    /// What the hook answers.
    pub decision: Decision,
    /// Why, for the model to read.
    pub reason: String,
    /// The verdict's own action.
    pub action: Action,
    /// The rules behind it, for the record.
    pub rules: Vec<String>,
}

/// Judges one request against one rule set.
#[must_use]
pub fn judge(set: &Set, request: &Request) -> Judgement {
    let tool = request.tool_name.as_deref().unwrap_or_default();
    if tool != BASH {
        return refusal(wrong_tool(tool), "tool not modelled");
    }
    let call = match request.bash() {
        Ok(call) => call,
        Err(why) => {
            let reason = format!("qwark could not read the Bash call it was asked about:\n  {why}");
            return refusal(reason, "unreadable payload");
        }
    };
    let parsed = match parse(call.command.as_deref().unwrap_or_default()) {
        Ok(parsed) => parsed,
        Err(why) => {
            let reason =
                format!("qwark could not parse this command, so it cannot judge it:\n  {why}");
            return refusal(reason, "unparseable");
        }
    };
    let context = Context {
        agent: request.agent_type.clone().unwrap_or_default(),
        cwd: request.cwd.clone().unwrap_or_default(),
        ..Context::default()
    };
    let outcome = set.evaluate(&parsed, &context);
    Judgement {
        decision: decision_of(outcome.action),
        reason: explain(&outcome),
        action: outcome.action,
        rules: outcome.findings.into_iter().map(|f| f.rule).collect(),
    }
}

/// A refusal made before any rule was asked. It is a block, as no rule can
/// lift it.
fn refusal(reason: String, cause: &str) -> Judgement {
    Judgement {
        decision: Decision::Deny,
        reason,
        action: Action::Block,
        rules: vec![format!("(engine) {cause}")],
    }
}

/// An action that decides nothing and still got here refuses: permitting on a
/// verdict nobody recognises is the direction that cannot be taken back.
const fn decision_of(action: Action) -> Decision {
    match action {
        Action::Allow => Decision::Allow,
        Action::Ask => Decision::Ask,
        Action::Block | Action::Deny | Action::Tag | Action::Untag => Decision::Deny,
    }
}

/// Every reason behind a verdict. Naming one problem of three would send its
/// reader round three times.
fn explain(outcome: &Outcome) -> String {
    let heading = match decision_of(outcome.action) {
        Decision::Allow => "qwark permitted this command.",
        Decision::Ask => "qwark wants this confirmed before it runs.",
        Decision::Deny => "qwark refused this command.",
    };
    let mut out = heading.to_owned();
    for finding in &outcome.findings {
        let _ = write!(out, "\n  {}: {}", finding.rule, flat(&finding.reason));
        if !finding.cause.is_empty() {
            let _ = write!(out, "\n    caused by: {}", finding.cause);
        }
    }
    out
}

/// A matcher wide enough to send Write here blocks loudly. Waving it through
/// would leave a gate that looks installed and judges nothing.
fn wrong_tool(name: &str) -> String {
    format!(
        "qwark gates Bash and was asked to judge {}, which it does not model.\n\
         Set the PreToolUse matcher to {} in settings.json; the Edit tool \
         reaches it without Bash.",
        quote(name),
        quote(BASH)
    )
}
