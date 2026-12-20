//! Judging a directory of cases.

use crate::common::{directory, text};
use qwark::suite::{Envelope, SuiteError, run};

const TWO_RULES: &str = r#"
[declarations]
required  = false
accounted = false
default   = "allow"

[[rule]]
id     = "no-shouting"
action = "block"
reason = "r"
  [[rule.clause]]
  value = "LOUD"

[[rule]]
id     = "no-whispering"
action = "block"
reason = "r"
  [[rule.clause]]
  value = "quiet"

[[rule]]
id     = "note"
action = "tag"
tag    = "noted"
reason = "r"
  [[rule.clause]]
  value = "note"
"#;

/// Runs a suite of one set, with the cases given by their path under it.
fn suite(cases: &[(&str, &str)]) -> Result<Envelope, SuiteError> {
    let cases: Vec<_> = cases
        .iter()
        .map(|(path, body)| (format!("only/{path}"), *body))
        .collect();
    let mut files = vec![
        ("rules.toml", TWO_RULES),
        ("only/set.txt", "# the one set\n\n../rules.toml\n"),
    ];
    files.extend(cases.iter().map(|(path, body)| (path.as_str(), *body)));
    run(&text(&directory(&files)))
}

fn messages(envelope: &Envelope, kind: &str) -> String {
    let reasons = envelope.reasons.iter().filter(|r| r.kind == kind);
    reasons.map(|r| format!("{}\n", r.message)).collect()
}

// COVERS FR-4.37, FR-4.37a, FR-4.36, FR-4.38 | positive
#[test]
fn the_shipped_cases_hold() {
    let envelope = run("rules/testdata").expect("a suite");
    assert!(envelope.success, "{:#?}", envelope.reasons);
    let counted = envelope.metadata.statistics;
    assert!(counted.rules > 0 && counted.cases > counted.rules);
    assert_eq!(counted.rules_triggered, counted.rules);
    assert_eq!(counted.rules_quieted, counted.rules);
}

// COVERS FR-4.37, FR-4.37a | negative
#[test]
fn a_rule_no_case_triggers_or_holds_quiet_is_named() {
    let envelope = suite(&[
        (
            "block/no-shouting.cmd",
            "# quiet: no-whispering\necho LOUD\n",
        ),
        ("allow/note.cmd", "echo note\n"),
    ]);
    let envelope = envelope.expect("a suite");
    assert!(!envelope.success);
    let untriggered = messages(&envelope, "rule-not-triggered");
    assert_eq!(untriggered, "no-whispering: no case triggered this rule\n");
    let unquieted = messages(&envelope, "rule-not-quieted");
    assert!(unquieted.contains("no-shouting: ") && !unquieted.contains("no-whispering"));
    let counted = envelope.metadata.statistics;
    assert_eq!((counted.rules_triggered, counted.rules_quieted), (2, 1));
}

// COVERS FR-4.37 | negative
#[test]
fn a_case_that_does_not_hold_is_named_with_how() {
    let envelope = suite(&[
        ("block/no-shouting.cmd", "echo quiet LOUD\n"),
        ("allow/default--wrong.cmd", "echo LOUD\n"),
        (
            "block/no-shouting--x.cmd",
            "# quiet: no-whispering\n# fires: no-shouting\necho quiet\n",
        ),
        ("block/engine--pipe.cmd", "echo LOUD\n"),
        ("block/default--parse.cmd", "echo )\n"),
    ]);
    let envelope = envelope.expect("a suite");
    let failed = messages(&envelope, "case-failed");
    for want in [
        "only/allow/default--wrong.cmd: block, want allow; reasons [no-shouting]",
        "no-shouting--x.cmd: no-shouting did not fire",
        "no-shouting--x.cmd: no-whispering fired and should not have",
        "engine--pipe.cmd: the engine did not refuse it",
        "default--parse.cmd: does not parse: line 1 col 6",
    ] {
        assert!(failed.contains(want), "{want}\n{failed}");
    }
    assert_eq!(envelope.metadata.statistics.cases_failed, 4);
}

// COVERS FR-4.37 | edge
#[test]
fn headers_set_what_a_case_is_judged_in() {
    let envelope = suite(&[
        (
            "block/no-shouting.cmd",
            "# tags: any\n# cwd: /elsewhere\necho LOUD\n",
        ),
        ("block/engine--two.cmd", "echo a\necho b\n"),
    ]);
    assert_eq!(messages(&envelope.expect("a suite"), "case-failed"), "");
}

// COVERS FR-4.37 | negative
#[test]
fn a_directory_that_is_not_a_suite_is_an_error() {
    let of = |files: &[(&str, &str)]| run(&text(&directory(files))).expect_err("no suite");
    assert_eq!(of(&[]), SuiteError::NoSets);
    assert_eq!(suite(&[]).expect_err("no cases"), SuiteError::NoCases);
    let misfiled = suite(&[("maybe/x.cmd", "ls\n")]).expect_err("no verdict");
    assert_eq!(misfiled, SuiteError::NoVerdict("only/maybe/x.cmd".into()));
    let tagged = suite(&[("tag/x.cmd", "ls\n")]).expect_err("no verdict");
    assert!(tagged.to_string().contains("not a verdict"));
    let stray = of(&[
        ("rules.toml", TWO_RULES),
        ("a/set.txt", "../rules.toml"),
        ("b/block/x.cmd", "ls"),
    ]);
    assert_eq!(stray, SuiteError::UnknownSet("b/block/x.cmd".into()));
    let unloadable = of(&[("a/set.txt", "../missing.toml")]);
    assert!(
        unloadable
            .to_string()
            .starts_with("set a: rule file could not be read")
    );
    for error in [SuiteError::NoSets, SuiteError::NoCases, stray] {
        assert!(!error.to_string().is_empty());
    }
}
