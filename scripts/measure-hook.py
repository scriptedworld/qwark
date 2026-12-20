#!/usr/bin/env python3
"""Measure one hook call by each of two builds of qwark.

    measure-hook.py --old GO --new RUST [--runs N] [--cpu N] [--out FILE]

A call is the whole of it: the process starts, loads the live rule set, reads
one payload, judges it, records it and answers. Both builds run on one CPU and
take turns, so whatever else the machine does falls on both. Each writes its log
to a directory that is thrown away.

Time comes from the kernel's account of each process. Peak memory comes from
/usr/bin/time, which is small: the kernel counts what starts a process towards
that process's peak, and this interpreter is larger than either build. The
instructions come from `perf stat`, in runs of their own, since perf's own start
would otherwise be in the time. Where perf cannot be used they are left out.

The load is read first, and nothing is measured where it is over --busy. It is
kept with the result, before and after.
"""

import argparse
import json
import os
import shutil
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path
from typing import Any

ROOT = Path(__file__).resolve().parent.parent
LIVE = ROOT / "rules" / "testdata" / "live"
COMMANDS = {
    "plain": "git status",
    "refused": "cat $HOME/x > y",
    "heredoc": "git commit -F - <<'E'\na title\n\na body of a few words\nE",
}


def rules() -> list[str]:
    lines = (line.strip() for line in (LIVE / "set.txt").read_text().splitlines())
    return [os.path.normpath(LIVE / line) for line in lines if line and not line.startswith("#")]


def once(argv: list[str], payload: bytes, env: dict[str, str]) -> tuple[float, float]:
    """Wall and processor time in milliseconds."""
    with tempfile.TemporaryFile() as stdin, tempfile.TemporaryFile() as out:
        stdin.write(payload)
        stdin.seek(0)
        files = [
            (os.POSIX_SPAWN_DUP2, stdin.fileno(), 0),
            (os.POSIX_SPAWN_DUP2, out.fileno(), 1),
        ]
        began = time.perf_counter_ns()
        pid = os.posix_spawn(argv[0], argv, env, file_actions=files)
        _, status, used = os.wait4(pid, 0)
        wall = (time.perf_counter_ns() - began) / 1e6
        if os.waitstatus_to_exitcode(status) != 0:
            raise SystemExit(f"{argv[0]} exited {os.waitstatus_to_exitcode(status)}")
    return wall, (used.ru_utime + used.ru_stime) * 1e3


def peak(argv: list[str], payload: bytes, env: dict[str, str], runs: int) -> int:
    """The peak memory of one call in KiB."""
    peaks = []
    for _ in range(runs):
        done = subprocess.run(
            ["/usr/bin/time", "-f", "%M", *argv],
            input=payload, capture_output=True, env=env, check=True,
        )
        peaks.append(int(done.stderr.split()[-1]))
    return round(statistics.median(peaks))


def instructions(argv: list[str], payload: bytes, env: dict[str, str], runs: int) -> int | None:
    """The instructions of one call, in user space and the kernel."""
    perf = shutil.which("perf")
    if not perf:
        return None
    counted = []
    for _ in range(runs):
        done = subprocess.run(
            [perf, "stat", "-x,", "-e", "instructions", *argv],
            input=payload, capture_output=True, env=env, check=False,
        )
        rows = [line.split(",") for line in done.stderr.decode().splitlines() if "instructions" in line]
        counts = [int(row[0]) for row in rows if row[0].isdigit()]
        if not counts:
            return None
        counted.append(sum(counts))
    return round(statistics.median(counted))


def summary(samples: list[tuple[float, float]]) -> dict[str, float]:
    walls = sorted(s[0] for s in samples)
    return {
        "wall_ms_median": round(statistics.median(walls), 3),
        "wall_ms_p95": round(walls[int(len(walls) * 0.95)], 3),
        "cpu_ms_mean": round(statistics.mean(s[1] for s in samples), 3),
    }


def main() -> int:
    parser = argparse.ArgumentParser(description=(__doc__ or "").split("\n", 1)[0])
    parser.add_argument("--old", type=Path, required=True)
    parser.add_argument("--new", type=Path, required=True)
    parser.add_argument("--runs", type=int, default=300)
    parser.add_argument("--cpu", type=int, default=4)
    parser.add_argument("--busy", type=float, default=1.0)
    parser.add_argument("--out", type=Path)
    args = parser.parse_args()

    before = os.getloadavg()
    if before[0] > args.busy:
        print(f"not measured: the load is {before[0]:.2f}", file=sys.stderr)
        return 1
    os.sched_setaffinity(0, {args.cpu})

    builds = {"old": args.old.resolve(), "new": args.new.resolve()}
    result: dict[str, Any] = {"runs": args.runs, "cpu": args.cpu, "load_before": before}
    with tempfile.TemporaryDirectory(prefix="qwark-measure-") as state:
        env = {**os.environ, "XDG_STATE_HOME": state}
        for label, command in COMMANDS.items():
            call = {"tool_name": "Bash", "cwd": "/srv/project", "tool_input": {"command": command}}
            payload = json.dumps(call).encode()
            argv = {name: [str(build), "hook", *rules()] for name, build in builds.items()}
            samples: dict[str, list[tuple[float, float]]] = {"old": [], "new": []}
            for _ in range(args.runs):
                for name in builds:
                    samples[name].append(once(argv[name], payload, env))
            result[label] = {
                name: {
                    **summary(samples[name]),
                    "peak_kib": peak(argv[name], payload, env, 15),
                    "instructions": instructions(argv[name], payload, env, 15),
                }
                for name in builds
            }
    result["load_after"] = os.getloadavg()
    result["sizes"] = {name: build.stat().st_size for name, build in builds.items()}
    text = json.dumps(result, indent=2)
    print(text)
    if args.out:
        args.out.write_text(text + "\n")
    return 0


if __name__ == "__main__":
    sys.exit(main())
