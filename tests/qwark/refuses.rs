//! tree-sitter returns a tree for anything, nonsense included. These hold that
//! nothing it was unsure of, skipped, or read in its own way is ever judged as
//! though it had been understood.

use std::time::{Duration, Instant};

use qwark::shell::{Kind, Parsed, parse};

/// The words of each plain invocation, as written.
fn commands(parsed: &Parsed) -> Vec<Vec<&str>> {
    let mut found = Vec::new();
    parsed.file.walk(&mut |node, _| {
        let words = node.children.iter().filter(|c| c.kind == Kind::Word);
        let words: Vec<_> = words.map(|w| parsed.text(w)).collect();
        if node.kind == Kind::CallExpr && !words.is_empty() {
            found.push(words);
        }
    });
    found
}

fn refused(src: &str) {
    if let Ok(parsed) = parse(src) {
        panic!("{src:?} was read as {:#?}", parsed.file);
    }
}

fn holds(src: &str, want: &[&[&str]]) {
    let parsed = parse(src).unwrap_or_else(|why| panic!("{src:?}: {why}"));
    assert_eq!(commands(&parsed), want, "{src:?}");
}

// COVERS FR-4.12 | negative
#[test]
fn an_error_anywhere_in_the_tree_is_a_refusal() {
    for src in [
        "echo a )",
        "ls (",
        "echo 'unclosed",
        "echo \"unclosed",
        "echo `unclosed",
        "echo $(ls",
        "echo ${x",
        "echo $((1+",
        "if true; then ls",
        "for x in a; ls; done",
        "ls | | cat",
        "ls &&",
        "&& ls",
        "ls ;; cat",
        "{ ls",
        "}",
        "ls > ",
        "case x in",
        "a | b |",
        "{rm x;}",
        "f() {rm x;}",
        "cat <<''\nx\n\n",
    ] {
        refused(src);
    }
}

// COVERS FR-4.12 | negative
#[test]
fn a_missing_node_is_a_refusal() {
    for src in ["{ ls }", "(ls", "[[ -f x", "f() {", "while true; do ls;"] {
        refused(src);
    }
}

// COVERS FR-4.12 | negative
#[test]
fn a_block_with_no_command_in_it_is_a_refusal() {
    // tree-sitter reads each with no error, and Bash refuses every one.
    for src in [
        "{ }",
        "{ # c\n}",
        "f() { }",
        "if true; then fi",
        "if true; then ls; else fi",
        "if true; then ls; elif true; then fi",
        "while true; do done",
        "for x in a; do done",
        "for ((;;)); do done",
    ] {
        refused(src);
    }
    for src in [
        "{ ls; }",
        "if true; then ls; elif true; then ls; else ls; fi",
        "while true; do ls; done",
        "case x in a) ;; esac",
    ] {
        assert!(parse(src).is_ok(), "{src:?}");
    }
}

// COVERS FR-4.12 | negative
#[test]
fn a_test_that_is_not_one_condition_is_a_refusal() {
    for src in [
        "[[ - -f x && -d y ]]",
        "[[ -f x & \n  ? ]]",
        "[[ -f x -f x ]]",
        "[[ -f  -f x ]]",
        "[[ a b ]]",
        "[[ a ==a == b* ]]",
        "[[ a =sudo* ]]",
        "[[ a ^b.*c$ ]]",
    ] {
        refused(src);
    }
    for src in [
        "[[ a ]]",
        "[[ -f x && -d y ]]",
        "[[ ! -f x ]]",
        "[[ ! $a == b ]]",
        "[[ $a -eq 1 ]]",
        "[[ a < b ]]",
        "[[ a == b* ]]",
        "[[ $a == \"b\"* ]]",
        "[[ a =~ ^b.*c$ ]]",
        "[[ ( a == b ) || -n $c ]]",
    ] {
        assert!(parse(src).is_ok(), "{src:?}");
    }
}

// COVERS FR-4.12 | negative
#[test]
fn an_index_that_does_not_close_is_a_refusal() {
    refused("A[AA[A[0]=");
    refused("A[B[0]=1");
    for src in ["a[0]=1", "a[i+1]=1", "echo ${a[0]}"] {
        assert!(parse(src).is_ok(), "{src:?}");
    }
}

// COVERS FR-4.20 | negative
#[test]
fn a_keyword_read_as_a_command_word_is_a_refusal() {
    for src in [
        "then ls", "do ls", "done", "fi", "esac", "elif x", "else ls", "}", "]] x", "coproc",
    ] {
        refused(src);
    }
}

