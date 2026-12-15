//! A chart's scene: the arenas that own its geometries, paints and segments (PLAN.md step 4b). The rest of the
//! engine holds small `Copy` ids into them ([`GeomId`], [`PaintId`], [`SegmentId`]) where the C# code holds
//! references, and reads or changes an object through the scene, with `&mut` borrows the compiler checks.
//!
//! Lifetime is reachability, as under the .NET garbage collector the port mirrors: the scene collects what the
//! chart no longer reaches ([`Scene::collect`], a mark and sweep from the chart's roots). A collection runs at the
//! end of an engine call (measure, frame, pointer), and only when the scene allocated more objects since the last
//! one than were alive after it, so a chart that only animates never collects. Removing a chart drops its scene,
//! and everything in it, at once.
//!
//! An id is a slot index and the slot's generation: a freed slot gets a new generation, so an id kept after its
//! object was collected never reads another object (it panics, as an access to a disposed object would fail).

use crate::drawing::{Geom, Paint, Segment};
use crate::motion::Time;
use crate::series::Point;
use std::hash::{Hash, Hasher};
use std::marker::PhantomData;

/// An object in an [`Arena`]: its slot and the slot's generation.
pub struct Id<T> {
    index: u32,
    generation: u32,
    _t: PhantomData<fn() -> T>,
}

impl<T> Clone for Id<T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T> Copy for Id<T> {}
impl<T> PartialEq for Id<T> {
    fn eq(&self, o: &Self) -> bool {
        self.index == o.index && self.generation == o.generation
    }
}
impl<T> Eq for Id<T> {}
impl<T> Hash for Id<T> {
    fn hash<H: Hasher>(&self, h: &mut H) {
        // one write: IdHasher keeps only the last one
        h.write_u64(((self.generation as u64) << 32) | self.index as u64)
    }
}
impl<T> std::fmt::Debug for Id<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "#{}.{}", self.index, self.generation)
    }
}

impl<T> Id<T> {
    /// A number unique among the scene's live objects of this kind (the recorder's resource keys).
    pub fn key(self) -> u32 {
        self.index
    }
}

pub type GeomId = Id<Geom>;
pub type PaintId = Id<Paint>;
pub type SegmentId = Id<Segment>;

/// A slot: the object is boxed, so growing the slot table moves 16 bytes per object, not the object (a geometry
/// is over 1 KB: a 10k-point line's first measure copied tens of megabytes while the table doubled).
struct Slot<T> {
    generation: u32,
    value: Option<Box<T>>,
}

/// An object that animates: the arena hands it the engine call's time (CoreMotionCanvas.ElapsedMilliseconds)
/// whenever it lends it out mutably, so its motion properties read the time the engine read once for the call,
/// never a clock.
pub trait Timed {
    fn set_now(&mut self, _now: i64) {}
}

/// A slot map: objects addressed by [`Id`], freed slots reused (most recently freed first).
pub struct Arena<T: Timed> {
    slots: Vec<Slot<T>>,
    free: Vec<u32>,
    live: usize,
    /// Objects added since the last collection.
    added: usize,
    /// The engine call's time, handed to every object lent out mutably ([`Timed`]).
    now: i64,
}

impl<T: Timed> Default for Arena<T> {
    fn default() -> Self {
        Arena { slots: Vec::new(), free: Vec::new(), live: 0, added: 0, now: 0 }
    }
}

impl<T: Timed> Arena<T> {
    pub fn add(&mut self, mut value: T) -> Id<T> {
        value.set_now(self.now);
        self.live += 1;
        self.added += 1;
        let index = match self.free.pop() {
            Some(i) => {
                let s = &mut self.slots[i as usize];
                s.value = Some(Box::new(value));
                i
            }
            None => {
                self.slots.push(Slot { generation: 0, value: Some(Box::new(value)) });
                (self.slots.len() - 1) as u32
            }
        };
        Id { index, generation: self.slots[index as usize].generation, _t: PhantomData }
    }

