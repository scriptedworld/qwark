//! Words by ordinal, indexes over them, and options against a table.

use std::collections::BTreeMap;

use qwark::command::{
    Declaration, Index, IndexError, Options, Problem, Simple, decompose, simples,
};
use qwark::shell::parse;

fn all(src: &str) -> Vec<Simple> {
    simples(&parse(src).unwrap_or_else(|why| panic!("{src:?}: {why}")))
}

fn one(src: &str) -> Simple {
    let mut found = all(src);
    assert!(!found.is_empty(), "{src:?} holds no command");
    found.remove(0)
}

fn value(src: &str) -> Option<String> {
    one(src).words[1].value.clone()
}

// COVERS FR-5.1 | positive
#[test]
fn words_carry_their_text_and_their_value() {
    let simple = one("rm -rf \"some dir\"");
    let words: Vec<_> = simple
        .words
        .iter()
        .map(|w| (w.text.as_str(), w.value.as_deref()))
        .collect();
    assert_eq!(
        words,
        [
            ("rm", Some("rm")),
            ("-rf", Some("-rf")),
            ("\"some dir\"", Some("some dir")),
        ]
    );
    assert_eq!((simple.line, simple.col), (1, 1));
}

// COVERS FR-5.1, FR-5.2 | positive
#[test]
fn a_command_has_a_name_and_a_last_ordinal() {
    for (src, name, last) in [
        ("rm -rf x", "rm", 2),
        ("pwd", "pwd", 0),
        ("/bin/ls -l", "/bin/ls", 1),
        ("$tool --force", "", 1),
    ] {
        let simple = one(src);
        assert_eq!((simple.name(), simple.last()), (name, last), "{src}");
    }
}

// COVERS FR-5.7 | negative
#[test]
fn a_word_holding_a_substitution_has_no_value() {
    for src in [
        "rm $HOME",
        "rm ${HOME}",
        "rm $HOME/x",
        "rm $(pwd)",
        "rm `pwd`",
        "rm $((1+1))",
        "rm \"$HOME/x\"",
        "rm $'\\x41'",
    ] {
        assert_eq!(value(src), None, "{src}");
    }
}

// COVERS FR-5.7, FR-5.9 | positive
#[test]
fn quoting_and_escapes_come_to_what_bash_passes() {
    for (word, want) in [
        ("plain", "plain"),
        ("'a b'", "a b"),
        ("\"a b\"", "a b"),
        ("'$HOME'", "$HOME"),
        ("a\"b\"'c'", "abc"),
        ("*.go", "*.go"),
        ("a\\ b", "a b"),
        ("a\\qb", "aqb"),
        ("a\\$b", "a$b"),
        ("\"a\\$b\"", "a$b"),
        ("\"a\\qb\"", "a\\qb"),
        ("\"a\\\\b\"", "a\\b"),
        ("'a\\qb'", "a\\qb"),
        ("a\\\nb", "ab"),
        ("\"a\\\nb\"", "ab"),
        ("\\ a", " a"),
        ("$\"a b\"", "a b"),
        ("\"\"", ""),
    ] {
        let got = value(&format!("rm {word}"));
        assert_eq!(got.as_deref(), Some(want), "{word}");
    }
}

// COVERS FR-5.9 | regression
#[test]
fn an_escape_inside_a_path_does_not_hide_it() {
    assert_eq!(value("rm /x/.cl\\aude/y"), value("rm /x/.claude/y"));
}

// COVERS FR-5.10 | positive
#[test]
fn an_escaped_name_is_told_from_a_plain_one() {
    let (plain, escaped) = (one("ls -la"), one("\\ls -la"));
    assert_eq!(plain.name(), escaped.name());
    assert!(!plain.words[0].escaped && escaped.words[0].escaped);
}

// COVERS FR-5.8 | positive
#[test]
fn every_simple_command_in_a_structure_is_found() {
    let found = all("cat a | grep b && for f in x; do rm $f; done");
    let names: Vec<_> = found.iter().map(Simple::name).collect();
    assert_eq!(names, ["cat", "grep", "rm"]);
}

// COVERS FR-5.8 | negative
#[test]
fn an_assignment_alone_is_not_a_command() {
    assert!(all("X=1").is_empty());
    assert_eq!(one("X=1 rm y").name(), "rm");
}

fn select(spec: &str, last: usize) -> Vec<usize> {
    Index::parse(spec).expect(spec).select(last)
}

// COVERS FR-5.1, FR-5.2, FR-5.3, FR-5.4 | positive
#[test]
fn an_index_names_ordinals() {
    for (spec, last, want) in [
        ("0", 2, vec![0]),
        ("2", 2, vec![2]),
        ("-1", 3, vec![3]),
        ("-4", 3, vec![0]),
        ("1..-1", 4, vec![1, 2, 3, 4]),
        ("-3..-1", 4, vec![2, 3, 4]),
        ("1,3..5,-1", 6, vec![1, 3, 4, 5, 6]),
        (" 1 , 2 ", 3, vec![1, 2]),
        ("2,1,2", 3, vec![1, 2]),
    ] {
        assert_eq!(select(spec, last), want, "{spec}");
    }
}

// COVERS FR-5.2 | property
#[test]
fn the_last_word_is_the_last_however_options_were_bundled() {
    for src in ["rm -rf x", "rm -r -f x"] {
        let simple = one(src);
        let at = select("-1", simple.last())[0];
        assert_eq!(simple.words[at].text, "x");
    }
}

// COVERS FR-5.5 | negative
#[test]
fn an_ordinal_the_command_lacks_selects_nothing() {
    for (spec, last) in [("3", 1), ("-5", 2), ("1..-1", 0), ("3..1", 4), ("1..9", 3)] {
        assert!(select(spec, last).is_empty(), "{spec}");
    }
}

