<!--
Every pull request is judged by tests against LiveCharts (C#). CI posts a comment with the three tables below,
filled from this commit (the "Conformance, performance and size" comment, also in the run's summary). Copy its
summary rows here or link to it. A step of PLAN.md lists the specs it should make pass.
-->

## What this changes

<!-- The PLAN.md step, what it ports, which LiveCharts sources it follows. -->

## Conformance (Rust vs LiveCharts C#, float for float)

| | before (base) | after (this PR) | change |
|---|---:|---:|---:|
| suites passing, bit-exact | | | |
| suites failing (output differs) | | | |
| suites not ported yet | | | |
| suites the oracle skips (not deterministic yet) | | | |
| specs passing every suite the oracle runs | | | |
| frames equal | | | |

- [ ] No suite that passed before fails now.
- [ ] `conformance/expected-unsupported.tsv` lists only what still does not pass (CI checks it).
- [ ] `references/manifest.tsv` did not change, or the change is explained (a LiveCharts bump, a corpus or an oracle change).

## Performance (ms; a change counts only beyond 15% and 3 combined standard errors)

| metric | Rust vs .NET JIT | Rust vs .NET NativeAOT | Rust head vs base |
|---|---:|---:|---|
| first chart | | | |
| layout + record (per frame) | | | |
| intro frame | | | |

## Memory and size

| | .NET | Rust base | Rust head |
|---|---:|---:|---:|
| wasm, brotli -q 11 | | | |
| process peak memory (RSS) | | | |
| allocated per frame, sum over the specs | | | |
| retained by the charts, sum over the specs | | | |
