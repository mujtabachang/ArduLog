#!/usr/bin/env python3
"""Compare this parser with pymavlink on real logs: scripts/crosscheck.py LOG.bin [...]"""
import json, math, subprocess, sys
from pathlib import Path
from pymavlink import mavutil

ROOT = Path(__file__).resolve().parent.parent

def same(a, b, rel=1e-9):
    if a is None or b is None:            # JSON has no NaN
        return (a is None or not math.isfinite(a)) and (b is None or not math.isfinite(b))
    return math.isclose(a, b, rel_tol=rel, abs_tol=1e-6)

bad = 0
for path in sys.argv[1:]:
    ours = json.loads(subprocess.run(
        ["cargo", "run", "-q", "--release", "--example", "dump", str(Path(path).resolve())],
        cwd=ROOT, check=True, stdout=subprocess.PIPE).stdout)
    rows = {}
    log = mavutil.mavlink_connection(path)
    while (m := log.recv_msg()) is not None:
        rows.setdefault(m.get_type(), []).append(m)
    problems, checked = [], 0
    for name in sorted(set(rows) | set(ours)):
        theirs, mine = rows.get(name, []), ours.get(name, {"count": 0, "fields": {}})
        if len(theirs) != mine["count"]:
            problems.append(f"{name}: {mine['count']} records, pymavlink has {len(theirs)}")
            continue
        for field, got in mine["fields"].items():
            vals = [getattr(m, field) for m in theirs]
            checked += 1
            if isinstance(vals[0], (int, float)):
                fin = [v for v in vals if math.isfinite(v)]
                ok = same(got[0], vals[0]) and same(got[1], vals[-1]) and got[2] == len(fin) and same(got[3], sum(fin), 1e-7)
            else:
                text = [v.decode("utf8", "replace") if isinstance(v, bytes) else v for v in vals]
                ok = [t.split("\0")[0].rstrip() for t in text] == got
            if not ok:
                problems.append(f"{name}.{field} differs: {str(got)[:150]} vs {str(vals[:2])[:150]}")
    total = sum(map(len, rows.values()))
    print(f"{Path(path).name}: {total} records, {len(rows)} types, {checked} fields compared, {len(problems)} differences")
    for p in problems:
        print("  ", p)
    bad += len(problems)
sys.exit(bool(bad))
