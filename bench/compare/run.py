#!/usr/bin/env python3
"""Compares Ferro with Go, Rust, C and C++, and writes the numbers the website shows.

    python3 bench/compare/run.py [--runs N] [--builds N] [--no-record]

1. Builds every program in `programs/` with each compiler, optimized, checks
   that all versions print the same thing, and times them.
2. Generates the same large program in each language (`modules.py`) and times
   a debug and an optimized build of it.
3. Writes the results to `web/src/data/benchmarks.json`.

Only one thing runs at a time, and each round runs every language once, in a
random order, so that a busy or hot machine slows all of them down alike.
"""

import argparse
import datetime
import json
import os
import platform
import random
import re
import shutil
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path

import modules

ROOT = Path(__file__).resolve().parents[2]
PROGRAMS = Path(__file__).resolve().parent / "programs"
FERRO = ROOT / (os.environ.get("CARGO_TARGET_DIR") or "target") / "release" / "ferro"
RESULTS = ROOT / "web" / "src" / "data" / "benchmarks.json"
NAMES = ["mandelbrot", "matmul", "fannkuch", "trees", "text", "sort"]
LANGS = {"ferro": "fe", "go": "go", "rust": "rs", "c": "c", "cpp": "cpp"}
CC = os.environ.get("CC") or "cc"
CXX = os.environ.get("CXX") or "c++"
C_FAMILY = {"c": [CC, "-std=c17"], "cpp": [CXX, "-std=c++23"]}
MODULES = 100


def ferro_version() -> str:
    """The version in `Cargo.toml`, without the patch number."""
    text = (ROOT / "Cargo.toml").read_text()
    return re.search(r'^version = "(\d+\.\d+)', text, re.M)[1]


def finish(cmd: list, cwd: Path = ROOT) -> subprocess.CompletedProcess:
    """Runs `cmd` to the end; exits if it fails."""
    result = subprocess.run([str(c) for c in cmd], cwd=cwd, text=True, capture_output=True)
    if result.returncode != 0:
        sys.exit(f"`{' '.join(map(str, cmd))}` failed:\n{result.stderr[:3000]}")
    return result


def run(cmd: list, cwd: Path = ROOT) -> str:
    """Runs `cmd` and returns its stdout; exits if it fails."""
    return finish(cmd, cwd).stdout


def timed(cmd: list, cwd: Path = ROOT) -> float:
    """The wall-clock time of `cmd`, in ms."""
    start = time.perf_counter()
    finish(cmd, cwd)
    return (time.perf_counter() - start) * 1000.0


def build_command(lang: str, src: Path, out: Path, optimized: bool) -> list:
    """How to build one file. Go has a single mode, which always optimizes."""
    if lang == "ferro":
        return [FERRO, "build", src, "-o", out, *(["--release"] if optimized else [])]
    if lang == "go":
        return ["go", "build", "-o", out, src]
    if lang in ("c", "cpp"):
        # The same optimization that Ferro asks the C compiler for.
        mode = ["-O2"] if optimized else ["-O0", "-g"]
        return [*C_FAMILY[lang], *mode, src, "-o", out]
    mode = ["-C", "opt-level=3"] if optimized else ["-g"]
    return ["rustc", "--edition", "2024", *mode, src, "-o", out]


def interleaved(rounds: int, commands: dict) -> dict:
    """Times each command `rounds` times, in a new random order each round."""
    samples = {key: [] for key in commands}
    for _ in range(rounds):
        order = list(commands)
        random.shuffle(order)
        for key in order:
            samples[key].append(commands[key]())
    return samples


def summary(samples: list) -> dict:
    return {
        "median_ms": round(statistics.median(samples), 1),
        "min_ms": round(min(samples), 1),
        "max_ms": round(max(samples), 1),
    }


def peak_mb(exe: Path) -> float | None:
    """Peak resident memory, from GNU time (Python's own rusage counts the
    memory of the Python process that forked the child)."""
    gnu_time = Path("/usr/bin/time")
    if not gnu_time.exists():
        return None
    result = subprocess.run([gnu_time, "-f", "%M", exe], text=True, capture_output=True)
    return round(int(result.stderr.split()[-1]) / 1024, 1)


def run_programs(tmp: Path, rounds: int) -> list:
    exes = {}
    for name in NAMES:
        outputs = {}
        for lang, ext in LANGS.items():
            exe = tmp / f"{name}-{lang}"
            run(build_command(lang, PROGRAMS / f"{name}.{ext}", exe, optimized=True))
            exes[name, lang] = exe
            outputs[lang] = run([exe])
        if len(set(outputs.values())) != 1:
            sys.exit(f"{name}: the outputs differ: {outputs}")
    samples = interleaved(rounds, {key: lambda e=exe: timed([e]) for key, exe in exes.items()})
    return [
        {
            "name": name,
            **{
                lang: summary(samples[name, lang])
                | {
                    "peak_mb": peak_mb(exes[name, lang]),
                    "binary_kb": round(exes[name, lang].stat().st_size / 1024),
                }
                for lang in LANGS
            },
        }
        for name in NAMES
    ]


