//! The engine as a value (PLAN.md step 4b): one [`Engine`] owns everything — the documents and charts (each chart
//! owns its scene: geometries, paints, segments, points, text caches), the host, the host functions and the frame
//! recorder. A host sends it messages (load, resize, measure, apply, pointer, clock, remove) and reads state back
//! (frames, handles, statistics). Nothing in the engine reads a global, and nothing it calls can call back into it:
//! a host function gets only immutable arguments, and `&mut Engine` cannot be borrowed twice, so re-entrancy is
//! ruled out by the borrow checker for Rust callers. The FFI edge ([`crate::api`]) keeps one engine per thread
//! and refuses a nested call there ("the engine is busy").

use crate::chart::Chart;
use crate::recorder::Recorder;
use crate::{functions, host, motion, spec, Error};

/// A loaded spec: its charts and the spec ids of their objects.
pub struct Document {
    pub charts: Vec<usize>,                      // chart handles
    pub ids: Vec<(String, usize, spec::Target)>, // spec id -> (chart handle, the object in the chart)
}

/// Objects by handle. A handle is never reused (the next one is always new, as spec/CAPI.md asks of the C API's
/// handles), so a handle kept after its object was removed addresses nothing, never another object. The table holds
/// only the live objects, in handle order (creation order): new handles are always the largest, so an insert is a
/// push and a lookup a binary search; a removed object frees its entry. (A sorted `Vec` rather than a `BTreeMap`,
/// whose nodes hold eleven charts inline: 18 KB for the first chart.)
pub struct Table<T> {
    items: Vec<(usize, T)>,
    next: usize,
}

impl<T> Default for Table<T> {
    fn default() -> Self {
        Table { items: Vec::new(), next: 0 }
    }
}

impl<T> Table<T> {
    /// The handle the next [`Table::insert`] returns.
    pub fn next_handle(&self) -> usize {
        self.next
    }
    pub fn insert(&mut self, v: T) -> usize {
        let h = self.next;
        self.next += 1;
        self.items.push((h, v));
        h
    }
    fn find(&self, h: usize) -> Option<usize> {
        self.items.binary_search_by_key(&h, |(k, _)| *k).ok()
    }
    pub fn get(&self, h: usize) -> Option<&T> {
        self.find(h).map(|i| &self.items[i].1)
    }
    pub fn get_mut(&mut self, h: usize) -> Option<&mut T> {
        self.find(h).map(|i| &mut self.items[i].1)
    }
    pub fn remove(&mut self, h: usize) -> Option<T> {
        self.find(h).map(|i| self.items.remove(i).1)
    }
    pub fn len(&self) -> usize {
        self.items.len()
    }
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
    /// The live objects, in handle order.
    pub fn iter(&self) -> impl Iterator<Item = (usize, &T)> {
        self.items.iter().map(|(h, v)| (*h, v))
    }
    pub fn iter_mut(&mut self) -> impl Iterator<Item = (usize, &mut T)> {
        self.items.iter_mut().map(|(h, v)| (*h, &mut *v))
    }
}

pub struct Engine {
    pub documents: Table<Document>,
    pub charts: Table<Chart>,
    pub recorder: Recorder,
    /// Collect every chart's scene after every engine call (a test switch, [`Engine::set_gc_stress`]).
    pub gc_stress: bool,
    /// The host: text measurement and the clocks. An immutable trait object the engine shares with each chart's
    /// text backend (`Rc`: it only answers questions).
    pub host: std::rc::Rc<dyn host::Host>,
    /// The host functions ("@name" in a spec) the specs loaded from now on bind.
    pub functions: functions::Functions,
}

impl Default for Engine {
    fn default() -> Self {
        Engine {
            documents: Table::default(),
            charts: Table::default(),
            recorder: Recorder::default(),
            gc_stress: false,
            host: std::rc::Rc::new(host::FakeHost),
            functions: functions::Functions::default(),
        }
    }
}

impl Engine {
    pub fn new() -> Engine {
        Engine::default()
    }

    /// Installs the host. Charts loaded from now on measure their text with it; loaded charts keep theirs.
    pub fn set_host(&mut self, host: Box<dyn host::Host>) {
        self.host = std::rc::Rc::from(host);
    }

