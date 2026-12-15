//! The engine's shared ownership and interior mutability, counted in its sources: every use of `Rc`, `Weak`,
//! `RefCell`, `Cell`, `Arc` and `Mutex` as an identifier (types, constructors, paths), and every `thread_local!`
//! block, outside comments, string literals and test modules (`#[cfg(test)]` to the end of the file). PLAN.md step
//! 4b replaces them with one engine that owns everything; the report shows the counts of the base and the head.

use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

pub const KINDS: [&str; 7] = ["Rc", "RefCell", "Cell", "Weak", "Arc", "Mutex", "thread_local"];

fn files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let mut entries: Vec<PathBuf> = entries.filter_map(|e| e.ok().map(|e| e.path())).collect();
    entries.sort();
    for p in entries {
        if p.is_dir() {
            files(&p, out);
        } else if p.extension().is_some_and(|e| e == "rs") {
            out.push(p);
        }
    }
}

/// The code of a source file without its comments, string and char literals, and test modules.
fn code(text: &str) -> String {
    let text = match text.find("#[cfg(test)]") {
        Some(i) => &text[..i],
        None => text,
    };
    let b = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if c == b'/' && b.get(i + 1) == Some(&b'/') {
            while i < b.len() && b[i] != b'\n' {
                i += 1;
            }
        } else if c == b'/' && b.get(i + 1) == Some(&b'*') {
            i += 2;
            while i + 1 < b.len() && !(b[i] == b'*' && b[i + 1] == b'/') {
                i += 1;
            }
            i += 2;
        } else if c == b'r' && (b.get(i + 1) == Some(&b'#') || b.get(i + 1) == Some(&b'"')) {
            // a raw string: r"..." or r#"..."#
            let mut hashes = 0;
            let mut j = i + 1;
            while b.get(j) == Some(&b'#') {
                hashes += 1;
                j += 1;
            }
            if b.get(j) != Some(&b'"') {
                out.push(c as char);
                i += 1;
                continue;
            }
            j += 1;
            loop {
                if j >= b.len() {
                    break;
                }
                if b[j] == b'"' && (0..hashes).all(|k| b.get(j + 1 + k) == Some(&b'#')) {
                    j += 1 + hashes;
                    break;
                }
                j += 1;
            }
            out.push(' ');
            i = j;
        } else if c == b'"' {
            i += 1;
            while i < b.len() && b[i] != b'"' {
                i += if b[i] == b'\\' { 2 } else { 1 };
            }
            i += 1;
            out.push(' ');
        } else if c == b'\'' && b.get(i + 2) == Some(&b'\'') {
            i += 3; // 'x'
            out.push(' ');
        } else if c == b'\'' && b.get(i + 1) == Some(&b'\\') {
            i += 2;
            while i < b.len() && b[i] != b'\'' {
                i += 1;
            }
            i += 1;
            out.push(' ');
        } else {
            out.push(c as char);
            i += 1;
        }
    }
    out
}

fn count_in(code: &str) -> [u64; KINDS.len()] {
    let mut n = [0u64; KINDS.len()];
    let mut word = String::new();
    let mut flush = |w: &mut String, next: Option<char>| {
        if let Some(k) = KINDS.iter().position(|k| *k == w.as_str()) {
            // thread_local counts only as the macro
            if KINDS[k] != "thread_local" || next == Some('!') {
                n[k] += 1;
            }
        }
        w.clear();
    };
    let mut chars = code.chars().peekable();
    while let Some(c) = chars.next() {
        if c.is_alphanumeric() || c == '_' {
            word.push(c);
            if !chars.peek().is_some_and(|d| d.is_alphanumeric() || *d == '_') {
                let next = chars.peek().copied();
                flush(&mut word, next);
            }
        }
    }
    n
}

pub fn count(dirs: &[PathBuf]) -> Value {
    let mut all = Vec::new();
    for d in dirs {
        files(d, &mut all);
    }
    let mut total = [0u64; KINDS.len()];
    let mut per_file = Map::new();
    for f in &all {
        let text = std::fs::read_to_string(f).unwrap_or_default();
        let n = count_in(&code(&text));
        if n.iter().any(|&x| x > 0) {
            let m: Map<String, Value> = KINDS.iter().zip(n).map(|(k, v)| (k.to_string(), json!(v))).collect();
            per_file.insert(f.display().to_string(), Value::Object(m));
        }
        for (t, x) in total.iter_mut().zip(n) {
            *t += x;
        }
    }
    let totals: Map<String, Value> = KINDS.iter().zip(total).map(|(k, v)| (k.to_string(), json!(v))).collect();
    json!({ "files": all.len(), "total": totals, "perFile": per_file })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_identifiers_outside_comments_strings_and_tests() {
        let src = "use std::rc::Rc; // Rc in a comment\nlet a: Rc<RefCell<u8>> = Rc::new(RefCell::new(0));\n\
                   let s = \"Rc RefCell\"; let r = r#\"Rc\"#; let c = 'R';\nthread_local! { static X: Cell<u8> = Cell::new(0); }\n\
                   let thread_local = 1; struct RcBox; /* Rc */\n#[cfg(test)]\nmod tests { Rc RefCell }";
        let n = count_in(&code(src));
        assert_eq!(n, [3, 2, 2, 0, 0, 0, 1]);
    }
}
