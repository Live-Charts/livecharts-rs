//! The engine as a value (PLAN.md step 4b): one [`Engine`] owns everything — the documents and charts (each chart
//! owns its scene: geometries, paints, segments, points, text caches), the host, the host functions and the frame
//! recorder. A host sends it messages (load, resize, measure, apply, pointer, clock, remove) and reads state back
//! (frames, handles, statistics). Nothing in the engine reads a global, and nothing it calls can call back into it:
//! a host function gets only immutable arguments, and `&mut Engine` cannot be borrowed twice, so re-entrancy is
//! ruled out by the borrow checker for Rust callers. The FFI edge ([`crate::api`]) keeps one engine per thread
//! and refuses a nested call there ("the engine is busy").

use crate::behaviors::{Behaviors, MAX_DEPTH};
use crate::chart::{Chart, Event};
use crate::json::Json;
use crate::recorder::Recorder;
use crate::{functions, host, motion, spec, Error};
use std::collections::VecDeque;

/// How many events a document keeps for the host (lvc.h's LVC_EVENT_QUEUE_CAPACITY): when the host does not drain
/// them, the oldest are dropped.
pub const EVENT_CAPACITY: usize = 4096;

/// A loaded spec: its charts, the spec ids of their objects, its behaviors and the events it raised.
pub struct Document {
    pub charts: Vec<usize>,                      // chart handles
    pub ids: Vec<(String, usize, spec::Target)>, // spec id -> (chart handle, the object in the chart)
    /// The events raised and not yet taken by the host ([`Engine::events`]), oldest first, with the handle of the
    /// chart that raised them (None: a watched property's propertyChanged).
    pub outbox: VecDeque<(Option<usize>, Event)>,
    /// The spec's "on", "state" and "watch" (SPEC.md 5d); None when it has none.
    pub behaviors: Option<Box<Behaviors>>,
}

