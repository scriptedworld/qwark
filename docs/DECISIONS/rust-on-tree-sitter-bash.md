# Rust, on tree-sitter-bash

qwark is rewritten in Rust, reading commands with tree-sitter and the
tree-sitter-bash grammar. This overrides `go-because-of-os-root.md` and the
conclusion of `what-the-two-parsers-actually-give.md`, whose measurements were
the list of what to look out for.

**The Rust build replaced the Go one, whose source is deleted.** What follows
about the Go build is what this one was held to before the switch. The last
commit with the Go source and the comparison tools is the parent of the one that
removed them.

    tree-sitter       0.27.2     both held to the exact version in Cargo.toml:
    tree-sitter-bash  0.25.1     a new one is a change of parser

## The names are qwark's own

A rule file says `TimeClause` and `Block`. Those were the Go parser's names for
its nodes, and they are now qwark's vocabulary, so no rule file changes. The
Rust build makes a tree of its own in those names and every rule reads that.

A name no mapping produces is refused at load. That refuses five names the Go
build accepts, `BraceExp`, `Expansion`, `Replace`, `Slice` and `TestDecl`, which
no Bash command produces in either build.

## A tree proves nothing until every byte is accounted for

tree-sitter returns a tree for anything. Looking for `ERROR` and `MISSING` nodes
is necessary and is not enough. `python3 - 2>f` comes back with no error of
either kind and without the `-`: the word is in no node. So a command is read
only when all of these hold, and is refused otherwise:

- no node is an error or is missing;
- every byte is in a node, or is a blank, a newline or a continued line;
- every node is of a kind the mapping names;
- every literal holds nothing the shell would act on, checked against the text
  by code that does not use the grammar;
- a quoted run ends at its first closing quote, and a comment begins a word;
- a block holds a command, a `[[ … ]]` is one condition made with Bash's own
  operators, and the brackets of an index pair. The grammar is looser than Bash
  on all three and marks none of them as an error;
- the text is UTF-8 with no control character but tab and newline;
- it is read within two seconds, and nests no deeper than 150 nodes.

A panic is caught and exits 2. The depth limit is there because a stack that runs
out cannot be caught: it kills the process, and only the `|| exit 2` of the
registration answers for that.

## How the hard forms are mapped

Three of them are put right in the text and not in the tree. The piece is
replaced by as many bytes of something the grammar reads as Bash does, what stood
there is remembered, and the text is read again. Offsets never move. Whatever was
replaced has to be met again where a command can stand, or the command is
refused.

| Form | What tree-sitter makes of it | What is done |
|---|---|---|
| `time`, `coproc` | a command of that name | blanked; the statement after it goes inside a `TimeClause` or `CoprocClause` |
| `let x=1` | a command of that name | a `LetClause`; each argument is read again as `((x=1))` |
| `[ a ]` | a test | the `[` is read as a command word, which it is, so `[ a && rm b ]` is two commands |
| `{ }` and `(( ))` | both `compound_statement` | told apart by the opening token |
| `&` | a sibling of the statement | a flag on the statement before it |
| `! a \| b` | the `!` on `a` | moved to the whole pipeline |
| `cat x > f y` | `y` a second destination | an argument of `cat` |
| `a && b > f c` | the redirection on the whole list | given to `b`, and `c` with it |
| here-documents | the rest of the line inside the here-document | the body is found by qwark and blanked, the operator read as `<`, and expansions in the body read one by one |
| `a\` newline `b` | two words | one word |
| `rm \ x`, `python3 - 2>f` | the escaped blank, or the `-`, in no node | a word |
| `$"f"`, `a-$$`, `b.$c` | a bare `$` and something after it | put back together |

Words are the general case of the last four. The grammar's idea of where a word
ends is not used at all: pieces that touch are one word, which is the shell's own
rule.

## Where the two differ

`scripts/compare-builds.py` gave both builds the same payloads and compared the
exit status, the decision, the reason word for word and what each wrote to its
log. Over the shipped cases, a list of awkward commands and 6,000 real ones,
nothing the Go build refused was let through.

Random commands found what those did not. Bash closes up a continued line before
it looks for keywords, expansions and comments, and a command behind one could go
unjudged. Two such shapes got past the Go build as well, so comparing the two
could not show them: judging a split command against the same command closed up
did. Both are refused here: a `$` at the end of a continued line, and a `#` that
continues a word.

`let x | f` is a pipe, as Bash has it, where the Go build read arithmetic.

What the Rust build refuses and the Go build allows, under rules that do not
refuse it for something else:

| Command | Why |
|---|---|
| `cat x <>f` | parser limit: the grammar has no `<>` |
| `echo $'a\\' 'b'` | parser limit: the grammar ends `$'…'` at the last quote it can |
| `echo $é` | parser limit |
| `1A=1 rm x` | parser limit: read as an assignment, where Bash runs `1A=1` |
| `rm x　y`, with a Unicode space | parser limit: the grammar splits words there and Bash does not |
| a `\` as the last byte | parser limit |
| `else rm x` | Bash refuses it too, and the Go parser does not |

Both refuse, and only the Go build can read it: extended globs such as
`ls !(a|b)`, `! { ls; }`, `coproc N (ls)`, `time -p` alone, `A=([a]=1)`, `$()`,
`let x=1<<2`, a backslash inside backquotes, a single quote holding a `$` inside
`${x:-…}`, and anything past the depth limit, which a chain of some 150 `&&`
reaches. These get the parser's reason where the Go build names a rule.

Where neither can read a command, each says so in its own parser's words, with
the line and column.

Outside the parser:

- A key in a rule file that differs from a known one only in case is refused at
  load. The Go build reads `Absent` as `absent`; passing over it would turn the
  clause round.
- A pattern in a form only one of the two regular expression engines has is
  refused at load. `\d`, `\w`, `\s` and `\b` keep their ASCII meaning.
- A payload with a key given twice, or that is not UTF-8, exits 2.
- `qwark ast --debug` prints this build's nodes and not the Go structs.

## What a call costs

One whole hook call with the live rule set: start, load the rules, judge, record,
answer. `scripts/measure-hook.py` took these from release builds pinned to one
processor and taking turns, 300 calls each.

| | Go | Rust |
|---|---|---|
| median time | 2.0 ms | 2.5 ms |
| instructions | 12.6 million | 15.5 million |
| peak memory | 4.6 MiB | 6.0 MiB |
| size of the binary | 5.7 MB | 5.0 MB |

The Rust build is the slower by about a quarter. A refused command and one with a
here-document cost within a tenth of these. The machine was not idle: the load was
between 2.7 and 2.9 on twelve processors. A second run on another core gave the
same figures, and the instructions do not depend on the load.
