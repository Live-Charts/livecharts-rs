//! conformance: the Rust engine against the oracle's references (LiveCharts, C#), the benchmark, and the
//! pull-request report.
//!
//!   conformance run --references <dir> [--corpus corpus] [--out results.json] [--expected <file>]
//!                   [--formats conformance/formatting.tsv] [--tight-bounds conformance/tightbounds.tsv] [spec ...]
//!       Every spec and suite of the references, through the conformance driver (drive.rs), compared float for
//!       float. Prints a table; with --expected, fails (exit 1) on any difference from the expected-unsupported list.
//!       --formats also checks the formatting table (formats.rs): any row that differs fails.
//!       --tight-bounds also checks the tight-bounds table (tightbounds.rs): any row that differs fails.
//!       LVC_DUMP=<dir> writes the Rust frames of every failing suite (.frames format) for inspection.
//!   conformance bench --references <dir> [--corpus corpus] --out <file> [--runs 5] (--passing <results.json> | spec ...)
//!   conformance specs --passing <results.json>       the specs whose settled and anim suites pass (the bench list)
//!   conformance leak --references <dir> [--corpus corpus] [--cycles 4] [--out <file>] [--expected <file>]
//!                    (--passing <results.json> | spec ...)
//!       The leak test (leak.rs): each spec's anim suite, loaded, updated and removed repeatedly on one engine, and
//!       charts whose data, series and pointer change for a long time. With --expected, fails (exit 1) on any
//!       difference from the expected-leaks list (a case outside it that does not return to its baseline, or a
//!       listed case that does now).
//!   conformance ownership <source dir>... [--out <file>]
//!       Counts the shared-ownership and interior-mutability types in the engine's sources (ownership.rs).
//!   conformance size --wasm <file> --glue <file> --out <file>
//!   conformance report --head <results.json> [--base ..] [--dotnet ..] [--dotnet-aot ..] [--rust-head ..] [--rust-base ..]
//!                      [--size-head ..] [--size-base ..] [--ownership-head ..] [--ownership-base ..]
//!                      [--leak-head ..] [--leak-base ..] --out <comment.md> [--fail-on-regression]

mod alloc;
mod bench;
mod drive;
mod formats;
mod leak;
mod ownership;
mod refs;
mod report;
mod table;
mod tightbounds;

#[global_allocator]
static ALLOCATOR: alloc::Counting = alloc::Counting;

use drive::Outcome;
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

struct Args(Vec<String>);

impl Args {
    fn get(&self, name: &str) -> Option<String> {
        self.0.iter().position(|a| a == name).and_then(|i| self.0.get(i + 1)).cloned()
    }
    fn path(&self, name: &str, fallback: &str) -> PathBuf {
        PathBuf::from(self.get(name).unwrap_or_else(|| fallback.to_string()))
    }
    fn flag(&self, name: &str) -> bool {
        self.0.iter().any(|a| a == name)
    }
    /// Arguments that are neither options nor option values.
    fn positional(&self) -> Vec<String> {
        let mut out = Vec::new();
        let mut skip = false;
        for a in self.0.iter().skip(1) {
            if skip {
                skip = false;
            } else if a.starts_with("--") {
                skip = !matches!(a.as_str(), "--fail-on-regression");
            } else {
                out.push(a.clone());
            }
        }
        out
    }
}

fn read_json(path: Option<String>) -> Option<Value> {
    let p = path?;
    let text = std::fs::read_to_string(&p).ok()?;
    serde_json::from_str(&text).ok()
}

pub(crate) fn fail(msg: impl std::fmt::Display) -> ! {
    eprintln!("conformance: {msg}");
    std::process::exit(2)
}

fn main() {
    let args = Args(std::env::args().skip(1).collect());
    let code = match args.0.first().map(String::as_str) {
        Some("run") => run(&args),
        Some("bench") => bench(&args),
        Some("leak") => leak_test(&args),
        Some("ownership") => ownership(&args),
        Some("specs") => {
            for s in passing(&read_json(args.get("--passing")).unwrap_or_else(|| fail("--passing <results.json>"))) {
                println!("{s}");
            }
            0
        }
        Some("size") => size(&args),
        Some("report") => report(&args),
        _ => {
            eprintln!("usage: conformance run|bench|specs|leak|ownership|size|report (see src/main.rs)");
            2
        }
    };
    std::process::exit(code);
}

