//! The hook contract, and the join of a request and a rule set.

use std::io::{self, Write};

use crate::common::rules;
use qwark::gate::judge;
use qwark::hook::{BROKEN, DECIDED, Decision, Request, run};
use qwark::rules::{Action, Set};
use serde_json::{Value, json};

const PAYLOAD: &str = r#"{
  "session_id": "1e422d1b",
  "transcript_path": "/home/user/.claude/projects/x/1e422d1b.jsonl",
  "cwd": "/srv/project",
  "prompt_id": "p-1",
  "permission_mode": "default",
  "agent_id": "a-7",
  "agent_type": "Explore",
  "effort": {"level": "high"},
  "hook_event_name": "PreToolUse",
  "tool_name": "Bash",
  "tool_use_id": "t-9",
  "tool_input": {"command": "rm -rf x", "description": "remove", "timeout": 120}
}"#;

const ECHO: &str = r#"
[command.echo]
operands = "text"

[[rule]]
id = "may-echo"
action = "allow"
reason = """Echo says something
  and changes nothing."""
  [[rule.clause]]
  index = "0"
  value = "echo"

[[rule]]
id = "check-first"
action = "ask"
reason = "Confirm this."
  [[rule.clause]]
  value = "maybe"

[[rule]]
id = "no-shouting"
action = "block"
reason = "Shouting is not permitted."
  [[rule.clause]]
  value = "LOUD"
"#;

fn read(body: &str) -> Request {
    Request::read(&mut body.as_bytes()).unwrap_or_else(|why| panic!("{why}"))
}

fn request(tool: &str, input: &Value) -> Request {
    read(&json!({"tool_name": tool, "tool_input": input}).to_string())
}

fn ask(set: &Set, command: &str) -> (Decision, String) {
    let judged = judge(set, &request("Bash", &json!({"command": command})));
    (judged.decision, judged.reason)
}

struct Ran {
    status: u8,
    out: String,
    err: String,
}

fn ran(body: &str, decide: impl FnOnce(&Request) -> (Decision, String)) -> Ran {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let status = run(&mut body.as_bytes(), &mut out, &mut err, decide);
    let text = |bytes| String::from_utf8(bytes).expect("UTF-8");
    Ran {
        status,
        out: text(out),
        err: text(err),
    }
}

// COVERS FR-10.1, FR-10.6 | positive
#[test]
fn a_request_is_read_as_it_is_sent() {
    let request = read(PAYLOAD);
    let said = |field: &Option<String>| field.clone().unwrap_or_default();
    for (got, want) in [
        (&request.session_id, "1e422d1b"),
        (&request.cwd, "/srv/project"),
        (&request.prompt_id, "p-1"),
        (&request.permission_mode, "default"),
        (&request.agent_id, "a-7"),
        (&request.agent_type, "Explore"),
        (&request.hook_event_name, "PreToolUse"),
        (&request.tool_name, "Bash"),
        (&request.tool_use_id, "t-9"),
    ] {
        assert_eq!(said(got), want);
    }
    assert!(said(&request.transcript_path).ends_with(".jsonl"));
    let call = request.bash().expect("a Bash call");
    assert_eq!(said(&call.command), "rm -rf x");
    assert_eq!((call.timeout, call.run_in_background), (Some(120), None));
    assert_eq!(said(&call.description), "remove");
}

// COVERS FR-10.6a | edge
#[test]
fn a_main_session_call_carries_no_agent_and_is_still_read() {
    let request = request("Bash", &json!({"command": "rm x"}));
    assert!(request.agent_id.is_none() && request.agent_type.is_none());
    assert_eq!(
        request.bash().expect("a call").command.as_deref(),
        Some("rm x")
    );
}

// COVERS FR-10.2 | negative
#[test]
fn a_payload_that_cannot_be_read_is_a_refusal() {
    for body in [
        "",
        "not json",
        "{\"tool_input\":",
        "[]",
        "[\"s\", \"t\", \"/srv\"]",
        "3",
        "{} {}",
        "{\"tool_name\": 3}",
        "{\"tool_name\": \"Bash\", \"tool_name\": \"Bash\"}",
        "{\"tool_name\": \"\\ud800\"}",
    ] {
        let read = Request::read(&mut body.as_bytes());
        assert!(read.is_err(), "{body}");
    }
    assert!(Request::read(&mut b"{\"tool_name\": \"\xff\"}".as_slice()).is_err());
}

// COVERS FR-10.2 | negative
#[test]
fn a_tool_input_that_is_not_a_bash_call_is_refused() {
    let set = rules(ECHO);
    for input in [
        json!("echo"),
        json!(["echo"]),
        json!({"command": 3}),
        json!(3),
    ] {
        let judged = judge(&set, &request("Bash", &input));
        assert_eq!(judged.decision, Decision::Deny, "{input}");
        assert_eq!(judged.rules, ["(engine) unreadable payload"], "{input}");
    }
    let absent = judge(&set, &read("{\"tool_name\": \"Bash\"}"));
    assert!(absent.reason.contains("could not read the Bash call"));
    // One that is there and says nothing is an empty command, and no command
    // is not one command.
    for input in [json!(null), json!({}), json!({"command": null})] {
        let judged = judge(&set, &request("Bash", &input));
        assert_eq!(judged.rules, ["(engine) one command at a time"], "{input}");
    }
}