impl Document {
    fn push_event(&mut self, e: (Option<usize>, Event)) {
        if self.outbox.len() == EVENT_CAPACITY {
            self.outbox.pop_front();
        }
        self.outbox.push_back(e);
    }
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
    /// Drops every object; the handles stay unused (the next insert still gets a new one).
    pub fn clear(&mut self) {
        self.items.clear();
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
    /// LiveCharts' animation clock (controlled, or real time from the host).
    pub clock: motion::Clock,
    /// The clock as the current (or last) engine call read it, once.
    pub time: motion::Time,
    /// The events [`Engine::dispatch`] took from the charts (reused, so a call that raised nothing allocates nothing).
    raised: Vec<(Option<usize>, Event)>,
    /// The maps the host registered by name ([`Engine::register_map`]): parsed once, immutable, shared by every map
    /// chart that shows one (`Rc`, ARCHITECTURE.md).
    pub maps: Vec<(String, std::rc::Rc<crate::geo::GeoMap>)>,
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
            clock: motion::Clock::default(),
            time: motion::Time::default(),
            raised: Vec::new(),
            maps: Vec::new(),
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

    /// The start of an engine call: the clock is read once (the host's clocks only while it is not controlled), and
    /// every chart gets that time: each motion property and each `now()` of the call reads it.
    fn enter(&mut self) {
        self.time = self.clock.read(&*self.host);
        for (_, c) in self.charts.iter_mut() {
            c.st.scene.set_time(self.time);
        }
    }

    /// LiveCharts' animation clock: `ms >= 0` freezes it there (DebugElapsedMilliseconds), a negative value (or NaN)
    /// = real time.
    pub fn set_clock(&mut self, ms: f64) {
        self.clock.set(ms);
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

    /// Registers a GeoJSON map under a name (a spec's {"activeMap": {"type": "geoJson", "source": name}}; "world"
    /// is the map a map chart shows by default). Maps loaded from now on use it; a name registered again is
    /// replaced (the charts that show the old map keep it).
    pub fn register_map(&mut self, name: &str, geojson: &str) -> Result<(), Error> {
        let map = std::rc::Rc::new(crate::geo::GeoMap::parse(geojson).map_err(Error::other)?);
        match self.maps.iter_mut().find(|(n, _)| n == name) {
            Some((_, m)) => *m = map,
            None => self.maps.push((name.to_string(), map)),
        }
        Ok(())
    }

    /// A registered map.
    pub fn map(&self, name: &str) -> Option<std::rc::Rc<crate::geo::GeoMap>> {
        self.maps.iter().find(|(n, _)| n == name).map(|(_, m)| m.clone())
    }

    /// Whether the pending update is a forced one (Update with Throttling = false): a host measures it at once
    /// instead of after its throttle. A map's RotateTo asks for one, and so does every frame that leaves its canvas
    /// valid while the globe still rotates (one measure per validated frame).
    pub fn forced(&mut self, h: usize) -> Result<bool, Error> {
        self.chart(h).map(|c| c.pending && c.forced)
    }

    /// Measures the chart now (what the update throttler runs after its delay). Clears the pending update.
    pub fn measure(&mut self, h: usize) -> Result<(), Error> {
        self.enter();
        let c = self.chart(h)?;
        c.pending = false;
        c.forced = false;
        let drawn = c.measure();
        let mut r = Ok(());
        if drawn && c.tooltip_open() {
            r = self.run_hover(h);
        }
        self.chart(h)?.measured(drawn);
        let d = self.dispatch_chart(h);
        self.collect(h);
        r.and(d)
    }

    /// The hover pipeline (Chart.DrawToolTip, as the tooltip throttler runs it), with the behaviors of the
    /// HoveredPointsChanged it raises run in the middle, where LiveCharts raises it: before the tooltip shows.
    fn run_hover(&mut self, h: usize) -> Result<(), Error> {
        if self.chart(h)?.is_map() {
            // GeoMapChart.TooltipThrottlerUnlocked: the land under the pointer
            let Some(hover) = self.chart(h)?.map_hover_enter() else { return Ok(()) };
            let r = self.dispatch_chart(h);
            self.chart(h)?.map_hover_show(hover);
            return r;
        }
        let Some(hover) = self.chart(h)?.hover_enter() else { return Ok(()) };
        let r = self.dispatch_chart(h);
        let c = self.chart(h)?;
        if c.hover_show(hover) {
            c.st.canvas.invalidate();
        }
        r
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

    /// Applies update operations (one JSON object, or an array applied in order; the first that fails stops the
    /// rest). Their events (a watched property) are handled before it returns.
    pub fn apply(&mut self, doc: usize, json: &str) -> Result<(), Error> {
        self.apply_result(doc, json).map(|_| ())
    }

    /// [`Engine::apply`], returning the last operation's result (a command's, else null).
    pub fn apply_result(&mut self, doc: usize, json: &str) -> Result<Json, Error> {
        self.enter();
        if self.documents.get(doc).is_none() {
            return Err(Error::other(format!("no document {doc}")));
        }
        let op = crate::json::parse(json).map_err(Error::not_ported)?;
        let ops: Vec<&Json> = match &op {
            Json::Arr(a) => a.iter().collect(),
            o => vec![o],
        };
        let mut last = Ok(Json::Null);
        for o in ops {
            last = self.run_op(doc, o, 0);
            if last.is_err() {
                break;
            }
        }
        let r = last.and_then(|v| self.dispatch(doc).map(|_| v));
        self.collect_document(doc);
        r
    }

    /// Pointer input as a host forwards it (0 move, 1 down, 2 up, 3 leave, 4 wheel), the spike's lvc_pointer: the
    /// chart's own handler (InvokePointerMove with its crosshairs, InvokePointerDown with DataPointerDown,
    /// InvokePointerUp, InvokePointerLeft), the pipeline its throttler runs (the hover), then the spec's pointer
    /// event (Runtime.Pointer: pointerMove, pointerDown, pointerUp). The events are handled before it returns.
    /// The wheel, panning and zooming sections are step 12 (not ported yet).
    pub fn pointer(&mut self, h: usize, kind: i32, x: f32, y: f32, _value: f32) -> Result<(), Error> {
        self.enter();
        let c = self.chart(h)?;
        let r = match kind {
            0 => c.pointer_move(x, y),
            1 => c.pointer_down(x, y),
            2 => c.pointer_up(x, y),
            3 => {
                c.pointer_leave();
                Ok(())
            }
            // a map zooms only with its InteractionMode (None by default, and not in the spec slice)
            4 if c.is_map() => Ok(()),
            4 => Err("the wheel (zooming) is step 12".to_string()),
            _ => return Err(Error::other(format!("unknown pointer kind {kind}"))),
        };
        // the handler's own events first (DataPointerDown, a leave's HoveredPointsChanged, which LiveCharts raises
        // before the points leave and the tooltip closes)
        let mut d = self.dispatch_chart(h);
        if kind == 3 {
            self.chart(h)?.pointer_left();
        }
        if r.is_ok() && self.chart(h)?.hovers_after(kind) {
            // the pipeline the handler asked its tooltip throttler for
            d = d.and(self.run_hover(h));
        }
        if r.is_ok() && kind <= 2 {
            let c = self.chart(h)?;
            let name = ["pointerMove", "pointerDown", "pointerUp"][kind as usize];
            let pressed = kind == 1 || (kind == 0 && c.is_pressed());
            c.raise_pointer(name, x, y, pressed);
            d = d.and(self.dispatch_chart(h));
        }
        self.collect(h);
        r.map_err(Error::not_ported)?;
        d
    }

    /// The oracle's Internals.MovePointer (the hover suites): the hover pipeline at a position, without the chart's
    /// pointer handler (no crosshair, no pointer event).
    pub fn hover(&mut self, h: usize, x: f32, y: f32) -> Result<(), Error> {
        self.enter();
        self.chart(h)?.move_pointer(x, y);
        let r = self.run_hover(h);
        self.collect(h);
        r
    }

    /// The oracle's Runtime.Pointer alone (the animation suites' clicks): the spec's pointer event ("move", "down"
    /// or "up") without the chart's handler.
    pub fn pointer_event(&mut self, h: usize, kind: &str, x: f32, y: f32, pressed: bool) -> Result<(), Error> {
        self.enter();
        let name = match kind {
            "move" => "pointerMove",
            "down" => "pointerDown",
            "up" => "pointerUp",
            _ => return Err(Error::other(format!("unknown pointer event '{kind}'"))),
        };
        self.chart(h)?.raise_pointer(name, x, y, pressed);
        let r = self.dispatch_chart(h);
        self.collect(h);
        r
    }

    /// The view leaves the visual tree (Chart.Unload): see [`Chart::detach`]. Measures do nothing until
    /// [`Engine::attach`].
    pub fn detach(&mut self, h: usize) -> Result<(), Error> {
        self.enter();
        self.chart(h)?.detach();
        self.collect(h);
        Ok(())
    }

    /// The view is in the visual tree again (Chart.Load): an update is requested.
    pub fn attach(&mut self, h: usize) -> Result<(), Error> {
        self.enter();
        self.chart(h)?.attach();
        self.collect(h);
        Ok(())
    }

    /// Takes the document's events, oldest first, as JSON texts (spec/SPEC.md 5b): {"event", "chart", ...}.
    pub fn events(&mut self, doc: usize) -> Result<Vec<String>, Error> {
        let d = self.documents.get_mut(doc).ok_or_else(|| Error::other(format!("no document {doc}")))?;
        let outbox = std::mem::take(&mut d.outbox);
        Ok(outbox
            .into_iter()
            .map(|(chart, e)| {
                let mut s = String::new();
                self.event_json(chart, e).write(&mut s);
                s
            })
            .collect())
    }

    /// An event's JSON: {"event", "chart" (the chart's spec id, for a chart's event), ...payload}.
    fn event_json(&self, chart: Option<usize>, e: Event) -> Json {
        let mut o = Vec::with_capacity(e.payload.len() + 2);
        o.push(("event".to_string(), Json::Str(e.name.to_string())));
        if let Some(h) = chart {
            let id = self.charts.get(h).map(|c| c.spec_id.clone()).unwrap_or_default();
            o.push(("chart".to_string(), Json::Str(id)));
        }
        o.extend(e.payload);
        Json::Obj(o)
    }

    /// The document a chart belongs to.
    fn document_of(&self, h: usize) -> Option<usize> {
        self.documents.iter().find(|(_, d)| d.charts.contains(&h)).map(|(i, _)| i)
    }

    fn dispatch_chart(&mut self, h: usize) -> Result<(), Error> {
        match self.document_of(h) {
            Some(d) => self.dispatch(d),
            None => Ok(()),
        }
    }

    /// The end of a call that may have raised events: the events the document's charts raised go to its outbox, in
    /// order, each followed by its behavior (the first failure is the call's error; the rest still run).
    fn dispatch(&mut self, doc: usize) -> Result<(), Error> {
        let mut result = Ok(());
        let mut raised = std::mem::take(&mut self.raised);
        while let Some(d) = self.documents.get(doc) {
            for &h in &d.charts {
                if let Some(c) = self.charts.get_mut(h) {
                    raised.extend(c.events.drain(..).map(|e| (Some(h), e)));
                }
            }
            if raised.is_empty() {
                break;
            }
            // handled in order; the events their behaviors raise are taken on the next turn
            for e in raised.drain(..) {
                if let Err(err) = self.handle(doc, e, 0) {
                    if result.is_ok() {
                        result = Err(err);
                    }
                }
            }
        }
        self.raised = raised;
        result
    }

    /// Runtime.Emit and Handle: the event goes to the outbox, then its handler's operations run (all of their
    /// expressions evaluated first), stopping at the first that fails.
    fn handle(&mut self, doc: usize, event: (Option<usize>, Event), depth: usize) -> Result<(), Error> {
        let now = self.time.now_ticks();
        let Some(d) = self.documents.get(doc) else { return Ok(()) };
        let ops = match &d.behaviors {
            Some(b) if depth <= MAX_DEPTH => {
                let chart = event.0.and_then(|h| self.charts.get(h)).map(|c| c.spec_id.as_str());
                b.handler(event.1.name, chart).map(|ops| {
                    // the payload as the behaviors read it (`event.points`...)
                    let json = self.event_json(event.0, Event { name: event.1.name, payload: event.1.payload.clone() });
                    b.resolve(ops, &json, now)
                })
            }
            _ => None,
        };
        let Some(d) = self.documents.get_mut(doc) else { return Ok(()) };
        d.push_event(event);
        let Some(ops) = ops else { return Ok(()) };
        for op in ops.map_err(Error::not_ported)? {
            self.run_op(doc, &op, depth + 1)?;
        }
        Ok(())
    }

    /// Runtime.Apply for one operation: "if" false or null skips it, "state" changes the behaviors' state, any
    /// other runs on its target; a "set" of a watched property raises propertyChanged.
    fn run_op(&mut self, doc: usize, op: &Json, depth: usize) -> Result<Json, Error> {
        if matches!(op.get("if"), Some(Json::Bool(false) | Json::Null)) {
            return Ok(Json::Null);
        }
        let name = op.get("op").and_then(|x| x.as_str()).unwrap_or("");
        if name == "state" {
            let set = op.get("set").cloned().unwrap_or(Json::Null);
            let d = self.documents.get_mut(doc).ok_or_else(|| Error::other(format!("no document {doc}")))?;
            return match d.behaviors.as_mut() {
                Some(b) => b.set_state(&set).map(|_| Json::Null).map_err(Error::not_ported),
                None => {
                    let mut b = Behaviors::default();
                    b.set_state(&set).map_err(Error::not_ported)?;
                    d.behaviors = Some(Box::new(b));
                    Ok(Json::Null)
                }
            };
        }
        let r = spec::apply_one(self, doc, op).map_err(Error::not_ported)?;
        if name == "set" {
            let (target, path) = (op.get("target").and_then(|x| x.as_str()), op.get("path").and_then(|x| x.as_str()));
            let watched = match (self.documents.get(doc).and_then(|d| d.behaviors.as_ref()), target, path) {
                (Some(b), Some(t), Some(p)) => b.watches(t, p),
                _ => false,
            };
            if let (true, Some(t), Some(p)) = (watched, target, path) {
                // the property's PropertyChanged: {"event", "target", "property" (camelCase), "value"}
                let mut camel = p.to_string();
                if let Some(c) = camel.get(..1) {
                    camel.replace_range(..1, &c.to_ascii_lowercase());
                }
                let payload = vec![
                    ("target".into(), Json::Str(t.into())),
                    ("property".into(), Json::Str(camel)),
                    ("value".into(), op.get("value").cloned().unwrap_or(Json::Null)),
                ];
                self.handle(doc, (None, Event { name: "propertyChanged", payload }), depth)?;
            }
        }
        Ok(r)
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

    /// Drops every document and chart, after a panic inside an engine call may have left one half updated (the FFI
    /// edge, [`crate::with`]); keeps everything else, the handle counters included: a dropped chart's handle
    /// addresses nothing, never a chart loaded later.
    pub fn drop_documents(&mut self) {
        self.documents.clear();
        self.charts.clear();
    }

    /// Drops every document and chart (and with them their text caches); keeps the host, the host functions, the
    /// registered maps and the stress switch. The conformance runner calls it between specs.
    pub fn reset(&mut self) {
        let (gc_stress, host, functions) = (self.gc_stress, self.host.clone(), std::mem::take(&mut self.functions));
        let (clock, maps) = (self.clock, std::mem::take(&mut self.maps));
        *self = Engine { gc_stress, host, functions, clock, maps, ..Engine::default() };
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

    /// A host whose clocks count their readings.
    struct CountingHost(std::rc::Rc<std::cell::Cell<u32>>);

    impl crate::host::Host for CountingHost {
        fn default_family(&self) -> String {
            crate::host::FakeHost.default_family()
        }
        fn font_metrics(&self, family: &[u16], weight: i32, slant: i32) -> [f32; 5] {
            crate::host::FakeHost.font_metrics(family, weight, slant)
        }
        fn shape(&self, family: &[u16], weight: i32, slant: i32, text: &[u16]) -> Vec<i32> {
            crate::host::FakeHost.shape(family, weight, slant, text)
        }
        fn now_ms(&self) -> f64 {
            self.0.set(self.0.get() + 1);
            1000.0 + 16.0 * self.0.get() as f64
        }
        fn has_family(&self, _family: &[u16]) -> bool {
            false
        }
        fn now_ticks(&self) -> i64 {
            self.0.set(self.0.get() + 1);
            42
        }
    }

    /// The engine owns the clock: an engine call reads the host's clocks once (none while the clock is controlled),
    /// every chart sees that reading, and engines do not share a clock.
    #[test]
    fn the_clock_is_read_once_per_engine_call() {
        let reads = std::rc::Rc::new(std::cell::Cell::new(0));
        let mut e = Engine::new();
        e.set_host(Box::new(CountingHost(reads.clone())));
        let d = e.load(SPEC, true).unwrap();
        let h = e.charts(d).unwrap()[0];
        assert_eq!(reads.get(), 2, "load: now_ms and now_ticks, once");
        // the stopwatch starts at the first reading
        assert_eq!(e.time, crate::motion::Time { elapsed: 0, controlled: false, ticks: 42 });
        e.measure(h).unwrap();
        assert_eq!(reads.get(), 4, "a measure animating a whole chart reads the clock once");
        assert_eq!(e.time.elapsed, 32);
        let t = e.time;
        assert_eq!(e.chart(h).unwrap().st.scene.time, t);

        e.set_clock(250.0);
        e.measure(h).unwrap();
        e.frame(h, |_| ()).unwrap();
        assert_eq!(reads.get(), 4, "a controlled clock never reads the host");
        assert_eq!(e.chart(h).unwrap().st.scene.time.elapsed, 250);
        assert_eq!(e.time.now_ticks(), 621_355_968_000_000_000 + 250 * 10_000);

        // another engine's clock is its own
        let other = Engine::new();
        assert!(!other.clock.frozen());
        e.reset();
        assert!(e.clock.frozen(), "reset keeps the clock, as it keeps the host");
    }
}
