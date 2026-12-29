#!/usr/bin/env python3
"""Runs the compile-speed benchmark and the v0.1 definition-of-done check.

    python3 bench/run.py [--lines N] [--no-record]

1. Builds `ferro` in release mode.
2. Generates a program of about N lines (default 50 000) with `gen.py`,
   runs `ferro check --timings` on it 5 times, prints the median time of
   each stage, and appends them as one row to `bench/results.csv`
   (unless `--no-record` is given).
3. Times `ferro check` on every program in `examples/` (the median wall-clock
   time of 10 runs) and compares it with the 50 ms budget of the
   definition of done.

Exits with 1 if an example fails to check or takes 50 ms or more, and 0
otherwise. The benchmark itself never fails: its numbers are tracked over
time, not judged.
"""

import argparse
import csv
import datetime
import os
import statistics
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
BENCH = ROOT / "bench"
# Cargo builds into `$CARGO_TARGET_DIR` (relative to `ROOT`) when it is set.
FERRO = ROOT / (os.environ.get("CARGO_TARGET_DIR") or "target") / "release" / "ferro"
BIG = BENCH / "out" / "big.fe"
RESULTS = BENCH / "results.csv"

STAGES = ["parse", "typecheck", "lower", "borrowck", "drops"]
COLUMNS = ["date", "commit", "lines"] + [f"{s}_ms" for s in STAGES] + ["total_ms"]
BENCH_RUNS = 5
EXAMPLE_RUNS = 10
BUDGET_MS = 50.0


def run(cmd: list, **kwargs) -> subprocess.CompletedProcess:
    """Runs `cmd` in the repository root; exits if it fails."""
    result = subprocess.run(cmd, cwd=ROOT, text=True, **kwargs)
    if result.returncode != 0:
        sys.exit(f"`{' '.join(map(str, cmd))}` failed with exit {result.returncode}:\n"
                 f"{result.stderr or ''}")
    return result


def parse_timings(stderr: str) -> dict:
    """The stage times, in ms, from the output of `--timings`."""
    times = {}
    for line in stderr.splitlines():
        parts = line.split()
        if len(parts) == 3 and parts[2] == "ms":
            times[parts[0]] = float(parts[1])
    return times


def commit() -> str:
    """The short SHA of HEAD, with `+dirty` if the tree has changes other
    than to the results file, which this script writes."""
    sha = run(["git", "rev-parse", "--short", "HEAD"], capture_output=True).stdout.strip()
    status = ["git", "status", "--porcelain", "--", ".", ":!bench/results.csv"]
    dirty = run(status, capture_output=True).stdout.strip()
    return sha + "+dirty" if dirty else sha


def benchmark(lines: int) -> dict:
    """Median `ferro check --timings` stage times on the generated program."""
    run([sys.executable, str(BENCH / "gen.py"), "--lines", str(lines), "-o", str(BIG)])
    actual = BIG.read_text().count("\n")
    samples = []
    for _ in range(BENCH_RUNS):
        result = run([str(FERRO), "check", "--timings", str(BIG)], capture_output=True)
        samples.append(parse_timings(result.stderr))
    medians = {s: statistics.median(t[s] for t in samples) for s in STAGES + ["total"]}
    print(f"\nferro check on {BIG.relative_to(ROOT)} ({actual} lines), "
          f"median of {BENCH_RUNS} runs:")
    for stage in STAGES + ["total"]:
        print(f"{stage:>10}  {medians[stage]:>9.1f} ms")
    row = {
        "date": datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "commit": commit(),
        "lines": actual,
    }
    for stage in STAGES:
        row[f"{stage}_ms"] = f"{medians[stage]:.1f}"
    row["total_ms"] = f"{medians['total']:.1f}"
    return row


def record(row: dict) -> None:
    """Appends `row` to `results.csv`, writing the header for a new file."""
    new = not RESULTS.exists() or RESULTS.stat().st_size == 0
    with RESULTS.open("a", newline="") as f:
        writer = csv.DictWriter(f, fieldnames=COLUMNS, lineterminator="\n")
        if new:
            writer.writeheader()
        writer.writerow(row)
    print(f"recorded in {RESULTS.relative_to(ROOT)}")


def check_examples() -> bool:
    """Times `ferro check` on each example; whether all are within budget."""
    paths = (ROOT / "examples").iterdir()
    examples = sorted(p for p in paths if p.is_dir() or p.suffix == ".fe")
    if not examples:
        print("\nno examples found: the definition of done can't be checked")
        return False
    print(f"\nferro check on each example, median wall-clock time of {EXAMPLE_RUNS} runs "
          f"(budget {BUDGET_MS:.0f} ms):")
    ok = True
    for path in examples:
        name = path.relative_to(ROOT)
        times = []
        status = None
        for _ in range(EXAMPLE_RUNS):
            start = time.perf_counter()
            result = subprocess.run([str(FERRO), "check", str(name)], cwd=ROOT,
                                    capture_output=True, text=True)
            times.append((time.perf_counter() - start) * 1000.0)
            if result.returncode != 0:
                status = "FAIL (does not check)"
                break
        ms = statistics.median(times)
        if status is None:
            status = "PASS" if ms < BUDGET_MS else "FAIL"
        ok = ok and status == "PASS"
        print(f"  {str(name):<28} {ms:>7.1f} ms  {status}")
    print("PASS: every example checks in under 50 ms" if ok
          else "FAIL: an example is over budget or does not check")
    return ok


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--lines", type=int, default=50_000,
                        help="size of the generated program (default 50000)")
    parser.add_argument("--no-record", action="store_true",
                        help="don't append the result to bench/results.csv")
    args = parser.parse_args()
    run(["cargo", "build", "--release", "-p", "ferro_driver"])
    row = benchmark(args.lines)
    if not args.no_record:
        record(row)
    return 0 if check_examples() else 1


if __name__ == "__main__":
    sys.exit(main())
