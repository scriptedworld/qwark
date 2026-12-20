//! The verdict a rule set comes to.

use std::os::unix::fs::symlink;

use crate::common::{directory, fired, judge, judge_in, rules, text};
use qwark::rules::{Action, Context, Outcome, Set};

/// rm and git described, so that clauses about options can be answered. This
/// permits nothing.
const DECLARED: &str = r#"
[command.rm]
operands = "path"
short.f = { means = "force" }
short.r = { means = "recursive" }
long.force = { means = "force" }

[command.git]
operands = "text"
short.m = { means = "message", takes_value = true, kind = "text" }
"#;

/// One rule, its clauses each given as the lines of one.
fn rule(id: &str, action: &str, clauses: &[&str]) -> String {
    let clauses = clauses.iter().map(|c| format!("[[rule.clause]]\n{c}\n"));
    let clauses: String = clauses.collect();
    format!("[[rule]]\nid = \"{id}\"\naction = \"{action}\"\nreason = \"why {id}\"\n{clauses}")
}

fn set(rules_text: &[String]) -> Set {
    rules(&format!("{DECLARED}{}", rules_text.concat()))
}

fn allow_rm() -> String {
    rule("allow-rm", "allow", &["index = \"0\"\nvalue = \"rm\""])
}

fn allow_all() -> String {
    rule("allow-all", "allow", &["index = \"0\"\npattern = \".*\""])
}

fn as_agent(set: &Set, agent: &str) -> Outcome {
    let context = Context {
        agent: agent.to_owned(),
        ..Context::default()
    };
    judge_in(set, "git status", &context)
}

fn from(set: &Set, src: &str, cwd: &str) -> Outcome {
    let context = Context {
        cwd: cwd.to_owned(),
        ..Context::default()
    };
    judge_in(set, src, &context)
}

// COVERS FR-4.35 | negative
#[test]
fn nothing_is_permitted_by_default() {
    let outcome = judge(&set(&[]), "rm x");
    assert_eq!(outcome.action, Action::Deny);
    assert_eq!(fired(&outcome), ["(engine) deny by default"]);
}

// COVERS FR-4.35 | edge
#[test]
fn a_default_of_allow_decides_only_where_no_rule_did() {
    let observing = "[declarations]\nrequired = false\naccounted = false\ndefault = \"allow\"\n";
    let set = rules(&format!(
        "{observing}{}",
        rule("ask-rm", "ask", &["index = \"0\"\nvalue = \"rm\""])
    ));
    assert_eq!(fired(&judge(&set, "ls")), ["(engine) allow by default"]);
    assert_eq!(judge(&set, "rm x").action, Action::Ask);
}

// COVERS FR-4.32, FR-4.33 | property
#[test]
fn the_highest_precedence_wins_whatever_the_order() {
    let mut layered = vec![
        rule("deny-rm", "deny", &["index = \"0\"\nvalue = \"rm\""]),
        rule("deny-keep", "deny", &["value = \"keep\""]),
        rule("ask-recursive", "ask", &["option = \"recursive\""]),
        rule("allow-keep", "allow", &["value = \"keep\""]),
        rule("block-force", "block", &["option = \"force\""]),
    ];
    for _ in 0..layered.len() {
        layered.rotate_left(1);
        let set = set(&layered);
        for (src, want) in [
            ("rm x", Action::Deny),
            ("rm -r x", Action::Ask),
            ("rm keep", Action::Allow),
            ("rm -r keep", Action::Allow),
            ("rm -f keep", Action::Block),
        ] {
            assert_eq!(judge(&set, src).action, want, "{src}");
        }
    }
}

// COVERS FR-4.34, FR-4.28 | positive
#[test]
fn a_verdict_lists_every_reason_of_its_kind_and_no_other() {
    let set = set(&[
        allow_rm(),
        rule("no-force", "block", &["option = \"force\""]),
        rule("no-recursion", "block", &["option = \"recursive\""]),
    ]);
    let outcome = judge(&set, "rm -rf x");
    assert_eq!(fired(&outcome), ["no-force", "no-recursion"]);
    assert_eq!(outcome.findings[0].reason, "why no-force");
    assert_eq!(outcome.findings[0].cause, "-f");
}