fn host(args: &Args, refs: &Path) -> Rc<table::TableHost> {
    let t = Rc::new(table::TableHost::load(&refs.join("text.json")).unwrap_or_else(|e| fail(e)));
    livecharts_core::api::set_host(Box::new(table::Shared(t.clone()))).unwrap_or_else(|e| fail(e.message));
    register_maps(args);
    t
}

/// The maps the oracle reads: LiveCharts' built-in world map (registered as "world", the map a map chart shows by
/// default) and the GeoJSON assets next to the specs ("assets/<file>", as a spec's activeMap source names them).
fn register_maps(args: &Args) {
    let world = args.path("--world", "external/LiveCharts2/src/LiveChartsCore/Geo/world.geojson");
    let text = std::fs::read_to_string(&world).unwrap_or_else(|e| fail(format!("{}: {e}", world.display())));
    livecharts_core::api::register_map(livecharts_core::map::WORLD_MAP, &text).unwrap_or_else(|e| fail(e.message));
    let corpus = args.path("--corpus", "corpus");
    for dir in std::fs::read_dir(&corpus).into_iter().flatten().flatten() {
        for f in std::fs::read_dir(dir.path().join("assets")).into_iter().flatten().flatten() {
            let name = f.file_name().to_string_lossy().to_string();
            if name.ends_with(".geojson") {
                let text = std::fs::read_to_string(f.path()).unwrap_or_else(|e| fail(e));
                livecharts_core::api::register_map(&format!("assets/{name}"), &text)
                    .unwrap_or_else(|e| fail(e.message));
            }
        }
    }
}

