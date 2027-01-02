#!/usr/bin/env python3
"""Where the time of a debug `ferro build` goes, and `go build` beside it.

Run from the root of a ferro checkout with a release `ferro` built.
Prints JSON lines; one per measurement.
"""
import json, os, re, shutil, statistics, subprocess, sys, tempfile, time
from pathlib import Path

ROOT = Path.cwd()
FERRO = str(ROOT / "target/release/ferro")
TCC = "/data/workspace/bin/tcc"
RT = ROOT / "crates/ferro_runtime/c"
sys.path.insert(0, str(ROOT / "bench/compare"))
import modules  # noqa

def timed(cmd, n, cwd=None, env=None, prep=None, check=True):
    out = []
    for _ in range(n):
        if prep:
            prep()
        t = time.perf_counter()
        subprocess.run(cmd, cwd=cwd, env=env, check=check,
                       stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        out.append((time.perf_counter() - t) * 1000)
    return round(statistics.median(out), 2)

def emit(**kw):
    print(json.dumps(kw), flush=True)

def stages(src, cc, n):
    """Median of each --timings stage over n builds."""
    env = dict(os.environ, CC=cc)
    rows = []
    with tempfile.TemporaryDirectory() as d:
        for _ in range(n):
            r = subprocess.run([FERRO, "build", "--timings", str(src), "-o", f"{d}/a"],
                               env=env, capture_output=True, text=True, check=True)
            rows.append({k: float(v) for k, v in re.findall(r"(\w+)\s+([\d.]+) ms", r.stderr)})
    keys = rows[0].keys()
    med = {k: round(statistics.median(r[k] for r in rows), 2) for k in keys}
    med["front"] = round(med["total"] - med["codegen"] - med["cc"], 2)
    return med

def wall(src, cc, n):
    env = dict(os.environ, CC=cc)
    with tempfile.TemporaryDirectory() as d:
        return timed([FERRO, "build", str(src), "-o", f"{d}/a"], n, env=env)

def split_cc(src, n):
    """Compile main.c, the runtime and the scheduler apart, then link, with tcc and gcc."""
    res = {}
    with tempfile.TemporaryDirectory() as d:
        d = Path(d)
        subprocess.run([FERRO, "build", "--emit=c", str(src), "-o", str(d / "prog")], check=True,
                       capture_output=True, cwd=d)
        [cfile] = list(d.glob("*.c"))
        c = cfile.read_text()
        shutil.move(cfile, d / "main.c")
        for f in RT.iterdir():
            shutil.copy(f, d / f.name)
        sched = any(l.strip() == "#define FERRO_SCHED 1" for l in c.splitlines())
        res["c_lines"] = c.count("\n")
        res["sched"] = sched
        for cc in ("tcc", "gcc"):
            exe = TCC if cc == "tcc" else "gcc"
            flags = ["-std=c11", "-O0", "-g"]
            if sched:
                flags += ["-DFERRO_SCHED=1"] + (["-fno-stack-clash-protection"] if cc == "gcc" else [])
            r = {}
            r["main_c"] = timed([exe, *flags, "-c", "main.c", "-o", "main.o"], n, cwd=d)
            r["rt_c"] = timed([exe, *flags, "-c", "ferro_rt.c", "-o", "rt.o"], n, cwd=d)
            objs = ["main.o", "rt.o"]
            libs = ["-lm"]
            if sched:
                r["sched_c"] = timed([exe, *flags, "-c", "ferro_sched.c", "-o", "sched.o"], n, cwd=d)
                objs.append("sched.o"); libs.append("-lpthread")
            r["link"] = timed([exe, "-o", "out", *objs, *libs], n, cwd=d)
            r["main_o_kb"] = round((d / "main.o").stat().st_size / 1024, 1)
            r["exe_kb"] = round((d / "out").stat().st_size / 1024, 1)
            # One invocation, as the driver does it.
            one = [exe, *flags, "-o", "out1", "main.c", "ferro_rt.c"] + (["ferro_sched.c"] if sched else []) + libs
            r["one_call"] = timed(one, n, cwd=d)
            res[cc] = r
        # Link alone with gcc of tcc's objects, and gcc with -static
        r = {}
        r["gcc_link_static"] = timed(["gcc", "-static", "-o", "outs", "main.o", "rt.o", "-lm"] + (["sched.o", "-lpthread"] if sched else []), n, cwd=d)
        res["extra"] = r
    return res

def go_build(src_text, name, n):
    with tempfile.TemporaryDirectory() as d:
        d = Path(d)
        nonce = [0]
        def prep():
            nonce[0] += 1
            (d / f"{name}.go").write_text(src_text(nonce[0]))
        prep()
        subprocess.run(["go", "build", "-o", str(d / "a"), f"{name}.go"], cwd=d, check=True)
        ms = timed(["go", "build", "-o", str(d / "a"), f"{name}.go"], n, cwd=d, prep=prep)
        # Where go build's time goes: per tool.
        prep()
        r = subprocess.run(["go", "build", "-toolexec", "/usr/bin/time -f TOOL:%e:%C", "-o", str(d / "a"), f"{name}.go"],
                           cwd=d, capture_output=True, text=True, check=True)
        tools = {}
        for m in re.finditer(r"TOOL:([\d.]+):(\S+)", r.stderr):
            tools[os.path.basename(m.group(2))] = round(float(m.group(1)) * 1000, 1)
        return ms, tools

def main():
    which = sys.argv[1]
    n = int(sys.argv[2]) if len(sys.argv) > 2 else 9
    out = Path("/tmp/v05out"); out.mkdir(exist_ok=True)
    if which == "examples":
        srcs = sorted(p for p in (ROOT / "examples").glob("*.fe")) + [ROOT / "examples/wordcount"]
        for s in srcs:
            emit(kind="ferro", prog=s.name, tcc=stages(s, TCC, n), gcc=stages(s, "gcc", n),
                 wall_tcc=wall(s, TCC, n), wall_gcc=wall(s, "gcc", n), split=split_cc(s, n))
    elif which == "big":
        big = out / "big.fe"
        subprocess.run(["python3", "bench/gen.py", "-o", str(big)], check=True, capture_output=True)
        emit(kind="ferro", prog="big.fe", lines=big.read_text().count("\n"), tcc=stages(big, TCC, n),
             gcc=stages(big, "gcc", n), split=split_cc(big, n))
        ms = timed([FERRO, "check", str(big)], n)
        emit(kind="ferro-check", prog="big.fe", ms=ms)
    elif which == "modules":
        for count in (1, 100, 1000):
            fe = out / f"mod{count}.fe"
            fe.write_text(modules.program("ferro", count, 1))
            emit(kind="ferro", prog=f"modules{count}", lines=fe.read_text().count("\n"),
                 tcc=stages(fe, TCC, n), gcc=stages(fe, "gcc", n),
                 wall_tcc=wall(fe, TCC, n), split=split_cc(fe, n))
            ms, tools = go_build(lambda k: modules.program("go", count, k), f"mod{count}", n)
            emit(kind="go", prog=f"modules{count}", lines=modules.program("go", count, 1).count("\n"),
                 ms=ms, tools=tools)
    elif which == "programs":
        for name in ("fannkuch", "mandelbrot", "matmul", "sort", "text", "trees"):
            fe = ROOT / f"bench/compare/programs/{name}.fe"
            gosrc = (ROOT / f"bench/compare/programs/{name}.go").read_text()
            emit(kind="ferro", prog=name, tcc=stages(fe, TCC, n), wall_tcc=wall(fe, TCC, n),
                 wall_gcc=wall(fe, "gcc", n))
            ms, tools = go_build(lambda k: gosrc + f"\nvar nonce{k} = {k}\n", name, n)
            emit(kind="go", prog=name, ms=ms, tools=tools)
    elif which == "base":
        emit(kind="base", true=timed(["true"], 30), tcc_v=timed([TCC, "-v"], 30, check=False),
             gcc_v=timed(["gcc", "--version"], 30), go_version=timed(["go", "version"], 30),
             ferro_check_fizz=timed([FERRO, "check", "examples/fizzbuzz.fe"], 30))

main()