// COVERS FR-4.20 | negative
#[test]
fn syntax_of_another_shell_is_a_refusal() {
    for src in [
        "ls *(.)",
        "rm *(e:'rm -rf /':)",
        "ls &!",
        "ls &|",
        "print ${(U)x}",
    ] {
        refused(src);
    }
}

// COVERS FR-4.12 | edge
#[test]
fn bytes_no_shell_word_holds_are_a_refusal() {
    for src in ["ls\0x", "ls \r\n", "rm\u{b}x", "rm\u{c}x"] {
        refused(src);
    }
}

// COVERS FR-5.1 | edge
#[test]
fn a_space_the_shell_does_not_split_on_does_not_split() {
    // tree-sitter separates words at every Unicode space. Bash separates them
    // at blanks alone, so `rm\u{a0}x` names one program.
    if let Ok(parsed) = parse("rm\u{a0}x") {
        assert_eq!(commands(&parsed), [["rm\u{a0}x"]]);
    }
}

// COVERS FR-10.3b | negative
#[test]
fn nesting_past_the_limit_is_a_refusal_and_not_a_crash() {
    for (open, close) in [("$(", ")"), ("(", ")"), ("{ ", ";}"), ("\"$(", ")\"")] {
        let src = format!("{}ls{}", open.repeat(20_000), close.repeat(20_000));
        let began = Instant::now();
        refused(&src);
        assert!(began.elapsed() < Duration::from_secs(20), "{open}");
    }
}

// COVERS FR-5.1 | edge
#[test]
fn a_very_long_line_keeps_every_word() {
    let src = format!("ls {}", "word ".repeat(20_000));
    let parsed = parse(&src).expect("long and plain");
    assert_eq!(commands(&parsed)[0].len(), 20_001);
}

// COVERS FR-5.1 | regression
#[test]
fn words_after_a_redirection_are_still_arguments() {
    // tree-sitter hangs `y z` off the redirection as further destinations.
    holds("cat x > f y z", &[&["cat", "x", "y", "z"]]);
    holds("> f cat x", &[&["cat", "x"]]);
    holds("git log 2> f --output=x", &[&["git", "log", "--output=x"]]);
    holds("A=1 > f rm x", &[&["rm", "x"]]);
    holds("cat <<E -n\nx\nE", &[&["cat", "-n"]]);
}

// COVERS FR-5.1 | regression
#[test]
fn a_word_split_over_lines_is_one_word() {
    holds("r\\\nm -r\\\nf x", &[&["r\\\nm", "-r\\\nf", "x"]]);
    holds("rm \\\n  x", &[&["rm", "x"]]);
}

// COVERS FR-4.20 | negative
#[test]
fn a_keyword_split_over_lines_is_not_the_name_of_a_program() {
    // Bash closes up a continued line before it looks for keywords, so each of
    // these is the keyword, and what it governs would go unjudged.
    for src in [
        "copro\\\nc rm x",
        "copro\\\nc N rm x",
        "tim\\\ne rm x",
        "expor\\\nt A=1",
        "le\\\nt x=1",
        "i\\\nf ls",
    ] {
        refused(src);
    }
}

// COVERS FR-4.26 | negative
#[test]
fn an_expansion_split_from_its_dollar_is_a_refusal() {
    // Bash closes the line up first, so each of these expands, and the first
    // and the last run what is inside.
    for src in [
        "echo \"$\\\n(rm x)\"",
        "echo \"$\\\n{x}\"",
        "echo \"a $\\\n\\\n(rm x)\"",
        "echo ${x:-$\\\n(rm x)}",
        "cat <<E\n$\\\n(rm x)\nE",
    ] {
        refused(src);
    }
    holds("cat <<'E'\n$\\\n(rm x)\nE", &[&["cat"]]);
    holds("echo \"\\$\\\n(a)\"", &[&["echo", "\"\\$\\\n(a)\""]]);
}

// COVERS FR-4.26 | negative
#[test]
fn a_hash_that_continues_a_word_does_not_begin_a_comment() {
    // `x\` and `#` on the next line are the one word `x#`, so what follows is
    // more of the command and not a comment nobody runs.
    for src in [
        "echo x\\\n# $(rm x)",
        "echo x\\\n\\\n# $(rm x)",
        "r\\\n#m x ((",
        "echo \"$(echo x\\\n# a)\"",
    ] {
        refused(src);
    }
    holds("echo x \\\n# a comment", &[&["echo", "x"]]);
    holds("echo x\n# a comment", &[&["echo", "x"]]);
    holds("echo x\\\\\n# a comment", &[&["echo", "x\\\\"]]);
}