fn run(args: &Args) -> i32 {
    let refs_dir = args.path("--references", "artifacts/references");
    let corpus = args.path("--corpus", "corpus");
    let table = host(args, &refs_dir);
    let names = if args.positional().is_empty() { refs::list(&refs_dir) } else { args.positional() };
    if names.is_empty() {
        fail(format!("no references in {}", refs_dir.display()));
    }
    // LVC_GC_STRESS=1: every chart's scene collects after every engine call (the output must not change)
    if std::env::var("LVC_GC_STRESS").as_deref() == Ok("1") {
        livecharts_core::api::set_gc_stress(true).unwrap_or_else(|e| fail(e.message));
        println!("GC stress: every scene collects after every engine call (LVC_GC_STRESS=1)");
    }
    let mut results = Map::new();
    let mut outcomes: BTreeMap<(String, String), Outcome> = BTreeMap::new();
    println!("{:<48} {:<22} {:<22} {:<22} {:<22}", "spec", "settled", "hover", "anim", "steps");
    for name in &names {
        let r = refs::load(&refs_dir, name).unwrap_or_else(|e| fail(e));
        let json = refs::spec_json(&corpus, name).unwrap_or_else(|e| fail(e));
        let mut suites = Map::new();
        let mut cells = Vec::new();
        for suite in refs::SUITES {
            if !r.has(suite) {
                cells.push("-".to_string());
                continue;
            }
            let o = drive::run(&r, suite, &json, &table);
            let (frames, passed, detail) = match &o {
                Outcome::Pass { frames } => (*frames, *frames, String::new()),
                Outcome::Fail { frames, passed, first } => (*frames, *passed, first.clone()),
                Outcome::NotPorted(m) | Outcome::OracleError(m) => (r.keys(suite).len(), 0, m.clone()),
            };
            cells.push(match &o {
                Outcome::Pass { .. } | Outcome::Fail { .. } => format!("{} {passed}/{frames}", o.label()),
                _ => o.label().to_string(),
            });
            suites.insert(
                suite.into(),
                json!({ "outcome": o.label(), "frames": frames, "passed": passed, "detail": detail }),
            );
            outcomes.insert((name.clone(), suite.to_string()), o);
        }
        println!("{name:<48} {:<22} {:<22} {:<22} {:<22}", cells[0], cells[1], cells[2], cells[3]);
        results.insert(name.clone(), Value::Object(suites));
    }

    let count = |f: &dyn Fn(&Outcome) -> bool| outcomes.values().filter(|o| f(o)).count();
    let pass = count(&|o| matches!(o, Outcome::Pass { .. }));
    let fails = count(&|o| matches!(o, Outcome::Fail { .. }));
    let not_ported = count(&|o| matches!(o, Outcome::NotPorted(_)));
    let oracle = count(&|o| matches!(o, Outcome::OracleError(_)));
    println!(
        "\n{} specs, {} suites: {pass} pass (bit-exact), {fails} fail, {not_ported} not ported yet, {oracle} skipped by the oracle",
        names.len(),
        outcomes.len()
    );
    for ((spec, suite), o) in &outcomes {
        if let Outcome::Fail { first, .. } = o {
            println!("FAIL {spec} {suite}: {first}");
        }
    }

    // the formatting table: every row must match
    let mut format_failures = 0;
    let mut formatting = Value::Null;
    if let Some(path) = args.get("--formats") {
        // the suites are done: now() reads the system clock again (the table host refuses it)
        livecharts_core::api::set_host(Box::new(livecharts_core::host::FakeHost)).unwrap_or_else(|e| fail(e.message));
        let s = formats::check(Path::new(&path)).unwrap_or_else(|e| fail(e));
        println!("\nformatting table ({path}): {} of {} rows match", s.matched(), s.rows());
        for (kind, (rows, matched)) in &s.kinds {
            println!("  {kind:<9} {matched} / {rows}");
        }
        for f in s.failures.iter().take(50) {
            println!("  DIFF {f}");
        }
        format_failures = s.failures.len();
        let kinds: Map<String, Value> =
            s.kinds.iter().map(|(k, (r, m))| (k.clone(), json!({ "rows": r, "matched": m }))).collect();
        formatting = json!({ "rows": s.rows(), "matched": s.matched(), "kinds": kinds });
    }

    // the tight-bounds table: every row must match
    let mut bounds_failures = 0;
    let mut bounds = Value::Null;
    if let Some(path) = args.get("--tight-bounds") {
        let s = tightbounds::check(Path::new(&path)).unwrap_or_else(|e| fail(e));
        println!(
            "\ntight-bounds table ({path}): {} of {} paths match ({} invalid paths)",
            s.matched, s.rows, s.invalid
        );
        for f in s.failures.iter().take(50) {
            println!("  DIFF {f}");
        }
        bounds_failures = s.failures.len();
        bounds = json!({ "rows": s.rows, "matched": s.matched, "invalid": s.invalid });
    }

    if let Some(out) = args.get("--out") {
        let mut doc = json!({ "engine": "livecharts-core", "specs": results });
        if !formatting.is_null() {
            doc["formatting"] = formatting;
        }
        if !bounds.is_null() {
            doc["tightBounds"] = bounds;
        }
        std::fs::write(&out, serde_json::to_string_pretty(&doc).unwrap() + "\n").unwrap_or_else(|e| fail(e));
    }

    // the expected-unsupported list: every suite not in it must pass; every suite in it must not
    let Some(expected_path) = args.get("--expected") else {
        return if fails > 0 || format_failures > 0 || bounds_failures > 0 { 1 } else { 0 };
    };
    let expected = std::fs::read_to_string(&expected_path).unwrap_or_default();
    let listed: std::collections::BTreeSet<(String, String)> = expected
        .lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
        .filter_map(|l| {
            let mut p = l.split_whitespace();
            Some((p.next()?.to_string(), p.next()?.to_string()))
        })
        .collect();
    let mut problems = Vec::new();
    for (key, o) in &outcomes {
        let is_listed = listed.contains(key);
        match o {
            Outcome::Pass { .. } if is_listed => {
                problems.push(format!("{} {}: passes now, remove it from {expected_path}", key.0, key.1))
            }
            Outcome::Fail { first, .. } if !is_listed => {
                problems.push(format!("{} {}: output differs ({first})", key.0, key.1))
            }
            Outcome::NotPorted(m) if !is_listed => {
                problems.push(format!("{} {}: not ported ({m}) but not expected to be", key.0, key.1))
            }
            _ => {}
        }
    }
    for key in &listed {
        if !outcomes.contains_key(key) && args.positional().is_empty() {
            problems.push(format!("{} {}: listed in {expected_path} but not in the references", key.0, key.1));
        }
    }
    if format_failures > 0 {
        problems.push(format!("the formatting table: {format_failures} row(s) differ"));
    }
    if bounds_failures > 0 {
        problems.push(format!("the tight-bounds table: {bounds_failures} row(s) differ"));
    }
    if problems.is_empty() {
        println!("expected-unsupported list ({} suites): up to date", listed.len());
        0
    } else {
        println!("\nexpected-unsupported list ({expected_path}): {} problem(s)", problems.len());
        for p in &problems {
            println!("  {p}");
        }
        1
    }
}

