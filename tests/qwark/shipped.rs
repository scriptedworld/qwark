//! The shipped rules, the shipped registration and what the source may not do.

use std::path::{Path, PathBuf};

use crate::common::{fired, judge};
use qwark::rules::{Action, Set};
use serde_json::Value;

fn shipped() -> Set {
    Set::load(&["rules".to_owned()]).expect("the shipped rules load")
}

// COVERS FR-4.3, FR-4.10 | positive
#[test]
fn each_member_of_tier_one_is_refused_for_its_own_reason() {
    let set = shipped();
    for (src, rule) in [
        ("cat a > b", "no-redirection"),
        ("cat $HOME", "no-substitution"),
        ("cat *", "no-glob"),
        ("cat a | grep b", "(engine) one command at a time"),
        ("cat a && cat b", "(engine) one command at a time"),
        ("cat > f.go <<EOF\npackage main\nEOF", "no-heredoc-write"),
    ] {
        let outcome = judge(&set, src);
        assert_eq!(outcome.action, Action::Block, "{src}");
        assert!(
            fired(&outcome).contains(&rule),
            "{src}: {:?}",
            fired(&outcome)
        );
    }
}

// COVERS FR-4.21, FR-4.36, FR-4.38 | positive
#[test]
fn what_runs_something_else_is_refused_by_name() {
    let set = shipped();
    for (src, rule) in [
        ("env rm x", "no-wrappers"),
        ("xargs rm", "no-wrappers"),
        ("just checks", "no-executors"),
        ("make all", "no-executors"),
        ("bash -lc ls", "no-inline-shell"),
        ("python3 -c'print(1)'", "no-inline-python"),
        ("perl -ne print", "no-inline-script-e"),
        ("node --eval=1", "no-inline-javascript"),
        ("deno eval 1", "no-deno-eval"),
        ("php -r 1", "no-inline-php"),
        ("git -C /x status", "no-git-elsewhere"),
        ("git --work-tree=/x status", "no-git-elsewhere"),
    ] {
        let outcome = judge(&set, src);
        assert_eq!(outcome.action, Action::Block, "{src}");
        assert!(
            fired(&outcome).contains(&rule),
            "{src}: {:?}",
            fired(&outcome)
        );
    }
}

fn registration() -> Value {
    let body = std::fs::read("install/settings-fragment.json").expect("shipped");
    serde_json::from_slice(&body).expect("JSON")
}

// COVERS FR-10.9 | property
#[test]
fn the_registration_refuses_when_qwark_dies() {
    let hook = &registration()["hooks"]["PreToolUse"][0];
    assert_eq!(hook["matcher"], "Bash");
    let command = hook["hooks"][0]["command"].as_str().expect("a command");
    assert!(command.contains("|| exit 2"), "{command}");
}

// COVERS FR-10.10, FR-10.11 | property
#[test]
fn the_registration_denies_the_paths_a_shell_rule_cannot_hold() {
    let deny = registration()["permissions"]["deny"].to_string();
    for path in [
        "~/.config/qwark/",
        "~/.local/state/qwark/",
        "shell-snapshots",
        ".zshrc",
        ".git/hooks",
        "justfile",
    ] {
        assert!(deny.contains(path), "{path}");
    }
}

// COVERS FR-10.11 | regression
#[test]
fn the_rules_hold_the_paths_qwark_uses() {
    let set = shipped();
    let log = qwark::audit::default_path();
    let home = std::env::var("HOME").expect("a home directory");
    let live = format!("{home}/.config/qwark/rules/01-structure.toml");
    for src in [
        format!("cp /tmp/x.toml {live}"),
        format!("rm {}", log.display()),
    ] {
        let outcome = judge(&set, &src);
        assert!(fired(&outcome).contains(&"no-touching-qwark"), "{src}");
    }
}

/// Every source file, with what its tests hold cut off.
fn sources(dir: &Path, into: &mut Vec<(PathBuf, String)>) {
    for entry in std::fs::read_dir(dir).expect("a directory") {
        let path = entry.expect("an entry").path();
        if path.is_dir() {
            sources(&path, into);
        } else {
            let body = std::fs::read_to_string(&path).expect("UTF-8");
            let code = body.split("#[cfg(test)]").next().unwrap_or_default();
            into.push((path, code.to_owned()));
        }
    }
}

// COVERS FR-10.8, FR-4.19, FR-8.9 | property
#[test]
fn qwark_starts_no_thread_and_no_program() {
    // A panic is caught in the thread that panicked and in no other, and a
    // program started from a file its subject can write would run the subject's
    // code inside the judge.
    let mut found = Vec::new();
    sources(Path::new("src"), &mut found);
    assert!(found.len() > 15, "the sources were not read");
    for (path, code) in found {
        for banned in [
            "thread::",
            "process::Command",
            "zoidberg",
            "unsafe",
            ".exec(",
        ] {
            assert!(!code.contains(banned), "{} uses {banned}", path.display());
        }
    }
}
