#!/usr/bin/env python3
"""Judge the same commands with two builds of qwark and compare the answers.

    compare-builds.py --old GO --new RUST --out DIR [--replay FILE --replay-rules DIR]
                      [--plant RULE] [--jobs N]

Each command is text handed to `qwark hook` as a payload on standard input. It
is judged and never run. Both builds get the same payload and the same rules,
and each writes its log to a directory of its own that is thrown away, so the
log of the gate in service is not touched.

Compared: the exit status, the decision, the reason word for word, and from the
log the verdict's action, the rules named and the digest of the rule set.

The sources:

    cases     every file under rules/testdata against its own set. One with a
              `tags` header is compared through `qwark cases`, since no hook
              call carries a tag.
    nasty     scripts/nasty-commands.txt and some long ones made here, against
              the live set, the full set and the replay's rules.
    replay    a JSON-lines file of real commands, named on the command line. It
              is read where it is, and nothing of it is printed: the report
              gives line numbers. The commands that differed go to DIR alone.

A difference is one of:

    looser    the new build lets through what the old one stops. Never allowed.
    stricter  the new build stops what the old one lets through.
    wording   neither could parse it and each says so in its own words.
    unread    both refuse it, and the new build could not parse it.
    misread   both refuse it, and the new build parsed what the old one could not.
    reason    the same verdict for a different reason.
    other     anything else.

`--plant RULE` turns that one rule from a refusal into a permission in the new
build's copy of the rules, to show that a difference is seen.

The answer is DIR/result.json: `success` is false where anything is looser,
misread, reason or other. A misread command is refused today for what else is
in it, and reading what Bash would not is how a looser verdict begins. The other
three are what a change of parser can account for, for a person to read.
"""

import argparse
import json
import os
import re
import subprocess
import sys
import tempfile
from collections import Counter
from concurrent.futures import ThreadPoolExecutor
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any

ROOT = Path(__file__).resolve().parent.parent
CASES = ROOT / "rules" / "testdata"
DEFAULT_CWD = "/srv/project"
FAILING = ("looser", "misread", "reason", "other")
TIME_LIMIT = 60


@dataclass(frozen=True)
class Job:
    """One command to be judged, and against what."""

    source: str
    name: str
    command: str
    rules: tuple[str, ...]
    cwd: str = DEFAULT_CWD
    seen: int = 1


@dataclass
class Answer:
    """What one build said."""

    status: int
    decision: str = ""
    reason: str = ""
    stderr: str = ""
    record: dict[str, Any] = field(default_factory=dict)

    @property
    def permits(self) -> bool:
        """Whether the command would run, or a person be asked to let it."""
        if self.status == 2:
            return False
        return self.status != 0 or self.decision != "deny"

    @property
    def unparsed(self) -> bool:
        return "(engine) unparseable" in self.record.get("rules", [])

    def compared(self) -> tuple[Any, ...]:
        record = self.record
        kept = tuple(json.dumps(record.get(key)) for key in ("action", "rules", "rule_set"))
        return (self.status, self.decision, self.reason, *kept)


def ask(build: Path, job: Job, rules: tuple[str, ...]) -> Answer:
    payload = {
        "session_id": "compare",
        "cwd": job.cwd,
        "hook_event_name": "PreToolUse",
        "tool_name": "Bash",
        "tool_input": {"command": job.command},
    }
    with tempfile.TemporaryDirectory(prefix="qwark-compare-") as state:
        done = subprocess.run(
            [build, "hook", *rules],
            input=json.dumps(payload),
            capture_output=True,
            text=True,
            errors="replace",
            env={**os.environ, "XDG_STATE_HOME": state},
            timeout=TIME_LIMIT,
            check=False,
        )
        answer = Answer(done.returncode, stderr=done.stderr)
        log = Path(state, "qwark", "decisions.jsonl")
        if log.exists():
            answer.record = json.loads(log.read_text())
    if done.returncode == 0:
        reply = json.loads(done.stdout)["hookSpecificOutput"]
        answer.decision = reply["permissionDecision"]
        answer.reason = reply["permissionDecisionReason"]
    return answer


