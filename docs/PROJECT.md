# qwark

A `PreToolUse` hook for Claude Code that decides whether a proposed Bash command
may run. It takes the tool call on stdin, parses the command the way a shell
would, judges it against declared rules, and answers with a decision.

It is written in Rust and reads commands with tree-sitter-bash.
`docs/DECISIONS/rust-on-tree-sitter-bash.md` says why, how each form is mapped,
and how it was held to the Go build it replaced. The shape of the new rule set is
`docs/PROPOSALS/a-tree-of-declared-commands.md` and
`docs/PROPOSALS/the-format-for-phases-one-and-two.md`. Read those before
building anything new here, and read this file for anything that runs now.

## What it is for

*"remember this is ALL about controlling what an Agent can run."*

qwark is a containment tool and its subject is an agent: a process that may be
careless, may be wrong about what a command does, and in the limit may be working
against the person who ran it.

So when qwark cannot account for something, it refuses. Unparseable command:
denied. Unparseable rule file: no Bash at all. Undeclared command: denied.
Undeclared option: denied. A word whose value is not fixed by its text: refused,
never guessed at.

Declaring every command is a smaller job than it looks: *"you don't use that many
tools."*

### Where it sits against the build tooling

qwark is not part of the quality tooling this project is gated by. It is a
consumer of it like any other project, and it gates the agent doing the work,
not the work itself.

## Layout

    src/main.rs         the entry point, one statement
    src/shell/          parse as Bash; gather every fact in one walk
    src/command/        ordinals, escape resolution, option decomposition
    src/rules/          TOML loading, validation, the evaluator
    src/gate.rs         the join: a rule set and a request become a decision
    src/hook.rs         the PreToolUse contract; every path ends in a decision
    src/cli.rs          ast, facts, rules, judge, hook
    src/reach.rs        blast-radius containment
    src/repo.rs         which branch is checked out, without running git
    src/audit.rs        the decision log, one JSON object per line
    src/suite.rs        the shipped rules against their cases
    tests/qwark/        the tests, one module to a part
    rules/              the shipped rule set, in five files plus declarations
    install/            the settings fragment that registers the hook
    docs/               this file, and one file per decision, lesson, pattern

`REQUIREMENTS.md` and `SUPPRESSIONS` are deliberately single files at the root,
and not directories. *The split is pending* below says why.

## The gate

    just checks

The gate runs through `bolt`, a quality-gate runner that executes a named jig
against a directory and writes a result file. It is a separate and unpublished
project, so a clone with no siblings runs `cargo test` and reviews the rest.

Three jigs: common-quality, rust-std-quality and secrets. After them the shipped
rules are judged against their cases. Every part runs whatever the one before it
said, and the recipe
fails if any did. Each verdict is read out of `result.yaml`, so a green line is
a quoted artifact and not an exit status.

`just test`, `just coverage`, `just format-check`, `just build`, `just install`
and `just leak-scan` run the pieces alone. `just --list` is the whole interface.

**Read `result.yaml` in the stamped run directory. Never the exit status.** bolt
has exited 0 on a run whose artifact said `success: false`, and it exits 1 when
it could not carry the run out at all, which is a different claim from a check
having failed.

Then read the `kind` on each reason, because a failure has two meanings. A tool
said no, or bolt could not run it, and only the second indicts the gate instead
of the tree. The two vocabularies are disjoint in bolt's source: `nonzero-exit`
is emitted in one place, `src/run.rs`, while folding a task's exit status, and
the refusal kinds (`base-missing`, `jig-unreadable`, `unknown-placeholder`,
`task-without-command` and the rest) live in `src/error.rs` and never appear
there. So the test is which file the kind comes from, not whether the message
reads sensibly.

A third kind, `time-limit`, is neither, and bolt withholds `nonzero-exit` for it
deliberately: a task its own limit killed never reaches the fold, because that
status is bolt's signal and not an answer the tool gave. Synthesising one would
report the kill twice, the second time as an exit nobody produced.

A killed task still fails, and still writes an envelope. `timed_out` in
`src/run.rs` writes `success: false` with the limit reason first and then
extends it with whatever the partial run had already reported, so a tool that
found forty problems before hanging keeps all forty. A timed-out run cannot
read as a pass, because what it did not reach is exactly what is unknown about
it.

The general form is bolt's FR-6.1a: it reaches a verdict itself only where no
adapter result is available to take, and each case says so where it arises.
Reading the kind is how a caller tells which happened.

