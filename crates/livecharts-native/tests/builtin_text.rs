//! The built-in text backend (LVC_TEXT_BUILTIN) against the oracle's text table: the table records what SkiaSharp
//! 2.88.9 and HarfBuzz answer for the bundled Open Sans (references/text.json), the backend computes the same
//! questions from the font files with rustybuzz. LVC_TEXT_TABLE=<references>/text.json runs it (CI does); without
//! it the test says so and passes.

use livecharts_core::host::Host;
use livecharts_core::json::{parse, Json};

#[test]
fn builtin_text_answers_the_oracle_table() {
    let Ok(path) = std::env::var("LVC_TEXT_TABLE") else {
        eprintln!("LVC_TEXT_TABLE is not set: the built-in text backend is not compared with the oracle's table");
        return;
    };
    let text = std::fs::read_to_string(&path).unwrap();
    let table = parse(&text).unwrap();
    let host = lvc::text::Builtin::new().unwrap();
    let utf16 = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
    let style = |k: &str| {
        let mut p = k.splitn(4, '|');
        let family = p.next().unwrap().to_string();
        let weight: i32 = p.next().unwrap().parse().unwrap();
        let slant: i32 = p.next().unwrap().parse().unwrap();
        (family, weight, slant, p.next().map(str::to_string))
    };
    assert_eq!(table.get("defaultFamily").and_then(|f| f.as_str()), Some(host.default_family().as_str()));
    let mut failures = Vec::new();
    let (mut metrics, mut shapes, mut families) = (0, 0, 0);
    for (family, exists) in table.get("families").and_then(Json::as_obj).unwrap() {
        families += 1;
        if host.has_family(&utf16(family)) != (exists.as_bool() == Some(true)) {
            failures.push(format!("family {family:?}"));
        }
    }
    for (k, v) in table.get("metrics").and_then(Json::as_obj).unwrap() {
        metrics += 1;
        let (family, weight, slant, _) = style(k);
        let want: Vec<f32> = v.as_arr().unwrap().iter().map(|x| x.as_f64().unwrap() as f32).collect();
        let got = host.font_metrics(&utf16(&family), weight, slant);
        if got.as_slice() != want.as_slice() {
            failures.push(format!("metrics {k}: {got:?}, the table has {want:?}"));
        }
    }
    for (k, v) in table.get("shape").and_then(Json::as_obj).unwrap() {
        shapes += 1;
        let (family, weight, slant, text) = style(k);
        let want: Vec<i32> = v.as_arr().unwrap().iter().map(|x| x.as_f64().unwrap() as i32).collect();
        let got = host.shape(&utf16(&family), weight, slant, &utf16(&text.unwrap_or_default()));
        if got != want {
            failures.push(format!("shape {k:?}: {got:?}, the table has {want:?}"));
        }
    }
    println!(
        "built-in text vs the oracle's table: {} of {} answers equal ({families} families, {metrics} metrics, {shapes} shapes)",
        families + metrics + shapes - failures.len(),
        families + metrics + shapes
    );
    for f in failures.iter().take(20) {
        println!("  DIFF {f}");
    }
    assert!(failures.is_empty(), "{} answers differ", failures.len());
}
