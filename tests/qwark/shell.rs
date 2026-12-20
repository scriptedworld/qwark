//! What a command is read as.

use qwark::shell::{Facts, Kind, Parsed, known_flag, known_node, outline, parse};

fn read(src: &str) -> Parsed {
    parse(src).unwrap_or_else(|why| panic!("{src:?} did not parse: {why}"))
}

fn facts(src: &str) -> Facts {
    read(src).facts()
}

// COVERS FR-1.1 | positive
#[test]
fn bash_beyond_posix_is_read() {
    for src in [
        "[[ -f x ]] && echo y",
        "diff <(sort a) <(sort b)",
        "arr=(one two three)",
        "{ echo a; echo b; }",
        "grep x <<< \"$body\"",
    ] {
        read(src);
    }
}

// COVERS FR-1.2 | negative
#[test]
fn a_refusal_says_where_reading_stopped() {
    let why = parse("echo a )").expect_err("a stray parenthesis");
    assert_eq!((why.line, why.col), (1, 8));
    assert_eq!(why.src, "echo a )");
    assert!(why.to_string().starts_with("line 1 col 8: "), "{why}");
}

// COVERS FR-1.3 | edge
#[test]
fn a_truncated_command_is_told_from_a_malformed_one() {
    for (src, incomplete) in [
        ("echo \"abc", true),
        ("echo 'abc", true),
        ("cat a |", true),
        ("a &&", true),
        ("for f in a; do echo", true),
        ("echo $(ls", true),
        ("cat <<E\nx", true),
        ("echo a )", false),
    ] {
        let why = parse(src).expect_err(src);
        assert_eq!(why.incomplete, incomplete, "{src:?}: {why}");
    }
}

// COVERS FR-1.4 | positive
#[test]
fn a_node_gives_back_its_source_as_written() {
    let parsed = read("grep   \"a  b\"   'c'");
    let mut words = Vec::new();
    parsed.file.walk(&mut |node, _| {
        if node.kind == Kind::Word {
            words.push(parsed.text(node));
        }
    });
    assert_eq!(words, ["grep", "\"a  b\"", "'c'"]);
}

// COVERS FR-1.4 | edge
#[test]
fn a_node_of_another_command_has_no_text_here() {
    let other = read("a much longer command line entirely");
    assert_eq!(read("echo a").text(&other.file), "");
}

// COVERS FR-2.1 | positive
#[test]
fn one_gather_answers_for_every_fact() {
    let facts = facts("a | b && c > d $(e) &");
    for fact in [
        "pipe",
        "logical",
        "redirect",
        "substitution.command",
        "background",
    ] {
        assert!(facts.has(fact), "{fact}");
    }
}

// COVERS FR-2.1 | property
#[test]
fn every_occurrence_is_counted() {
    assert_eq!(facts("a > x 2> y >> z").count("redirect"), 3);
}

// COVERS FR-2.2 | property
#[test]
fn a_fact_records_every_level_it_satisfies() {
    for (src, parent, child) in [
        ("echo $(date)", "substitution", "substitution.command"),
        ("echo a > b", "redirect", "redirect.truncate"),
    ] {
        let facts = facts(src);
        assert!(facts.has(parent) && facts.has(child), "{src}");
    }
}

// COVERS FR-2.3 | positive
#[test]
fn redirections_are_told_apart_by_what_they_do() {
    for (src, want) in [
        ("echo a > f", "redirect.truncate"),
        ("echo a >| f", "redirect.truncate"),
        ("echo a &> f", "redirect.truncate"),
        ("echo a >> f", "redirect.append"),
        ("echo a &>> f", "redirect.append"),
        ("cat < f", "redirect.input"),
        ("echo a 2>&1", "redirect.dup"),
        ("cat <<E\nx\nE", "redirect.heredoc"),
        ("cat <<-E\n\tx\n\tE", "redirect.heredoc"),
        ("cat <<< x", "redirect.heredoc"),
    ] {
        let facts = facts(src);
        assert!(facts.has("redirect") && facts.has(want), "{src}");
    }
}

// COVERS FR-2.4 | negative
#[test]
fn a_pipe_is_not_a_logical_concatenation() {
    for (src, want, unwanted) in [
        ("a | b", "pipe", "logical"),
        ("a |& b", "pipe", "logical"),
        ("a && b", "logical", "pipe"),
        ("a || b", "logical", "pipe"),
    ] {
        let facts = facts(src);
        assert!(facts.has(want) && !facts.has(unwanted), "{src}");
    }
}