    /// The start of an engine call: the host's clocks are read once, when the animation clock is not controlled.
    fn enter(&self) {
        if !motion::clock_frozen() {
            motion::set_wall(self.host.now_ms(), self.host.now_ticks());
        }
    }

    /// The end of an engine call on a chart: its scene collects what it no longer reaches (always under the
    /// stress switch, otherwise when it allocated enough since the last collection).
    fn collect(&mut self, h: usize) {
        let force = self.gc_stress;
        if let Some(c) = self.charts.get_mut(h) {
            c.collect(force);
        }
    }

    /// The end of an engine call on a document: every chart of it collects.
    fn collect_document(&mut self, doc: usize) {
        let charts = match self.documents.get(doc) {
            Some(d) => d.charts.clone(),
            None => return,
        };
        for h in charts {
            self.collect(h);
        }
    }

    fn chart(&mut self, h: usize) -> Result<&mut Chart, Error> {
        self.charts.get_mut(h).ok_or_else(|| Error::other(format!("no chart {h}")))
    }

    /// Loads a spec (one chart or a layout); returns the document's handle. `animations: false` = every frame is the
    /// final state. A spec that uses something this engine has not ported fails here.
    pub fn load(&mut self, json: &str, animations: bool) -> Result<usize, Error> {
        self.enter();
        let doc = spec::load(self, json, animations).map_err(Error::not_ported)?;
        self.collect_document(doc);
        Ok(doc)
    }

    /// The chart handles of a document, in spec order.
    pub fn charts(&self, doc: usize) -> Result<Vec<usize>, Error> {
        self.documents.get(doc).map(|d| d.charts.clone()).ok_or_else(|| Error::other(format!("no document {doc}")))
    }

    /// The chart's id in the spec ("id", or "chart{index}").
    pub fn chart_id(&mut self, h: usize) -> Result<String, Error> {
        self.chart(h).map(|c| c.spec_id.clone())
    }

    /// The control's size changed (OnDrawnViewSizeChanged: an update is requested).
    pub fn resize(&mut self, h: usize, width: f32, height: f32) -> Result<(), Error> {
        self.enter();
        let c = self.chart(h)?;
        if c.width != width || c.height != height {
            c.width = width;
            c.height = height;
            c.pending = true;
        }
        self.collect(h);
        Ok(())
    }

    /// Measures the chart now (what the update throttler runs after its delay). Clears the pending update.
    pub fn measure(&mut self, h: usize) -> Result<(), Error> {
        self.enter();
        let c = self.chart(h)?;
        c.pending = false;
        c.measure();
        let crosshair = c.crosshair_not_ported;
        self.collect(h);
        if crosshair {
            return Err(Error::not_ported("crosshairs (a measure with the pointer in the chart draws them)"));
        }
        Ok(())
    }

    /// Whether an update was requested since the last measure (a host's throttle timer runs [`Engine::measure`]).
    pub fn pending(&mut self, h: usize) -> Result<bool, Error> {
        self.chart(h).map(|c| c.pending)
    }

    /// The charts with an update pending, in handle order.
    pub fn pending_charts(&self) -> Vec<usize> {
        self.charts.iter().filter(|(_, c)| c.pending).map(|(h, _)| h).collect()
    }

    /// Records a frame of the chart if anything changed since the last one: calls `f` with its floats and returns
    /// its result; returns None (and does not call `f`) when the last frame is still valid.
    pub fn frame<R>(&mut self, h: usize, f: impl FnOnce(&[f32]) -> R) -> Result<Option<R>, Error> {
        self.enter();
        let Engine { charts, recorder, .. } = self;
        let c = charts.get_mut(h).ok_or_else(|| Error::other(format!("no chart {h}")))?;
        let r = if c.frame(recorder) { Some(f(&recorder.data)) } else { None };
        self.collect(h);
        Ok(r)
    }

    /// Applies update operations (one JSON object, or an array applied in order).
    pub fn apply(&mut self, doc: usize, json: &str) -> Result<(), Error> {
        self.enter();
        let r = spec::apply(self, doc, json).map_err(Error::not_ported);
        self.collect_document(doc);
        r
    }