def run_builds(tmp: Path, rounds: int) -> dict:
    nonce = 0
    cc_ms: dict = {"debug": [], "optimized": []}
    lines = {}
    outputs = {}

    def write(lang: str) -> Path:
        # A new constant each time: Go would otherwise reuse its last build.
        nonlocal nonce
        nonce += 1
        src = tmp / f"big.{LANGS[lang]}"
        text = modules.program(lang, MODULES, nonce)
        src.write_text(text)
        lines[lang] = text.count("\n")
        return src

    def build(lang: str, optimized: bool) -> float:
        src = write(lang)
        exe = tmp / f"big-{lang}"
        command = build_command(lang, src, exe, optimized)
        if lang == "ferro":
            command.append("--timings")
        start = time.perf_counter()
        stderr = finish(command).stderr
        ms = (time.perf_counter() - start) * 1000.0
        if lang == "ferro":
            # How much of the build is the C compiler's.
            cc = float(first(r"\bcc\s+([\d.]+) ms", stderr))
            cc_ms["optimized" if optimized else "debug"].append(cc)
        outputs[lang] = int(run([exe])) - nonce
        return ms

    def check(cmd: list, lang: str) -> float:
        return timed([*cmd, write(lang)])

    rust_check = ["rustc", "--edition", "2024", "--emit=metadata", "-o", tmp / "big.rmeta"]
    commands = {
        ("check", "ferro"): lambda: check([FERRO, "check"], "ferro"),
        ("check", "rust"): lambda: check(rust_check, "rust"),
        ("check", "c"): lambda: check([*C_FAMILY["c"], "-fsyntax-only"], "c"),
        ("check", "cpp"): lambda: check([*C_FAMILY["cpp"], "-fsyntax-only"], "cpp"),
        ("debug", "ferro"): lambda: build("ferro", False),
        ("debug", "rust"): lambda: build("rust", False),
        ("debug", "c"): lambda: build("c", False),
        ("debug", "cpp"): lambda: build("cpp", False),
        ("optimized", "ferro"): lambda: build("ferro", True),
        ("optimized", "rust"): lambda: build("rust", True),
        ("optimized", "c"): lambda: build("c", True),
        ("optimized", "cpp"): lambda: build("cpp", True),
        ("build", "go"): lambda: build("go", True),
    }
    # Warm the file cache, and Go's cache of its compiled standard library.
    commands["build", "go"]()
    for lang in ("ferro", "rust", "c", "cpp"):
        commands["check", lang]()
    samples = interleaved(rounds, commands)
    if len(set(outputs.values())) != 1:
        sys.exit(f"the generated programs disagree: {outputs}")
    result: dict = {"modules": MODULES, "lines": {lang: lines[lang] for lang in LANGS}}
    for (mode, lang), values in samples.items():
        result.setdefault(mode, {})[lang] = summary(values)
    for mode, values in cc_ms.items():
        result[mode]["ferro"]["cc_ms"] = round(statistics.median(values), 1)
    return result


def first(pattern: str, text: str) -> str:
    match = re.search(pattern, text)
    return match.group(1) if match else "unknown"


def machine() -> dict:
    cpuinfo = Path("/proc/cpuinfo").read_text()
    system = f"{platform.system()} {platform.machine()}"
    if "microsoft" in platform.release().lower():
        system += ", under WSL2"
    return {
        "cpu": first(r"model name\s*:\s*(.+)", cpuinfo),
        "threads": os.cpu_count(),
        "system": system,
    }


def commit() -> str:
    """HEAD, with `+dirty` if the compiler or the benchmark has changed."""
    sha = run(["git", "rev-parse", "--short", "HEAD"]).strip()
    dirty = run(["git", "status", "--porcelain", "--", "crates", "bench"]).strip()
    return sha + "+dirty" if dirty else sha


def report(results: dict) -> None:
    print(f"\n{'':<12}" + "".join(f"{lang:>22}" for lang in LANGS))
    rows = [(p["name"], p) for p in results["programs"]]
    builds = results["builds"]
    rows += [(m, builds[m]) for m in ("check", "debug", "optimized", "build")]
    for name, row in rows:
        cells = [
            f"{row[l]['median_ms']:.0f} ({row[l]['min_ms']:.0f}-{row[l]['max_ms']:.0f}) ms"
            if l in row else "-"
            for l in LANGS
        ]
        print(f"{name:<12}" + "".join(f"{c:>22}" for c in cells))


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--runs", type=int, default=15, help="runs of each program (default 15)")
    parser.add_argument("--builds", type=int, default=5, help="runs of each build (default 5)")
    parser.add_argument("--no-record", action="store_true", help="don't write the results file")
    args = parser.parse_args()
    for tool in ("go", "rustc", "cargo", CC, CXX):
        if not shutil.which(tool):
            sys.exit(f"`{tool}` is not on PATH")
    run(["cargo", "build", "--release", "-p", "ferro_driver"])

    with tempfile.TemporaryDirectory(prefix="ferro-compare-") as tmp:
        programs = run_programs(Path(tmp), args.runs)
        builds = run_builds(Path(tmp), args.builds)
    results = {
        "date": datetime.date.today().isoformat(),
        "commit": commit(),
        "machine": machine(),
        "versions": {
            "ferro": ferro_version(),
            "cc": run([CC, "--version"]).splitlines()[0],
            "cxx": run([CXX, "--version"]).splitlines()[0],
            "tcc": shutil.which("tcc") is not None,
            "go": first(r"go(\d[\d.]*)", run(["go", "version"])),
            "rust": first(r"rustc ([\d.]+)", run(["rustc", "-V"])),
        },
        "runs": args.runs,
        "build_runs": args.builds,
        "programs": programs,
        "builds": builds,
    }
    report(results)
    if not args.no_record:
        RESULTS.parent.mkdir(parents=True, exist_ok=True)
        RESULTS.write_text(json.dumps(results, indent=2) + "\n")
        print(f"\nwrote {RESULTS.relative_to(ROOT)}")


if __name__ == "__main__":
    main()