// COVERS FR-2.4 | positive
#[test]
fn the_operators_used_are_reported() {
    for (src, want) in [
        ("a | b", "|"),
        ("a |& b", "|&"),
        ("a && b", "&&"),
        ("a || b", "||"),
        ("a > f", ">"),
        ("a >> f", ">>"),
        ("a <<E\nx\nE", "<<"),
        ("a <<-E\nx\nE", "<<-"),
        ("a <<< x", "<<<"),
        ("[[ -f x ]]", "-f"),
    ] {
        assert!(facts(src).op(want).is_some(), "{src}");
    }
    let plain = facts("a | b");
    for op in ["&&", "||", ">", "<<"] {
        assert!(plain.op(op).is_none(), "{op}");
    }
}

// COVERS FR-2.5 | positive
#[test]
fn the_four_substitutions_are_named_apart() {
    for (src, want) in [
        ("echo $(date)", "substitution.command"),
        ("echo `date`", "substitution.command"),
        ("echo \"$(date)\"", "substitution.command"),
        ("diff <(a) <(b)", "substitution.process"),
        ("echo ${HOME}", "substitution.parameter"),
        ("echo $HOME", "substitution.parameter"),
        ("echo $((1 + 1))", "substitution.arithmetic"),
    ] {
        assert!(facts(src).has(want), "{src}");
    }
}

// COVERS FR-2.6 | edge
#[test]
fn a_wildcard_counts_only_where_the_shell_expands_one() {
    for (src, want) in [
        ("ls *", true),
        ("ls a?c", true),
        ("ls [ab]c", true),
        ("ls a\\*b*", true),
        ("grep \"*\" f", false),
        ("grep '*' f", false),
        ("ls a\\*b", false),
        ("ls a", false),
    ] {
        assert_eq!(facts(src).has("glob"), want, "{src}");
    }
}

// COVERS FR-2.7 | positive
#[test]
fn a_finding_carries_its_position_and_its_text() {
    let facts = facts("echo a > out.log");
    let found = facts.first("redirect.truncate").expect("a redirection");
    assert_eq!((found.line, found.col), (1, 8));
    assert_eq!(found.text, "> out.log");
}

// COVERS FR-2.7 | negative
#[test]
fn a_plain_command_establishes_nothing() {
    let facts = facts("git status");
    assert!(facts.names().is_empty() && facts.first("pipe").is_none());
    assert_eq!(facts.count("pipe"), 0);
}

// COVERS FR-2.7 | property
#[test]
fn a_vocabulary_quotes_the_source_of_the_first_occurrence() {
    assert_eq!(facts("rm $HOME/x").node("ParamExp"), Some("$HOME"));
    let redirects = facts("a > first >> second");
    assert_eq!(redirects.node("Redirect"), Some("> first"));
}

// COVERS FR-2.8 | positive
#[test]
fn every_command_form_carries_a_fact() {
    for (src, want) in [
        ("time rm x", "time"),
        ("time -p rm x", "time"),
        ("coproc foo", "coproc"),
        ("coproc NAME { ls; }", "coproc"),
        ("export PATH=/tmp/evil", "declaration"),
        ("declare -x A=b", "declaration"),
        ("readonly PATH=/tmp", "declaration"),
        ("((x=1))", "arithmetic"),
        ("let x=1", "arithmetic"),
        ("{ ls; }", "block"),
        ("(ls)", "subshell"),
        ("f() { ls; }", "function"),
        ("sleep 1 &", "background"),
        ("! false", "negation"),
    ] {
        let facts = facts(src);
        assert!(facts.has(want), "{src}: {:?}", facts.names());
    }
}

// COVERS FR-2.8 | positive
#[test]
fn the_flags_a_statement_carries_are_reported() {
    assert!(facts("sleep 1 &").flag("Background").is_some());
    assert!(facts("! false").flag("Negated").is_some());
    let plain = facts("ls");
    for flag in ["Background", "Negated", "Coprocess", "Disown"] {
        assert!(plain.flag(flag).is_none(), "{flag}");
    }
}

// COVERS FR-2.9 | regression
#[test]
fn a_statement_with_no_command_name_is_still_addressable() {
    for src in ["time rm x", "((x=1))", "let x=1", "coproc foo"] {
        assert!(!facts(src).names().is_empty(), "{src}");
    }
}