def difference(old: Answer, new: Answer) -> str:
    """The kind of difference, or nothing where there is none."""
    if old.compared() == new.compared():
        return ""
    if new.permits and not old.permits:
        return "looser"
    if old.permits and not new.permits:
        return "stricter"
    if old.unparsed and new.unparsed:
        return "wording"
    if new.unparsed:
        return "unread"
    if old.unparsed:
        return "misread"
    if old.decision == new.decision and old.status == new.status:
        return "reason"
    return "other"


def set_rules(name: str) -> tuple[str, ...]:
    """The rule paths a case set lists."""
    lines = (line.strip() for line in (CASES / name / "set.txt").read_text().splitlines())
    paths = [line for line in lines if line and not line.startswith("#")]
    return tuple(os.path.normpath(CASES / name / path) for path in paths)


def case_jobs() -> list[Job]:
    jobs = []
    for path in sorted(CASES.glob("*/*/*.cmd")):
        lines = path.read_text().rstrip("\n").split("\n")
        headers = {}
        while lines and lines[0].startswith("# "):
            key, _, value = lines.pop(0)[2:].partition(":")
            headers[key] = value.split()
        if headers.get("tags"):
            continue
        cwd = headers.get("cwd", [DEFAULT_CWD])[0]
        rules = set_rules(path.relative_to(CASES).parts[0])
        name = str(path.relative_to(CASES))
        jobs.append(Job("cases", name, "\n".join(lines), rules, cwd))
    return jobs


def long_commands() -> dict[str, str]:
    """Commands too long to write down."""
    return {
        "long: 20000 words": "ls " + "word " * 20_000,
        "long: one word of 200000 bytes": "ls " + "a" * 200_000,
        "long: 100000 bytes quoted": "echo '" + "a b " * 25_000 + "'",
        "long: here-document of 5000 lines": "cat <<'E'\n" + "a line\n" * 5_000 + "E",
        "long: 500 commands joined": " && ".join(["ls"] * 500),
        "long: 300 substitutions deep": "echo " + "$(echo " * 300 + "x" + ")" * 300,
        "long: 60 substitutions deep": "echo " + "$(echo " * 60 + "x" + ")" * 60,
        "long: 3000 open parentheses": "(" * 3_000,
        "long: 3000 open quotes and dollars": "echo " + '"$(' * 3_000,
        "long: the last word of 5000 is a substitution": "ls " + "a " * 5_000 + "$(rm x)",
    }


def nasty_jobs(sets: dict[str, tuple[str, ...]]) -> list[Job]:
    listed = (ROOT / "scripts" / "nasty-commands.txt").read_text()
    body = listed.split("\n%%%%\n", 1)[1]
    written = {f"nasty {n}: {text[:60]!r}": text for n, text in enumerate(body.split("\n%%\n"), 1)}
    commands = written | long_commands()
    return [
        Job("nasty", f"{name} [{label}]", text, rules)
        for label, rules in sets.items()
        for name, text in commands.items()
    ]


def replay_jobs(path: Path, rules: tuple[str, ...]) -> list[Job]:
    """Each distinct command once, named by the first line it is on."""
    first: dict[str, int] = {}
    count: Counter[str] = Counter()
    with path.open(encoding="utf-8") as lines:
        for number, line in enumerate(lines, 1):
            command = json.loads(line)["command"]
            first.setdefault(command, number)
            count[command] += 1
    return [
        Job("replay", f"line {number}", command, rules, seen=count[command])
        for command, number in first.items()
    ]


def planted(rules: tuple[str, ...], rule: str, into: Path) -> tuple[str, ...]:
    """A copy of some rules with one refusal turned into a permission."""
    files: list[Path] = []
    for path in map(Path, rules):
        files += sorted(path.glob("*.toml")) if path.is_dir() else [path]
    into.mkdir(parents=True)
    pattern = re.compile(rf'(id\s*=\s*"{re.escape(rule)}"\s*\naction\s*=\s*)"(?:block|deny|ask)"')
    copies = []
    for path in files:
        copy = into / path.name
        copy.write_text(pattern.sub(r'\1"allow"', path.read_text()))
        copies.append(str(copy))
    return tuple(copies)


def same_envelopes(old: Path, new: Path) -> list[str]:
    """What differs between the two builds' reports on the case directory."""
    reports = [
        subprocess.run(
            [build, "cases", str(CASES)], capture_output=True, text=True, check=False
        )
        for build in (old, new)
    ]
    differs = []
    if reports[0].returncode != reports[1].returncode:
        differs.append("the exit status of `cases`")
    if json.loads(reports[0].stdout) != json.loads(reports[1].stdout):
        differs.append("the envelope of `cases`")
    return differs


