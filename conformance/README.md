# Conformance

The Rust engine is compared with LiveCharts float for float, on every spec of the corpus and in three suites
(settled, hover, anim). The references come from the oracle (`oracle/README.md`). The runner is
`crates/conformance`.

```sh
# the references: build the oracle and run it (or download the "references" artifact of a CI run)
dotnet build oracle/Oracle/Oracle.csproj -c Release
dotnet oracle/Oracle/bin/Release/net10.0/oracle.dll references --out artifacts/references

cargo run --profile bench-native -p conformance -- run --references artifacts/references \
    --expected conformance/expected-unsupported.tsv
```

Each suite ends up in one of these states:

| outcome | meaning |
|---|---|
| pass | every frame equal, bit for bit |
| FAIL | the engine ran the suite, and a frame differs (the report gives the first differing float) |
| not ported yet | the engine refused the spec or an operation (`Error::not_ported`) |
| oracle error | the oracle has no reference for the suite (`oracle/skip.tsv`) |

`expected-unsupported.tsv` lists every suite that is not expected to pass yet. CI fails when a suite outside the
list does not pass, and when a listed suite starts passing. In that case, remove its line, so the progress shows
in the pull request.

`LVC_DUMP=<dir>` writes the Rust frames of every failing suite in the references' `.frames` format, next to the
oracle's, for a diff.

## Benchmark

`conformance bench` and `oracle bench` make the same measurements on the same specs (those whose settled and anim
suites pass), with text answered from the same table:

| measurement | what |
|---|---|
| first chart | load + resize + measure + first frame, animations off, after a warm-up run |
| layout + record | one measure and one frame of a loaded chart, mean of 20 |
| intro frame | one intro-animation frame on the controlled clock, no measure, mean of 20 |
| cold first chart | the process's first chart (JIT compilation included for .NET JIT) |
| allocated | bytes allocated by the first chart and per frame (.NET: GC allocated bytes; Rust: a counting allocator) |
| retained | the live heap a loaded chart keeps |
| peak RSS | the process's peak resident memory over the whole benchmark |

CI runs 5 runs per spec, twice (the first round warms the machine), for this branch, the pull request's base,
.NET JIT and .NET NativeAOT. The report's noise gate, the same as LiveCharts' `benchmarks.yml`, counts a head vs base
change only when it is beyond 15% **and** 3 combined standard errors of the mean.