// COVERS FR-2.8 | negative
#[test]
fn a_brace_group_is_not_an_arithmetic_command() {
    let (group, sum) = (facts("{ ls; }"), facts("((x=1))"));
    assert!(group.node("Block").is_some() && group.node("ArithmCmd").is_none());
    assert!(sum.node("ArithmCmd").is_some() && sum.node("Block").is_none());
}

// COVERS FR-4.5 | negative
#[test]
fn a_name_that_maps_to_nothing_is_not_known() {
    for name in ["CallExpr", "Redirect", "TimeClause", "DeclClause", "Block"] {
        assert!(known_node(name), "{name}");
    }
    for name in ["Wibble", "callexpr", "", "Command", "TestDecl", "BraceExp"] {
        assert!(!known_node(name), "{name}");
    }
    assert!(known_flag("Negated") && known_flag("Disown") && !known_flag("Wibble"));
}

// COVERS FR-3.1 | positive
#[test]
fn the_outline_names_every_node_type_the_rules_cite() {
    for (name, src) in [
        ("ArithmCmd", "((x=1))"),
        ("ArithmExp", "echo $((1+1))"),
        ("Assign", "A=1 ls"),
        ("Block", "{ ls; }"),
        ("CaseClause", "case x in a) ls;; esac"),
        ("CmdSubst", "echo $(ls)"),
        ("CoprocClause", "coproc ls"),
        ("DeclClause", "declare -x A=1"),
        ("ForClause", "for x in a; do ls; done"),
        ("ForClause", "for ((i=0;i<3;i++)); do ls; done"),
        ("FuncDecl", "f() { ls; }"),
        (
            "IfClause",
            "if true; then ls; elif false; then a; else b; fi",
        ),
        ("LetClause", "let x=1"),
        ("ParamExp", "echo $HOME"),
        ("ProcSubst", "diff <(ls) b"),
        ("Redirect", "ls > a"),
        ("Subshell", "(ls)"),
        ("TestClause", "[[ -f a ]]"),
        ("TimeClause", "time ls"),
        ("WhileClause", "while true; do ls; done"),
    ] {
        let got = outline(&read(src));
        assert!(got.contains(&format!(" {name} ")), "{name}:\n{got}");
    }
}

// COVERS FR-3.1 | positive
#[test]
fn the_outline_is_the_tree_line_by_line() {
    let want = "\
File                                        │ cat a | grep b > c
  Stmt                                      │ cat a | grep b > c
    BinaryCmd                               │ cat a | grep b > c   op=|
      Stmt                                  │ cat a
        CallExpr                            │ cat a
          Word                              │ cat
            Lit                             │ cat
          Word                              │ a
            Lit                             │ a
      Stmt                                  │ grep b > c
        CallExpr                            │ grep b
          Word                              │ grep
            Lit                             │ grep
          Word                              │ b
            Lit                             │ b
        Redirect                            │ > c   op=>
          Word                              │ c
            Lit                             │ c
";
    assert_eq!(outline(&read("cat a | grep b > c")), want);
}

// COVERS FR-3.1 | positive
#[test]
fn the_outline_says_what_tells_nodes_of_one_type_apart() {
    for (src, want) in [
        ("a | b", "op=|"),
        ("a >> f", "op=>>"),
        ("echo $HOME", "param=HOME"),
        ("X=1 echo", "name=X"),
        ("declare -x A=1", "name=A"),
        ("f() { echo; }", "name=f"),
        ("sleep 1 &", "background"),
        ("! false", "negated"),
        ("echo `date`", "backquotes"),
        ("[[ -f x ]]", "op=-f"),
    ] {
        let got = outline(&read(src));
        assert!(got.contains(want), "{src}:\n{got}");
    }
}

// COVERS FR-3.1 | edge
#[test]
fn a_long_node_is_cut_and_stays_on_one_line() {
    let got = outline(&read(&format!("echo {}", "word ".repeat(120))));
    assert!(got.contains('…'));
    assert!(got.lines().all(|line| line.chars().count() <= 120), "{got}");
    let heredoc = outline(&read("cat <<E\nline one\nline two\nE"));
    assert!(heredoc.lines().all(|l| !l.trim().is_empty()), "{heredoc}");
}
