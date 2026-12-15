#!/usr/bin/env python3
"""spec/tools/validate.py: validates every spec file of the conformance corpus (corpus/samples, dynamic, animation,
perf) against spec/schema/livecharts.schema.json, and the update operations inside their "test" blocks against
spec/schema/livecharts.ops.schema.json.
Test-only tokens ($ref..., $vm..., $changed...) are replaced by placeholders of the right shape first.
Needs the jsonschema package (python3 -m venv v && v/bin/pip install jsonschema)."""
import json, glob, pathlib, sys
from jsonschema import Draft202012Validator
from referencing import Registry, Resource
root = pathlib.Path(__file__).resolve().parents[2]  # the repository
chart = json.load(open(root / "spec/schema/livecharts.schema.json"))
ops = json.load(open(root / "spec/schema/livecharts.ops.schema.json"))
reg = Registry().with_resources([(chart["$id"], Resource.from_contents(chart)), (ops["$id"], Resource.from_contents(ops)),
                                 ("livecharts.schema.json", Resource.from_contents(chart))])
vc = Draft202012Validator(chart, registry=reg); vo = Draft202012Validator(ops, registry=reg)

def placeholders(n, key=None):
    if isinstance(n, dict): return {k: (True if k == "if" else placeholders(v, k)) for k, v in n.items() if k != "forEach"}
    if isinstance(n, list): return [placeholders(x) for x in n]
    if isinstance(n, str) and n.startswith(("$ref.", "$vm.", "$changed", "=")) and key in ("values", "fields", "index", "value", "target"):
        return {"values": [], "fields": {}, "index": 0, "target": "x"}.get(key, 0)
    return n

def test_ops(spec):
    t = spec.get("test") or {}
    for st in t.get("steps", []): yield from ([st["spec"]] if "spec" in st else [])
    for e in (t.get("animation") or {}).get("events", []): yield from ([e["spec"]] if "spec" in e else [])
    for handler in (t.get("on") or {}).values(): yield handler
    for c in [spec] + spec.get("charts", []):
        for handler in (c.get("on") or {}).values(): yield handler

bad = 0; files = sorted(f for d in ("samples", "dynamic", "animation", "perf") for f in glob.glob(str(root / "corpus" / d / "*.json")))
def target(spec):
    # validate against the definition the file is (precise errors), the whole schema accepts the same
    if "charts" in spec: return {"$ref": "#/$defs/layout"}
    return {"$ref": f"#/$defs/chart.{spec.get('chart', 'cartesian')}"}

def against(ref):
    v = {k: x for k, x in chart.items() if k != "anyOf"}; v["$ref"] = ref["$ref"]
    return Draft202012Validator(v, registry=reg)

def chart_errors(spec):
    if "charts" in spec:
        yield from (e for e in against(target(spec)).iter_errors({k: v for k, v in spec.items() if k != "charts"} | {"charts": []}))
        for i, c in enumerate(spec["charts"]):
            for e in against(target(c)).iter_errors(c):
                e.path.appendleft(i); e.path.appendleft("charts"); yield e
    else:
        yield from against(target(spec)).iter_errors(spec)

def explain(instance, at):
    # an anyOf failure on a typed object: check it against its own type's definition, recursively
    if isinstance(instance, dict) and isinstance(instance.get("type"), str) and f"type.{instance['type']}" in chart["$defs"]:
        out = []
        for e in against({"$ref": f"#/$defs/type.{instance['type']}"}).iter_errors(instance):
            sub = at + ("/" if at else "") + "/".join(map(str, e.absolute_path))
            out.extend(explain(e.instance, sub) if e.context else [f"  {sub}: {e.message[:160]}"])
        return out or [f"  {at}: valid against type.{instance['type']} but not where it is used"]
    if isinstance(instance, list):
        out = [x for i, item in enumerate(instance) for x in explain(item, f"{at}/{i}")
               if not x.endswith("matches none of the allowed shapes") or not isinstance(item, (int, float, str))]
        return out or [f"  {at}: the list matches none of the allowed shapes"]
    return [f"  {at}: {str(instance)[:100]} matches none of the allowed shapes"]

for f in files:
    spec = json.load(open(f)); errs = []
    for e in sorted(chart_errors(spec), key=lambda e: list(e.absolute_path)):
        # report the deepest cause of an anyOf failure, it names the real problem
        errs.extend(explain(e.instance, '/'.join(map(str, e.absolute_path))) if e.context else [f"  {'/'.join(map(str, e.absolute_path))}: {e.message[:160]}"])
    for o in test_ops(spec):
        for e in vo.iter_errors(placeholders(o)): errs.append(f"  test op: {e.message[:160]}")
    if errs:
        bad += 1; print(pathlib.Path(f).relative_to(root)); print("\n".join(errs[:6]))
print(f"{len(files) - bad}/{len(files)} spec files valid")
sys.exit(1 if bad else 0)
