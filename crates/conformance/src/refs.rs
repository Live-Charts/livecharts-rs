//! The oracle's references (oracle/README.md): per spec, <spec>.json (the driver's inputs and each suite's frame
//! list) and <spec>.frames (the frames' floats), plus text.json and manifest.tsv for the whole corpus.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub const FOLDERS: [&str; 4] = ["samples", "dynamic", "animation", "perf"];
pub const SUITES: [&str; 4] = ["settled", "hover", "anim", "steps"];

pub struct Reference {
    pub name: String,
    pub doc: serde_json::Value,
    /// key -> floats (empty = "unchanged since the chart's previous frame")
    pub frames: HashMap<String, Vec<f32>>,
}

impl Reference {
    pub fn suite(&self, suite: &str) -> &serde_json::Value {
        &self.doc["suites"][suite]
    }

    /// The frame keys of a suite, in order.
    pub fn keys(&self, suite: &str) -> Vec<String> {
        self.suite(suite)["frames"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|f| f["key"].as_str().map(String::from))
            .collect()
    }

    /// Whether the references have the suite: every spec has settled, hover and anim; only the specs with
    /// `test.steps` have steps.
    pub fn has(&self, suite: &str) -> bool {
        self.doc["suites"].get(suite).is_some()
    }

    /// The oracle's error for a suite, if it failed (the spec cannot be judged on that suite).
    pub fn error(&self, suite: &str) -> Option<String> {
        self.suite(suite)["error"].as_str().map(String::from)
    }
}

/// Every spec the references have, as <folder>/<Group>.<Name>, sorted.
pub fn list(dir: &Path) -> Vec<String> {
    let mut names = Vec::new();
    for folder in FOLDERS {
        let Ok(entries) = std::fs::read_dir(dir.join(folder)) else { continue };
        for e in entries.flatten() {
            let p = e.path();
            if p.extension().and_then(|x| x.to_str()) == Some("json") {
                names.push(format!("{folder}/{}", p.file_stem().unwrap().to_string_lossy()));
            }
        }
    }
    names.sort();
    names
}

pub fn load(dir: &Path, name: &str) -> Result<Reference, String> {
    let json_path: PathBuf = dir.join(format!("{name}.json"));
    let text = std::fs::read_to_string(&json_path).map_err(|e| format!("{}: {e}", json_path.display()))?;
    let doc: serde_json::Value = serde_json::from_str(&text).map_err(|e| format!("{}: {e}", json_path.display()))?;
    let frames_path = dir.join(format!("{name}.frames"));
    let bytes = std::fs::read(&frames_path).map_err(|e| format!("{}: {e}", frames_path.display()))?;
    Ok(Reference { name: name.to_string(), doc, frames: read_frames(&bytes)? })
}

/// The .frames format: per frame a .NET BinaryWriter string (7-bit encoded length + UTF-8), an i32 count, then
/// count f32 (all little endian).
pub fn read_frames(b: &[u8]) -> Result<HashMap<String, Vec<f32>>, String> {
    let mut out = HashMap::new();
    let mut i = 0usize;
    while i < b.len() {
        let mut len = 0usize;
        let mut shift = 0;
        loop {
            let c = *b.get(i).ok_or("truncated frames file")?;
            i += 1;
            len |= ((c & 0x7f) as usize) << shift;
            shift += 7;
            if c & 0x80 == 0 {
                break;
            }
        }
        let key = std::str::from_utf8(b.get(i..i + len).ok_or("truncated frames file")?)
            .map_err(|e| e.to_string())?
            .to_string();
        i += len;
        let n = i32::from_le_bytes(b.get(i..i + 4).ok_or("truncated frames file")?.try_into().unwrap()) as usize;
        i += 4;
        let data = b.get(i..i + n * 4).ok_or("truncated frames file")?;
        i += n * 4;
        out.insert(key, data.as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes(*c)).collect());
    }
    Ok(out)
}

/// The corpus spec as the engines load it: the file without its test-only "test" blocks (the core's own JSON
/// reader and writer, which keep the key order).
pub fn spec_json(corpus: &Path, name: &str) -> Result<String, String> {
    use livecharts_core::json::{self, Json};
    let path = corpus.join(format!("{name}.json"));
    let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut root = json::parse(&text)?;
    fn strip(j: &mut Json) {
        if let Json::Obj(o) = j {
            o.retain(|(k, _)| k != "test");
        }
    }
    strip(&mut root);
    if let Json::Obj(o) = &mut root {
        for (k, v) in o.iter_mut() {
            if k == "charts" {
                if let Json::Arr(a) = v {
                    a.iter_mut().for_each(strip);
                }
            }
        }
    }
    let mut out = String::new();
    root.write(&mut out);
    Ok(out)
}
