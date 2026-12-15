//! The oracle's text-measure table (references/text.json) as the engine's host: every text question is answered
//! from it. A question the table does not have means the Rust engine asked something the C# engine never asked,
//! so the run that asked it fails.

use livecharts_core::host::Host;
use std::cell::RefCell;
use std::collections::HashMap;

pub struct TableHost {
    default_family: String,
    metrics: HashMap<String, [f32; 5]>,
    shapes: HashMap<String, Vec<i32>>,
    families: HashMap<String, bool>,
    misses: RefCell<Vec<String>>,
}

impl TableHost {
    pub fn load(path: &std::path::Path) -> Result<TableHost, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let v: serde_json::Value = serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
        let mut metrics = HashMap::new();
        for (k, m) in v["metrics"].as_object().into_iter().flatten() {
            let a: Vec<f32> = m.as_array().into_iter().flatten().map(|x| x.as_f64().unwrap_or(0.0) as f32).collect();
            if a.len() == 5 {
                metrics.insert(k.clone(), [a[0], a[1], a[2], a[3], a[4]]);
            }
        }
        let mut shapes = HashMap::new();
        for (k, s) in v["shape"].as_object().into_iter().flatten() {
            shapes.insert(
                k.clone(),
                s.as_array().into_iter().flatten().map(|x| x.as_i64().unwrap_or(0) as i32).collect(),
            );
        }
        let families = v["families"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(k, b)| (k.clone(), b.as_bool() == Some(true)))
            .collect();
        Ok(TableHost {
            default_family: v["defaultFamily"].as_str().unwrap_or("").to_string(),
            metrics,
            shapes,
            families,
            misses: RefCell::new(Vec::new()),
        })
    }

    /// The questions the table could not answer since the last call (and forgets them).
    pub fn take_misses(&self) -> Vec<String> {
        std::mem::take(&mut self.misses.borrow_mut())
    }

    fn miss(&self, q: String) {
        let mut m = self.misses.borrow_mut();
        if m.len() < 20 {
            m.push(q);
        }
    }
}

fn key(family: &[u16], weight: i32, slant: i32) -> String {
    format!("{}|{weight}|{slant}", String::from_utf16_lossy(family))
}

impl Host for TableHost {
    fn default_family(&self) -> String {
        self.default_family.clone()
    }

    fn font_metrics(&self, family: &[u16], weight: i32, slant: i32) -> [f32; 5] {
        let k = key(family, weight, slant);
        match self.metrics.get(&k) {
            Some(m) => *m,
            None => {
                self.miss(format!("metrics {k}"));
                [0.0; 5]
            }
        }
    }

    fn shape(&self, family: &[u16], weight: i32, slant: i32, text: &[u16]) -> Vec<i32> {
        let k = format!("{}|{}", key(family, weight, slant), String::from_utf16_lossy(text));
        match self.shapes.get(&k) {
            Some(a) => a.clone(),
            None => {
                self.miss(format!("shape {k:?}"));
                vec![0; text.len()]
            }
        }
    }

    fn now_ms(&self) -> f64 {
        0.0 // the conformance driver always controls the clock
    }

    fn has_family(&self, family: &[u16]) -> bool {
        let f = String::from_utf16_lossy(family);
        match self.families.get(&f) {
            Some(b) => *b,
            None => {
                self.miss(format!("family {f:?}"));
                false
            }
        }
    }

    fn now_ticks(&self) -> i64 {
        // the engine reads the wall clock once per call, only while the clock is not controlled; the driver always
        // controls it, so a read means a suite ran unfrozen, and it fails
        self.miss("now(): the wall clock".into());
        0
    }
}

/// A host that shares one table with the runner (the engine owns its host box; the runner reads the misses).
pub struct Shared(pub std::rc::Rc<TableHost>);

impl Host for Shared {
    fn default_family(&self) -> String {
        self.0.default_family()
    }
    fn font_metrics(&self, family: &[u16], weight: i32, slant: i32) -> [f32; 5] {
        self.0.font_metrics(family, weight, slant)
    }
    fn shape(&self, family: &[u16], weight: i32, slant: i32, text: &[u16]) -> Vec<i32> {
        self.0.shape(family, weight, slant, text)
    }
    fn now_ms(&self) -> f64 {
        self.0.now_ms()
    }
    fn has_family(&self, family: &[u16]) -> bool {
        self.0.has_family(family)
    }
    fn now_ticks(&self) -> i64 {
        self.0.now_ticks()
    }
}