// COVERS FR-5.11 | positive
#[test]
fn an_open_end_never_reaches_the_command() {
    assert_eq!(select("1..", 3), [1, 2, 3]);
    assert_eq!(select("..2", 3), [1, 2]);
}

// COVERS FR-5.6, FR-5.13 | negative
#[test]
fn a_malformed_index_says_what_could_not_be_read() {
    for (spec, want) in [
        ("", IndexError::Empty),
        ("1,", IndexError::Empty),
        ("x", IndexError::Ordinal("x".into())),
        ("1..x", IndexError::Ordinal("x".into())),
        ("1..2..3", IndexError::Range("1..2..3".into())),
        ("..", IndexError::Unbounded("..".into())),
    ] {
        let why = Index::parse(spec).expect_err(spec);
        assert_eq!(why, want);
        assert!(!why.to_string().is_empty());
    }
}

fn table() -> BTreeMap<String, Declaration> {
    toml::from_str(
        r#"
[rm]
operands = "path"
short.f = { means = "force" }
short.r = { means = "recursive" }
long.force = { means = "force" }
long.recursive = { means = "recursive" }

[tar]
operands = "path"
short.x = { means = "extract" }
short.f = { means = "file", takes_value = true, kind = "path" }
long.file = { means = "file", takes_value = true, kind = "path" }
long.exclude = { means = "exclude", takes_value = true }
long.exclude-from = { means = "exclude-from", takes_value = true }

[git]
short.m = { means = "message", takes_value = true, kind = "text" }
"#,
    )
    .expect("a table")
}

fn options(src: &str) -> Options {
    decompose(&one(src), &table()).expect("declared")
}

fn means(src: &str) -> Vec<String> {
    options(src).given.into_iter().map(|g| g.means).collect()
}

fn operands(src: &str) -> Vec<String> {
    let found = options(src).operands;
    found.into_iter().map(|v| v.value).collect()
}

// COVERS FR-6.1, FR-6.2, FR-6.3, FR-6.4 | positive
#[test]
fn every_spelling_of_an_option_means_the_same() {
    for src in [
        "rm -f x",
        "rm --force x",
        "rm --forc x",
        "rm --f x",
        "rm \\-f x",
    ] {
        assert_eq!(means(src), ["force"], "{src}");
    }
    assert_eq!(means("rm -rf x"), ["recursive", "force"]);
    assert_eq!(means("tar -f a"), ["file"]);
}

// COVERS FR-6.3 | edge
#[test]
fn an_exact_name_wins_over_what_it_abbreviates() {
    assert_eq!(means("tar --exclude a"), ["exclude"]);
}

// COVERS FR-6.5, FR-6.9 | edge
#[test]
fn a_word_after_the_terminator_is_an_operand_and_so_is_a_dash() {
    assert_eq!(operands("rm -- -f --"), ["-f", "--"]);
    assert_eq!(operands("rm - x"), ["-", "x"]);
}

// COVERS FR-6.6 | positive
#[test]
fn an_option_takes_its_value_from_wherever_it_stands() {
    for src in [
        "tar -f a.tar x",
        "tar -fa.tar x",
        "tar -xfa.tar x",
        "tar --file a.tar x",
        "tar --file=a.tar x",
    ] {
        let found = options(src);
        let file = found.given.iter().find(|g| g.means == "file");
        assert_eq!(file.map(|g| g.value.as_str()), Some("a.tar"), "{src}");
        assert_eq!(operands(src), ["x"], "{src}");
    }
}

// COVERS FR-6.7 | negative
#[test]
fn what_cannot_be_accounted_for_is_a_fault() {
    let both = vec!["exclude".to_owned(), "exclude-from".to_owned()];
    for (src, text, problem) in [
        ("rm -Z x", "-Z", Problem::Undeclared(None)),
        (
            "rm --nope x",
            "--nope",
            Problem::Undeclared(Some("nope".into())),
        ),
        (
            "tar --excl a",
            "--excl",
            Problem::Ambiguous("excl".into(), both),
        ),
        ("tar -f", "-f", Problem::MissingValue),
        ("tar --file", "--file", Problem::MissingValue),
        ("rm $x", "$x", Problem::Undetermined),
    ] {
        let faults = options(src).faults;
        assert_eq!(faults.len(), 1, "{src}");
        assert_eq!(
            (faults[0].text.as_str(), &faults[0].problem),
            (text, &problem)
        );
        assert!(!problem.to_string().is_empty());
    }
    assert!(decompose(&one("wibble x"), &table()).is_none());
}

// COVERS FR-6.8 | property
#[test]
fn every_fault_is_reported() {
    let faults = options("rm -Zr --nope $x y").faults;
    let found: Vec<_> = faults
        .iter()
        .map(|f| (f.ordinal, f.text.as_str()))
        .collect();
    assert_eq!(found, [(1, "-Z"), (2, "--nope"), (3, "$x")]);
    // A value that cannot be read is reported for the option and again as the
    // word it is, since nothing took it.
    assert_eq!(options("tar -f $x").faults.len(), 2);
}

// COVERS FR-6.10 | positive
#[test]
fn the_words_denoting_a_kind_are_found_wherever_they_stand() {
    let found = options("tar -f a.tar b").values("path");
    let found: Vec<_> = found
        .iter()
        .map(|v| (v.ordinal, v.value.as_str()))
        .collect();
    assert_eq!(found, [(1, "a.tar"), (3, "b")]);
    assert!(options("git -m 'rm /etc' x").values("path").is_empty());
}

// COVERS FR-6.11 | negative
#[test]
fn a_word_of_no_declared_kind_has_none() {
    let found = options("git -m a b");
    assert!(found.values("").is_empty() && found.values("path").is_empty());
}
