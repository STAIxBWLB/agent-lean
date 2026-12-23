#!/usr/bin/env python3
"""Compare `alean facts` with the answers of the engine it replaced.

    scripts/compare-engine.py OLD NEW REPO...

OLD is the `alean` of release v0.1.0 with its engine (ripwire 0.7.1) installed, NEW the build to
check, and each REPO a clean clone at the commit to compare. For each verb it prints how many rows
agree and the rows only one side has, in the languages that NEW reads; the engine's rows in other
languages are counted only. A development tool: CI does not run it, because it needs the engine.
The sample depends on the commit only.
"""

import json
import pathlib
import random
import subprocess
import sys
from bisect import bisect_right
from collections import Counter
from concurrent.futures import ThreadPoolExecutor
from itertools import accumulate

EXTENSIONS = (".rs", ".ts", ".mts", ".cts", ".tsx", ".js", ".mjs", ".cjs", ".jsx", ".py", ".go")
LINES, SYMBOLS, SHOWN = 200, 50, 40
# Commits back from HEAD. Further back, the engine's answer passes its 8 MiB limit.
MAX_FILE_BYTES = 8 << 20  # as in `alean`
BASES = (2, 5, 10, 20, 50, 100)

other = Counter()


def git(repo, *args):
    run = subprocess.run(["git", "-C", repo, *args], capture_output=True, check=True)
    return run.stdout.decode(errors="replace")


def facts(alean, repo, verb, arg, *options):
    run = subprocess.run([alean, "facts", "--root", repo, verb, arg, *options], capture_output=True)
    # A usage error, as for a path that starts with a hyphen, prints no JSON.
    return json.loads(run.stdout or f'{{"reason": "exit {run.returncode}"}}')


def rows(answer):
    """The rows in order; a member's name without its type, which the engine puts before it."""
    found = []
    for s in answer.get("symbols", []):
        if not s["path"].endswith(EXTENSIONS):
            other[s["path"].rsplit(".", 1)[-1]] += 1
            continue
        name = s["name"].replace("::", ".").rsplit(".", 1)[-1]
        found.append((s["path"], s["line"], s["kind"], name))
    return found


def line_count(path):
    """0 for a file that `alean` does not read: no regular file, too large, or unreadable."""
    try:
        if path.is_symlink() or not path.is_file() or path.stat().st_size > MAX_FILE_BYTES:
            raise OSError("no regular file, or too large")
        data = path.read_bytes()
    except OSError as e:
        print(f"  not sampled: {path}: {e}")
        return 0
    return data.count(b"\n") + (data[-1:] not in (b"", b"\n"))


def failed(side, query, answer):
    """Say why a side has no answer, unless it is that the name has no definition."""
    reason = answer.get("reason", "symbol-not-found")
    if reason != "symbol-not-found":
        print(f"  {side}: {' '.join(query)}: {reason}")
    return reason != "symbol-not-found"


def both(pool, old, new, repo, queries):
    # Compare full edge sets even for common names.
    options = lambda q: ["--all"] if q[0] in ("callers", "callees") else []
    ask = lambda q: (q, facts(old, repo, *q), facts(new, repo, *q, *options(q)))
    return list(pool.map(ask, queries))


def show(title, only):
    print(f"  only {title}: {len(only)}")
    for line in sorted(only)[:SHOWN]:
        print("   ", *line)


def share(part, whole):
    return f"{part} of {whole} ({100 * part / max(whole, 1):.1f}%)"