The composition is one jig per run, not an overlay. The CLI is
`bolt <jig> <directory>`, with flags before the positionals, and has no
`-c a -c b` form. How the two quality jigs should compose is unsettled, and it is a
question for the tooling, not for this repository.

**`main()` is measured, not excluded.** Hard rule 5. `tests/qwark/binary.rs` runs
the built binary, and the coverage the jig reads includes what that run reached.

The secrets jig passes. It takes a `.secrets.baseline` when one exists and scans
`git ls-files` when none does, so this tree needs no baseline. The recipe is
`leak-scan` and not `secrets`, because a recipe named `secrets` can be read by
detect-secrets as a key whose value is the line beneath it, and a project then
fails its own leak check on the recipe that runs it.

Every requirement held to coverage has a test, every test cites a requirement
`REQUIREMENTS.md` defines, and the open questions are exempt instead of counted
against it. The traceability task prints the figures; take them from a run, not
from here.

### The jig files are links, and that is why a clone is missing them

The jig definitions, the adapters and the checker scripts are symlinks into a
sibling checkout. Ten of them, and this is how to see that they all resolve:

    for f in bin/*.py adapters/*/*.py config/*.yml bolt.*.yaml; do
      [ -e "$f" ] && echo "ok   $f" || echo "BROKEN $f"
    done

They are gitignored. A tracked symlink stores its target path as content, which
would encode where the sibling happens to sit, and in a built image the same
files arrive from the layer beneath, so a committed copy would be a third
statement of one thing.

### The split is pending, and this is why

`test-traceability.py --requirements <DIR>` dies with an unhandled
`IsADirectoryError`, and `suppression-register.py` takes a single path. Both gate
this repository.

So `docs/REQUIREMENTS/` and `docs/SUPPRESSIONS/` are not here yet, because
splitting a gated file into a directory turns a passing task into a crashing one.
`LESSONS`, `PATTERNS` and `DECISIONS` gate nothing, and they use the directory
layout already.

`docs/MOCKS/` is absent because nothing is mocked, and `SUPPRESSIONS` carries no
pragmas: `grep -rnE '#!?\[(allow|expect)' src tests` returns nothing.

## The chain, and how it is enforced

    docs/DECISIONS/  ->  REQUIREMENTS.md  ->  the tests
      why                what must be true     COVERS names the requirement

Every test states which requirement it discharges, in a comment immediately
above it:

    // COVERS FR-2.4 | negative

Kinds: `positive`, `negative`, `edge`, `property`, `regression`. The
`traceability` task fails a test that cites nothing, and one that cites a
requirement `REQUIREMENTS.md` never defined, so renaming a requirement means
fixing every test that cites it.

A requirement marked `[?]` is an open question. It carries no test, and the
checker holds only settled requirements to one.

## Conventions particular to this repository

- Tests live in `tests/qwark/`, exercising the public API.
- Tests are held to the same bar as the code. No exemption from the length or
  complexity limits. A table that has outgrown the length limit wants splitting
  into several.
- Doc comments say why. The what is in the code underneath them.
- No path reaches outside this directory except the jigs, which are
  configuration and not code.

## What is not done

`NEXT_STEPS.md` carries the detail.

qwark gates this repository, and what that costs is measured, not predicted. The
hook in `.claude/settings.local.json` is live, and the tree is workable because
the loaded set is shape, inline programs, wrappers and git in place: a session
commits, builds and runs the gate, and only compound shapes, `-c`-style
programs, commands like `env` and `git -C` are refused.

With declarations required and almost nothing declared, the gate refuses `ls`,
`cat`, `find`, `grep`, `go`, `bolt`, `git add -N` and `git commit -F`, most of
them at `declared commands only`. That is the shape of a half-declared table and
not a verdict on the design, and it is why the declaration work is sized by
command plus option set.

Installing the full source set would still cost nine commands, listed in
`NEXT_STEPS.md` under *What installing the source set costs*. Four of them are
how qwark is built and gated, they are deny rules that no amount of declaration
reaches, and the `cwd` clause is the mechanism that resolves it. `qwark judge`
is not among them: `allow-trying-a-rule` permits it, so trying a rule before
trusting it works from inside the tree the gate protects.

**Two properties of the registration matter more than they look.** A change to an
existing hook takes effect on the very next command, with no restart. And
`permissions.deny` naming `settings.local.json` itself removes the documented
escape from anything but a person: deleting the `hooks` key with the Edit tool
stops being available to the session that needs it.

Getting out needs no Bash and no root: move `.claude/settings.local.json` aside,
which is a person's command when the gate is wedged and the session's own Edit
otherwise.