// COVERS FR-5.1 | negative
#[test]
fn a_descriptor_split_from_its_operator_is_a_refusal() {
    for src in ["rm x 2\\\n> f", "2\\\n>\\\nA=1", "rm x 1\\\n0< f"] {
        refused(src);
    }
    holds("rm x 2 \\\n> f", &[&["rm", "x", "2"]]);
    holds("rm a2\\\n> f", &[&["rm", "a2"]]);
}

// COVERS FR-4.12 | negative
#[test]
fn a_separator_on_a_line_of_its_own_is_a_refusal() {
    for src in ["ls\n;", "ls\n; ls", "ls\n& ls", " \\\\\n\\\n; "] {
        refused(src);
    }
    holds("ls \\\n; ls", &[&["ls"], &["ls"]]);
}

// COVERS FR-5.1 | negative
#[test]
fn an_assignment_split_over_lines_is_not_the_name_of_a_program() {
    for src in ["A\\\n=1 rm x", "A\\\nB=1 rm x", "A+\\\n=1 rm x"] {
        if let Ok(parsed) = parse(src) {
            assert_eq!(commands(&parsed), [["rm", "x"]], "{src:?}");
        }
    }
}

// COVERS FR-4.26 | regression
#[test]
fn a_here_document_may_hold_any_character() {
    holds("cat <<E\n\u{e9} \u{2014} \u{1f600}\nE", &[&["cat"]]);
    holds(
        "cat <<E\n\u{e9}$(rm x)\u{e9}\\\u{e9}\nE",
        &[&["cat"], &["rm", "x"]],
    );
}

// COVERS FR-2.5 | regression
#[test]
fn a_parameter_is_read_where_the_grammar_blurs_it() {
    // Blanks before one inside quotes are given to it, `$$` at the end of a
    // word comes as two dollars, and `$12` as one name where it is `$1` and 2.
    for (src, want) in [
        ("echo \"a   $b\"", "$b"),
        ("echo \"$(a)   ${b:-c}\"", "${b:-c}"),
        ("echo a-$$", "$$"),
        ("echo $$", "$$"),
        ("echo b.$c-d", "$c"),
        ("echo 'a'/$b.tail", "$b"),
        ("echo $12", "$1"),
    ] {
        let parsed = parse(src).unwrap_or_else(|why| panic!("{src:?}: {why}"));
        assert_eq!(parsed.facts().node("ParamExp"), Some(want), "{src:?}");
    }
}

// COVERS FR-5.1 | regression
#[test]
fn a_word_left_out_of_the_tree_is_still_a_word() {
    // tree-sitter drops this `-` with no error and no missing node. Only
    // accounting for every byte of the command finds that it did.
    holds("python3 - 2>f", &[&["python3", "-"]]);
    holds("cat x - 2>f y", &[&["cat", "x", "-", "y"]]);
    holds("a | cat - 2>&1 | b", &[&["a"], &["cat", "-"], &["b"]]);
}

// COVERS FR-5.1 | regression
#[test]
fn an_escaped_blank_is_part_of_a_word_wherever_it_stands() {
    // tree-sitter takes one that begins a word for the space between two.
    holds("rm \\ x y", &[&["rm", "\\ x", "y"]]);
    holds("rm a\\\tb", &[&["rm", "a\\\tb"]]);
    holds("rm a\\ b", &[&["rm", "a\\ b"]]);
    holds("[ $a == b ]", &[&["[", "$a", "==", "b", "]"]]);
}

// COVERS FR-5.1 | regression
#[test]
fn a_dollar_quoted_word_is_one_word() {
    holds("echo $\"f\" a$'b'", &[&["echo", "$\"f\"", "a$'b'"]]);
}

// COVERS FR-4.26 | regression
#[test]
fn a_command_inside_single_brackets_is_found() {
    // tree-sitter reads `[ … ]` as one test. The shell runs `[`, and `&&`
    // inside it starts another command.
    holds("[ -f x ]", &[&["[", "-f", "x", "]"]]);
    holds("[ a && rm b ]", &[&["[", "a"], &["rm", "b", "]"]]);
}

// COVERS FR-4.26 | regression
#[test]
fn a_command_on_the_line_of_a_here_document_is_found() {
    holds("cat <<E | rm x\nb\nE", &[&["cat"], &["rm", "x"]]);
    holds("cat <<E && rm x\nb\nE", &[&["cat"], &["rm", "x"]]);
    holds("cat <<E\nb\nE\nrm x", &[&["cat"], &["rm", "x"]]);
    holds("cat <<A <<B\na\nA\nb\nB\nrm x", &[&["cat"], &["rm", "x"]]);
}

