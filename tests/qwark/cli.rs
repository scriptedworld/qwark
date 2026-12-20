//! The command line, driven in this process. `hook` is not driven here past its
//! usage, since it would write to the log of whoever runs the tests.

use std::io::{self, Read};

use crate::common::{directory, text};
use qwark::cli::{Streams, run};

fn invoke(input: &mut dyn Read, args: &[&str]) -> (u8, String, String) {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let args: Vec<_> = args.iter().map(|a| (*a).to_owned()).collect();
    let mut streams = Streams {
        input,
        out: &mut out,
        err: &mut err,
    };
    let status = run(&args, &mut streams);
    let text = |bytes| String::from_utf8(bytes).expect("UTF-8");
    (status, text(out), text(err))
}

fn with(args: &[&str]) -> (u8, String, String) {
    invoke(&mut io::empty(), args)
}

// COVERS FR-3.1 | positive
#[test]
fn ast_outlines_the_tree_or_prints_it_whole() {
    let (status, out, _) = with(&["ast", "cat a | grep b"]);
    assert!(status == 0 && out.contains("BinaryCmd") && out.contains("op=|"));
    let (status, out, _) = with(&["ast", "--debug", "echo a"]);
    assert!(status == 0 && out.contains("kind: CallExpr"));
}

// COVERS FR-3.2 | positive
#[test]
fn facts_lists_what_a_command_establishes_and_nothing_for_a_plain_one() {
    let (status, out, _) = with(&["facts", "cat a > c"]);
    assert_eq!(status, 0);
    let want = "redirect                   1:7   │ > c\n\
                redirect.truncate          1:7   │ > c\n";
    assert_eq!(out, want);
    assert_eq!(
        with(&["facts", "git status"]),
        (0, String::new(), String::new())
    );
}

// COVERS FR-3.3 | positive
#[test]
fn a_command_comes_from_the_arguments_or_from_standard_input() {
    let (_, out, _) = invoke(&mut "cat a | grep b".as_bytes(), &["facts"]);
    assert!(out.contains("pipe"));
    let (_, out, _) = with(&["facts", "cat", "a", "|", "grep", "b"]);
    assert!(out.contains("pipe"));
}

struct Broken;

impl Read for Broken {
    fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
        Err(io::Error::other("it is gone"))
    }
}

// COVERS FR-3.3 | negative
#[test]
fn a_standard_input_that_cannot_be_read_is_reported() {
    let (status, out, err) = invoke(&mut Broken, &["facts"]);
    assert_eq!((status, out.as_str()), (1, ""));
    assert!(err.contains("reading command from stdin: it is gone"));
    let (status, ..) = invoke(&mut b"rm \xff".as_slice(), &["ast"]);
    assert_eq!(status, 1);
}

// COVERS FR-1.2 | negative
#[test]
fn a_command_that_will_not_parse_fails() {
    for name in ["facts", "ast"] {
        let (status, out, err) = with(&[name, "echo a )"]);
        assert_eq!((status, out.as_str()), (1, ""));
        assert!(err.starts_with("qwark: line 1 col 8"), "{err}");
    }
}

// COVERS FR-3.4 | negative
#[test]
fn what_is_not_a_command_is_an_error() {
    let (status, _, err) = with(&["wibble"]);
    assert!(status == 2 && err.contains("unknown command \"wibble\""));
    let (status, _, err) = with(&[]);
    assert!(status == 2 && err.contains("usage:"));
    for asked in ["help", "-h", "--help"] {
        let (status, out, err) = with(&[asked]);
        assert!(status == 0 && out.contains("usage:") && err.is_empty());
    }
    let (status, out, err) = with(&["hook"]);
    assert!(status == 2 && out.is_empty() && err.contains("rules path"));
}

// COVERS FR-4.4, FR-1.7 | positive
#[test]
fn rules_says_what_a_set_holds() {
    let (status, out, _) = with(&["rules", "rules"]);
    assert_eq!(status, 0);
    assert!(out.starts_with("shells:       /bin/bash, /usr/bin/bash\ngroups:       "));
    for line in [
        "declarations: ",
        "rules:        ",
        "  block       ",
        "  untag       ",
    ] {
        assert!(out.contains(line), "{line}\n{out}");
    }
    let (status, out, err) = with(&["rules", "/nonexistent/rules"]);
    assert!(status == 1 && out.is_empty() && err.contains("/nonexistent/rules"));
    assert_eq!(with(&["rules"]).0, 1);
}

// COVERS FR-4.33, FR-4.12 | negative
#[test]
fn judge_prints_the_verdict_and_every_reason() {
    let (status, out, _) = with(&["judge", "rules", "--", "rm", "-rf", "/"]);
    assert!(status == 0 && out.starts_with("block\n") && out.contains("caused by: "));
    let (status, out, _) = with(&["judge", "rules", "--", "echo", "a", ")"]);
    assert_eq!(status, 0);
    assert!(out.starts_with("deny\n  (engine) unparseable: line 1 col 8"));
}

// COVERS FR-4.15 | negative
#[test]
fn judge_needs_rules_and_a_command() {
    for args in [
        vec!["judge"],
        vec!["judge", "rules"],
        vec!["judge", "--", "ls"],
    ] {
        let (status, _, err) = with(&args);
        assert!(status == 2 && err.contains("rules path"), "{args:?}");
    }
    assert_eq!(with(&["judge", "/nonexistent", "--", "ls"]).0, 1);
}

// COVERS FR-7.12, FR-7.14 | positive
#[test]
fn judge_can_be_told_who_is_asking_and_from_where() {
    let body = r#"
[declarations]
required = false
accounted = false
[[rule]]
id = "here"
action = "allow"
reason = "r"
  [[rule.clause]]
  agent = "runner"
  [[rule.clause]]
  cwd = "/srv"
[[rule]]
id = "note"
action = "tag"
tag = "seen"
ttl = 6
reason = "r"
  [[rule.clause]]
  index = "0"
"#;
    let rules = text(&directory(&[("00.toml", body)]));
    let (_, out, _) = with(&["judge", "--agent=runner", "--cwd=/srv/x", &rules, "ls"]);
    assert!(out.starts_with("allow\n  here "), "{out}");
    assert!(
        out.ends_with("  tag seen                           set=true ttl=6\n"),
        "{out}"
    );
    let (_, out, _) = with(&["judge", &rules, "ls", "--agent=runner"]);
    assert!(out.starts_with("deny\n"), "{out}");
}

// COVERS FR-4.37 | positive
#[test]
fn cases_prints_an_envelope_whichever_way_it_went() {
    let (status, out, _) = with(&["cases", "rules/testdata"]);
    assert!(
        status == 0 && out.contains("\n  \"success\": true,"),
        "{out}"
    );
    let rules = "[[rule]]\nid = \"never\"\naction = \"block\"\nreason = \"r\"\n\
                 [[rule.clause]]\nvalue = \"<never>\"\n";
    let dir = directory(&[
        ("rules.toml", rules),
        ("s/set.txt", "../rules.toml\n"),
        ("s/allow/default.cmd", "echo hello\n"),
    ]);
    let (status, out, _) = with(&["cases", &text(&dir)]);
    assert!(status == 1 && out.contains("\"success\": false"));
    assert!(out.contains("never: no case triggered this rule"));
    let empty = text(&directory(&[]));
    let (status, out, err) = with(&["cases", &empty]);
    assert!(status == 1 && out.is_empty() && err.contains("set.txt"));
    assert_eq!(with(&["cases"]).0, 2);
}
