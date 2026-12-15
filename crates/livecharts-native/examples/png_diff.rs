//! The painter smoke test: compares the PNGs the C conformance driver painted through lvc_chart_paint (this crate's
//! painter, behind liblvc) with the oracle's (SkiaSharp 2.88 painting the same frames with the same fonts), pixel by pixel.
//!
//!   cargo run --release -p livecharts-native --features skia --example png_diff -- <oracle png dir> <liblvc png dir>
//!       [--report report.md] [--diffs <dir>] [--max-diff-images N]
//!
//! Both sides are composited over white (the oracle paints on white, lvc_chart_paint on a transparent surface); a
//! pixel differs when any of its channels differs. The report counts the identical
//! images, the differing pixels per image and the largest channel difference; `--diffs` writes, for the worst images,
//! the differing pixels in red over a faded copy of the oracle's. Exit status 1 when an oracle PNG has no counterpart
//! (the pixels may differ: the gate is the frames, bit-exact; the report says how close the painting is).

use livecharts_skia::skia_safe::{self, AlphaType, ColorType, Data, Image, ImageInfo};
use std::path::{Path, PathBuf};

/// The PNG's pixels as RGBA over an opaque white background (the oracle paints on white, lvc_chart_paint on a
/// transparent surface; source-over on white of a premultiplied pixel is c + 255 - a, exact in 8 bits).
fn rgba(path: &Path) -> Result<(i32, i32, Vec<u8>), String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let image =
        Image::from_encoded(Data::new_copy(&bytes)).ok_or_else(|| format!("{}: not an image", path.display()))?;
    let (w, h) = (image.width(), image.height());
    let info = ImageInfo::new((w, h), ColorType::RGBA8888, AlphaType::Premul, None);
    let mut out = vec![0u8; (w * h * 4) as usize];
    if !image.read_pixels(&info, &mut out, (w * 4) as usize, (0, 0), skia_safe::image::CachingHint::Allow) {
        return Err(format!("{}: cannot read its pixels", path.display()));
    }
    for p in out.as_chunks_mut::<4>().0 {
        let a = p[3];
        for c in &mut p[..3] {
            *c = c.saturating_add(255 - a);
        }
        p[3] = 255;
    }
    Ok((w, h, out))
}

fn write_png(path: &Path, w: i32, h: i32, mut pixels: Vec<u8>) {
    let info = ImageInfo::new((w, h), ColorType::RGBA8888, AlphaType::Unpremul, None);
    let pixmap = skia_safe::Pixmap::new(&info, &mut pixels, (w * 4) as usize).unwrap();
    if let Some(png) = skia_safe::png_encoder::encode_pixmap(&pixmap, &Default::default()) {
        let _ = std::fs::write(path, png);
    }
}

