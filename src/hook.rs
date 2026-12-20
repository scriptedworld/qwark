//! The `PreToolUse` contract: what Claude Code sends, and what it takes back.
//!
//! Exit 0 with a decision is honoured. Exit 0 without one lets the normal
//! permission flow go on, and any other status but 2 lets the command run, so
//! every way out of here is a decision or a 2.

use std::fmt;
use std::io::{Read, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::value::RawValue;

use crate::text::json_escapes;

/// The status when a decision was reached and delivered.
pub const DECIDED: u8 = 0;

/// The status when qwark broke: the only one that refuses on its behalf.
pub const BROKEN: u8 = 2;

/// The tool this gates.
pub const BASH: &str = "Bash";

const EVENT: &str = "PreToolUse";

/// A payload that is not the contract. Reading a truncated one as empty would
/// turn a broken pipe into an approval.
#[derive(Debug)]
pub struct NotJson(String);

impl fmt::Display for NotJson {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "the tool call could not be read: {}", self.0)
    }
}

impl std::error::Error for NotJson {}

/// One proposed tool call. Every field is what was sent and none is derived.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Request {
    /// The session asking.
    pub session_id: Option<String>,
    /// Where its transcript is.
    pub transcript_path: Option<String>,
    /// The directory the call is made from.
    pub cwd: Option<String>,
    /// The prompt it answers.
    pub prompt_id: Option<String>,
    /// The session's permission mode.
    pub permission_mode: Option<String>,
    /// Which subagent is asking, absent for the main session.
    pub agent_id: Option<String>,
    /// What type of subagent it is, absent for the main session.
    pub agent_type: Option<String>,
    /// The event this is sent for.
    pub hook_event_name: Option<String>,
    /// The tool called.
    pub tool_name: Option<String>,
    /// The tool's own input, whose shape is the tool's.
    #[serde(deserialize_with = "stated")]
    pub tool_input: Option<Box<RawValue>>,
    /// The call's id.
    pub tool_use_id: Option<String>,
}

/// Takes whatever was sent, `null` included, so that an input that is null is
/// told from one that is not there.
fn stated<'de, D: Deserializer<'de>>(from: D) -> Result<Option<Box<RawValue>>, D::Error> {
    Box::<RawValue>::deserialize(from).map(Some)
}

/// The Bash tool's own input.
///
/// `description` is the caller's account of what the command does. It is read
/// because reading the payload faithfully is the contract, and no rule sees
/// it: it is the one field the subject writes freely.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct BashCall {
    /// The command.
    pub command: Option<String>,
    /// What the caller says it does.
    pub description: Option<String>,
    /// How long it may run.
    pub timeout: Option<i64>,
    /// Whether it outlives the call.
    pub run_in_background: Option<bool>,
}

impl Request {
    /// Reads one request.
    ///
    /// # Errors
    ///
    /// When the stream cannot be read or does not hold one.
    pub fn read(from: &mut dyn Read) -> Result<Self, NotJson> {
        let mut body = Vec::new();
        from.read_to_end(&mut body)
            .map_err(|why| NotJson(why.to_string()))?;
        // A list would be read as the fields in order, and an empty one as a
        // request with nothing in it.
        if !body.trim_ascii_start().starts_with(b"{") {
            return Err(NotJson("it is not an object".to_owned()));
        }
        serde_json::from_slice(&body).map_err(|why| NotJson(why.to_string()))
    }

    /// The Bash tool's input.
    ///
    /// # Errors
    ///
    /// When there is none, or it is not the Bash tool's.
    pub fn bash(&self) -> Result<BashCall, NotJson> {
        let wrong = |why: String| NotJson(format!("tool_input: {why}"));
        let input = self.tool_input.as_ref();
        let input = input.ok_or_else(|| wrong("there is none".to_owned()))?;
        if input.get() == "null" {
            return Ok(BashCall::default());
        }
        if !input.get().starts_with('{') {
            return Err(wrong("it is not an object".to_owned()));
        }
        serde_json::from_str(input.get()).map_err(|why| wrong(why.to_string()))
    }
}

/// What qwark says back. There is a fourth answer, `defer`, by which a hook
/// declines to decide; every call here gets a decision, so it is not one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Decision {
    /// The command may run.
    Allow,
    /// It may not.
    Deny,
    /// A person is to say.
    Ask,
}

impl Decision {
    /// The decision as it is written.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Allow => "allow",
            Self::Deny => "deny",
            Self::Ask => "ask",
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Reply<'a> {
    hook_specific_output: Specific<'a>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Specific<'a> {
    hook_event_name: &'a str,
    permission_decision: Decision,
    permission_decision_reason: &'a str,
}

/// Writes the reply: the event it answers, the decision and the reason. It
/// never carries `updatedInput`, which would make qwark the author of what runs.
///
/// # Errors
///
/// When it cannot be delivered.
pub fn answer(decision: Decision, reason: &str, to: &mut dyn Write) -> std::io::Result<()> {
    let encoded = serde_json::to_string(&Reply {
        hook_specific_output: Specific {
            hook_event_name: EVENT,
            permission_decision: decision,
            permission_decision_reason: reason,
        },
    })?;
    writeln!(to, "{}", json_escapes(&encoded))?;
    to.flush()
}

/// Reads a request, decides, and answers. Returns the exit status.
///
/// A panic while judging is caught and refused. It is caught in the thread that
/// panicked and in no other, so this holds only while qwark runs in one.
pub fn run(
    from: &mut dyn Read,
    out: &mut dyn Write,
    err: &mut dyn Write,
    decide: impl FnOnce(&Request) -> (Decision, String),
) -> u8 {
    let request = match Request::read(from) {
        Ok(request) => request,
        Err(why) => return broke(err, &why.to_string()),
    };
    let decided = catch_unwind(AssertUnwindSafe(|| decide(&request)));
    let (decision, reason) = match decided {
        Ok(decided) => decided,
        Err(why) => {
            let said = why
                .downcast_ref::<&str>()
                .map(|s| (*s).to_owned())
                .or_else(|| why.downcast_ref::<String>().cloned())
                .unwrap_or_default();
            return broke(err, &format!("qwark panicked while judging: {said}"));
        }
    };
    match answer(decision, &reason, out) {
        Ok(()) => DECIDED,
        // The decision was reached and not delivered. Exiting 0 would deliver
        // silence, which reads as no decision.
        Err(why) => broke(err, &format!("writing the decision: {why}")),
    }
}

fn broke(err: &mut dyn Write, cause: &str) -> u8 {
    let _ = writeln!(
        err,
        "qwark could not decide, so it refused: {cause}\n\
         This is a fault in the gate, not a judgement about the command."
    );
    BROKEN
}
