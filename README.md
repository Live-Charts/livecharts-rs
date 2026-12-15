# livecharts-rs

> **Experimental.** This repository is an experiment. It is not production-ready and it is not an official
> LiveCharts release. Nothing here is published as a package. APIs, formats and the code itself may change at any
> time, and the project may be dropped.

livecharts-rs is a port of the [LiveCharts](https://github.com/beto-rodriguez/LiveCharts2) core to Rust. It is
based on LiveCharts, but it is not LiveCharts. LiveCharts (C#) is still the main product and the reference
implementation, and this port follows it.

## What it is for

LiveCharts can be described by a JSON spec: a chart, its series, axes, styles, animations and update operations,
with no .NET code. This repository builds a small native engine for that JSON. Hosts are the web (wasm), a native
library with a C API (`lvc.h`), and later language bindings. The engine records each frame as a flat
drawing-command buffer, and a host paints that buffer with its own graphics library.

An earlier experiment ported a slice of the core (cartesian line and column charts) to Rust. Its output was
bit-identical to the .NET engine on 611 of 611 animation frames. The Rust wasm was about 12 times smaller, and
the engine was about 3 times faster. This repository continues from that slice, one step at a time. The steps
are in [PLAN.md](PLAN.md).

## How it is judged

Only by tests against LiveCharts (C#):

1. **Same output.** An *oracle* runs the real LiveCharts code (C#, pinned as a git submodule) on every spec of
   the conformance corpus. It writes reference outputs: the drawing commands of the settled chart and of every
   animation frame, on a controlled clock. The Rust engine must produce the same commands, float for float. A spec
   that the Rust engine does not support yet is reported as *not ported yet*. It never counts as a pass.
2. **Memory and speed.** Every pull request reports the time to first chart, the time per frame, allocations,
   peak memory and the wasm size. Each is compared with .NET and with the base branch, behind a noise gate.

Every pull request shows these tables in its description and in a CI comment:

- conformance before and after (specs and frames that pass, fail, or are not ported yet);
- performance (Rust vs .NET, Rust vs base);
- memory and size.

## Layout

The layout fills in as the first pull requests land.

| path | what |
|---|---|
| `PLAN.md` | the porting roadmap, as a sequence of stacked pull requests |
| `ARCHITECTURE.md` | the engine's design: one owner, per-chart arenas, messages in and state out, the panic boundary |
| `spec/` | the contracts: the JSON spec and its schema, the drawing-command buffer, the C API |
| `corpus/` | the conformance corpus: the test specs |
| `oracle/` | the C# oracle that produces the references from LiveCharts itself |
| `crates/` | the Rust engine, the wasm package, the conformance runner and the benchmarks |

## License

MIT, see [LICENSE](LICENSE). This port is derived from LiveCharts (MIT). The oracle contains code derived
from Skia (BSD-3-Clause) and SkiaSharp (MIT). See [NOTICE](NOTICE).