    /// The object, or None for an id whose object was collected.
    #[inline]
    pub fn get(&self, id: Id<T>) -> Option<&T> {
        let s = self.slots.get(id.index as usize)?;
        if s.generation == id.generation {
            s.value.as_deref()
        } else {
            None
        }
    }

    #[inline]
    pub fn get_mut(&mut self, id: Id<T>) -> Option<&mut T> {
        let s = self.slots.get_mut(id.index as usize)?;
        if s.generation == id.generation {
            let v = s.value.as_deref_mut()?;
            v.set_now(self.now);
            Some(v)
        } else {
            None
        }
    }

    #[inline]
    pub fn contains(&self, id: Id<T>) -> bool {
        self.get(id).is_some()
    }

    pub fn len(&self) -> usize {
        self.live
    }

    pub fn is_empty(&self) -> bool {
        self.live == 0
    }

    /// The live objects.
    pub fn values(&self) -> impl Iterator<Item = &T> {
        self.slots.iter().filter_map(|s| s.value.as_deref())
    }

    /// Frees every object whose slot is not marked (`marked[id.index]`).
    pub fn sweep(&mut self, marked: &[bool]) {
        self.free_unmarked(marked, &mut |_| {});
    }

    fn free_unmarked(&mut self, marked: &[bool], on_free: &mut impl FnMut(&T)) {
        for (i, s) in self.slots.iter_mut().enumerate() {
            if s.value.is_some() && !marked.get(i).copied().unwrap_or(false) {
                if let Some(v) = s.value.take() {
                    on_free(&v);
                }
                s.generation = s.generation.wrapping_add(1);
                self.free.push(i as u32);
                self.live -= 1;
            }
        }
        self.added = 0;
    }
}

#[cold]
#[inline(never)]
fn collected<T>(id: Id<T>) -> ! {
    panic!("{id:?}: the object was collected")
}

impl<T: Timed> std::ops::Index<Id<T>> for Arena<T> {
    type Output = T;
    #[inline]
    fn index(&self, id: Id<T>) -> &T {
        match self.get(id) {
            Some(v) => v,
            None => collected(id),
        }
    }
}

impl<T: Timed> std::ops::IndexMut<Id<T>> for Arena<T> {
    #[inline]
    fn index_mut(&mut self, id: Id<T>) -> &mut T {
        match self.get_mut(id) {
            Some(v) => v,
            None => collected(id),
        }
    }
}

/// What a collection keeps: the objects the roots reach, and what those reach.
#[derive(Default)]
pub struct Marker {
    geoms: Vec<bool>,
    paints: Vec<bool>,
    segments: Vec<bool>,
    points: Vec<bool>,
    geom_stack: Vec<GeomId>,
    paint_stack: Vec<PaintId>,
    point_stack: Vec<Id<Point>>,
}

/// Marks an object's slot; true when it was not marked yet.
pub fn mark<T>(bits: &mut Vec<bool>, id: Id<T>) -> bool {
    mark_index(bits, id.index)
}

fn mark_index(bits: &mut Vec<bool>, index: u32) -> bool {
    let i = index as usize;
    if bits.len() <= i {
        bits.resize(i + 1, false);
    }
    !std::mem::replace(&mut bits[i], true)
}

impl Marker {
    pub fn geom(&mut self, id: GeomId) {
        if mark_index(&mut self.geoms, id.index) {
            self.geom_stack.push(id);
        }
    }
    pub fn geom_opt(&mut self, id: Option<GeomId>) {
        if let Some(id) = id {
            self.geom(id);
        }
    }
    pub fn paint(&mut self, id: PaintId) {
        if mark_index(&mut self.paints, id.index) {
            self.paint_stack.push(id);
        }
    }
    pub fn paint_opt(&mut self, id: Option<PaintId>) {
        if let Some(id) = id {
            self.paint(id);
        }
    }
    pub fn point(&mut self, id: Id<Point>) {
        if mark_index(&mut self.points, id.index) {
            self.point_stack.push(id);
        }
    }
    pub fn point_opt(&mut self, id: Option<Id<Point>>) {
        if let Some(id) = id {
            self.point(id);
        }
    }
    pub fn segment(&mut self, id: SegmentId) {
        mark_index(&mut self.segments, id.index);
    }
    pub fn segment_opt(&mut self, id: Option<SegmentId>) {
        if let Some(id) = id {
            self.segment(id);
        }
    }
}

