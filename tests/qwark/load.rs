//! Reading rule files: everything wrong with one is fatal and says where.

use crate::common::{directory, load, rules, text};
use qwark::rules::{Action, Problem, Set};

/// A rule with one clause, as text.
fn rule(id: &str, action: &str, clause: &str) -> String {
    format!(
        "[[rule]]\nid = \"{id}\"\naction = \"{action}\"\ntag = \"t\"\nreason = \"r\"\n\
         [[rule.clause]]\n{clause}\n"
    )
}

fn refused(body: &str, problem: Problem) -> String {
    let why = load(&[("00.toml", body)]).expect_err(body);
    assert_eq!(why.problem, problem, "{why}\n{body}");
    why.to_string()
}

// COVERS FR-4.4, FR-4.15 | positive
#[test]
fn a_directory_contributes_every_rule_file_in_it() {
    let (first, second) = (
        rule("a", "deny", "fact = \"pipe\""),
        rule("b", "ask", "fact = \"glob\""),
    );
    let dir = directory(&[
        ("02.toml", &second),
        ("01.toml", &first),
        ("notes.md", "not a rule file"),
        ("sub.toml/03.toml", "nonsense"),
    ]);
    let ids = |set: Set| set.rules.into_iter().map(|r| r.id).collect::<Vec<_>>();
    assert_eq!(ids(Set::load(&[text(&dir)]).expect("loads")), ["a", "b"]);
    let one = text(&dir.join("02.toml"));
    assert_eq!(ids(Set::load(&[one]).expect("loads")), ["b"]);
}

// COVERS FR-4.15, FR-4.5 | negative
#[test]
fn nothing_to_load_is_a_refusal() {
    let none = Set::load(&[]).expect_err("no paths");
    assert_eq!(
        (none.problem, none.to_string().as_str()),
        (Problem::NoRuleFiles, "no rule files given")
    );
    let empty = Set::load(&[text(&directory(&[]))]).expect_err("no files");
    assert_eq!(empty.problem, Problem::NoRulesFound);
    let absent = Set::load(&["/nonexistent/rules".to_owned()]).expect_err("absent");
    assert_eq!(absent.problem, Problem::Unreadable);
    assert!(absent.to_string().contains("/nonexistent/rules"));
}

// COVERS FR-4.5, FR-4.6 | negative
#[test]
fn a_file_that_is_not_toml_names_the_file_the_line_and_the_text() {
    let why = refused("[shell]\n[[rule]\nid = 1\n", Problem::Syntax);
    assert!(
        why.contains("00.toml") && why.contains("line 2") && why.contains("[[rule]"),
        "{why}"
    );
}

// COVERS FR-4.5 | negative
#[test]
fn a_file_of_the_wrong_shape_is_a_refusal() {
    for body in [
        "rule = \"x\"",
        "[[rule]]\nid = 3",
        "[[rule]]\nttl = \"six\"",
        "[group.g]\nmembers = \"x\"",
        "[declarations]\nrequired = \"no\"",
    ] {
        let why = refused(body, Problem::Unreadable);
        assert!(why.contains("00.toml"), "{why}");
    }
}

// COVERS FR-4.5 | edge
#[test]
fn a_key_in_another_case_is_refused_and_not_passed_over() {
    // Passed over, `Absent = true` would leave a clause meaning its opposite.
    for body in [
        rule("a", "block", "value = \"x\"\nAbsent = true"),
        rule("a", "block", "value = \"x\"").replace("action", "Action"),
        "[Shell]\nallow = []".to_owned(),
        "[shell]\nAllow = []".to_owned(),
        "[declarations]\nRequired = false".to_owned(),
        "[group.g]\nMembers = [\"x\"]".to_owned(),
        "[command.rm]\nOperands = \"path\"".to_owned(),
        "[command.rm]\nshort.f = { Means = \"force\" }".to_owned(),
    ] {
        let why = refused(&body, Problem::Unreadable);
        assert!(why.contains("lower case"), "{why}");
    }
    // A key qwark has no meaning for is nobody's misspelling of one.
    rules("[shell]\nallow = []\nnote = \"x\"\n[other]\nValue = 1");
}

// COVERS FR-4.13a | negative
#[test]
fn a_definition_belongs_to_the_file_that_made_it() {
    for body in [
        "[group.g]\nmembers = [\"x\"]",
        "[command.rm]\noperands = \"path\"",
        "[shell]\nallow = [\"/bin/bash\"]",
        "[declarations]\nrequired = false",
    ] {
        let why = load(&[("a.toml", body), ("b.toml", body)]).expect_err(body);
        assert_eq!(why.problem, Problem::Redefined);
        let why = why.to_string();
        assert!(why.contains("a.toml") && why.contains("b.toml"), "{why}");
    }
    let one = rule("a", "deny", "fact = \"pipe\"");
    let why = load(&[("a.toml", &one), ("b.toml", &one)]).expect_err("one id twice");
    assert_eq!(why.problem, Problem::DuplicateRule);
}