// COVERS FR-4.30 | positive
#[test]
fn clauses_combine_as_the_rule_says() {
    let clauses = ["option = \"force\"", "index = \"1\"\nvalue = \"shred\""];
    let all = rule("both", "block", &clauses);
    let any = all.replace("reason", "match = \"any\"\nreason");
    let blocks = |text: &str, src: &str| {
        judge(&set(&[allow_rm(), text.to_owned()]), src).action == Action::Block
    };
    assert!(!blocks(&all, "rm -f x") && !blocks(&all, "rm shred"));
    assert!(blocks(&any, "rm -f x") && blocks(&any, "rm shred") && !blocks(&any, "rm x"));
}

// COVERS FR-4.26 | negative
#[test]
fn more_than_one_command_is_refused_whatever_the_rules_say() {
    for src in [
        "rm a | rm b",
        "rm a && rm b",
        "rm a; rm b",
        "rm a\nrm b",
        "rm $(echo b)",
        "rm a & rm b",
    ] {
        let outcome = judge(&set(&[allow_all()]), src);
        assert_eq!(outcome.action, Action::Block, "{src}");
        assert_eq!(fired(&outcome), ["(engine) one command at a time"]);
        assert_eq!(outcome.findings[0].cause, src);
    }
}

// COVERS FR-4.26 | regression
#[test]
fn a_call_doing_more_than_one_thing_is_refused_with_one_command_in_it() {
    // Each holds a single program, and still does more than run it: a second
    // statement, a join, or a substitution. Output to a file and input from one
    // are not that.
    for src in [
        "((x=1)); rm a",
        "A=1; rm a",
        "rm a; A=1",
        "export A=1; rm a",
        "[[ -f a ]] && rm a",
        "((x)) || rm a",
        "rm a | ((x=1))",
        "rm \"$(< f)\"",
        "rm a <<E\n$(< f)\nE",
    ] {
        let outcome = judge(&set(&[allow_all()]), src);
        assert_eq!(fired(&outcome), ["(engine) one command at a time"], "{src}");
    }
    for src in [
        "rm a > f 2>&1",
        "rm a < f",
        "rm a >> f",
        "rm a <<E\nbody $HOME\nE",
        "rm a <<< b",
        "A=1 rm a",
    ] {
        assert_eq!(
            judge(&set(&[allow_all()]), src).action,
            Action::Allow,
            "{src}"
        );
    }
}

// COVERS FR-4.20 | negative
#[test]
fn a_form_with_no_command_in_it_is_refused() {
    for src in [
        "((x=1))",
        "let x=1",
        "export PATH=/tmp",
        "A=1",
        "> f",
        "",
        "time",
    ] {
        let outcome = judge(&set(&[allow_all()]), src);
        assert_eq!(outcome.action, Action::Block, "{src}");
    }
}

// COVERS FR-4.16, FR-4.16a | negative
#[test]
fn an_undeclared_command_is_refused_and_still_gets_its_other_reasons() {
    let set = set(&[
        allow_all(),
        rule("no-redirection", "block", &["nodes = [\"Redirect\"]"]),
    ]);
    let outcome = judge(&set, "wibble > f");
    let want = ["(engine) declared commands only", "no-redirection"];
    assert_eq!(fired(&outcome), want);
    assert_eq!(outcome.findings[0].cause, "wibble");
}

// COVERS FR-4.13b, FR-4.23 | negative
#[test]
fn a_declaration_permits_nothing_by_itself() {
    assert!(judge(&set(&[]), "rm x").action.refuses());
    let blocked = [
        allow_rm(),
        rule("no-rm", "block", &["index = \"0\"\nvalue = \"rm\""]),
    ];
    assert_eq!(judge(&set(&blocked), "rm x").action, Action::Block);
}

// COVERS FR-6.7, FR-6.8 | negative
#[test]
fn every_word_not_accounted_for_reaches_the_verdict() {
    let outcome = judge(&set(&[allow_rm()]), "rm -Z --nope x");
    assert_eq!(outcome.action, Action::Block);
    let causes: Vec<_> = outcome.findings.iter().map(|f| f.cause.as_str()).collect();
    assert_eq!(causes, ["-Z", "--nope"]);
    assert!(
        outcome.findings[1]
            .reason
            .ends_with("not declared for this command.")
    );
}

// COVERS FR-4.27 | negative
#[test]
fn a_clause_that_cannot_be_answered_does_not_hold() {
    // git is declared, and nothing says what forcing is to it.
    let clauses = ["index = \"0\"\nvalue = \"git\"", "option = \"force\""];
    let set = set(&[rule("forced-git", "allow", &clauses)]);
    assert!(judge(&set, "git log").action.refuses());
}

