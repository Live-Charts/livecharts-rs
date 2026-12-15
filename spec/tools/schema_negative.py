#!/usr/bin/env python3
"""spec/tools/schema_negative.py: the schema must reject broken specs (typos, wrong enums, bad colors, wrong shapes, bad ops)."""
import json, copy, sys, os
os.chdir(os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", ".."))  # the repository
from jsonschema import Draft202012Validator
from referencing import Registry, Resource
chart = json.load(open("spec/schema/livecharts.schema.json")); ops = json.load(open("spec/schema/livecharts.ops.schema.json"))
reg = Registry().with_resources([(chart["$id"], Resource.from_contents(chart)), ("livecharts.schema.json", Resource.from_contents(chart))])
vc = Draft202012Validator(chart, registry=reg); vo = Draft202012Validator(ops, registry=reg)
base = json.load(open("corpus/samples/Bars.Basic.json")); base.pop("test", None)
cases = {
  "typo in a series property (shwoDataLabels)": lambda d: d["series"][0].__setitem__("shwoDataLabels", True),
  "unknown series type": lambda d: d["series"][0].__setitem__("type", "colum"),
  "bad enum value (legendPosition: middle)": lambda d: d.__setitem__("legendPosition", "middle"),
  "bad color (#12)": lambda d: d["xAxes"][0].__setitem__("separatorsPaint", "#12"),
  "number as text (minStep: 'one')": lambda d: d["xAxes"][0].__setitem__("minStep", "one"),
  "unknown chart key": lambda d: d.__setitem__("zoomModes", "x"),
  "paint object without type": lambda d: d["xAxes"][0].__setitem__("ticksPaint", {"color": "#000"}),
  "padding with 3 numbers": lambda d: d["series"][0].__setitem__("padding", [1, 2, 3]),
  "unknown geometry name": lambda d: d["series"][0].__setitem__("geometry", "stars"),
  "untyped paint inside defaults": lambda d: d.__setitem__("defaults", {"column": {"fill": {"color": "#f00"}}}),
  "unknown key inside defaults": lambda d: d.__setitem__("defaults", {"axis": {"labelz": ["a"]}}),
  "behavior on an unknown event": lambda d: d.__setitem__("on", {"pointerClick": [{"op": "clear", "target": "a"}]}),
  "behavior op without op": lambda d: d.__setitem__("on", {"pointerDown": [{"target": "a"}]}),
}
ok = True
base_ok = not list(vc.iter_errors(base))
print("valid base:", base_ok)
for name, f in cases.items():
    d = copy.deepcopy(base); f(d); rejected = bool(list(vc.iter_errors(d))); ok &= rejected
    print(("rejected " if rejected else "ACCEPTED ") + name)
for name, op in {"unknown op": {"op": "sett", "target": "a"}, "set without path": {"op": "set", "target": "a", "value": 1},
                 "unknown command": {"op": "command", "target": "m", "name": "spin"}}.items():
    rejected = bool(list(vo.iter_errors(op))); ok &= rejected; print(("rejected " if rejected else "ACCEPTED ") + name)
print("ALL REJECTED" if ok else "SOME ACCEPTED")
sys.exit(0 if ok and base_ok else 1)