// COVERS FR-4.28, FR-4.31, FR-4.34 | positive
#[test]
fn a_decision_names_its_rule_and_quotes_the_cause() {
    let set = rules(ECHO);
    let (decision, reason) = ask(&set, "echo hello");
    assert_eq!(decision, Decision::Allow);
    assert_eq!(
        reason,
        "qwark permitted this command.\n  \
         may-echo: Echo says something and changes nothing.\n    caused by: echo"
    );
    let (decision, reason) = ask(&set, "echo LOUD");
    assert_eq!(decision, Decision::Deny);
    assert!(reason.starts_with("qwark refused this command.\n  no-shouting: "));
    assert!(!reason.contains("may-echo"));
    let asking = rules(&ECHO.replace("action = \"allow\"", "action = \"deny\""));
    let (decision, reason) = ask(&asking, "echo maybe");
    assert_eq!(decision, Decision::Ask);
    assert!(reason.contains("confirmed"));
}

// COVERS FR-4.12 | negative
#[test]
fn a_command_that_will_not_parse_is_refused_with_the_parsers_message() {
    let (decision, reason) = ask(&rules(ECHO), "echo a )");
    assert_eq!(decision, Decision::Deny);
    assert!(reason.contains("could not parse") && reason.contains("line 1 col 8"));
}

// COVERS FR-4.20 | negative
#[test]
fn a_tool_this_does_not_model_is_refused() {
    let judged = judge(&rules(ECHO), &request("Write", &json!({})));
    assert_eq!(
        (judged.decision, judged.action),
        (Decision::Deny, Action::Block)
    );
    assert!(judged.reason.contains("\"Write\"") && judged.reason.contains("matcher"));
}

// COVERS FR-7.12, FR-7.14 | positive
#[test]
fn the_agent_and_the_directory_reach_the_rules() {
    let scoped = ECHO.replacen(
        "  [[rule.clause]]",
        "  [[rule.clause]]\n  agent = \"Explore\"\n  [[rule.clause]]\n  cwd = \"/srv\"\n  [[rule.clause]]",
        1,
    );
    let set = rules(&scoped);
    let body = PAYLOAD.replace("rm -rf x", "echo hi");
    assert_eq!(judge(&set, &read(&body)).decision, Decision::Allow);
    for (from, to) in [("Explore", "Other"), ("/srv/project", "/home")] {
        let other = read(&body.replace(from, to));
        assert_eq!(judge(&set, &other).decision, Decision::Deny);
    }
}

// COVERS FR-10.3, FR-10.4, FR-10.5, FR-10.7 | positive
#[test]
fn a_decision_exits_zero_and_travels_in_the_json() {
    for (decision, name) in [
        (Decision::Allow, "allow"),
        (Decision::Deny, "deny"),
        (Decision::Ask, "ask"),
    ] {
        let ran = ran(PAYLOAD, |_| (decision, "a < b && c".to_owned()));
        assert_eq!((ran.status, ran.err.as_str()), (DECIDED, ""));
        let reply: Value = serde_json::from_str(&ran.out).expect("JSON");
        assert_eq!(
            reply,
            json!({"hookSpecificOutput": {
                "hookEventName": "PreToolUse",
                "permissionDecision": name,
                "permissionDecisionReason": "a < b && c",
            }})
        );
        assert!(ran.out.contains("a \\u003c b \\u0026\\u0026 c") && ran.out.ends_with("}\n"));
    }
}

// COVERS FR-10.3a, FR-10.3b | negative
#[test]
fn an_unreadable_payload_exits_two_without_deciding() {
    let ran = ran("not json", |_| panic!("it was judged"));
    assert_eq!((ran.status, ran.out.as_str()), (BROKEN, ""));
    assert!(ran.err.contains("fault in the gate"), "{}", ran.err);
}

// COVERS FR-10.3b | negative
#[test]
fn a_panic_while_judging_exits_two() {
    let lazy = ran(PAYLOAD, |_| panic!("deep inside"));
    let built = ran(PAYLOAD, |r| panic!("deep inside {:?}", r.tool_name));
    for ran in [lazy, built] {
        assert_eq!((ran.status, ran.out.as_str()), (BROKEN, ""));
        assert!(ran.err.contains("panicked while judging: deep inside"));
    }
}

/// A standard output that has gone away.
struct Gone;

impl Write for Gone {
    fn write(&mut self, _: &[u8]) -> io::Result<usize> {
        Err(io::Error::other("stdout is gone"))
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

// COVERS FR-10.3b | negative
#[test]
fn a_decision_that_cannot_be_delivered_exits_two() {
    let mut err = Vec::new();
    let allow = |_: &Request| (Decision::Allow, String::new());
    let status = run(&mut PAYLOAD.as_bytes(), &mut Gone, &mut err, allow);
    assert_eq!(status, BROKEN);
    assert!(String::from_utf8_lossy(&err).contains("stdout is gone"));
}
