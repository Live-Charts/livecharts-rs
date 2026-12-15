# Conformance corpus

The specs every engine is tested on. Each one is a LiveCharts JSON spec (`spec/SPEC.md`), valid against
`spec/schema/livecharts.schema.json` (`python3 spec/tools/validate.py`). The oracle (`oracle/`) runs each spec through
LiveCharts (C#) and writes the reference outputs. The Rust conformance runner must reproduce them float for float.

| folder | specs | what they cover |
|---|---:|---|
| `samples/` | 111 | one spec per LiveCharts sample (the samples gallery), written so that the spec and the real sample render the same pixels. Tested settled, through the intro animation (0 to 1200 ms, a frame every 50 ms), and with the pointer at the chart's center (hover) |
| `dynamic/` | 7 | samples whose data or behavior changes (update operations, behaviors in the spec) |
| `animation/` | 22 | update operations, pointer moves and clicks at fixed times on the controlled clock (`test.animation`), so overlapping transitions are compared frame by frame |
| `perf/` | 2 | large charts for the benchmarks (10,000 points, 2 x 1,000 columns) |

`samples/assets/` holds the files that specs reference (a GeoJSON map).

The `test` block of a spec is for the test drivers only (SPEC.md 5): engines ignore it. Its `animation.events` are
the operations, moves and clicks of the animation suites. Their `$ref…`/`$vm…` placeholders stand for data that the
real sample generated at random. The oracle replaces them with values from a generator seeded per spec, and writes
the resolved schedule into the reference, so every engine replays exactly the same operations.

Each spec belongs to one step of `PLAN.md` (`python3 spec/tools/plan_coverage.py` checks it).
