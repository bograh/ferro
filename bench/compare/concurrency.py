#!/usr/bin/env python3
"""Compares Ferro's goroutines and channels with Go's.

    python3 bench/compare/concurrency.py [--runs N] [--no-record]

1. Builds every program in `concurrency/` with `ferro build --release` and
   with `go build`, and checks that both versions print the same thing.
2. Times them, each round in a new random order, and measures their peak
   memory.
3. Writes the medians to `web/src/data/concurrency.json`.

The word count is `examples/wordcount`, against the same program written in
Go. It counts a text of about 100 MB, whose path it reads from standard
input. The script writes the text once, with a fixed seed, to
`bench/out/words.txt`.
"""

import argparse
import datetime
import json
import os
import random
import shutil
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path

from run import commit, ferro_version, first, machine, summary

ROOT = Path(__file__).resolve().parents[2]
PROGRAMS = Path(__file__).resolve().parent / "concurrency"
FERRO = ROOT / (os.environ.get("CARGO_TARGET_DIR") or "target") / "release" / "ferro"
RESULTS = ROOT / "web" / "src" / "data" / "concurrency.json"
WORDS = ROOT / "bench" / "out" / "words.txt"
NAMES = ["spawn", "pingpong", "pipeline", "wordcount"]
LANGS = ["ferro", "go"]
# Spec section 9: Ferro within three times of Go.
TARGET = 3.0


def write_words(path: Path, size: int = 100_000_000) -> None:
    """A text of `size` bytes or so: lines of 0 to 16 words."""
    if path.exists() and path.stat().st_size >= size:
        return
    path.parent.mkdir(parents=True, exist_ok=True)
    rng = random.Random(4)
    vocab = ("the of and to in a is that for it as was with be by on not he I this are or "
             "his from at which but have an they you were her she there one all we their "
             "its").split() + [f"word{i}" for i in range(200)]
    with path.open("w") as f:
        written = 0
        while written < size:
            line = " ".join(rng.choice(vocab) for _ in range(rng.randint(0, 16))) + "\n"
            f.write(line)
            written += len(line)


def stdin_for(name: str) -> str:
    """What a program reads: the path of the text, for the word count."""
    return f"{WORDS}\n" if name == "wordcount" else ""


def execute(exe: Path, name: str) -> subprocess.CompletedProcess:
    """Runs one program, with the path of the text on stdin for the word count."""
    result = subprocess.run([exe], input=stdin_for(name), capture_output=True, text=True)
    if result.returncode != 0:
        sys.exit(f"{exe} failed with {result.returncode}:\n{result.stderr[:3000]}")
    return result


def timed(exe: Path, name: str) -> float:
    start = time.perf_counter()
    execute(exe, name)
    return (time.perf_counter() - start) * 1000.0


def peak_mb(exe: Path, name: str) -> float | None:
    """Peak resident memory, from GNU time."""
    gnu_time = Path("/usr/bin/time")
    if not gnu_time.exists():
        return None
    result = subprocess.run([gnu_time, "-f", "%M", exe], input=stdin_for(name), text=True,
                            capture_output=True)
    return round(int(result.stderr.split()[-1]) / 1024, 1)


def build(lang: str, name: str, out: Path) -> None:
    if lang == "ferro":
        # The word count is the example itself, a module of two packages.
        source = ROOT / "examples" / "wordcount" if name == "wordcount" else PROGRAMS / f"{name}.fe"
        cmd = [FERRO, "build", "--release", source, "-o", out]
    else:
        cmd = ["go", "build", "-o", out, PROGRAMS / f"{name}.go"]
    result = subprocess.run([str(c) for c in cmd], cwd=ROOT, text=True, capture_output=True)
    if result.returncode != 0:
        sys.exit(f"building {name} ({lang}) failed:\n{result.stderr[:3000]}")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--runs", type=int, default=21, help="runs of each program (default 21)")
    parser.add_argument("--no-record", action="store_true", help="don't write the results file")
    args = parser.parse_args()
    for tool in ("go", "cargo"):
        if not shutil.which(tool):
            sys.exit(f"`{tool}` is not on PATH")
    subprocess.run(["cargo", "build", "--release", "-p", "ferro_driver"], cwd=ROOT, check=True)
    write_words(WORDS)

    with tempfile.TemporaryDirectory(prefix="ferro-concurrency-") as tmp:
        exes = {}
        for name in NAMES:
            outputs = {}
            for lang in LANGS:
                exe = Path(tmp) / f"{name}-{lang}"
                build(lang, name, exe)
                exes[name, lang] = exe
                outputs[lang] = execute(exe, name).stdout
            if len(set(outputs.values())) != 1:
                sys.exit(f"{name}: the outputs differ: {outputs}")
        samples = {key: [] for key in exes}
        for _ in range(args.runs):
            order = list(exes)
            random.shuffle(order)
            for key in order:
                samples[key].append(timed(exes[key], key[0]))
        programs = []
        for name in NAMES:
            row = {"name": name}
            for lang in LANGS:
                row[lang] = summary(samples[name, lang]) | {
                    "peak_mb": peak_mb(exes[name, lang], name)
                }
            row["ratio"] = round(row["ferro"]["median_ms"] / row["go"]["median_ms"], 2)
            programs.append(row)

    results = {
        "date": datetime.date.today().isoformat(),
        "commit": commit(),
        "machine": machine(),
        "max_map_count": int(Path("/proc/sys/vm/max_map_count").read_text()),
        "versions": {
            "ferro": ferro_version(),
            "cc": subprocess.run(["cc", "--version"], capture_output=True,
                                 text=True).stdout.splitlines()[0],
            "go": first(r"go(\d[\d.]*)",
                        subprocess.run(["go", "version"], capture_output=True, text=True).stdout),
        },
        "runs": args.runs,
        "target_ratio": TARGET,
        "programs": programs,
    }
    print(f"\n{'':<12}{'ferro':>16}{'go':>16}{'ratio':>8}")
    for p in programs:
        verdict = "" if p["ratio"] <= TARGET else "  over the target"
        print(f"{p['name']:<12}{p['ferro']['median_ms']:>13.1f} ms{p['go']['median_ms']:>13.1f} ms"
              f"{p['ratio']:>8.2f}{verdict}")
    if not args.no_record:
        RESULTS.parent.mkdir(parents=True, exist_ok=True)
        RESULTS.write_text(json.dumps(results, indent=2) + "\n")
        print(f"\nwrote {RESULTS.relative_to(ROOT)}")


if __name__ == "__main__":
    main()
