//! What a clause compares a word against.

use std::time::{Duration, Instant};

use qwark::command::{Word, simples};
use qwark::rules::{Comparison, Form, MatchError, Reading};
use qwark::shell::parse;

fn pattern(text: &str) -> Comparison {
    Comparison::pattern(text).unwrap_or_else(|why| panic!("{why}"))
}

// COVERS FR-7.1 | positive
#[test]
fn a_value_is_the_whole_word() {
    let value = Comparison::value("rm");
    assert!(value.matches("rm") && value.form() == Form::Value);
    for other in ["rmdir", "arm", "RM", "rm ", ""] {
        assert!(!value.matches(other), "{other}");
    }
}

// COVERS FR-7.2 | positive
#[test]
fn a_partial_is_anywhere_in_the_word() {
    let partial = Comparison::partial(".archive").expect("not empty");
    assert!(partial.matches("web.archive.org") && !partial.matches("archive"));
    assert_eq!(partial.form(), Form::Partial);
}

// COVERS FR-7.5 | negative
#[test]
fn an_empty_partial_is_refused_and_an_empty_value_is_not() {
    let why = Comparison::partial("").expect_err("empty");
    assert_eq!(why, MatchError::Empty);
    assert!(why.to_string().contains("match everything"));
    assert!(Comparison::value("").matches("") && !Comparison::value("").matches("x"));
}

// COVERS FR-7.3 | property
#[test]
fn a_pattern_has_to_match_the_whole_word() {
    for (text, word, want) in [
        ("rm", "rm", true),
        ("rm", "rmdir", false),
        ("rm", "arm", false),
        ("rm|rmdir", "rmdir", true),
        ("rm|rmdir", "xrmdir", false),
        ("rm|force", "enforcement", false),
        (r".*\.claude.*", "/x/.claude/y", true),
        (r"\.archive", "web.archive.org", false),
        ("a.", "a\n", false),
        ("a.", "aé", true),
    ] {
        assert_eq!(pattern(text).matches(word), want, "{text} on {word}");
    }
}

// COVERS FR-7.3 | edge
#[test]
fn a_pattern_means_what_rule_files_have_always_meant_by_it() {
    // The classes are ASCII, and brackets, `&` and `~` in a class themselves.
    for (text, word, want) in [
        (r"\d+", "12", true),
        (r"\d", "\u{663}", false),
        (r"\w+", "a_9", true),
        (r"\w", "é", false),
        (r"\W", "é", true),
        (r"\S\s\S", "a b", true),
        (r"\s", "\u{a0}", false),
        (r"a\b.*", "a-b", true),
        (r"[\d.]+", "1.2", true),
        (r"[^\d]", "x", true),
        (r"[\D]", "1", false),
        (r"[a&&b]+", "a&b", true),
        (r"[[a]", "[", true),
        (r"[]a]", "]", true),
        (r"[^]a]", "b", true),
        (r"[[:alpha:]-]+", "a-b", true),
        (r"[[:^alpha:]]", "1", true),
        (r"[a~]", "~", true),
        (r"\<a\>", "<a>", true),
        (r"(?i)rm", "RM", true),
        (r"((?i)(a)|b)", "A", true),
        (r"[)(]+", ")(", true),
        (r"(?:a|b)c", "bc", true),
        (r"(?P<n>a)", "a", true),
        (r"\x41", "A", true),
        (r"\-x\/", "-x/", true),
    ] {
        assert_eq!(pattern(text).matches(word), want, "{text} on {word:?}");
    }
}

// COVERS FR-7.4 | negative
#[test]
fn a_pattern_that_is_not_one_is_refused() {
    for text in [
        "[unclosed",
        "(",
        "a)(",
        "*",
        "a\\",
        r"\h",
        r"\Qa\E",
        r"\1",
        "(?x)a b",
        "(?=a)",
        "[a--b]",
        "[[:",
        "[[:alpha",
        "[[:nope:]]",
        r"\u0041",
        "(?",
    ] {
        let why = Comparison::pattern(text).expect_err(text);
        assert!(matches!(why, MatchError::Pattern(..)), "{text}");
        assert!(why.to_string().contains("will not compile"), "{why}");
    }
}

// COVERS FR-7.6 | negative
#[test]
fn a_clause_states_exactly_one_comparison() {
    let stated = |v, p, r| Comparison::stated(v, p, r);
    assert_eq!(
        stated(Some("a"), None, None).expect("one").form(),
        Form::Value
    );
    assert_eq!(
        stated(None, Some("a"), None).expect("one").form(),
        Form::Partial
    );
    assert_eq!(
        stated(None, None, Some("a")).expect("one").form(),
        Form::Pattern
    );
    let none = stated(None, None, None).expect_err("none");
    assert!(none.to_string().contains("no match"));
    let all = stated(Some("a"), Some("b"), Some("c")).expect_err("all");
    assert!(all.to_string().contains("value, partial, pattern"), "{all}");
}

// COVERS FR-7.7 | positive
#[test]
fn a_comparison_is_quoted_as_it_was_written() {
    let text = r"/home/user/\.claude/.*";
    assert_eq!(pattern(text).to_string(), text);
}

// COVERS FR-7.10 | property
#[test]
fn no_pattern_makes_the_gate_slow() {
    let began = Instant::now();
    assert!(!pattern("(a+)+b").matches(&"a".repeat(50_000)));
    assert!(began.elapsed() < Duration::from_secs(5));
}

fn word(src: &str, at: usize) -> Word {
    let parsed = parse(src).expect(src);
    simples(&parsed)[0].words[at].clone()
}

// COVERS FR-7.8 | positive
#[test]
fn a_word_has_two_readings() {
    for (src, at, written, value) in [
        ("\\ls -la", 0, "\\ls", "ls"),
        ("rm a\\ b", 1, "a\\ b", "a b"),
        ("rm \"a b\"", 1, "\"a b\"", "a b"),
        ("rm .cl\\aude", 1, ".cl\\aude", ".claude"),
    ] {
        let word = word(src, at);
        assert_eq!(Reading::Written.of(&word), Some(written));
        assert_eq!(Reading::Interpreted.of(&word), Some(value));
    }
}

// COVERS FR-7.8 | edge
#[test]
fn the_interpreted_value_is_the_default_reading() {
    assert_eq!(Reading::named(""), Some(Reading::Interpreted));
    assert_eq!(Reading::named("interpreted"), Some(Reading::default()));
    assert_eq!(Reading::named("written"), Some(Reading::Written));
    assert_eq!(Reading::named("wibble"), None);
}

// COVERS FR-7.9 | negative
#[test]
fn a_value_that_does_not_exist_is_not_the_empty_one() {
    let word = word("rm $HOME", 1);
    assert_eq!(Reading::Interpreted.of(&word), None);
    assert_eq!(Reading::Written.of(&word), Some("$HOME"));
}