/// The benchmark's specs: those whose settled and anim suites pass, the two code paths the benchmark measures
/// (first chart with animations off; layout, record and intro frames). A spec whose output differs is not timed.
fn passing(results: &Value) -> Vec<String> {
    let mut out = Vec::new();
    for (name, suites) in results["specs"].as_object().into_iter().flatten() {
        if ["settled", "anim"].iter().all(|s| suites[*s]["outcome"] == "pass") {
            out.push(name.clone());
        }
    }
    out
}

fn bench(args: &Args) -> i32 {
    let refs_dir = args.path("--references", "artifacts/references");
    let corpus = args.path("--corpus", "corpus");
    let table = host(args, &refs_dir);
    let names = match read_json(args.get("--passing")) {
        Some(r) => passing(&r),
        None => args.positional(),
    };
    let runs: usize = args.get("--runs").and_then(|r| r.parse().ok()).unwrap_or(5);
    let specs: Vec<(String, String)> =
        names.iter().map(|n| (n.clone(), refs::spec_json(&corpus, n).unwrap_or_else(|e| fail(e)))).collect();
    let mut result = bench::run(&specs, runs);
    let misses = table.take_misses();
    if !misses.is_empty() {
        result["textMisses"] = json!(misses);
    }
    let out = args.get("--out").unwrap_or_else(|| fail("--out <file>"));
    std::fs::write(&out, serde_json::to_string_pretty(&result).unwrap() + "\n").unwrap_or_else(|e| fail(e));
    println!("bench: {} specs x {runs} runs -> {out}", specs.len());
    0
}

fn leak_test(args: &Args) -> i32 {
    let refs_dir = args.path("--references", "artifacts/references");
    let corpus = args.path("--corpus", "corpus");
    let table = host(args, &refs_dir);
    let results = read_json(args.get("--passing"));
    let names = match &results {
        Some(r) => passing(r),
        None => args.positional(),
    };
    // the steps suites run too where they pass (without a results file: every spec that has one)
    let steps = |name: &str| match &results {
        Some(r) => r["specs"][name]["steps"]["outcome"] == "pass",
        None => true,
    };
    let cycles: usize = args.get("--cycles").and_then(|r| r.parse().ok()).unwrap_or(4);
    let mut leaks = leak::run(&refs_dir, &corpus, &names, &steps, cycles);
    for (name, _) in leak::STREAMS {
        leaks.push(leak::stream(name, cycles));
    }
    table.take_misses();
    for l in &leaks {
        let growth: Vec<String> = l.growth.iter().map(|g| g.to_string()).collect();
        let state = match (&l.error, l.leaks()) {
            (Some(e), _) => format!("ERROR {e}"),
            (None, true) => "LEAK".to_string(),
            (None, false) => "ok".to_string(),
        };
        println!("{:<48} {state:<6} bytes over the baseline after each cycle: {}", l.name, growth.join(", "));
    }
    let leaking: Vec<&leak::SpecLeak> = leaks.iter().filter(|l| l.leaks()).collect();
    let errors = leaks.iter().filter(|l| l.error.is_some()).count();
    println!(
        "\nleak test: {} cases x {cycles} cycles after the warm-up: {} return to the baseline, {} leak, {errors} error(s)",
        leaks.len(),
        leaks.len() - leaking.len() - errors,
        leaking.len()
    );
    if let Some(out) = args.get("--out") {
        let v = leak::to_json(&leaks, cycles);
        std::fs::write(&out, serde_json::to_string_pretty(&v).unwrap() + "\n").unwrap_or_else(|e| fail(e));
    }
    // the expected-leaks list: every case not in it must return to the baseline; every case in it must still leak
    let listed: std::collections::BTreeSet<String> = match args.get("--expected") {
        Some(path) => std::fs::read_to_string(&path)
            .unwrap_or_default()
            .lines()
            .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
            .filter_map(|l| l.split('\t').next().map(|n| n.trim().to_string()))
            .collect(),
        None => Default::default(),
    };
    let mut problems = Vec::new();
    for l in &leaks {
        match (l.leaks(), listed.contains(&l.name)) {
            (true, false) => problems.push(format!("{}: leaks, and is not in the expected-leaks list", l.name)),
            (false, true) if l.error.is_none() => problems
                .push(format!("{}: returns to the baseline now, remove it from the expected-leaks list", l.name)),
            _ => {}
        }
        if let Some(e) = &l.error {
            problems.push(format!("{}: {e}", l.name));
        }
    }
    if problems.is_empty() {
        println!("expected-leaks list ({} cases): up to date", listed.len());
        0
    } else {
        println!("\n{} problem(s):", problems.len());
        for p in &problems {
            println!("  {p}");
        }
        1
    }
}