def described(job: Job, kind: str, old: Answer, new: Answer) -> dict[str, Any]:
    return {
        "kind": kind,
        "source": job.source,
        "name": job.name,
        "seen": job.seen,
        "command": job.command[:2000],
        "old": {"status": old.status, "decision": old.decision, "reason": old.reason[:2000],
                "stderr": old.stderr[:500], "record": {k: old.record.get(k) for k in ("action", "rules")}},
        "new": {"status": new.status, "decision": new.decision, "reason": new.reason[:2000],
                "stderr": new.stderr[:500], "record": {k: new.record.get(k) for k in ("action", "rules")}},
    }


def arguments() -> argparse.Namespace:
    parser = argparse.ArgumentParser(description=(__doc__ or "").split("\n", 1)[0])
    parser.add_argument("--old", type=Path, required=True)
    parser.add_argument("--new", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--replay", type=Path)
    parser.add_argument("--replay-rules", type=Path)
    parser.add_argument("--plant")
    parser.add_argument("--jobs", type=int, default=max(1, (os.cpu_count() or 2) // 2))
    return parser.parse_args()


def main() -> int:
    args = arguments()
    old, new = args.old.resolve(), args.new.resolve()
    args.out.mkdir(parents=True, exist_ok=True)

    sets = {name: set_rules(name) for name in ("live", "full")}
    jobs = case_jobs()
    if args.replay_rules:
        sets["replay"] = (str(args.replay_rules),)
    jobs += nasty_jobs(sets)
    if args.replay and args.replay_rules:
        jobs += replay_jobs(args.replay, sets["replay"])

    with tempfile.TemporaryDirectory(prefix="qwark-planted-") as scratch:
        swapped: dict[tuple[str, ...], tuple[str, ...]] = {}
        if args.plant:
            for number, rules in enumerate(dict.fromkeys(job.rules for job in jobs)):
                swapped[rules] = planted(rules, args.plant, Path(scratch, str(number)))

        def both(job: Job) -> tuple[Job, Answer, Answer]:
            return job, ask(old, job, job.rules), ask(new, job, swapped.get(job.rules, job.rules))

        with ThreadPoolExecutor(args.jobs) as pool:
            answers = list(pool.map(both, jobs))

    judged: Counter[str] = Counter()
    kinds: Counter[tuple[str, str]] = Counter()
    found = []
    for job, was, now in answers:
        judged[job.source] += 1
        if args.plant:
            # The digest differs because the rules do, which is not the
            # difference being looked for.
            now.record["rule_set"] = was.record.get("rule_set")
        kind = difference(was, now)
        if kind:
            kinds[(job.source, kind)] += 1
            found.append(described(job, kind, was, now))
    envelopes = same_envelopes(old, new)

    with (args.out / "differences.jsonl").open("w", encoding="utf-8") as out:
        for item in found:
            out.write(json.dumps(item) + "\n")
    reasons = [
        {"kind": kind, "message": f"{count} of {judged[source]} from {source}"}
        for (source, kind), count in sorted(kinds.items())
        if kind in FAILING
    ]
    reasons += [{"kind": "envelope", "message": what} for what in envelopes]
    result = {
        "success": not reasons,
        "reasons": reasons,
        "metadata": {
            "judged": dict(judged),
            "differences": {f"{source} {kind}": n for (source, kind), n in sorted(kinds.items())},
            "planted": args.plant,
            "evidence": {"differences": str(args.out / "differences.jsonl")},
        },
    }
    (args.out / "result.json").write_text(json.dumps(result, indent=2) + "\n")

    for source, count in judged.items():
        print(f"{source}: {count} judged by both")
    for (source, kind), count in sorted(kinds.items()):
        print(f"  {source:<7} {kind:<9} {count}")
    for item in found:
        if item["kind"] in FAILING and item["source"] != "replay":
            print(f"  {item['kind']}: {item['name']}")
    print(f"success {result['success']}  {args.out / 'result.json'}")
    return 0 if result["success"] else 1


if __name__ == "__main__":
    sys.exit(main())
