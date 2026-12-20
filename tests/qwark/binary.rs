//! The built program, started as Claude Code would start it.
//!
//! Every start here names its own state directory. The log of the gate in
//! service is under the real one and no test writes to it.

use std::path::{Path, PathBuf};

use crate::common::{directory, text};
use serde_json::{Value, json};
use zoidberg::proc::{Output, Program};

/// Runs qwark with `input` on standard input and these variables changed.
fn qwark(args: &[&str], input: &[u8], changed: &[(&str, &str)]) -> Output {
    let is_changed = |name: &str| changed.iter().any(|(n, _)| *n == name);
    let kept = std::env::vars().filter(|(name, _)| !is_changed(name));
    let changed = changed
        .iter()
        .map(|(n, v)| ((*n).to_owned(), (*v).to_owned()));
    let program = Program::new(env!("CARGO_BIN_EXE_qwark"))
        .args(args)
        .input(input)
        .environment(kept.chain(changed));
    program.capture().expect("qwark starts")
}

fn said(bytes: &[u8]) -> String {
    String::from_utf8(bytes.to_vec()).expect("UTF-8")
}

fn payload(command: &str) -> Vec<u8> {
    let call = json!({
        "session_id": "s-1",
        "cwd": "/srv/project",
        "tool_name": "Bash",
        "tool_input": {"command": command},
    });
    call.to_string().into_bytes()
}

fn rule_file(body: &str) -> String {
    text(&directory(&[("00.toml", body)]))
}

/// Runs the hook against one rule file, its log in `state`.
fn hook(body: &str, command: &str, state: &Path) -> Output {
    let (rules, state) = (rule_file(body), text(state));
    qwark(
        &["hook", &rules],
        &payload(command),
        &[("XDG_STATE_HOME", &state)],
    )
}

fn decision(output: &Output) -> (String, String) {
    let reply: Value = serde_json::from_slice(&output.stdout).expect("a reply");
    let reply = &reply["hookSpecificOutput"];
    let field = |name: &str| reply[name].as_str().expect("text").to_owned();
    (
        field("permissionDecision"),
        field("permissionDecisionReason"),
    )
}

fn log(state: &Path) -> (PathBuf, Vec<Value>) {
    let path = state.join("qwark/decisions.jsonl");
    let body = std::fs::read_to_string(&path).expect("a log");
    let entries = body.lines().map(|l| serde_json::from_str(l).expect("JSON"));
    (path, entries.collect())
}

const TWO: &str = r#"
[declarations]
default = "allow"
required = false
accounted = false

[[rule]]
id = "stop-rm"
action = "block"
reason = "r"
  [[rule.clause]]
  index = "0"
  value = "rm"

[[rule]]
id = "stop-mv"
action = "deny"
reason = "r"
  [[rule.clause]]
  index = "0"
  value = "mv"
"#;

// COVERS FR-4.8, FR-4.9b, FR-4.9c | positive
#[test]
fn every_decision_is_written_down_and_added_to_the_last() {
    use std::os::unix::fs::PermissionsExt;

    let state = directory(&[]);
    for (command, want) in [("rm x < y", "deny"), ("mv x y", "deny"), ("ls", "allow")] {
        let output = hook(TWO, command, &state);
        assert_eq!((output.status, said(&output.stderr)), (0, String::new()));
        assert_eq!(decision(&output).0, want, "{command}");
    }
    let (path, entries) = log(&state);
    let actions: Vec<_> = entries.iter().map(|e| e["action"].as_str()).collect();
    assert_eq!(actions, [Some("block"), Some("deny"), Some("allow")]);
    let first = &entries[0];
    assert_eq!(first["command"], "rm x < y");
    assert_eq!(first["rules"], json!(["stop-rm"]));
    assert_eq!(
        (&first["tool"], &first["cwd"]),
        (&json!("Bash"), &json!("/srv/project"))
    );
    assert_eq!(first["session"], "s-1");
    assert_eq!(first["rule_set"].as_str().map(str::len), Some(16));
    assert!(first.get("agent").is_none());
    let mode = std::fs::metadata(path).expect("a log").permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
}

// COVERS FR-4.8 | negative
#[test]
fn a_log_that_cannot_be_opened_changes_no_verdict() {
    let dir = directory(&[("not-a-directory", "x")]);
    let output = hook(TWO, "rm x", &dir.join("not-a-directory"));
    assert_eq!(output.status, 0);
    assert_eq!(decision(&output).0, "deny");
    assert!(said(&output.stderr).contains("could not open its log"));
}

// COVERS FR-4.8 | negative
#[test]
fn a_log_that_cannot_be_written_changes_no_verdict() {
    let state = directory(&[("qwark/x", "")]);
    let full = state.join("qwark/decisions.jsonl");
    std::os::unix::fs::symlink("/dev/full", full).expect("a link");
    let output = hook(TWO, "ls", &state);
    assert_eq!((output.status, decision(&output).0.as_str()), (0, "allow"));
    assert!(said(&output.stderr).contains("could not record its decision"));
}

