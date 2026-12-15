//! The pull-request report: three markdown tables (conformance before and after, performance, memory and size)
//! from the runner's results, the benchmarks of both engines and the wasm sizes. The same tables go in the PR
//! comment and in the PR description template (.github/pull_request_template.md).

use serde_json::Value;
use std::collections::BTreeSet;
use std::fmt::Write;

/// The noise gate (as LiveCharts' benchmarks.yml): a change counts only beyond 15% AND 3 combined standard errors.
pub const GATE_PERCENT: f64 = 15.0;
pub const GATE_SIGMAS: f64 = 3.0;

/// The .NET wasm engine's size, measured in the spike (NativeAOT-LLVM builds only on Windows, so CI cannot rebuild
/// it): `brotli -q 11` at LiveCharts e7c930a5e. lite-cartesian is the build with the same chart kinds as the slice.
/// The last value is the engine's own JS (glue + engine loader, brotli): the page total minus the wasm and minus the
/// buffer painter, which both engines share (12,355 B).
pub const DOTNET_WASM: [(&str, u64, u64, u64); 2] = [
    ("lite-cartesian, cartesian only", 4_631_614, 1_017_588, 25_332),
    ("default, every chart kind", 8_687_297, 1_726_066, 25_428),
];

pub struct Inputs {
    pub head: Value,
    pub base: Option<Value>,
    pub dotnet: Option<Value>,
    pub dotnet_aot: Option<Value>,
    pub rust_head: Option<Value>,
    pub rust_base: Option<Value>,
    pub size_head: Option<Value>,
    pub size_base: Option<Value>,
    pub ownership_head: Option<Value>,
    pub ownership_base: Option<Value>,
    pub leak_head: Option<Value>,
    pub leak_base: Option<Value>,
}

pub struct Report {
    pub markdown: String,
    pub regressions: Vec<String>,
}

fn counts(results: &Value) -> [usize; 6] {
    // pass, fail, not ported, oracle, specs fully passing, frames equal
    let mut c = [0usize; 6];
    for (_, suites) in results["specs"].as_object().into_iter().flatten() {
        let mut all = true;
        let mut any = false;
        for (_, s) in suites.as_object().into_iter().flatten() {
            match s["outcome"].as_str().unwrap_or("") {
                "pass" => {
                    c[0] += 1;
                    any = true
                }
                "FAIL" => {
                    c[1] += 1;
                    all = false
                }
                "not ported yet" => {
                    c[2] += 1;
                    all = false
                }
                _ => c[3] += 1,
            }
            c[5] += s["passed"].as_u64().unwrap_or(0) as usize;
        }
        if all && any {
            c[4] += 1;
        }
    }
    c
}

fn outcome(results: Option<&Value>, spec: &str, suite: &str) -> String {
    results.and_then(|r| r["specs"][spec][suite]["outcome"].as_str()).unwrap_or("-").to_string()
}

fn cell(results: &Value, spec: &str, suite: &str) -> String {
    let s = &results["specs"][spec][suite];
    match s["outcome"].as_str().unwrap_or("-") {
        "pass" => format!("pass {}/{}", s["passed"], s["frames"]),
        "FAIL" => format!("**FAIL** {}/{}", s["passed"], s["frames"]),
        "not ported yet" => "not ported".into(),
        "oracle error" => "skipped".into(),
        o => o.into(),
    }
}

fn signed(n: i64) -> String {
    if n > 0 {
        format!("+{n}")
    } else {
        n.to_string()
    }
}

fn stats(v: &Value) -> Option<(f64, f64)> {
    let a: Vec<f64> = v.as_array()?.iter().filter_map(|x| x.as_f64()).collect();
    if a.is_empty() {
        return None;
    }
    let n = a.len() as f64;
    let mean = a.iter().sum::<f64>() / n;
    let var = if a.len() > 1 { a.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / (n - 1.0) } else { 0.0 };
    Some((mean, (var / n).sqrt()))
}

fn ms(v: f64) -> String {
    if v >= 100.0 {
        format!("{v:.0}")
    } else if v >= 10.0 {
        format!("{v:.1}")
    } else if v >= 1.0 {
        format!("{v:.2}")
    } else {
        format!("{v:.3}")
    }
}