def compare(pool, old, new, repo):
    head = git(repo, "rev-parse", "HEAD").strip()
    pick = random.Random(head)
    print(f"\n== {repo.rstrip('/').rsplit('/', 1)[-1]} at {head}")
    files = [f for f in git(repo, "ls-files", "-z").split("\0") if f.endswith(EXTENSIONS)]

    # at: the innermost definition of sampled lines.
    sizes = {f: line_count(pathlib.Path(repo, f)) for f in files}
    filled = [f for f in files if sizes[f]]
    lines = set()
    for _ in range(20 * LINES if filled else 0):
        if len(lines) == LINES:
            break
        f = pick.choice(filled)
        lines.add(("at", f"{f}:{pick.randint(1, sizes[f])}"))
    # Few files: take the rest from all lines, numbered through the files, as far as there are any.
    # What is drawn here also moves the symbol samples below, so compare two reports only when
    # one version of this script wrote both.
    ends = list(accumulate(sizes[f] for f in filled))
    total = ends[-1] if ends else 0
    for i in pick.sample(range(total), min(total, LINES)) if len(lines) < min(total, LINES) else ():
        if len(lines) == LINES:
            break
        k = bisect_right(ends, i)
        lines.add(("at", f"{filled[k]}:{i - ends[k] + sizes[filled[k]] + 1}"))
    answers = [a for a in both(pool, old, new, repo, sorted(lines))
               if not failed("engine", a[0], a[1]) | failed("native", a[0], a[2])]
    inner = lambda a: rows(a)[-1] if "symbols" in a else a["reason"]  # outermost first
    differ = [(q[1], "engine", inner(o), "native", inner(n)) for q, o, n in answers
              if inner(o) != inner(n)]
    print(f"at: same innermost definition for {share(len(answers) - len(differ), len(answers))}")
    for d in differ[:SHOWN]:
        print("   ", *d)

    # pr-context: every definition of the changed files, for bases at some distances.
    log = git(repo, "rev-list", "--first-parent", "HEAD").split()
    bases = sorted({log[min(n, len(log) - 1)] for n in BASES})
    ours, theirs = set(), set()
    for q, o, n in both(pool, old, new, repo, [("pr-context", b) for b in bases]):
        failed("native", q, n)  # the engine's rows then count as missing
        if not failed("engine", q, o):
            theirs |= {(q[1][:7], *r) for r in rows(o)}
            ours |= {(q[1][:7], *r) for r in rows(n)}
    print(f"pr-context: {share(len(ours & theirs), len(ours | theirs))} rows on both sides")
    show("engine", theirs - ours)
    show("native", ours - theirs)

    # callers and callees of sampled functions: those that the engine lists a caller for.
    names = sorted({r[4] for r in ours | theirs if r[3] in ("fn", "method")})
    pick.shuffle(names)
    asked = []
    while names and len(asked) < SYMBOLS:
        some, names = names[:20], names[20:]
        some = both(pool, old, new, repo, [("callers", s) for s in some])
        asked += [a for a in some if not failed("engine", a[0], a[1]) and rows(a[1])]
    asked = asked[:SYMBOLS]
    for verb in ("callers", "callees"):
        if verb == "callees":
            asked = both(pool, old, new, repo, [("callees", q[1]) for q, _, _ in asked])
            asked = [a for a in asked if not failed("engine", a[0], a[1])]
        ours, theirs, defs, sure = set(), set(), 0, Counter()
        for q, o, n in asked:
            failed("native", q, n)  # the engine's rows then count as missing
            theirs |= {(q[1], *r) for r in rows(o)}
            ours |= {(q[1], *r) for r in rows(n)}
            defs += o.get("defs") == n.get("defs")
            if verb == "callers" and o.get("defs") != n.get("defs"):
                print("    defs of", q[1], "engine", o.get("defs"), "native", n.get("defs"))
            sure.update(not s["ambiguous"] for s in n.get("symbols", []))
        print(f"{verb}: {share(len(ours & theirs), len(theirs))} engine rows are native rows; "
              f"same defs for {share(defs, len(asked))}; "
              f"{sure[True]} of {sum(sure.values())} native rows not ambiguous")
        show("engine", theirs - ours)
        show("native", ours - theirs)
    print(f"engine rows in other languages: {dict(other)}")
    other.clear()


def main():
    if len(sys.argv) < 4:
        sys.exit(__doc__)
    old, new, *repos = sys.argv[1:]
    with ThreadPoolExecutor(2) as pool:
        for repo in repos:
            compare(pool, old, new, repo)


main()