/// The native objects' keys (shaders, filters): the C# objects' identities, unique within the scene.
#[derive(Default)]
pub struct Keys(u32);

impl Keys {
    /// A new native object key (the C# code creates a new native object).
    pub fn take(&mut self) -> u32 {
        self.0 += 1;
        self.0
    }
}

/// The arenas of one chart.
#[derive(Default)]
pub struct Scene {
    pub geoms: Arena<Geom>,
    pub paints: Arena<Paint>,
    pub segments: Arena<Segment>,
    /// The series' points (ChartPoint): in the scene, not in their series, so a hovered point outlives its
    /// series' removal as the C# object does while the chart's active points hold it.
    pub points: Arena<Point>,
    pub keys: Keys,
    /// The gradient paints alive: while there are none, no paint reads the canvas' local clip bounds, and the
    /// recorder skips tracking the canvas matrix and clip.
    pub gradients: usize,
    /// PointStyles.s_paints: one SolidColorPaint per color text. The oracle's cache is process-wide; here it is
    /// per chart (a quirk relocated: the paint's SKPaint takes its style at first use, so a color used as a fill in
    /// one chart and as a stroke in another would differ; the oracle's specs only use fills).
    pub style_paints: Vec<(String, PaintId)>,
    /// Collections run, for tests and the report.
    pub collections: u32,
    /// Whether the chart's first population was taken as live (see [`Scene::wants_collection`]).
    populated: bool,
    /// The chart's text backend (the host's answers, cached).
    pub text: crate::text::Text,
    /// The engine call's time ([`Scene::set_time`]).
    pub time: Time,
}

impl Timed for Point {}

impl Scene {
    /// The start of an engine call: the time every motion property and every `now()` of the call sees (the engine
    /// reads its clock once per call).
    pub fn set_time(&mut self, t: Time) {
        self.time = t;
        self.geoms.now = t.elapsed;
        self.paints.now = t.elapsed;
        self.segments.now = t.elapsed;
    }

    pub fn add_geom(&mut self, g: Geom) -> GeomId {
        self.geoms.add(g)
    }

    pub fn add_paint(&mut self, p: Paint) -> PaintId {
        if p.gradient.is_some() {
            self.gradients += 1;
        }
        self.paints.add(p)
    }

    pub fn add_segment(&mut self, s: Segment) -> SegmentId {
        self.segments.add(s)
    }

    /// Whether enough was allocated since the last collection for one to be worth it: more drawn objects than
    /// were alive after it, or more points (a hidden series' points have no visuals, so they count apart; counted
    /// together, the points would move the collections of the drawn objects); at least 256 either way. The first
    /// time that holds, the objects are the chart's first population (its load and first measure), which is all
    /// alive: they become the baseline instead of being traced, so a chart's first frame never pays for a
    /// collection.
    pub fn wants_collection(&mut self) -> bool {
        const MIN: usize = 256;
        let wants = |added: usize, live: usize| added > MIN && added > live - added.min(live);
        let any = wants(
            self.geoms.added + self.paints.added + self.segments.added,
            self.geoms.live + self.paints.live + self.segments.live,
        ) || wants(self.points.added, self.points.live);
        if any && !self.populated {
            self.populated = true;
            self.geoms.added = 0;
            self.paints.added = 0;
            self.segments.added = 0;
            self.points.added = 0;
            return false;
        }
        any
    }