// COVERS FR-5.12 | edge
#[test]
fn a_clause_with_no_index_is_about_the_arguments() {
    let set = rules(&format!(
        "[declarations]\nrequired = false\ndefault = \"allow\"\n{}{}",
        rule("no-rm", "block", &["value = \"rm\""]),
        rule("no-first", "block", &["index = \"0\"\nvalue = \"mv\""]),
    ));
    assert_eq!(judge(&set, "rm x").action, Action::Allow);
    assert_eq!(judge(&set, "echo rm").action, Action::Block);
    assert_eq!(judge(&set, "echo mv").action, Action::Allow);
    assert_eq!(judge(&set, "mv a b").action, Action::Block);
}

// COVERS FR-7.8, FR-7.9 | regression
#[test]
fn a_clause_reads_what_the_shell_will_pass() {
    let on = |clause: &str, src: &str| {
        let set = set(&[allow_rm(), rule("no", "block", &[clause])]);
        judge(&set, src).action == Action::Block
    };
    assert!(on("partial = \".claude\"", "rm /x/.cl\\aude/y"));
    let written = "partial = \".claude\"\nreading = \"written\"";
    assert!(!on(written, "rm /x/.cl\\aude/y"));
    let undeclared = rules(&format!(
        "[declarations]\nrequired = false\naccounted = false\ndefault = \"allow\"\n{}",
        rule("no", "block", &["pattern = \".*\""])
    ));
    assert_eq!(judge(&undeclared, "rm $x").action, Action::Allow);
}

// COVERS FR-7.11 | edge
#[test]
fn an_inverted_clause_holds_where_nothing_satisfies_it() {
    let clauses = [
        "index = \"0\"\nvalue = \"git\"",
        "option = \"message\"\nabsent = true",
    ];
    let set = set(&[allow_all(), rule("say-why", "block", &clauses)]);
    assert_eq!(judge(&set, "git commit").action, Action::Block);
    assert_eq!(judge(&set, "git commit -m x").action, Action::Allow);
}

fn duties() -> Set {
    let git = "index = \"0\"\nvalue = \"git\"";
    set(&[
        rule("runner", "allow", &["agent = \"gate-runner\"", git]),
        rule("main", "allow", &["agent = \"\"", git]),
    ])
}

// COVERS FR-7.12 | positive
#[test]
fn a_clause_names_the_agent_that_asked_and_compares_it_whole() {
    let set = duties();
    let outcome = as_agent(&set, "gate-runner");
    assert_eq!(
        (outcome.action, outcome.findings[0].cause.as_str()),
        (Action::Allow, "gate-runner")
    );
    for other in ["gate-runner-2", "gate", "file-writer"] {
        assert!(as_agent(&set, other).action.refuses(), "{other}");
    }
}

// COVERS FR-7.13 | edge
#[test]
fn the_main_session_is_a_caller_and_not_every_caller() {
    let outcome = as_agent(&duties(), "");
    assert_eq!(outcome.findings[0].cause, "(main session)");
    let anyone = set(&[rule("any", "allow", &["index = \"0\"\nvalue = \"git\""])]);
    assert_eq!(as_agent(&anyone, "whoever").action, Action::Allow);
}

// COVERS FR-7.14, FR-7.14a, FR-7.14b | property
#[test]
fn a_directory_clause_holds_inside_its_tree_alone() {
    let clauses = ["cwd = \"/srv/project\"", "index = \"0\"\nvalue = \"git\""];
    let set = set(&[rule("here", "allow", &clauses)]);
    for (cwd, want) in [
        ("/srv/project", true),
        ("/srv/project/deep/down", true),
        ("/srv/project-old", false),
        ("/srv", false),
        ("", false),
        ("project", false),
    ] {
        let allowed = from(&set, "git status", cwd).action == Action::Allow;
        assert_eq!(allowed, want, "{cwd}");
    }
}