// COVERS FR-4.31 | positive
#[test]
fn every_action_is_accepted_and_no_other() {
    for action in Action::ALL {
        let set = rules(&rule("a", action.name(), "fact = \"pipe\""));
        assert_eq!(set.rules[0].action, action);
    }
    refused(
        &rule("a", "warn", "fact = \"pipe\""),
        Problem::UnknownAction,
    );
    refused(
        &rule("a", "Deny", "fact = \"pipe\""),
        Problem::UnknownAction,
    );
}

// COVERS FR-4.30, FR-4.30a | negative
#[test]
fn how_clauses_combine_is_all_or_any_and_any_never_widens() {
    let with = |action: &str, combines: &str| {
        rule("a", action, "fact = \"pipe\"")
            .replace("tag =", &format!("match = \"{combines}\"\ntag ="))
    };
    for action in ["block", "deny", "ask", "tag"] {
        assert!(rules(&with(action, "any")).rules[0].any);
        assert!(!rules(&with(action, "all")).rules[0].any);
    }
    refused(&with("allow", "any"), Problem::AnyWidens);
    refused(&with("untag", "any"), Problem::AnyWidens);
    refused(&with("deny", "some"), Problem::UnknownMatch);
}

// COVERS FR-4.35 | negative
#[test]
fn a_default_is_allow_or_deny_and_nothing_else() {
    rules("[declarations]\ndefault = \"deny\"");
    refused("[declarations]\ndefault = \"ask\"", Problem::UnknownDefault);
}

// COVERS FR-8.1 | negative
#[test]
fn a_tagging_rule_names_its_tag() {
    let untagged = rule("a", "tag", "fact = \"pipe\"").replace("tag = \"t\"\n", "");
    refused(&untagged, Problem::TagMissing);
}

// COVERS FR-7.11 | negative
#[test]
fn a_clause_that_says_nothing_is_refused_and_one_with_a_test_alone_is_not() {
    refused(
        "[[rule]]\nid = \"a\"\naction = \"deny\"",
        Problem::NoClauses,
    );
    refused(&rule("a", "deny", ""), Problem::ClauseEmpty);
    refused(&rule("a", "deny", "absent = true"), Problem::ClauseEmpty);
    rules(&rule("a", "deny", "value = \"rm\""));
}

// COVERS FR-4.5 | negative
#[test]
fn a_clause_naming_what_does_not_exist_is_refused() {
    for (clause, problem) in [
        ("group = \"nobody\"", Problem::UnknownGroup),
        ("nodes = [\"Redirect\", \"Wibble\"]", Problem::UnknownNode),
        ("nodes = [\"TestDecl\"]", Problem::UnknownNode),
        ("flags = [\"Wibble\"]", Problem::UnknownFlag),
        ("value = \"x\"\nreading = \"wibble\"", Problem::Clause),
        ("index = \"..\"", Problem::Clause),
        ("index = \"x\"", Problem::Clause),
        ("pattern = \"[\"", Problem::Clause),
        ("partial = \"\"", Problem::Clause),
        ("value = \"a\"\npartial = \"b\"", Problem::Clause),
    ] {
        let why = refused(&rule("the-rule", "deny", clause), problem);
        assert!(why.contains("the-rule"), "{why}");
    }
}

// COVERS FR-7.14b | negative
#[test]
fn a_relative_working_directory_is_refused() {
    refused(
        &rule("a", "allow", "cwd = \"project\""),
        Problem::RelativeCwd,
    );
}

// COVERS FR-4.5 | edge
#[test]
fn a_group_has_members_and_compares_as_groups_can() {
    refused("[group.g]\nmembers = []", Problem::EmptyGroup);
    refused(
        "[group.g]\nmatch = \"pattern\"\nmembers = [\"x\"]",
        Problem::GroupMatch,
    );
    let set = rules("[group.g]\nmatch = \"partial\"\nmembers = [\".claude\"]");
    assert!(set.groups["g"].has("/x/.claude/y") && !set.groups["g"].has("/x/claude"));
}

// COVERS FR-4.9b | property
#[test]
fn a_rule_set_is_named_by_what_is_in_it_and_not_by_where_it_is() {
    let (one, two) = (
        rule("a", "deny", "fact = \"pipe\""),
        rule("b", "ask", "fact = \"glob\""),
    );
    let digest = |files: &[(&str, &str)]| load(files).expect("loads").digest;
    let first = digest(&[("01.toml", &one), ("02.toml", &two)]);
    assert_eq!(first.len(), 16);
    assert_eq!(first, digest(&[("x.toml", &one), ("y.toml", &two)]));
    assert_ne!(first, digest(&[("01.toml", &one)]));
    // Where one file ends and the next begins is part of it.
    assert_ne!(first, digest(&[("01.toml", &format!("{one}{two}"))]));
}