fn bytes(v: f64) -> String {
    if v.abs() >= 1_048_576.0 {
        format!("{:.1} MB", v / 1_048_576.0)
    } else if v.abs() >= 1024.0 {
        format!("{:.1} KB", v / 1024.0)
    } else {
        format!("{v:.0} B")
    }
}

fn thousands(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// head vs base under the noise gate: the change in percent and whether it passes the gate (Some(true) = slower).
fn gate(base: Option<(f64, f64)>, head: Option<(f64, f64)>) -> (String, Option<bool>) {
    match (base, head) {
        (Some((bm, bs)), Some((hm, hs))) if bm > 0.0 => {
            let pct = (hm - bm) / bm * 100.0;
            let se = (bs * bs + hs * hs).sqrt();
            let significant = pct.abs() > GATE_PERCENT && (hm - bm).abs() > GATE_SIGMAS * se;
            let text = format!("{pct:+.0}%");
            if significant {
                (format!("**{text}**"), Some(pct > 0.0))
            } else {
                (text, None)
            }
        }
        _ => ("n/a".into(), None),
    }
}

/// The suites of a spec: settled, hover and anim for every spec, steps for the specs with `test.steps`.
const SUITES: [&str; 4] = ["settled", "hover", "anim", "steps"];

pub fn build(i: &Inputs) -> Report {
    let mut md = String::new();
    let mut regressions = Vec::new();

    // ---------------------------------------------------------------------------------------------- conformance
    let h = counts(&i.head);
    let b = i.base.as_ref().map(counts);
    let _ = writeln!(md, "### Conformance (Rust vs LiveCharts C#, float for float)\n");
    let _ = writeln!(md, "| | before (base) | after (this PR) | change |\n|---|---:|---:|---:|");
    let rows = [
        ("suites passing, bit-exact", 0),
        ("suites failing (output differs)", 1),
        ("suites not ported yet", 2),
        ("suites the oracle skips (not deterministic yet)", 3),
        ("specs passing every suite the oracle runs", 4),
        ("frames equal", 5),
    ];
    for (label, k) in rows {
        let before = b.map(|b| b[k].to_string()).unwrap_or_else(|| "no engine".into());
        let change = b.map(|b| signed(h[k] as i64 - b[k] as i64)).unwrap_or_else(|| signed(h[k] as i64));
        let _ = writeln!(md, "| {label} | {before} | {} | {change} |", h[k]);
    }
    let total_specs = i.head["specs"].as_object().map(|o| o.len()).unwrap_or(0);
    let _ = writeln!(
        md,
        "\n{} specs, 3 suites each (settled, hover, anim), and a steps suite for the specs with `test.steps`. A suite \
         passes when every frame is equal, bit for bit.",
        total_specs
    );

    let mut newly = Vec::new();
    let mut lost = Vec::new();
    let specs: BTreeSet<String> = i.head["specs"].as_object().into_iter().flatten().map(|(k, _)| k.clone()).collect();
    for spec in &specs {
        for suite in SUITES {
            let now = outcome(Some(&i.head), spec, suite);
            let before = outcome(i.base.as_ref(), spec, suite);
            if now == "pass" && before != "pass" {
                newly.push(format!("`{spec}` {suite}"));
            }
            if before == "pass" && now != "pass" {
                lost.push(format!("`{spec}` {suite} ({now})"));
            }
        }
    }
    if !lost.is_empty() {
        let _ = writeln!(md, "\n**Regressions ({}):** {}", lost.len(), lost.join(", "));
    }
    if !newly.is_empty() {
        let shown: Vec<_> = newly.iter().take(60).cloned().collect();
        let more = if newly.len() > 60 { format!(" and {} more", newly.len() - 60) } else { String::new() };
        let _ = writeln!(md, "\nNewly passing ({}): {}{more}", newly.len(), shown.join(", "));
    }
    let fails: Vec<String> = specs
        .iter()
        .flat_map(|s| SUITES.map(|x| (s.clone(), x)))
        .filter(|(s, x)| outcome(Some(&i.head), s, x) == "FAIL")
        .map(|(s, x)| format!("`{s}` {x}: {}", i.head["specs"][&s][x]["detail"].as_str().unwrap_or("")))
        .collect();
    if !fails.is_empty() {
        let _ = writeln!(md, "\n**Failing:**\n");
        for f in fails.iter().take(30) {
            let _ = writeln!(md, "- {f}");
        }
    }
    let _ = writeln!(
        md,
        "\n<details><summary>Every spec</summary>\n\n| spec | settled | hover | anim | steps |\n|---|---|---|---|---|"
    );
    for spec in &specs {
        let _ = writeln!(
            md,
            "| `{spec}` | {} | {} | {} | {} |",
            cell(&i.head, spec, "settled"),
            cell(&i.head, spec, "hover"),
            cell(&i.head, spec, "anim"),
            cell(&i.head, spec, "steps")
        );
    }
    let _ = writeln!(md, "\n</details>\n");

    // ---------------------------------------------------------------------------------------- the formatting table
    let f = &i.head["formatting"];
    if let (Some(rows), Some(matched)) = (f["rows"].as_u64(), f["matched"].as_u64()) {
        let _ = writeln!(md, "### Formatting table (conformance/formatting.tsv, Rust vs .NET)\n");
        let _ = writeln!(md, "| kind | match | differ |\n|---|---:|---:|");
        for (kind, k) in f["kinds"].as_object().into_iter().flatten() {
            let (r, m) = (k["rows"].as_u64().unwrap_or(0), k["matched"].as_u64().unwrap_or(0));
            let _ = writeln!(md, "| {kind} | {m} | {} |", r - m);
        }
        let _ = writeln!(md, "| **all** | **{matched} of {rows}** | **{}** |\n", rows - matched);
    }

    // ------------------------------------------------------------------------------------- the tight-bounds table
    let b = &i.head["tightBounds"];
    if let (Some(rows), Some(matched)) = (b["rows"].as_u64(), b["matched"].as_u64()) {
        let invalid = b["invalid"].as_u64().unwrap_or(0);
        let _ = writeln!(
            md,
            "### Tight-bounds table (conformance/tightbounds.tsv, Rust vs .NET)\n\n\
             SVG path data parsed and measured (`SKPath.ParseSvgPathData`, `GetTightBounds`): **{matched} of {rows}** \
             paths match bit for bit ({invalid} of them invalid data), {} differ.\n",
            rows - matched
        );
    }

    // ---------------------------------------------------------------------------------------------- performance
    let _ = writeln!(md, "### Performance (ms, mean of the runs; lower is better)\n");
    let Some(rh) = i.rust_head.as_ref() else {
        let _ = writeln!(md, "No benchmark ran.\n");
        return Report { markdown: md, regressions };
    };
    let runs = rh["runs"].as_u64().unwrap_or(0);
    let dotnets: Vec<(&str, &Value)> = [("JIT", i.dotnet.as_ref()), ("NativeAOT", i.dotnet_aot.as_ref())]
        .into_iter()
        .filter_map(|(n, v)| Some((n, v?)))
        .collect();
    let runtimes: Vec<String> = dotnets.iter().map(|(_, v)| v["runtime"].as_str().unwrap_or("?").to_string()).collect();
    let _ = writeln!(
        md,
        "Same runner, same specs (the {} specs that pass), text answered from the same table. .NET: {}. Rust: {}. {runs} runs; \
         frame times average {} iterations. \
         Noise gate for head vs base: a change counts only beyond {GATE_PERCENT}% **and** {GATE_SIGMAS} combined standard errors (in bold).\n",
        rh["specs"].as_object().map(|o| o.len()).unwrap_or(0),
        if runtimes.is_empty() { "not run".to_string() } else { runtimes.join(", ") },
        rh["runtime"].as_str().unwrap_or("?"),
        rh["iterations"]
    );
    let metrics =
        [("firstChartMs", "first chart"), ("frameMs", "layout + record (per frame)"), ("introFrameMs", "intro frame")];
    let bench_specs: Vec<String> = rh["specs"].as_object().into_iter().flatten().map(|(k, _)| k.clone()).collect();
    // summary: geometric mean over the specs of the .NET / Rust time ratio, per metric and .NET runtime
    let mut head = String::from("| metric |");
    let mut rule = String::from("|---|");
    for (n, _) in &dotnets {
        head += &format!(" Rust vs .NET {n} (geomean) |");
        rule += "---:|";
    }
    let _ = writeln!(md, "{head} Rust head vs base |\n{rule}---|");
    let mut detail = String::new();
    let mut dhead = String::from("| spec | metric |");
    let mut drule = String::from("|---|---|");
    for (n, _) in &dotnets {
        dhead += &format!(" .NET {n} |");
        drule += "---:|";
    }
    let _ =
        writeln!(detail, "{dhead} Rust base | Rust head | Rust vs .NET | head vs base |\n{drule}---:|---:|---:|---:|");
    for (key, label) in metrics {
        let mut logs = vec![vec![]; dotnets.len()];
        let mut changes = vec![];
        for spec in &bench_specs {
            let hb = stats(&rh["specs"][spec][key]);
            let bb = i.rust_base.as_ref().and_then(|r| stats(&r["specs"][spec][key]));
            let f = |x: Option<(f64, f64)>| x.map(|(m, _)| ms(m)).unwrap_or_else(|| "n/a".into());
            let mut cells = String::new();
            let mut ratios = vec![];
            for (n, (_, d)) in dotnets.iter().enumerate() {
                let dm = stats(&d["specs"][spec][key]);
                cells += &format!(" {} |", f(dm));
                if let (Some((dm, _)), Some((hm, _))) = (dm, hb) {
                    if hm > 0.0 {
                        logs[n].push((dm / hm).ln());
                        ratios.push(format!("{:.1}x", dm / hm));
                    }
                }
            }
            let (change, sig) = gate(bb, hb);
            if sig == Some(true) {
                regressions.push(format!("{spec} {label} {change}"));
            }
            if sig.is_some() {
                changes.push(format!("`{spec}` {change}"));
            }
            let ratio = if ratios.is_empty() { "n/a".to_string() } else { ratios.join(" / ") };
            let _ = writeln!(detail, "| `{spec}` | {label} |{cells} {} | {} | {ratio} | {change} |", f(bb), f(hb));
        }
        let mut row = format!("| {label} |");
        for l in &logs {
            row += &if l.is_empty() {
                " n/a |".to_string()
            } else {
                format!(" {:.1}x faster |", (l.iter().sum::<f64>() / l.len() as f64).exp())
            };
        }
        let vs_base = if i.rust_base.is_none() {
            "no base engine".to_string()
        } else if changes.is_empty() {
            "no significant change".to_string()
        } else {
            changes.join(", ")
        };
        let _ = writeln!(md, "{row} {vs_base} |");
    }
    let cold =
        |v: Option<&Value>| v.and_then(|v| v["coldFirstChartMs"].as_f64()).map(ms).unwrap_or_else(|| "n/a".into());
    let mut row = format!(
        "| cold first chart, ms (the process's first chart, `{}`) |",
        bench_specs.first().map(String::as_str).unwrap_or("-")
    );
    for (n, d) in &dotnets {
        row += &format!(" .NET {n} {} vs Rust {} |", cold(Some(d)), cold(Some(rh)));
    }
    let _ = writeln!(md, "{row} base {} |", cold(i.rust_base.as_ref()));
    let _ = writeln!(md, "\n<details><summary>Per spec</summary>\n\n{detail}\n</details>\n");

    // ---------------------------------------------------------------------------------------------- memory and size
    let _ = writeln!(md, "### Memory and size\n");
    let _ = writeln!(md, "| | .NET | Rust base | Rust head |\n|---|---:|---:|---:|");
    let sz = |v: Option<&Value>, k: &str| v.and_then(|v| v[k].as_u64()).map(thousands).unwrap_or_else(|| "n/a".into());
    let (dn, draw, dbr, dglue) = DOTNET_WASM[0];
    let _ = writeln!(
        md,
        "| wasm, raw bytes | {} ({dn}) | {} | {} |",
        thousands(draw),
        sz(i.size_base.as_ref(), "wasmRaw"),
        sz(i.size_head.as_ref(), "wasmRaw")
    );
    let _ = writeln!(
        md,
        "| wasm, brotli -q 11 | {} | {} | {} |",
        thousands(dbr),
        sz(i.size_base.as_ref(), "wasmBrotli"),
        sz(i.size_head.as_ref(), "wasmBrotli")
    );
    let _ = writeln!(
        md,
        "| engine JS (glue), brotli | {} | {} | {} |",
        thousands(dglue),
        sz(i.size_base.as_ref(), "glueBrotli"),
        sz(i.size_head.as_ref(), "glueBrotli")
    );
    let (dn2, draw2, dbr2, _) = DOTNET_WASM[1];
    let _ = writeln!(md, "| .NET {dn2} | {} raw, {} brotli | | |", thousands(draw2), thousands(dbr2));
    let rss = |v: Option<&Value>| {
        v.and_then(|v| v["peakRssBytes"].as_f64()).filter(|b| *b > 0.0).map(bytes).unwrap_or_else(|| "n/a".into())
    };
    let _ = writeln!(
        md,
        "| process peak memory (RSS), whole benchmark | JIT {}, NativeAOT {} | {} | {} |",
        rss(i.dotnet.as_ref()),
        rss(i.dotnet_aot.as_ref()),
        rss(i.rust_base.as_ref()),
        rss(Some(rh))
    );
    let mut sums = [[0f64; 3]; 3];
    let mut detail = String::new();
    let _ = writeln!(detail, "| spec | first chart allocated (.NET / Rust) | per frame allocated (.NET / Rust) | retained by the chart (.NET / Rust) |\n|---|---:|---:|---:|");
    for spec in &bench_specs {
        let g = |v: Option<&Value>, k: &str| v.and_then(|v| v["specs"][spec][k].as_f64());
        let keys = ["firstChartAllocBytes", "frameAllocBytes", "retainedBytes"];
        let mut cells = vec![];
        for (n, k) in keys.iter().enumerate() {
            let (d, r) = (g(i.dotnet.as_ref(), k), g(Some(rh), k));
            sums[n][0] += d.unwrap_or(0.0);
            sums[n][2] += r.unwrap_or(0.0);
            sums[n][1] += g(i.rust_base.as_ref(), k).unwrap_or(0.0);
            cells.push(format!(
                "{} / {}",
                d.map(bytes).unwrap_or_else(|| "n/a".into()),
                r.map(bytes).unwrap_or_else(|| "n/a".into())
            ));
        }
        let _ = writeln!(detail, "| `{spec}` | {} | {} | {} |", cells[0], cells[1], cells[2]);
    }
    let base_sum = |n: usize| if i.rust_base.is_some() { bytes(sums[n][1]) } else { "n/a".into() };
    let _ = writeln!(
        md,
        "| allocated by the first chart, sum over the specs | {} | {} | {} |",
        bytes(sums[0][0]),
        base_sum(0),
        bytes(sums[0][2])
    );
    let _ = writeln!(
        md,
        "| allocated per frame, sum over the specs | {} | {} | {} |",
        bytes(sums[1][0]),
        base_sum(1),
        bytes(sums[1][2])
    );
    let _ = writeln!(
        md,
        "| retained by the charts, sum over the specs | {} | {} | {} |",
        bytes(sums[2][0]),
        base_sum(2),
        bytes(sums[2][2])
    );
    let _ = writeln!(
        md,
        "\nThe .NET wasm sizes are the spike's measurements (`brotli -q 11`; its NativeAOT-LLVM build runs only on Windows, so CI cannot rebuild it). \
         The Rust wasm is built here (`wasm32-unknown-unknown`, release profile, `wasm-opt` not applied) and compressed with brotli quality 11. \
         The buffer painter (JS) is shared by both engines and not counted. .NET memory is the managed heap (GC allocated bytes; live heap \
         after a full collection); Rust memory is the heap (a counting allocator).\n"
    );
    let _ = writeln!(md, "<details><summary>Per spec</summary>\n\n{detail}\n</details>\n");
    ownership_and_leaks(&mut md, i);
    Report { markdown: md, regressions }
}

/// (cases, returning to the baseline, leaking, bytes over the baseline after the last cycle, summed)
fn leak_summary(v: &Value) -> (usize, usize, usize, i64) {
    let mut c = (0, 0, 0, 0);
    for (_, s) in v["specs"].as_object().into_iter().flatten() {
        c.0 += 1;
        if !s["error"].is_null() {
            continue;
        }
        let growth: Vec<i64> = s["growthBytes"].as_array().into_iter().flatten().filter_map(|g| g.as_i64()).collect();
        if growth.iter().all(|&g| g == 0) {
            c.1 += 1;
        } else {
            c.2 += 1;
            c.3 += growth.last().copied().unwrap_or(0);
        }
    }
    c
}

/// The fourth table: shared ownership in the engine's sources (PLAN.md step 4b) and the leak test.
fn ownership_and_leaks(md: &mut String, i: &Inputs) {
    if i.ownership_head.is_none() && i.leak_head.is_none() {
        return;
    }
    let _ = writeln!(md, "### Ownership and leaks\n");
    let _ = writeln!(md, "| | Rust base | Rust head | change |\n|---|---:|---:|---:|");
    for k in crate::ownership::KINDS {
        let get = |v: Option<&Value>| v.and_then(|v| v["total"][k].as_i64());
        let (b, h) = (get(i.ownership_base.as_ref()), get(i.ownership_head.as_ref()));
        let label = if k == "thread_local" { "`thread_local!` blocks".to_string() } else { format!("`{k}` uses") };
        let show = |x: Option<i64>| x.map(|x| x.to_string()).unwrap_or_else(|| "n/a".into());
        let change = match (b, h) {
            (Some(b), Some(h)) => signed(h - b),
            _ => String::new(),
        };
        let _ = writeln!(md, "| {label} | {} | {} | {change} |", show(b), show(h));
    }
    let base = i.leak_base.as_ref().map(leak_summary);
    let head = i.leak_head.as_ref().map(leak_summary);
    let show = |x: Option<(usize, usize, usize, i64)>, f: &dyn Fn((usize, usize, usize, i64)) -> String| {
        x.map(f).unwrap_or_else(|| "n/a".into())
    };
    let cycles = i.leak_head.as_ref().and_then(|v| v["cycles"].as_u64()).unwrap_or(0);
    let _ = writeln!(
        md,
        "| leak test: cases that return to the baseline | {} | {} | |",
        show(base, &|c| format!("{} of {}", c.1, c.0)),
        show(head, &|c| format!("{} of {}", c.1, c.0))
    );
    let _ = writeln!(
        md,
        "| leak test: bytes left after {cycles} cycles, sum over the leaking cases | {} | {} | |",
        show(base, &|c| bytes(c.3 as f64)),
        show(head, &|c| bytes(c.3 as f64))
    );
    // the long-lived charts are the leak test's `stream/` cases
    let streams = i
        .leak_head
        .as_ref()
        .and_then(|v| v["specs"].as_object())
        .map(|specs| specs.keys().filter(|k| k.starts_with("stream/")).count())
        .unwrap_or(0);
    let _ = writeln!(
        md,
        "\nThe counts are identifier uses in the engine's sources (crates/livecharts-core, crates/livecharts-wasm), \
         outside comments, strings and tests. The leak test (`conformance leak`) loads, updates and removes each \
         passing spec repeatedly on one engine, and keeps {streams} long-lived charts alive while their data, series \
         and pointer change; a case passes when the live heap returns to its baseline, byte for byte, after every \
         cycle.\n"
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn noise_gate_needs_both_percent_and_standard_errors() {
        // +20% with tight runs: significant (slower)
        assert_eq!(gate(Some((10.0, 0.1)), Some((12.0, 0.1))).1, Some(true));
        // +20% but noisy runs (combined SE 1.41, 3 SE = 4.2 > 2.0): not significant
        assert_eq!(gate(Some((10.0, 1.0)), Some((12.0, 1.0))).1, None);
        // +10% with tight runs: under 15%, not significant
        assert_eq!(gate(Some((10.0, 0.01)), Some((11.0, 0.01))).1, None);
        // -30%: significant (faster)
        assert_eq!(gate(Some((10.0, 0.1)), Some((7.0, 0.1))).1, Some(false));
        // no base
        assert_eq!(gate(None, Some((7.0, 0.1))).1, None);
    }

    #[test]
    fn standard_error_of_the_mean() {
        let (mean, se) = stats(&serde_json::json!([1.0, 2.0, 3.0])).unwrap();
        assert_eq!(mean, 2.0);
        assert!((se - (1.0f64 / 3.0).sqrt()).abs() < 1e-12);
    }

    #[test]
    fn conformance_counts() {
        let r = serde_json::json!({ "specs": {
            "a": { "settled": { "outcome": "pass", "passed": 1 }, "hover": { "outcome": "oracle error" }, "anim": { "outcome": "pass", "passed": 25 } },
            "b": { "settled": { "outcome": "FAIL", "passed": 0 }, "hover": { "outcome": "not ported yet" }, "anim": { "outcome": "pass", "passed": 3 } },
            "c": { "settled": { "outcome": "oracle error" }, "hover": { "outcome": "oracle error" }, "anim": { "outcome": "oracle error" } },
        }});
        assert_eq!(counts(&r), [3, 1, 1, 4, 1, 29]);
    }
}