    /// Mark and sweep: `roots` marks what the chart holds; everything those objects reach is kept, the rest freed.
    pub fn collect(&mut self, roots: impl FnOnce(&mut Marker)) {
        let mut m = Marker::default();
        for (_, p) in self.style_paints.iter() {
            m.paint(*p);
        }
        roots(&mut m);
        loop {
            if let Some(g) = m.geom_stack.pop() {
                if let Some(g) = self.geoms.get(g) {
                    g.trace(&mut m);
                }
            } else if let Some(p) = m.paint_stack.pop() {
                if let Some(p) = self.paints.get(p) {
                    p.trace(&mut m);
                }
            } else if let Some(p) = m.point_stack.pop() {
                if let Some(p) = self.points.get(p) {
                    p.trace(&mut m);
                }
            } else {
                break;
            }
        }
        let mut gradients = 0;
        self.geoms.free_unmarked(&m.geoms, &mut |_| {});
        self.paints.free_unmarked(&m.paints, &mut |p: &Paint| {
            if p.gradient.is_some() {
                gradients += 1;
            }
        });
        self.gradients -= gradients;
        self.segments.free_unmarked(&m.segments, &mut |_| {});
        self.points.free_unmarked(&m.points, &mut |_| {});
        self.collections += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drawing::Kind;
    use crate::motion::Color;

    #[test]
    fn a_collected_id_never_reads_the_slot_again() {
        let mut sc = Scene::default();
        let a = sc.geom(Kind::Rect);
        sc.collect(|_| {});
        assert!(!sc.geoms.contains(a));
        let b = sc.geom(Kind::Circle); // reuses the slot, with a new generation
        assert_eq!(a.key(), b.key());
        assert_ne!(a, b);
        assert!(sc.geoms.get(a).is_none());
        assert_eq!(sc.geoms[b].kind, Kind::Circle);
    }

    #[test]
    fn what_the_roots_reach_is_kept() {
        let mut sc = Scene::default();
        let kept = sc.geom(Kind::Rect);
        let dropped = sc.geom(Kind::Rect);
        let mut p = Paint::solid(Color::rgb(1, 2, 3), 1.0);
        p.add_geometry(kept);
        let p = sc.add_paint(p);
        let gradient = sc.add_paint(Paint::linear_gradient(vec![Color::rgb(0, 0, 0)], (0.0, 0.0), (1.0, 1.0), 0));
        assert_eq!(sc.gradients, 1);
        sc.collect(|m| m.paint(p));
        assert!(sc.paints.contains(p) && sc.geoms.contains(kept));
        assert!(!sc.geoms.contains(dropped) && !sc.paints.contains(gradient));
        assert_eq!((sc.geoms.len(), sc.paints.len(), sc.gradients, sc.collections), (1, 1, 0, 1));
    }

    #[test]
    fn a_point_lives_while_reached_and_keeps_its_visuals() {
        let mut sc = Scene::default();
        let visual = sc.geom(Kind::Circle);
        let mut point = Point::new(1, false);
        point.visual = Some(visual);
        let held = sc.points.add(point);
        let dropped = sc.points.add(Point::new(2, false));
        sc.collect(|m| m.point(held));
        assert!(sc.points.contains(held) && sc.geoms.contains(visual));
        assert!(!sc.points.contains(dropped));
        sc.collect(|_| {});
        assert!(!sc.points.contains(held) && !sc.geoms.contains(visual));
    }

    #[test]
    fn points_count_apart_for_a_collection() {
        let mut sc = Scene::default();
        for i in 0..256 {
            sc.points.add(Point::new(i, false));
        }
        assert!(!sc.wants_collection());
        // the first population is taken as alive
        sc.points.add(Point::new(256, false));
        assert!(!sc.wants_collection());
        // then more points than are alive, with no drawn object allocated, ask for a collection
        for i in 0..258 {
            sc.points.add(Point::new(257 + i, false));
        }
        assert!(sc.wants_collection());
    }

    #[test]
    fn a_collection_waits_for_enough_garbage() {
        let mut sc = Scene::default();
        for _ in 0..256 {
            sc.geom(Kind::Rect);
        }
        assert!(!sc.wants_collection());
        // the first population is taken as alive, not traced
        sc.geom(Kind::Rect);
        assert!(!sc.wants_collection());
        // then a collection waits until more than the 257 alive were allocated
        for _ in 0..257 {
            sc.geom(Kind::Rect);
        }
        assert!(!sc.wants_collection());
        sc.geom(Kind::Rect);
        assert!(sc.wants_collection());
    }
}