// COVERS FR-4.8 | edge
#[test]
fn the_log_is_under_the_home_directory_where_nothing_else_is_said() {
    let home = directory(&[]);
    let rules = rule_file(TWO);
    let changed = [("XDG_STATE_HOME", ""), ("HOME", &*text(&home))];
    let output = qwark(&["hook", &rules], &payload("ls"), &changed);
    assert_eq!(output.status, 0);
    assert_eq!(log(&home.join(".local/state")).1.len(), 1);
}

// COVERS FR-4.5, FR-4.6 | negative
#[test]
fn a_rule_set_that_will_not_load_refuses_everything_and_says_where() {
    let state = directory(&[]);
    let output = hook("[[rule]]\nid = \"unclosed\n", "git status", &state);
    assert_eq!(output.status, 0);
    let (decision, reason) = decision(&output);
    assert_eq!(decision, "deny");
    assert!(
        reason.contains("00.toml") && reason.contains("line 2"),
        "{reason}"
    );
    assert!(reason.contains("Edit tool"), "{reason}");
}

// COVERS FR-10.3a | negative
#[test]
fn what_cannot_be_decided_exits_two() {
    let rules = rule_file(TWO);
    let state = text(&directory(&[]));
    let changed = [("XDG_STATE_HOME", state.as_str())];
    let cut = qwark(&["hook", &rules], b"{\"tool_name\"", &changed);
    assert_eq!((cut.status, cut.stdout.len()), (2, 0));
    assert!(said(&cut.stderr).contains("fault in the gate"));
    let bare = qwark(&["hook"], &payload("ls"), &changed);
    assert_eq!((bare.status, bare.stdout.len()), (2, 0));
    assert!(said(&bare.stderr).contains("rules path"));
}

// COVERS FR-10.3b | regression
#[test]
fn an_input_made_to_exhaust_it_is_still_answered() {
    let state = directory(&[]);
    for command in [
        "(".repeat(50_000),
        "$(".repeat(50_000),
        format!("ls {}", "a ".repeat(100_000)),
        "\"$(".repeat(50_000),
        "cat <<E\n".repeat(5_000),
    ] {
        let output = hook(TWO, &command, &state);
        assert_eq!(output.status, 0, "{}", &command[..20]);
        let want = if command.starts_with("ls") {
            "allow"
        } else {
            "deny"
        };
        assert_eq!(decision(&output).0, want, "{}", &command[..20]);
    }
}

// COVERS FR-4.29 | positive
#[test]
fn a_member_under_the_home_directory_is_resolved_to_it() {
    let home = directory(&[]);
    let body = r#"
[command.rm]
operands = "path"
[group.mine]
match = "partial"
members = ["~/held/", "a~/b"]
[[rule]]
id = "held"
action = "block"
reason = "r"
  [[rule.clause]]
  kind = "path"
  group = "mine"
"#;
    let (rules, at) = (rule_file(body), text(&home));
    let judged = |word: &str| {
        let args = ["judge", &rules, "--", "rm", word];
        said(&qwark(&args, b"", &[("HOME", &at)]).stdout)
    };
    assert!(judged(&format!("{at}/held/x")).contains("held"));
    assert!(judged("/x/a~/b").contains("held"));
    assert!(judged("/held/x").starts_with("deny"));
}

// COVERS FR-4.29 | negative
#[test]
fn a_home_directory_that_would_widen_a_member_is_refused() {
    let rules = rule_file("[group.g]\nmembers = [\"~/bin/\"]");
    for (home, want) in [
        ("", "none was found"),
        ("/", "the root"),
        ("//", "the root"),
        ("x", "not absolute"),
    ] {
        let output = qwark(&["rules", &rules], b"", &[("HOME", home)]);
        assert_eq!(output.status, 1, "{home:?}");
        let why = said(&output.stderr);
        assert!(why.contains(want) && why.contains("~/bin/"), "{why}");
    }
}

// COVERS FR-3.4, FR-3.1 | positive
#[test]
fn the_program_answers_with_the_status_it_means() {
    let help = qwark(&["help"], b"", &[]);
    assert_eq!((help.status, said(&help.stderr)), (0, String::new()));
    assert!(said(&help.stdout).contains("usage:"));
    assert_eq!(qwark(&["wibble"], b"", &[]).status, 2);
    let outline = qwark(&["ast"], b"ls", &[]);
    assert!(said(&outline.stdout).contains("CallExpr"));
}

// COVERS FR-3.4 | edge
#[test]
fn an_argument_that_is_not_utf8_is_refused_and_not_mended() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    let args = [OsStr::new("facts"), OsStr::from_bytes(b"rm \xff")];
    let program = Program::new(env!("CARGO_BIN_EXE_qwark")).args(args);
    let output = program.capture().expect("qwark starts");
    assert_eq!(output.status, 2);
    assert!(said(&output.stderr).contains("not UTF-8"));
}