// COVERS FR-7.15 | property
#[test]
fn a_path_is_tested_as_written_and_as_it_lands() {
    let dir = directory(&[("real/file", ""), ("work/x", "")]);
    symlink(dir.join("real"), dir.join("link")).expect("a link");
    let (real, link) = (text(&dir.join("real/")), text(&dir.join("link/")));
    for member in [&real, &link] {
        let guard = format!("[group.held]\nmatch = \"partial\"\nmembers = [\"{member}\"]\n");
        let clause = "kind = \"path\"\ngroup = \"held\"";
        let set = set(&[guard, allow_rm(), rule("held", "block", &[clause])]);
        let cwd = text(&dir.join("work"));
        for word in [
            format!("{real}file"),
            format!("{link}file"),
            "../link/new".into(),
        ] {
            let outcome = from(&set, &format!("rm {word}"), &cwd);
            assert_eq!(outcome.action, Action::Block, "{member} against {word}");
        }
        assert_eq!(from(&set, "rm x", &cwd).action, Action::Allow);
        assert_eq!(judge(&set, "rm ../link/new").action, Action::Allow);
    }
}

// COVERS FR-6.10 | positive
#[test]
fn a_clause_about_a_kind_reads_the_words_declared_to_be_one() {
    let clause = "kind = \"path\"\npartial = \"/etc\"";
    let set = set(&[allow_all(), rule("no-etc", "block", &[clause])]);
    assert_eq!(judge(&set, "rm /etc/x").action, Action::Block);
    assert_eq!(judge(&set, "git -m /etc/x").action, Action::Allow);
    let bare = rule("any-path", "block", &["kind = \"path\""]);
    let bare = crate::common::rules(&format!("{DECLARED}{}{bare}", allow_all()));
    assert_eq!(judge(&bare, "rm x").findings[0].cause, "x");
}

// COVERS FR-6.2 | positive
#[test]
fn a_clause_can_test_the_value_an_option_was_given() {
    let clause = "option = \"message\"\npartial = \"wip\"";
    let set = set(&[allow_all(), rule("no-wip", "block", &[clause])]);
    let outcome = judge(&set, "git -m 'a wip'");
    assert_eq!(outcome.findings[0].cause, "-m a wip");
    assert_eq!(judge(&set, "git -m done").action, Action::Allow);
}

// COVERS FR-2.8, FR-2.9 | positive
#[test]
fn a_rule_reaches_a_command_by_its_shape() {
    for (clause, src, cause) in [
        ("nodes = [\"TimeClause\"]", "time rm x", "time rm x"),
        ("nodes = [\"Block\"]", "{ rm x; }", "{ rm x; }"),
        ("nodes = [\"CoprocClause\"]", "coproc rm x", "coproc rm x"),
        ("flags = [\"Background\"]", "rm x &", "rm x &"),
        ("flags = [\"Coprocess\", \"Negated\"]", "! rm x", "! rm x"),
        ("ops = [\">>\", \"<<<\"]", "rm x <<< y", "<<< y"),
        ("fact = \"glob\"", "rm *", "*"),
    ] {
        let set = set(&[allow_rm(), rule("shape", "block", &[clause])]);
        let outcome = judge(&set, src);
        assert_eq!(fired(&outcome), ["shape"], "{src}");
        assert_eq!(outcome.findings[0].cause, cause);
        assert_eq!(judge(&set, "rm x").action, Action::Allow);
    }
}

// COVERS FR-4.24, FR-8.1, FR-8.5 | negative
#[test]
fn a_tag_decides_nothing_and_a_refused_command_changes_none() {
    let tagging = rule("note", "tag", &["index = \"0\"\nvalue = \"rm\""])
        .replace("reason", "tag = \"did\"\nttl = 6\nreason");
    let clearing =
        rule("clear", "untag", &["value = \"done\""]).replace("reason", "tag = \"did\"\nreason");
    let block = rule("no-force", "block", &["option = \"force\""]);
    let alone = judge(&set(std::slice::from_ref(&tagging)), "rm x");
    assert!(alone.action.refuses() && alone.tags.is_empty());
    let set = set(&[tagging, clearing, block, allow_rm()]);
    assert!(judge(&set, "rm -f x").tags.is_empty());
    let tags = judge(&set, "rm done").tags;
    let found: Vec<_> = tags
        .iter()
        .map(|t| (t.name.as_str(), t.ttl, t.set))
        .collect();
    assert_eq!(found, [("did", 6, true), ("did", 0, false)]);
}

// COVERS FR-8.3 | positive
#[test]
fn a_clause_can_test_a_tag() {
    let set = set(&[allow_rm(), rule("after", "block", &["tag = \"rebased\""])]);
    let context = Context {
        tags: ["rebased".to_owned()].into(),
        ..Context::default()
    };
    assert_eq!(
        judge_in(&set, "rm x", &context).findings[0].cause,
        "rebased"
    );
    assert_eq!(judge(&set, "rm x").action, Action::Allow);
}