fn walk(dir: &Path, root: &Path, out: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            walk(&p, root, out);
        } else if p.extension().is_some_and(|x| x == "png") {
            out.push(p.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/"));
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let opt = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned();
    let positional: Vec<&String> = {
        let mut v = Vec::new();
        let mut i = 1;
        while i < args.len() {
            if args[i].starts_with("--") {
                i += 2;
                continue;
            }
            v.push(&args[i]);
            i += 1;
        }
        v
    };
    if positional.len() < 2 {
        eprintln!(
            "usage: png_diff <oracle png dir> <liblvc png dir> [--report file] [--diffs dir] [--max-diff-images N]"
        );
        std::process::exit(2);
    }
    let (oracle, ours) = (PathBuf::from(positional[0]), PathBuf::from(positional[1]));
    let diffs = opt("--diffs").map(PathBuf::from);
    let max_images: usize = opt("--max-diff-images").and_then(|n| n.parse().ok()).unwrap_or(40);
    let mut names = Vec::new();
    walk(&oracle, &oracle, &mut names);
    names.sort();

    // (name, differing pixels, largest channel difference, note)
    let mut rows: Vec<(String, usize, u8, String)> = Vec::new();
    // every differing pixel by its largest channel difference: 1, 2, 3-16, 17-64, >64
    let mut by_size = [0usize; 5];
    let mut missing = Vec::new();
    for name in &names {
        let mine = ours.join(name);
        if !mine.exists() {
            missing.push(name.clone());
            continue;
        }
        let (wa, ha, a) = rgba(&oracle.join(name)).unwrap();
        let (wb, hb, b) = rgba(&mine).unwrap();
        if (wa, ha) != (wb, hb) {
            rows.push((name.clone(), (wa * ha) as usize, 255, format!("({wb}x{hb}, the oracle's {wa}x{ha})")));
            continue;
        }
        let (mut count, mut worst) = (0usize, 0u8);
        for (pa, pb) in a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0) {
            if pa != pb {
                count += 1;
                let d = pa.iter().zip(pb).map(|(x, y)| x.abs_diff(*y)).max().unwrap();
                worst = worst.max(d);
                by_size[match d {
                    1 => 0,
                    2 => 1,
                    3..=16 => 2,
                    17..=64 => 3,
                    _ => 4,
                }] += 1;
            }
        }
        rows.push((name.clone(), count, worst, String::new()));
    }

    let total = rows.len();
    let equal = rows.iter().filter(|r| r.1 == 0).count();
    let mut lines = vec![
        format!("painter smoke test: {total} PNGs compared with the oracle's ({} missing)", missing.len()),
        format!("- identical: {equal} of {total}"),
    ];
    if total > 0 {
        let mut px: Vec<usize> = rows.iter().map(|r| r.1).collect();
        px.sort_unstable();
        let pixels = 900.0 * 600.0;
        let mean = px.iter().sum::<usize>() as f64 / total as f64;
        lines.push(format!(
            "- differing pixels per image: mean {mean:.0} ({:.3}%), median {}, max {} ({:.3}%)",
            100.0 * mean / pixels,
            px[total / 2],
            px[total - 1],
            100.0 * px[total - 1] as f64 / pixels
        ));
        let all: usize = by_size.iter().sum();
        let share = |n: usize| if all == 0 { 0.0 } else { 100.0 * n as f64 / all as f64 };
        lines.push(format!(
            "- the differing pixels by their largest channel difference: 1: {:.1}%, 2: {:.1}%, 3-16: {:.1}%, 17-64: {:.1}%, >64: {:.1}%",
            share(by_size[0]),
            share(by_size[1]),
            share(by_size[2]),
            share(by_size[3]),
            share(by_size[4])
        ));
        let mut by_worst = [0usize; 4]; // largest channel difference 1-2, 3-16, 17-64, >64
        for r in rows.iter().filter(|r| r.1 > 0) {
            by_worst[match r.2 {
                0..=2 => 0,
                3..=16 => 1,
                17..=64 => 2,
                _ => 3,
            }] += 1;
        }
        lines.push(format!(
            "- largest channel difference: {} (images by their largest difference: 1-2: {}, 3-16: {}, 17-64: {}, >64: {})",
            rows.iter().map(|r| r.2).max().unwrap(),
            by_worst[0],
            by_worst[1],
            by_worst[2],
            by_worst[3]
        ));
        let buckets = [(1, 100), (101, 1000), (1001, 10000), (10001, usize::MAX)];
        lines.push(format!(
            "- images by differing pixels: 0: {equal}, {}",
            buckets
                .iter()
                .map(|&(lo, hi)| {
                    let n = rows.iter().filter(|r| r.1 >= lo && r.1 <= hi).count();
                    if hi == usize::MAX {
                        format!(">{}: {n}", lo - 1)
                    } else {
                        format!("{lo}-{hi}: {n}")
                    }
                })
                .collect::<Vec<_>>()
                .join(", ")
        ));
        lines.push(String::new());
        lines.push("| worst images | differing pixels | largest channel difference |".into());
        lines.push("|---|---:|---:|".into());
        let mut worst: Vec<&(String, usize, u8, String)> = rows.iter().filter(|r| r.1 > 0).collect();
        worst.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        for r in worst.iter().take(15) {
            lines.push(format!("| {} {} | {} | {} |", r.0, r.3, r.1, r.2));
        }
        lines.push(String::new());
        lines.push("| largest channel differences | differing pixels | largest channel difference |".into());
        lines.push("|---|---:|---:|".into());
        let mut by_channel: Vec<&(String, usize, u8, String)> = rows.iter().filter(|r| r.1 > 0).collect();
        by_channel.sort_by(|a, b| b.2.cmp(&a.2).then(b.1.cmp(&a.1)).then(a.0.cmp(&b.0)));
        for r in by_channel.iter().take(10) {
            lines.push(format!("| {} {} | {} | {} |", r.0, r.3, r.1, r.2));
        }
        if let Some(dir) = &diffs {
            std::fs::create_dir_all(dir).unwrap();
            for r in worst.iter().take(max_images) {
                let (w, h, a) = rgba(&oracle.join(&r.0)).unwrap();
                let (_, _, b) = rgba(&ours.join(&r.0)).unwrap();
                if b.len() != a.len() {
                    continue;
                }
                let mut out = vec![0u8; a.len()];
                for ((o, pa), pb) in
                    out.as_chunks_mut::<4>().0.iter_mut().zip(a.as_chunks::<4>().0).zip(b.as_chunks::<4>().0)
                {
                    if pa != pb {
                        o.copy_from_slice(&[255, 0, 0, 255]);
                    } else {
                        for c in 0..3 {
                            o[c] = 255 - (255 - pa[c]) / 4;
                        }
                        o[3] = 255;
                    }
                }
                let flat = r.0.replace('/', "_");
                write_png(&dir.join(format!("{}.diff.png", flat.trim_end_matches(".png"))), w, h, out);
                let _ =
                    std::fs::copy(oracle.join(&r.0), dir.join(format!("{}.oracle.png", flat.trim_end_matches(".png"))));
                let _ = std::fs::copy(ours.join(&r.0), dir.join(format!("{}.lvc.png", flat.trim_end_matches(".png"))));
            }
        }
    }
    for m in missing.iter().take(20) {
        lines.push(format!("MISSING {m}"));
    }
    let text = lines.join("\n");
    println!("{text}");
    if let Some(report) = opt("--report") {
        std::fs::write(report, text + "\n").unwrap();
    }
    std::process::exit(if missing.is_empty() && total > 0 { 0 } else { 1 });
}