    /// Pointer input as a host forwards it (0 move, 1 down, 2 up, 3 leave, 4 wheel). A move runs the hover pipeline
    /// (tooltips, hover states); the pointer events, zooming and panning are not ported yet (PLAN.md steps 8 and 12).
    pub fn pointer(&mut self, h: usize, kind: i32, x: f32, y: f32, _value: f32) -> Result<(), Error> {
        if kind != 0 {
            return Err(Error::not_ported("pointer events (down, up, leave, wheel)"));
        }
        self.enter();
        self.chart(h)?.move_pointer(x, y);
        self.collect(h);
        Ok(())
    }

    /// Unloads a document and its charts (their scenes, and everything in them, are dropped).
    pub fn remove(&mut self, doc: usize) -> Result<(), Error> {
        let d = self.documents.remove(doc).ok_or_else(|| Error::other(format!("no document {doc}")))?;
        for h in d.charts {
            self.charts.remove(h);
        }
        Ok(())
    }

    /// The collector's stress switch: every chart's scene collects after every engine call (instead of when it
    /// allocated enough), so an object the chart still uses but does not reach fails the next call. A test switch:
    /// slower, same output.
    pub fn set_gc_stress(&mut self, on: bool) {
        self.gc_stress = on;
    }

    /// Collects every chart's scene now (what a leak test runs before it reads the heap, as a .NET one runs
    /// GC.Collect).
    pub fn collect_all(&mut self) {
        for (_, c) in self.charts.iter_mut() {
            c.collect(true);
        }
    }

    /// Scene statistics of a chart: (live geometries, live paints, live segments, collections run).
    pub fn scene_stats(&mut self, h: usize) -> Result<(usize, usize, usize, u32), Error> {
        self.chart(h).map(|c| {
            let s = &c.st.scene;
            (s.geoms.len(), s.paints.len(), s.segments.len(), s.collections)
        })
    }

    /// Measure statistics of a chart: (time in measures, ms; throttled measures run; measures started).
    pub fn measure_stats(&mut self, h: usize) -> Result<(f64, i32, i32), Error> {
        self.chart(h).map(|c| (c.measure_ms, c.measure_count, c.measures))
    }

    /// Drops every document and chart (and with them their text caches); keeps the host, the host functions and the
    /// stress switch. The conformance runner calls it between specs.
    pub fn reset(&mut self) {
        let (gc_stress, host, functions) = (self.gc_stress, self.host.clone(), std::mem::take(&mut self.functions));
        *self = Engine { gc_stress, host, functions, ..Engine::default() };
    }
}

#[cfg(test)]
mod tests {
    use super::Engine;

    const SPEC: &str = r#"{"series": [{"type": "column", "id": "s", "values": [1, 2, 3]}]}"#;

    /// Engines are values: two of them share nothing, and a handle kept after its document was removed addresses
    /// nothing (handles are never reused), not the chart loaded after it.
    #[test]
    fn engines_are_independent_and_handles_are_not_reused() {
        let (mut a, mut b) = (Engine::new(), Engine::new());
        let da = a.load(SPEC, false).unwrap();
        let ha = a.charts(da).unwrap()[0];
        let db = b.load(r#"{"id": "other", "series": []}"#, false).unwrap();
        assert_eq!(b.chart_id(b.charts(db).unwrap()[0]).unwrap(), "other");
        assert_eq!(a.chart_id(ha).unwrap(), "chart0");

        a.remove(da).unwrap();
        assert!(a.charts.is_empty() && a.documents.is_empty());
        let d2 = a.load(SPEC, false).unwrap();
        let h2 = a.charts(d2).unwrap()[0];
        assert!(d2 != da && h2 != ha);
        assert!(a.measure(ha).is_err() && a.chart_id(ha).is_err() && a.remove(da).is_err());
        assert!(a.apply(da, r#"{"op": "remove", "target": "s", "index": 0}"#).is_err());
        a.measure(h2).unwrap();
        assert!(a.frame(h2, |f| f.len()).unwrap().is_some());
        assert_eq!(a.pending_charts(), Vec::<usize>::new());
        assert_eq!(b.pending_charts(), vec![b.charts(db).unwrap()[0]]);
    }
}
