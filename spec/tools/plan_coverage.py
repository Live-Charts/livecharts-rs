#!/usr/bin/env python3
"""spec/tools/plan_coverage.py: every spec of the conformance corpus is assigned to exactly one step of PLAN.md, and
PLAN.md names no spec that is not in the corpus. Spec names are written `<folder>/<Group>.<Name>` in PLAN.md."""
import pathlib, re, sys
root = pathlib.Path(__file__).resolve().parents[2]
corpus = sorted(f"{p.parent.name}/{p.stem}" for d in ("samples", "dynamic", "animation", "perf")
                for p in (root / "corpus" / d).glob("*.json"))
named = re.findall(r"`((?:samples|dynamic|animation|perf)/[A-Za-z0-9.]+)`", (root / "PLAN.md").read_text())
ok = True
for s in corpus:
    n = named.count(s)
    if n != 1:
        ok = False
        print(f"{s}: named {n} times in PLAN.md (expected once)")
for s in sorted(set(named) - set(corpus)):
    ok = False
    print(f"{s}: in PLAN.md but not in corpus/")
print(f"{len(corpus)} corpus specs, {len(set(named))} named in PLAN.md: {'OK' if ok else 'MISMATCH'}")
sys.exit(0 if ok else 1)
