//! Paths, shells and branches: what is read from the machine.

use std::os::unix::fs::symlink;
use std::path::Path;

use crate::common::{directory, text};
use qwark::reach::{Radius, ReachError, clean, resolve};
use qwark::repo::{RepoError, branch};
use qwark::rules::{ShellError, ShellPolicy};

fn inside(root: &str, base: &str, path: &str) -> bool {
    let radius = Radius::new(root).expect("absolute");
    radius.contains(base, path).expect("absolute")
}

// COVERS FR-9.1, FR-9.2 | property
#[test]
fn a_neighbour_with_a_longer_name_is_not_inside() {
    for (path, want) in [
        ("/srv/proj", true),
        ("/srv/proj/a/b", true),
        ("/srv/project", false),
        ("/srv/project/a", false),
        ("/srv/proj/../project", false),
        ("/srv", false),
    ] {
        assert_eq!(inside("/srv/proj", "/srv/proj", path), want, "{path}");
    }
    assert!(inside("/", "/", "/anything"));
}

// COVERS FR-9.3 | positive
#[test]
fn a_relative_path_is_taken_from_where_the_command_runs() {
    assert!(inside("/srv/proj", "/srv/proj/sub", "../a"));
    assert!(!inside("/srv/proj", "/srv/proj/sub", "../../a"));
    assert!(!inside("/srv/proj", "/elsewhere", "a"));
}

// COVERS FR-9.4 | regression
#[test]
fn a_link_in_the_middle_of_a_path_is_followed() {
    let dir = directory(&[("inside/x", ""), ("outside/y", "")]);
    symlink(dir.join("outside"), dir.join("inside/link")).expect("a link");
    let root = text(&dir.join("inside"));
    assert!(inside(&root, &root, "not/yet/made"));
    assert!(!inside(&root, &root, "link/not-yet-made"));
    let landed = resolve(&dir.join("inside/link/new"));
    assert!(landed.ends_with("outside/new"), "{landed:?}");
}

// COVERS FR-9.4 | edge
#[test]
fn a_path_that_cannot_be_resolved_is_left_as_it_was() {
    let dir = directory(&[("file", "")]);
    let through = dir.join("file/below");
    assert_eq!(resolve(&through), through);
    assert_eq!(resolve(Path::new("bash")), Path::new("bash"));
}

// COVERS FR-9.5 | negative
#[test]
fn a_relative_radius_or_base_is_refused() {
    let why = Radius::new("proj").expect_err("relative");
    assert_eq!(why, ReachError::RelativeRoot("proj".into()));
    let radius = Radius::new("/srv").expect("absolute");
    let why = radius.contains("proj", "x").expect_err("relative");
    assert!(why.to_string().contains("proj"));
    assert_eq!(radius.root(), Path::new("/srv"));
}

// COVERS FR-9.2 | edge
#[test]
fn a_path_is_cleaned_by_its_text() {
    for (path, want) in [
        ("/a/./b//c/", "/a/b/c"),
        ("/a/../../b", "/b"),
        ("../a", "../a"),
        ("a/..", "."),
        ("", "."),
    ] {
        assert_eq!(clean(Path::new(path)), Path::new(want), "{path}");
    }
}

fn policy(allow: &[&str]) -> ShellPolicy {
    ShellPolicy {
        allow: allow.iter().map(|s| (*s).to_owned()).collect(),
    }
}

// COVERS FR-1.5, FR-1.8 | negative
#[test]
fn a_shell_that_is_not_permitted_is_refused_naming_both() {
    let why = policy(&["/bin/bash"]).verify("/bin/no-such-zsh");
    let why = why.expect_err("another shell").to_string();
    assert!(
        why.contains("/bin/no-such-zsh") && why.contains("/bin/bash"),
        "{why}"
    );
    let silent = policy(&["/bin/bash"]).verify("  ");
    assert_eq!(silent, Err(ShellError::Unreported("/bin/bash".into())));
}

// COVERS FR-1.7 | negative
#[test]
fn no_declared_shell_refuses_every_command() {
    assert_eq!(policy(&[]).verify("/bin/bash"), Err(ShellError::Undeclared));
    assert!(ShellError::Undeclared.to_string().contains("no rule file"));
}

// COVERS FR-1.9 | negative
#[test]
fn a_permitted_shell_has_to_be_an_absolute_path() {
    let why = policy(&["/bin/bash", "bash"]).verify("/bin/bash");
    assert_eq!(why, Err(ShellError::Relative("bash".into())));
    assert!(
        ShellError::Relative("bash".into())
            .to_string()
            .contains("\"bash\"")
    );
}

// COVERS FR-1.10 | property
#[test]
fn two_spellings_of_one_shell_reach_one_answer() {
    let dir = directory(&[("real", ""), ("other", "")]);
    symlink(dir.join("real"), dir.join("link")).expect("a link");
    let (real, link) = (text(&dir.join("real")), text(&dir.join("link")));
    assert_eq!(policy(&[&link]).verify(&real), Ok(()));
    assert_eq!(policy(&[&real]).verify(&link), Ok(()));
    std::fs::remove_file(dir.join("link")).expect("removable");
    symlink(dir.join("other"), dir.join("link")).expect("a link");
    assert!(policy(&[&real]).verify(&link).is_err());
}

// COVERS FR-8.9 | positive
#[test]
fn the_branch_is_read_from_above_and_through_a_worktree() {
    let dir = directory(&[
        (".git/HEAD", "ref: refs/heads/main\n"),
        ("a/b/file", ""),
        ("tree/.git", "gitdir: ../.git/worktrees/tree\n"),
        (".git/worktrees/tree/HEAD", "ref: refs/heads/topic/one\n"),
    ]);
    assert_eq!(branch(&dir.join("a/b")).as_deref(), Ok("main"));
    assert_eq!(branch(&dir.join("tree")).as_deref(), Ok("topic/one"));
}

// COVERS FR-8.9 | negative
#[test]
fn each_way_of_having_no_branch_is_told_apart() {
    assert_eq!(branch(Path::new("/")), Err(RepoError::NoRepository));
    for (head, want_detached) in [("0123abc\n", true), ("ref: refs/heads/\n", true)] {
        let dir = directory(&[(".git/HEAD", head)]);
        assert_eq!(branch(&dir) == Err(RepoError::Detached), want_detached);
    }
    for marker in ["nonsense", "gitdir: "] {
        let dir = directory(&[("x/.git", marker)]);
        let why = branch(&dir.join("x")).expect_err(marker);
        assert!(matches!(why, RepoError::Unreadable(_)), "{why}");
    }
    let dir = directory(&[(".git/config", "")]);
    let why = branch(&dir).expect_err("no HEAD").to_string();
    assert!(why.contains("HEAD"), "{why}");
    for error in [RepoError::NoRepository, RepoError::Detached] {
        assert!(!error.to_string().is_empty());
    }
}