fn ownership(args: &Args) -> i32 {
    let dirs = args.positional();
    if dirs.is_empty() {
        fail("conformance ownership <source dir>... [--out <file>]");
    }
    let v = ownership::count(&dirs.iter().map(PathBuf::from).collect::<Vec<_>>());
    println!("{v}");
    if let Some(out) = args.get("--out") {
        std::fs::write(out, v.to_string() + "\n").unwrap_or_else(|e| fail(e));
    }
    0
}

fn brotli_size(data: &[u8]) -> usize {
    let mut out = Vec::new();
    let params = brotli::enc::BrotliEncoderParams { quality: 11, lgwin: 24, ..Default::default() };
    brotli::BrotliCompress(&mut std::io::Cursor::new(data), &mut out, &params).unwrap_or_else(|e| fail(e));
    out.len()
}

fn size(args: &Args) -> i32 {
    let wasm = std::fs::read(args.get("--wasm").unwrap_or_else(|| fail("--wasm <file>"))).unwrap_or_else(|e| fail(e));
    let glue = std::fs::read(args.get("--glue").unwrap_or_else(|| fail("--glue <file>"))).unwrap_or_else(|e| fail(e));
    let v = json!({
        "wasmRaw": wasm.len(),
        "wasmBrotli": brotli_size(&wasm),
        "glueRaw": glue.len(),
        "glueBrotli": brotli_size(&glue),
    });
    println!("{v}");
    if let Some(out) = args.get("--out") {
        std::fs::write(out, v.to_string() + "\n").unwrap_or_else(|e| fail(e));
    }
    0
}

fn report(args: &Args) -> i32 {
    let inputs = report::Inputs {
        head: read_json(args.get("--head")).unwrap_or_else(|| fail("--head <results.json>")),
        base: read_json(args.get("--base")),
        dotnet: read_json(args.get("--dotnet")),
        dotnet_aot: read_json(args.get("--dotnet-aot")),
        rust_head: read_json(args.get("--rust-head")),
        rust_base: read_json(args.get("--rust-base")),
        size_head: read_json(args.get("--size-head")),
        size_base: read_json(args.get("--size-base")),
        ownership_head: read_json(args.get("--ownership-head")),
        ownership_base: read_json(args.get("--ownership-base")),
        leak_head: read_json(args.get("--leak-head")),
        leak_base: read_json(args.get("--leak-base")),
    };
    let r = report::build(&inputs);
    let out = args.get("--out").unwrap_or_else(|| fail("--out <file>"));
    std::fs::write(&out, &r.markdown).unwrap_or_else(|e| fail(e));
    println!("{}", r.markdown);
    if !r.regressions.is_empty() {
        eprintln!("performance regressions beyond the noise gate: {}", r.regressions.join("; "));
        if args.flag("--fail-on-regression") {
            return 1;
        }
    }
    0
}