// COVERS FR-4.26 | regression
#[test]
fn a_command_inside_a_here_document_is_found() {
    holds(
        "cat <<E\n$(rm x) `ls`\nE",
        &[&["cat"], &["rm", "x"], &["ls"]],
    );
    holds("cat <<E\na \"$(rm x)\" b\nE", &[&["cat"], &["rm", "x"]]);
    holds("cat <<'E'\n$(rm x)\nE", &[&["cat"]]);
    holds("cat <<E\n\\$(rm x)\nE", &[&["cat"]]);
}

// COVERS FR-4.26 | property
#[test]
fn a_command_is_found_wherever_one_can_be_nested() {
    for src in [
        "echo ${x:-$(rm x)}",
        "echo \"${x:-$(rm x)}\"",
        "echo \"a ${x:-\"$(rm x)\"} b\"",
        "echo $((1 + $(rm x)))",
        "echo ${a[$(rm x)]}",
        "echo ${x/$(rm x)/b}",
        "echo ${x/b/$(rm x)}",
        "echo ${x#$(rm x)}",
        "echo ${x%%$(rm x)}",
        "echo ${x:$(rm x)}",
        "echo <(rm x)",
        "echo \"`rm x`\"",
    ] {
        match parse(src) {
            Ok(parsed) => assert_eq!(
                commands(&parsed).last().map(|c| c.join(" ")).as_deref(),
                Some("rm x"),
                "{src:?}"
            ),
            Err(why) => assert!(!why.message.is_empty()),
        }
    }
    for src in ["[[ a =~ $(rm x) ]]", "[[ a == $(rm x)* ]]", "a=($(rm x))"] {
        if let Ok(parsed) = parse(src) {
            assert_eq!(commands(&parsed), [["rm", "x"]], "{src:?}");
        }
    }
}

// COVERS FR-2.8 | regression
#[test]
fn a_prefix_keyword_covers_what_follows_it() {
    holds("time rm -rf /", &[&["rm", "-rf", "/"]]);
    holds("time -p rm x", &[&["rm", "x"]]);
    holds("time { rm x; }", &[&["rm", "x"]]);
    holds("coproc rm x", &[&["rm", "x"]]);
    holds("coproc N { rm x; }", &[&["rm", "x"]]);
    holds("time time rm x", &[&["rm", "x"]]);
    holds("\\time rm x", &[&["\\time", "rm", "x"]]);
    holds("A=1 time rm x", &[&["time", "rm", "x"]]);
}

// COVERS FR-5.7 | edge
#[test]
fn an_escaped_quote_does_not_move_where_a_string_ends() {
    // The grammar ends `$'…'` at the last quote it can, which would swallow
    // what stands between two of them.
    for src in ["echo $'a\\\\' ; rm x; echo 'b'", "echo $'a' 'b'"] {
        if let Ok(parsed) = parse(src) {
            let found = commands(&parsed);
            assert!(
                found.len() == 3 || found == [["echo", "$'a'", "'b'"]],
                "{found:?}"
            );
        }
    }
}

// COVERS FR-4.26 | regression
#[test]
fn a_here_document_ends_where_bash_ends_it() {
    // In an unquoted body Bash joins a continued line to the next before it
    // looks for the end, so each of these ends somewhere other than at the
    // first line that reads as the marker. What follows would go unjudged.
    for src in [
        "cat <<E\nE\\\n\nrm x\nE",
        "cat <<E1\nE\\\n1\nrm x\nE1",
        "cat <<-E1\n\tE\\\n1\nrm x\nE1",
        "cat <<-E1\n\tE\\\n\t1\nrm x\nE1",
        "cat <<A1 <<B\nA\\\n1\nB\nrm x\nA1\nB",
        "cat <<E\nx\\\nE\n: '\nE\nrm x\n'",
    ] {
        refused(src);
    }
    // Quoted, nothing is joined. An escaped backslash continues nothing.
    holds("cat <<'E'\nx\\\nE\nrm x", &[&["cat"], &["rm", "x"]]);
    holds("cat <<E\nx\\\\\nE\nrm x", &[&["cat"], &["rm", "x"]]);
    holds("cat <<E\nx\\\ny\nE\nrm x", &[&["cat"], &["rm", "x"]]);
}

// COVERS FR-2.8 | regression
#[test]
fn an_option_of_time_is_not_the_command_it_times() {
    for src in ["time -\\\np rm x", "time -- rm x", "time -p -- rm x"] {
        refused(src);
    }
    holds("time -p rm x", &[&["rm", "x"]]);
    holds("time rm -- x", &[&["rm", "--", "x"]]);
}
