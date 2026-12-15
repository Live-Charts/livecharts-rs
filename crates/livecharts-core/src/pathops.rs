//! SkPathOps' TightBounds: what `SKPath.GetTightBounds` (and `SKPath.TightBounds`) call in SkiaSharp
//! (`sk_pathop_tight_bounds`, not `SkPath::computeTightBounds`). A port of the oracle's recording shim
//! (oracle/Shim/SkiaSharp.Recording/Path/PathOpsBounds.cs), itself a port of Skia m88 (BSD 3-Clause, NOTICE):
//! - SkPathOpsTightBounds.cpp: a path whose curves keep their control points between their end points returns its
//!   plain bounds; otherwise the bounds of the path-ops segments, joined with the move points;
//! - SkOpEdgeBuilder (preFetch and walk): small values forced to zero, curves reduced in order (SkReduceOrder),
//!   contours closed, sharp quads and conics chopped at their max curvature, complex cubics split (ComplexBreak),
//!   exactly opposite consecutive lines dropped;
//! - the segments' bounds in double precision (SkDRect::setBounds over SkDQuad, SkDConic, SkDCubic), cast to float.
//!
//! The approximate comparisons (SkPathOpsTypes) are kept as they are: they decide which segments exist. Every float
//! and double step is the shim's, in its order, so the bounds are bit-identical (conformance/tightbounds.tsv).

use crate::path::{net_maxf, net_minf, PathGeometry, Pt, Verb};

const FLT_EPSILON: f64 = 1.19209290E-07;
const FLT_EPSILON_HALF: f64 = FLT_EPSILON / 2.0;
const FLT_EPSILON_CUBED: f64 = FLT_EPSILON * FLT_EPSILON * FLT_EPSILON;
const FLT_EPSILON_ORDERABLE_ERR: f64 = FLT_EPSILON * 16.0;
const FLT_EPSILON_INVERSE: f64 = 1.0 / FLT_EPSILON;
const DBL_EPSILON_ERR: f64 = 2.220446049250313e-16 * 4.0;
const ROUGH_EPSILON: f64 = FLT_EPSILON * 64.0;
const PI: f64 = std::f64::consts::PI; // 3.141592653589793

/// The edge builder's verbs (SkPath::Verb, with Done).
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum V {
    Move,
    Line,
    Quad,
    Conic,
    Cubic,
    Close,
    Done,
}

fn points(v: V) -> usize {
    match v {
        V::Line => 1,
        V::Quad | V::Conic => 2,
        V::Cubic => 3,
        _ => 0,
    }
}

fn between(a: f32, b: f32, c: f32) -> bool {
    (a - b) * (c - b) <= 0.0
}

fn sub(a: Pt, b: Pt) -> Pt {
    (a.0 - b.0, a.1 - b.1)
}

/// SKPath.GetTightBounds: (left, top, right, bottom) and whether it succeeded; (0, 0, 0, 0) and false when a point is
/// not finite or the edge builder fails.
pub fn tight_bounds(g: &PathGeometry) -> ([f32; 4], bool) {
    // ------------------------------------------------ TightBounds: the well-behaved shortcut
    let (mut ml, mut mt, mut mr, mut mb) = (f32::MAX, f32::MAX, -f32::MAX, -f32::MAX);
    let mut well_behaved = true;
    let pts = &g.points;
    let mut pi = 0;
    let mut last: Pt = (0.0, 0.0);
    for verb in g.verbs.iter() {
        match verb {
            Verb::Move => {
                let m = pts[pi];
                pi += 1;
                ml = net_minf(ml, m.0);
                mt = net_minf(mt, m.1);
                mr = net_maxf(mr, m.0);
                mb = net_maxf(mb, m.1);
                last = m;
            }
            Verb::Line => {
                last = pts[pi];
                pi += 1;
            }
            Verb::Quad | Verb::Conic => {
                if well_behaved {
                    well_behaved =
                        between(last.0, pts[pi].0, pts[pi + 1].0) && between(last.1, pts[pi].1, pts[pi + 1].1);
                }
                last = pts[pi + 1];
                pi += 2;
            }
            Verb::Cubic => {
                if well_behaved {
                    well_behaved = between(last.0, pts[pi].0, pts[pi + 2].0)
                        && between(last.1, pts[pi].1, pts[pi + 2].1)
                        && between(last.0, pts[pi + 1].0, pts[pi + 2].0)
                        && between(last.1, pts[pi + 1].1, pts[pi + 2].1);
                }
                last = pts[pi + 2];
                pi += 3;
            }
            Verb::Close => {}
        }
    }
    if well_behaved {
        return (g.bounds(), true);
    }

    if pts.iter().any(|p| !p.0.is_finite() || !p.1.is_finite()) {
        return ([0.0; 4], false);
    }

    let mut b = Builder::default();
    pre_fetch(g, &mut b);
    if !b.walk() {
        return ([0.0; 4], false);
    }

    if !b.any {
        return ([ml, mt, mr, mb], true);
    }
    let mut r = [b.left, b.top, b.right, b.bottom];
    if ml < mr && mt < mb {
        // SkRect::join, when the move bounds are not empty
        r = [net_minf(r[0], ml), net_minf(r[1], mt), net_maxf(r[2], mr), net_maxf(r[3], mb)];
    }
    (r, true)
}

// ---------------------------------------------------------------- SkOpEdgeBuilder::preFetch

fn pre_fetch(g: &PathGeometry, b: &mut Builder) {
    let mut curve: [Pt; 4] = [(0.0, 0.0); 4];
    let mut curve_start: Pt = (0.0, 0.0);
    let mut last_curve = false;
    let (mut pi, mut wi) = (0, 0);
    for path_verb in g.verbs.iter() {
        let verb;
        let mut w = 1f32;
        match path_verb {
            Verb::Move => {
                if last_curve {
                    b.close_contour(curve[0], curve_start);
                }
                b.verbs.push(V::Move);
                curve[0] = small(g.points[pi]);
                pi += 1;
                b.pts.push(curve[0]);
                curve_start = curve[0];
                last_curve = false;
                continue;
            }
            Verb::Line => {
                curve[1] = small(g.points[pi]);
                pi += 1;
                if approximately_equal_pt(curve[0], curve[1]) {
                    let last_verb = *b.verbs.last().unwrap();
                    if last_verb != V::Line && last_verb != V::Move {
                        curve[0] = curve[1];
                        *b.pts.last_mut().unwrap() = curve[1];
                    }
                    continue; // skip degenerate points
                }
                verb = V::Line;
            }
            Verb::Quad => {
                curve[1] = small(g.points[pi]);
                curve[2] = small(g.points[pi + 1]);
                pi += 2;
                verb = reduce_quad_in_place(&mut curve);
                if verb == V::Move {
                    continue;
                }
            }
            Verb::Conic => {
                curve[1] = small(g.points[pi]);
                curve[2] = small(g.points[pi + 1]);
                pi += 2;
                w = g.weights[wi];
                wi += 1;
                let mut v = reduce_quad_in_place(&mut curve);
                if v == V::Quad && w != 1.0 {
                    v = V::Conic;
                } else if v == V::Move {
                    continue;
                }
                verb = v;
            }
            Verb::Cubic => {
                curve[1] = small(g.points[pi]);
                curve[2] = small(g.points[pi + 1]);
                curve[3] = small(g.points[pi + 2]);
                pi += 3;
                let a = curve;
                verb = reduce_cubic(&a, &mut curve);
                if verb == V::Move {
                    continue;
                }
            }
            Verb::Close => {
                b.close_contour(curve[0], curve_start);
                last_curve = false;
                continue;
            }
        }
        b.verbs.push(verb);
        let n = points(verb);
        for p in curve.iter().take(n + 1).skip(1) {
            b.pts.push(*p);
        }
        if verb == V::Conic {
            b.weights.push(w);
        }
        curve[0] = curve[n];
        last_curve = true;
    }
    if last_curve {
        b.close_contour(curve[0], curve_start);
    }
    b.verbs.push(V::Done);
}

/// SkReduceOrder::Quad(curve, curve): the reduced points written over the curve's own.
fn reduce_quad_in_place(curve: &mut [Pt; 4]) -> V {
    let a = [curve[0], curve[1], curve[2]];
    reduce_quad(&a, &mut curve[..])
}

/// The edge list and the segments (only their bounds are kept) of SkOpEdgeBuilder.
struct Builder {
    verbs: Vec<V>,
    pts: Vec<Pt>,
    weights: Vec<f32>,
    last_is_line: bool,
    l0: Pt,
    l1: Pt,
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
    any: bool,
    /// Segments added to the current contour (the pending line excluded).
    contour_count: usize,
}

impl Default for Builder {
    fn default() -> Self {
        Builder {
            verbs: Vec::new(),
            pts: Vec::new(),
            weights: Vec::new(),
            last_is_line: false,
            l0: (0.0, 0.0),
            l1: (0.0, 0.0),
            left: f32::MAX,
            top: f32::MAX,
            right: -f32::MAX,
            bottom: -f32::MAX,
            any: false,
            contour_count: 0,
        }
    }
}

/// One part of a cubic split at its breaks (SkOpEdgeBuilder::walk's Splitsville).
#[derive(Clone, Copy)]
struct Split {
    t0: f64,
    t1: f64,
    pts: [Pt; 4],
    reduced: [Pt; 4],
    verb: V,
    can_add: bool,
}

impl Builder {
    fn close_contour(&mut self, curve_end: Pt, curve_start: Pt) {
        let n = self.pts.len();
        if !approximately_equal_pt(curve_end, curve_start) {
            self.verbs.push(V::Line);
            self.pts.push(curve_start);
        } else if *self.verbs.last().unwrap() == V::Line && self.pts[n - 2] == curve_start {
            self.verbs.pop();
            self.pts.pop();
        } else {
            self.pts[n - 1] = curve_start;
        }
        self.verbs.push(V::Close);
    }

    fn add(&mut self, r: [f32; 4]) {
        self.contour_count += 1;
        // SkPathOpsBounds::add
        if r[0] < self.left {
            self.left = r[0];
        }
        if r[1] < self.top {
            self.top = r[1];
        }
        if r[2] > self.right {
            self.right = r[2];
        }
        if r[3] > self.bottom {
            self.bottom = r[3];
        }
        self.any = true;
    }

    // SkOpContourBuilder
    fn add_line(&mut self, a: Pt, b: Pt) {
        if self.last_is_line {
            if self.l0 == b && self.l1 == a {
                // exactly opposite: both dropped
                self.last_is_line = false;
                return;
            }
            self.flush();
        }
        self.l0 = a;
        self.l1 = b;
        self.last_is_line = true;
    }

    fn flush(&mut self) {
        if !self.last_is_line {
            return;
        }
        let (l0, l1) = (self.l0, self.l1);
        self.add([net_minf(l0.0, l1.0), net_minf(l0.1, l1.1), net_maxf(l0.0, l1.0), net_maxf(l0.1, l1.1)]);
        self.last_is_line = false;
    }

    fn add_quad(&mut self, p: &[Pt]) {
        self.flush();
        self.add(quad_bounds(p[0], p[1], p[2]));
    }

    fn add_conic(&mut self, p: &[Pt], w: f32) {
        self.flush();
        self.add(conic_bounds(p[0], p[1], p[2], w));
    }

    fn add_cubic(&mut self, p: &[Pt]) {
        self.flush();
        self.add(cubic_bounds(p[0], p[1], p[2], p[3]));
    }

    fn add_curve(&mut self, verb: V, p: &[Pt], w: f32) {
        match verb {
            V::Line => self.add_line(p[0], p[1]),
            V::Quad => self.add_quad(p),
            V::Conic => self.add_conic(p, w),
            V::Cubic => self.add_cubic(p),
            _ => {}
        }
    }

    /// SkOpEdgeBuilder::walk (one operand, closed contours).
    fn walk(&mut self) -> bool {
        let mut ptr = 0;
        let mut move_bump = 0;
        let mut wi = 0;
        let mut vi = 0;
        loop {
            let verb = self.verbs[vi];
            vi += 1;
            if verb == V::Done {
                break;
            }
            match verb {
                V::Move => {
                    // a new contour completes the previous one (flushing its pending line) only if it has segments
                    if self.contour_count > 0 {
                        self.flush();
                        self.contour_count = 0;
                    }
                    ptr += move_bump;
                    move_bump = 1;
                    continue;
                }
                V::Line => {
                    let (a, b) = (self.pts[ptr], self.pts[ptr + 1]);
                    self.add_line(a, b);
                }
                V::Quad => {
                    let q = [self.pts[ptr], self.pts[ptr + 1], self.pts[ptr + 2]];
                    if !self.walk_quad(q) {
                        return false;
                    }
                }
                V::Conic => {
                    let q = [self.pts[ptr], self.pts[ptr + 1], self.pts[ptr + 2]];
                    let weight = self.weights[wi];
                    wi += 1;
                    self.walk_conic(q, weight);
                }
                V::Cubic => {
                    let c = [self.pts[ptr], self.pts[ptr + 1], self.pts[ptr + 2], self.pts[ptr + 3]];
                    if !self.walk_cubic(c) {
                        return false;
                    }
                }
                V::Close => {
                    self.flush();
                    self.contour_count = 0;
                    continue;
                }
                V::Done => unreachable!(),
            }
            ptr += points(verb);
        }
        self.flush();
        true
    }

    fn walk_quad(&mut self, q: [Pt; 3]) -> bool {
        let d = dot(sub(q[1], q[0]), sub(q[2], q[1]));
        if d < 0.0 {
            let t = find_quad_max_curvature(&q);
            if t != 0.0 && t != 1.0 {
                let mut pair = chop_quad_at(&q, t);
                if pair.iter().any(|p| !p.0.is_finite() || !p.1.is_finite()) {
                    return false;
                }
                for p in pair.iter_mut() {
                    *p = small(*p);
                }
                let mut s1 = [(0.0f32, 0.0f32); 2];
                let mut s2 = [(0.0f32, 0.0f32); 2];
                let v1 = reduce_quad(&[pair[0], pair[1], pair[2]], &mut s1);
                let v2 = reduce_quad(&[pair[2], pair[3], pair[4]], &mut s2);
                let mut c1: Vec<Pt> = if v1 != V::Line { vec![pair[0], pair[1], pair[2]] } else { s1.to_vec() };
                let mut c2: Vec<Pt> = if v2 != V::Line { vec![pair[2], pair[3], pair[4]] } else { s2.to_vec() };
                if can_add_curve(v1, &mut c1) && can_add_curve(v2, &mut c2) {
                    self.add_curve(v1, &c1, 1.0);
                    self.add_curve(v2, &c2, 1.0);
                    return true;
                }
            }
        }
        self.add_quad(&q);
        true
    }

    fn walk_conic(&mut self, q: [Pt; 3], weight: f32) {
        if dot(sub(q[1], q[0]), sub(q[2], q[1])) < 0.0 {
            let max_curvature = find_quad_max_curvature(&q);
            if 0.0 < max_curvature && max_curvature < 1.0 {
                let Some((a, wa, b, wb)) = chop_conic_at(&q, weight, max_curvature) else {
                    self.add_conic(&q, weight);
                    return;
                };
                let mut s1 = [(0.0f32, 0.0f32); 3];
                let mut s2 = [(0.0f32, 0.0f32); 3];
                let v1 = reduce_conic(&a, wa, &mut s1);
                let v2 = reduce_conic(&b, wb, &mut s2);
                let mut c1 = if v1 != V::Line { a } else { s1 };
                let mut c2 = if v2 != V::Line { b } else { s2 };
                if can_add_curve(v1, &mut c1) && can_add_curve(v2, &mut c2) {
                    self.add_curve(v1, &c1, wa);
                    self.add_curve(v2, &c2, wb);
                    return;
                }
            }
        }
        self.add_conic(&q, weight);
    }

    fn walk_cubic(&mut self, c: [Pt; 4]) -> bool {
        let mut split_t = [0f32; 3];
        let breaks = complex_break(&c, &mut split_t);
        if breaks == 0 {
            self.add_cubic(&c);
            return true;
        }
        // Array.Sort(splitT, 0, breaks): at most three floats, none NaN (a break is in (0, 1))
        split_t[..breaks].sort_by(|a, b| a.partial_cmp(b).unwrap());
        let mut splits: Vec<Split> = Vec::with_capacity(breaks + 1);
        for index in 0..=breaks {
            let mut s = Split {
                t0: if index > 0 { split_t[index - 1] as f64 } else { 0.0 },
                t1: if index < breaks { split_t[index] as f64 } else { 1.0 },
                pts: [(0.0, 0.0); 4],
                reduced: [(0.0, 0.0); 4],
                verb: V::Move,
                can_add: false,
            };
            let part = sub_divide(&c, s.t0, s.t1);
            if !to_float_points(&part, &mut s.pts) {
                return false;
            }
            let pts = s.pts;
            s.verb = reduce_cubic(&pts, &mut s.reduced);
            s.can_add = if s.verb == V::Cubic {
                can_add_curve(s.verb, &mut s.pts)
            } else {
                can_add_curve(s.verb, &mut s.reduced)
            };
            splits.push(s);
        }
        for index in 0..=breaks {
            if !splits[index].can_add {
                continue;
            }
            let mut prior = index;
            while prior > 0 && !splits[prior - 1].can_add {
                prior -= 1;
            }
            if prior < index {
                splits[index].t0 = splits[prior].t0;
                splits[index].pts[0] = splits[prior].pts[0];
            }
            let mut next = index;
            let break_limit = breaks.min(3);
            while next < break_limit && !splits[next + 1].can_add {
                next += 1;
            }
            if next > index {
                splits[index].t1 = splits[next].t1;
                splits[index].pts[3] = splits[next].pts[3];
            }
            let s = &mut splits[index];
            if prior < index || next > index {
                let pts = s.pts;
                s.verb = reduce_cubic(&pts, &mut s.reduced);
            }
            let verb = s.verb;
            let curve: &mut [Pt; 4] = if verb == V::Cubic { &mut s.pts } else { &mut s.reduced };
            if !can_add_curve(verb, curve) {
                return false;
            }
            let curve = *curve;
            self.add_curve(verb, &curve, 1.0);
        }
        true
    }
}

// ---------------------------------------------------------------- helpers (SkPathOpsTypes, SkPathOpsPoint)

fn dot(a: Pt, b: Pt) -> f32 {
    a.0 * b.0 + a.1 * b.1
}

/// force_small_to_zero: |v| below FLT_EPSILON_ORDERABLE_ERR becomes 0.
fn small(p: Pt) -> Pt {
    let f = |v: f32| if ((v as f64).abs()) < FLT_EPSILON_ORDERABLE_ERR { 0.0 } else { v };
    (f(p.0), f(p.1))
}

fn can_add_curve(verb: V, curve: &mut [Pt]) -> bool {
    if verb == V::Move {
        return false;
    }
    for p in curve.iter_mut().take(points(verb) + 1) {
        *p = small(*p);
    }
    verb != V::Line || !approximately_equal_pt(curve[0], curve[1])
}

fn approximately_zero(x: f64) -> bool {
    x.abs() < FLT_EPSILON
}

fn approximately_equal(x: f64, y: f64) -> bool {
    approximately_zero(x - y)
}

fn precisely_negative(x: f64) -> bool {
    x < DBL_EPSILON_ERR
}

fn approximately_zero_when_compared_to(x: f64, y: f64) -> bool {
    x == 0.0 || x.abs() < (y * FLT_EPSILON).abs()
}

fn roughly_negative(x: f64) -> bool {
    x < ROUGH_EPSILON
}

fn precisely_between(a: f64, b: f64, c: f64) -> bool {
    if a <= c {
        precisely_negative(a - b) && precisely_negative(b - c)
    } else {
        precisely_negative(b - a) && precisely_negative(c - b)
    }
}

fn roughly_between(a: f64, b: f64, c: f64) -> bool {
    if a <= c {
        roughly_negative(a - b) && roughly_negative(b - c)
    } else {
        roughly_negative(b - a) && roughly_negative(c - b)
    }
}

fn d_between(a: f64, b: f64, c: f64) -> bool {
    (a - b) * (c - b) <= 0.0
}

fn as_2s_compliment(x: f32) -> i32 {
    let bits = x.to_bits() as i32;
    if bits < 0 {
        -(bits & 0x7FFF_FFFF)
    } else {
        bits
    }
}

fn denormalized(a: f32, b: f32, epsilon: i32) -> bool {
    let check = (FLT_EPSILON * epsilon as f64 / 2.0) as f32;
    a.abs() <= check && b.abs() <= check
}

fn equal_ulps(a: f32, b: f32, epsilon: i32, depsilon: i32) -> bool {
    if denormalized(a, b, depsilon) {
        return true;
    }
    let (ab, bb) = (as_2s_compliment(a), as_2s_compliment(b));
    // the C# int arithmetic wraps (unchecked), as Skia's int32 does in practice
    ab < bb.wrapping_add(epsilon) && bb < ab.wrapping_add(epsilon)
}

fn almost_equal_ulps(a: f64, b: f64) -> bool {
    equal_ulps(a as f32, b as f32, 16, 16)
}

fn almost_pequal_ulps(a: f64, b: f64) -> bool {
    equal_ulps(a as f32, b as f32, 8, 8)
}

fn roughly_equal_ulps(a: f64, b: f64) -> bool {
    equal_ulps(a as f32, b as f32, 256, 1024)
}

fn almost_equal_ulps_pin(a: f64, b: f64) -> bool {
    let (fa, fb) = (a as f32, b as f32);
    if !fa.is_finite() || !fb.is_finite() {
        return false;
    }
    equal_ulps(fa, fb, 16, 16)
}

fn almost_dequal_ulps(a: f64, b: f64) -> bool {
    if a.abs() < f32::MAX as f64 && b.abs() < f32::MAX as f64 {
        let (ab, bb) = (as_2s_compliment(a as f32), as_2s_compliment(b as f32));
        return ab < bb.wrapping_add(16) && bb < ab.wrapping_add(16);
    }
    (a - b).abs() / crate::expr::net_max(a.abs(), b.abs()) < FLT_EPSILON * 16.0
}

/// Math.Min / Math.Max over doubles (.NET semantics).
fn dmin(a: f64, b: f64) -> f64 {
    crate::expr::net_min(a, b)
}

fn dmax(a: f64, b: f64) -> f64 {
    crate::expr::net_max(a, b)
}

/// SkDPoint::ApproximatelyEqual(SkPoint, SkPoint).
fn approximately_equal_pt(a: Pt, b: Pt) -> bool {
    if approximately_equal(a.0 as f64, b.0 as f64) && approximately_equal(a.1 as f64, b.1 as f64) {
        return true;
    }
    if !roughly_equal_ulps(a.0 as f64, b.0 as f64) || !roughly_equal_ulps(a.1 as f64, b.1 as f64) {
        return false;
    }
    let dist = length(a.0 as f64 - b.0 as f64, a.1 as f64 - b.1 as f64);
    // Math.Min / Math.Max over floats: float results
    let tiniest = net_minf(net_minf(net_minf(a.0, b.0), a.1), b.1);
    let largest = net_maxf(net_maxf(net_maxf(a.0, b.0), a.1), b.1);
    let largest = net_maxf(largest, -tiniest);
    almost_dequal_ulps(largest as f64, largest as f64 + dist)
}

/// SkDPoint::approximatelyEqual(SkDPoint).
fn approximately_equal_d(ax: f64, ay: f64, bx: f64, by: f64) -> bool {
    if approximately_equal(ax, bx) && approximately_equal(ay, by) {
        return true;
    }
    if !roughly_equal_ulps(ax, bx) || !roughly_equal_ulps(ay, by) {
        return false;
    }
    let dist = length(ax - bx, ay - by);
    let tiniest = dmin(dmin(dmin(ax, bx), ay), by);
    let largest = dmax(dmax(dmax(ax, bx), ay), by);
    let largest = dmax(largest, -tiniest);
    almost_pequal_ulps(largest, largest + dist)
}

/// SkDPoint::approximatelyDEqual(SkDPoint).
fn approximately_dequal(ax: f64, ay: f64, bx: f64, by: f64) -> bool {
    if approximately_equal(ax, bx) && approximately_equal(ay, by) {
        return true;
    }
    if !roughly_equal_ulps(ax, bx) || !roughly_equal_ulps(ay, by) {
        return false;
    }
    let dist = length(ax - bx, ay - by);
    let tiniest = dmin(dmin(dmin(ax, bx), ay), by);
    let largest = dmax(dmax(dmax(ax, bx), ay), by);
    let largest = dmax(largest, -tiniest);
    almost_dequal_ulps(largest, largest + dist)
}

fn length(x: f64, y: f64) -> f64 {
    (x * x + y * y).sqrt()
}

// ---------------------------------------------------------------- SkReduceOrder

/// SkLineParameters (end points s..e) normalized: the line's a, b, c.
fn line_parameters(x: &[f64], y: &[f64], s: usize, e: usize) -> (f64, f64, f64) {
    let (a, b, c) = (y[s] - y[e], x[e] - x[s], x[s] * y[e] - x[e] * y[s]);
    let normal = (a * a + b * b).sqrt();
    if approximately_zero(normal) {
        return (0.0, 0.0, 0.0);
    }
    let reciprocal = 1.0 / normal;
    (a * reciprocal, b * reciprocal, c * reciprocal)
}

fn quad_is_linear(x: &[f64], y: &[f64]) -> bool {
    let (a, b, c) = line_parameters(x, y, 0, 2);
    let distance = a * x[1] + b * y[1] + c;
    let tiniest = dmin(dmin(dmin(dmin(dmin(x[0], y[0]), x[1]), y[1]), x[2]), y[2]);
    let largest = dmax(dmax(dmax(dmax(dmax(x[0], y[0]), x[1]), y[1]), x[2]), y[2]);
    let largest = dmax(largest, -tiniest);
    approximately_zero_when_compared_to(distance, largest)
}

fn cubic_is_linear(x: &[f64; 4], y: &[f64; 4]) -> bool {
    if approximately_dequal(x[0], y[0], x[3], y[3]) {
        return quad_is_linear(&[x[0], x[1], x[2]], &[y[0], y[1], y[2]]);
    }
    let (a, b, c) = line_parameters(x, y, 0, 3);
    let tiniest = dmin(dmin(dmin(dmin(dmin(dmin(dmin(x[0], y[0]), x[1]), y[1]), x[2]), y[2]), x[3]), y[3]);
    let largest = dmax(dmax(dmax(dmax(dmax(dmax(dmax(x[0], y[0]), x[1]), y[1]), x[2]), y[2]), x[3]), y[3]);
    let largest = dmax(largest, -tiniest);
    if !approximately_zero_when_compared_to(a * x[1] + b * y[1] + c, largest) {
        return false;
    }
    approximately_zero_when_compared_to(a * x[2] + b * y[2] + c, largest)
}

/// SkReduceOrder::Quad: Move (degenerate), Line (2 points written to `reduce`) or Quad.
fn reduce_quad(a: &[Pt; 3], reduce: &mut [Pt]) -> V {
    let x = [a[0].0 as f64, a[1].0 as f64, a[2].0 as f64];
    let y = [a[0].1 as f64, a[1].1 as f64, a[2].1 as f64];
    let (mut min_x, mut max_x, mut min_y, mut max_y, mut min_x_set, mut min_y_set) = (0, 0, 0, 0, 0, 0);
    for i in 1..3 {
        if x[min_x] > x[i] {
            min_x = i;
        }
        if y[min_y] > y[i] {
            min_y = i;
        }
        if x[max_x] < x[i] {
            max_x = i;
        }
        if y[max_y] < y[i] {
            max_y = i;
        }
    }
    let _ = (max_x, max_y);
    for i in 0..3 {
        if almost_equal_ulps(x[i], x[min_x]) {
            min_x_set |= 1 << i;
        }
        if almost_equal_ulps(y[i], y[min_y]) {
            min_y_set |= 1 << i;
        }
    }
    let order = if (min_x_set & 5) == 5 && (min_y_set & 5) == 5 {
        1
    } else if min_x_set == 7 || min_y_set == 7 || quad_is_linear(&x, &y) {
        if approximately_equal_d(x[0], y[0], x[2], y[2]) {
            1
        } else {
            2
        }
    } else {
        3
    };
    if order == 2 {
        reduce[0] = (x[0] as f32, y[0] as f32);
        reduce[1] = (x[2] as f32, y[2] as f32);
    }
    match order {
        1 => V::Move,
        2 => V::Line,
        _ => V::Quad,
    }
}

fn reduce_conic(p: &[Pt; 3], w: f32, reduce: &mut [Pt]) -> V {
    let verb = reduce_quad(p, reduce);
    if verb > V::Line && w == 1.0 {
        return V::Quad;
    }
    if verb == V::Quad {
        V::Conic
    } else {
        verb
    }
}

/// SkReduceOrder::Cubic (quadratics allowed): Move, Line, Quad (points written to `reduce`) or Cubic.
fn reduce_cubic(a: &[Pt; 4], reduce: &mut [Pt; 4]) -> V {
    if approximately_equal_pt(a[0], a[1]) && approximately_equal_pt(a[0], a[2]) && approximately_equal_pt(a[0], a[3]) {
        reduce[0] = a[0];
        return V::Move;
    }
    let x = [a[0].0 as f64, a[1].0 as f64, a[2].0 as f64, a[3].0 as f64];
    let y = [a[0].1 as f64, a[1].1 as f64, a[2].1 as f64, a[3].1 as f64];
    let (mut min_x, mut min_y, mut min_x_set, mut min_y_set) = (0, 0, 0, 0);
    for i in 1..4 {
        if x[min_x] > x[i] {
            min_x = i;
        }
        if y[min_y] > y[i] {
            min_y = i;
        }
    }
    for i in 0..4 {
        let (cx, cy) = (x[i], y[i]);
        let denom = dmax(cx.abs(), dmax(cy.abs(), dmax(x[min_x].abs(), y[min_y].abs())));
        if denom == 0.0 {
            min_x_set |= 1 << i;
            min_y_set |= 1 << i;
            continue;
        }
        let inv = 1.0 / denom;
        if (cx * inv - x[min_x] * inv).abs() < FLT_EPSILON_HALF {
            min_x_set |= 1 << i;
        }
        if (cy * inv - y[min_y] * inv).abs() < FLT_EPSILON_HALF {
            min_y_set |= 1 << i;
        }
    }
    let mut rx = [0f64; 3];
    let mut ry = [0f64; 3];
    let order = if min_x_set == 0xF && min_y_set == 0xF {
        1
    } else if min_x_set == 0xF || min_y_set == 0xF || cubic_is_linear(&x, &y) {
        rx[0] = x[0];
        ry[0] = y[0];
        rx[1] = x[3];
        ry[1] = y[3];
        if approximately_equal_d(x[0], y[0], x[3], y[3]) {
            1
        } else {
            2
        }
    } else if let Some((mid_x, mid_y)) = check_quadratic(&x, &y) {
        rx[0] = x[0];
        ry[0] = y[0];
        rx[1] = mid_x;
        ry[1] = mid_y;
        rx[2] = x[3];
        ry[2] = y[3];
        3
    } else {
        4
    };
    if order == 2 || order == 3 {
        for i in 0..order {
            reduce[i] = (rx[i] as f32, ry[i] as f32);
        }
    }
    match order {
        1 => V::Move,
        2 => V::Line,
        3 => V::Quad,
        _ => V::Cubic,
    }
}

fn check_quadratic(x: &[f64; 4], y: &[f64; 4]) -> Option<(f64, f64)> {
    let dx10 = x[1] - x[0];
    let dx23 = x[2] - x[3];
    let mid_x = x[0] + dx10 * 3.0 / 2.0;
    let side_ax = mid_x - x[3];
    let side_bx = dx23 * 3.0 / 2.0;
    if if approximately_zero(side_ax) {
        !approximately_equal(side_ax, side_bx)
    } else {
        !almost_equal_ulps_pin(side_ax, side_bx)
    } {
        return None;
    }
    let dy10 = y[1] - y[0];
    let dy23 = y[2] - y[3];
    let mid_y = y[0] + dy10 * 3.0 / 2.0;
    let side_ay = mid_y - y[3];
    let side_by = dy23 * 3.0 / 2.0;
    if if approximately_zero(side_ay) {
        !approximately_equal(side_ay, side_by)
    } else {
        !almost_equal_ulps_pin(side_ay, side_by)
    } {
        return None;
    }
    Some((mid_x, mid_y))
}

// ---------------------------------------------------------------- SkGeometry (float)

fn find_quad_max_curvature(s: &[Pt; 3]) -> f32 {
    let ax = s[1].0 - s[0].0;
    let ay = s[1].1 - s[0].1;
    let bx = s[0].0 - s[1].0 - s[1].0 + s[2].0;
    let by = s[0].1 - s[1].1 - s[1].1 + s[2].1;
    let mut numer = -(ax * bx + ay * by);
    let mut denom = bx * bx + by * by;
    if denom < 0.0 {
        numer = -numer;
        denom = -denom;
    }
    if numer <= 0.0 {
        return 0.0;
    }
    if numer >= denom {
        return 1.0;
    }
    numer / denom
}

fn interp(a: Pt, b: Pt, t: f32) -> Pt {
    (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t)
}

fn chop_quad_at(s: &[Pt; 3], t: f32) -> [Pt; 5] {
    let p01 = interp(s[0], s[1], t);
    let p12 = interp(s[1], s[2], t);
    [s[0], p01, interp(p01, p12, t), p12, s[2]]
}

/// SkConic::chopAt: None when a result is not finite.
fn chop_conic_at(p: &[Pt; 3], w: f32, t: f32) -> Option<([Pt; 3], f32, [Pt; 3], f32)> {
    fn l(x: f32, y: f32, t: f32) -> f32 {
        x + (y - x) * t
    }
    // ratquad_mapTo3D + p3d_interp per coordinate
    let (x0, y0, z0) = (p[0].0, p[0].1, 1.0f32);
    let (x1, y1, z1) = (p[1].0 * w, p[1].1 * w, w);
    let (x2, y2, z2) = (p[2].0, p[2].1, 1.0f32);
    let (abx, bcx, aby, bcy, abz, bcz) =
        (l(x0, x1, t), l(x1, x2, t), l(y0, y1, t), l(y1, y2, t), l(z0, z1, t), l(z1, z2, t));
    let (mx, my, mz) = (l(abx, bcx, t), l(aby, bcy, t), l(abz, bcz, t));
    let mid = (mx / mz, my / mz);
    let a = [p[0], (abx / abz, aby / abz), mid];
    let b = [mid, (bcx / bcz, bcy / bcz), p[2]];
    let root = mz.sqrt();
    let wa = abz / root;
    let wb = bcz / root;
    if a.iter().chain(b.iter()).any(|q| !q.0.is_finite() || !q.1.is_finite()) {
        return None;
    }
    if wa.is_finite() && wb.is_finite() {
        Some((a, wa, b, wb))
    } else {
        None
    }
}

// ---------------------------------------------------------------- SkDQuad / SkDCubic roots (double)

fn handle_zero(b: f64, c: f64, s: &mut [f64]) -> usize {
    if approximately_zero(b) {
        s[0] = 0.0;
        return if c == 0.0 { 1 } else { 0 };
    }
    s[0] = -c / b;
    1
}

fn quad_roots_real(a: f64, b: f64, c: f64, s: &mut [f64]) -> usize {
    if a == 0.0 {
        return handle_zero(b, c, s);
    }
    let p = b / (2.0 * a);
    let q = c / a;
    if approximately_zero(a) && (p.abs() > FLT_EPSILON_INVERSE || q.abs() > FLT_EPSILON_INVERSE) {
        return handle_zero(b, c, s);
    }
    let p2 = p * p;
    if !almost_dequal_ulps(p2, q) && p2 < q {
        return 0;
    }
    let mut sqrt_d = 0.0;
    if p2 > q {
        sqrt_d = (p2 - q).sqrt();
    }
    s[0] = sqrt_d - p;
    s[1] = -sqrt_d - p;
    1 + if almost_dequal_ulps(s[0], s[1]) { 0 } else { 1 }
}

fn add_valid_ts(s: &[f64], real_roots: usize, t: &mut [f64]) -> usize {
    let mut found = 0;
    for &v0 in s.iter().take(real_roots) {
        let mut v = v0;
        if !(v > -FLT_EPSILON && v < 1.0 + FLT_EPSILON) {
            continue;
        }
        if v < FLT_EPSILON {
            v = 0.0;
        } else if v > 1.0 - FLT_EPSILON {
            v = 1.0;
        }
        if !t[..found].iter().any(|&x| approximately_equal(x, v)) {
            t[found] = v;
            found += 1;
        }
    }
    found
}

fn quad_roots_valid_t(a: f64, b: f64, c: f64, t: &mut [f64]) -> usize {
    let mut s = [0f64; 2];
    let n = quad_roots_real(a, b, c, &mut s);
    add_valid_ts(&s, n, t)
}

fn cube_root(x: f64) -> f64 {
    if x.abs() < FLT_EPSILON_CUBED {
        return 0.0;
    }
    // Kahan's cbrt start (bit hack on the high word) + 3 Halley iterations, as SkDCubeRoot
    let d = x.abs();
    let hi = (d.to_bits() >> 32) as u32;
    let mut a = f64::from_bits(((hi / 3).wrapping_add(715094163) as u64) << 32);
    for _ in 0..3 {
        let a3 = a * a * a;
        a = a * (a3 + d + d) / (a3 + a3 + d);
    }
    if x < 0.0 {
        -a
    } else {
        a
    }
}

fn cubic_roots_real(aa: f64, bb: f64, cc: f64, dd: f64, s: &mut [f64; 3]) -> usize {
    if approximately_zero(aa)
        && approximately_zero_when_compared_to(aa, bb)
        && approximately_zero_when_compared_to(aa, cc)
        && approximately_zero_when_compared_to(aa, dd)
    {
        return quad_roots_real(bb, cc, dd, s);
    }
    if approximately_zero_when_compared_to(dd, aa)
        && approximately_zero_when_compared_to(dd, bb)
        && approximately_zero_when_compared_to(dd, cc)
    {
        let mut num = quad_roots_real(aa, bb, cc, s);
        if s.iter().take(num).any(|&r| approximately_zero(r)) {
            return num;
        }
        s[num] = 0.0;
        num += 1;
        return num;
    }
    if approximately_zero(aa + bb + cc + dd) {
        let mut num = quad_roots_real(aa, aa + bb, -dd, s);
        if s.iter().take(num).any(|&r| almost_dequal_ulps(r, 1.0)) {
            return num;
        }
        s[num] = 1.0;
        num += 1;
        return num;
    }
    let (a, b, c);
    {
        let inv_a = 1.0 / aa;
        a = bb * inv_a;
        b = cc * inv_a;
        c = dd * inv_a;
    }
    let a2 = a * a;
    let q = (a2 - b * 3.0) / 9.0;
    let r = (2.0 * a2 * a - 9.0 * a * b + 27.0 * c) / 54.0;
    let r2 = r * r;
    let q3 = q * q * q;
    let r2_minus_q3 = r2 - q3;
    let adiv3 = a / 3.0;
    let mut n = 0;
    if r2_minus_q3 < 0.0 {
        // Math.Clamp(R / Math.Sqrt(Q3), -1, 1): NaN passes through
        let ratio = r / q3.sqrt();
        let clamped = ratio.clamp(-1.0, 1.0); // NaN stays NaN
        let theta = clamped.acos();
        let neg2_root_q = -2.0 * q.sqrt();
        let mut rr = neg2_root_q * (theta / 3.0).cos() - adiv3;
        s[n] = rr;
        n += 1;
        rr = neg2_root_q * ((theta + 2.0 * PI) / 3.0).cos() - adiv3;
        if !almost_dequal_ulps(s[0], rr) {
            s[n] = rr;
            n += 1;
        }
        rr = neg2_root_q * ((theta - 2.0 * PI) / 3.0).cos() - adiv3;
        if !almost_dequal_ulps(s[0], rr) && (n == 1 || !almost_dequal_ulps(s[1], rr)) {
            s[n] = rr;
            n += 1;
        }
    } else {
        let sqrt_r2_minus_q3 = r2_minus_q3.sqrt();
        let mut a2 = r.abs() + sqrt_r2_minus_q3;
        a2 = cube_root(a2);
        if r > 0.0 {
            a2 = -a2;
        }
        if a2 != 0.0 {
            a2 += q / a2;
        }
        let mut rr = a2 - adiv3;
        s[n] = rr;
        n += 1;
        if almost_dequal_ulps(r2, q3) {
            rr = -a2 / 2.0 - adiv3;
            if !almost_dequal_ulps(s[0], rr) {
                s[n] = rr;
                n += 1;
            }
        }
    }
    n
}

#[allow(clippy::collapsible_if)] // the C#'s shape: an else-if with its own duplicate test
fn cubic_roots_valid_t(a: f64, b: f64, c: f64, d: f64, t: &mut [f64; 3]) -> usize {
    let mut s = [0f64; 3];
    let real = cubic_roots_real(a, b, c, d, &mut s);
    let mut found = add_valid_ts(&s, real, t);
    for &v in s.iter().take(real) {
        if !(v < 1.0 + FLT_EPSILON) && d_between(1.0, v, 1.00005) {
            if !t[..found].iter().any(|&x| approximately_equal(x, 1.0)) {
                t[found] = 1.0;
                found += 1;
            }
        } else if !(v > -FLT_EPSILON) && d_between(-0.00005, v, 0.0) {
            if !t[..found].iter().any(|&x| approximately_equal(x, 0.0)) {
                t[found] = 0.0;
                found += 1;
            }
        }
    }
    found
}

// ---------------------------------------------------------------- ComplexBreak (SkDCubic + SkClassifyCubic)

fn dot_cross(p0: Pt, p1: Pt, p2: Pt) -> f64 {
    let x_comp = p0.0 as f64 * (p1.1 as f64 - p2.1 as f64);
    let y_comp = p0.1 as f64 * (p2.0 as f64 - p1.0 as f64);
    let w_comp = p1.0 as f64 * p2.1 as f64 - p1.1 as f64 * p2.0 as f64;
    x_comp + y_comp + w_comp
}

fn previous_inverse_pow2(n: f64) -> f64 {
    let mut bits = n.to_bits();
    bits = ((1023u64 * 2) << 52).wrapping_add((1u64 << 52) - 1).wrapping_sub(bits);
    bits &= 0x7ffu64 << 52;
    f64::from_bits(bits)
}

#[derive(PartialEq, Eq, Clone, Copy)]
enum CubicType {
    Serpentine,
    Loop,
    LocalCusp,
    CuspAtInfinity,
    Quadratic,
    LineOrPoint,
}

/// Math.CopySign (.NET): the magnitude of `x` with the sign bit of `y`.
fn copy_sign(x: f64, y: f64) -> f64 {
    x.copysign(y)
}

fn write_roots(t0: f64, s0: f64, t1: f64, s1: f64, t: &mut [f64; 2], s: &mut [f64; 2]) {
    t[0] = t0;
    s[0] = s0;
    t[1] = -copy_sign(t1, t1 * s1);
    s[1] = -s1.abs();
    if copy_sign(s[1], s[0]) * t[0] > -s[0].abs() * t[1] {
        t.swap(0, 1);
        s.swap(0, 1);
    }
}

fn classify_cubic(p: &[Pt; 4], t: &mut [f64; 2], s: &mut [f64; 2]) -> CubicType {
    let a1 = dot_cross(p[0], p[3], p[2]);
    let a2 = dot_cross(p[1], p[0], p[3]);
    let a3 = dot_cross(p[2], p[1], p[0]);
    let d3 = 3.0 * a3;
    let d2 = d3 - a2;
    let d1 = d2 - a2 + a1;
    let dmax_ = dmax(dmax(d1.abs(), d2.abs()), d3.abs());
    let norm = previous_inverse_pow2(dmax_);
    let (d1, d2, d3) = (d1 * norm, d2 * norm, d3 * norm);
    if d1 != 0.0 {
        let discr = 3.0 * d2 * d2 - 4.0 * d1 * d3;
        if discr > 0.0 {
            let q = 3.0 * d2 + copy_sign((3.0 * discr).sqrt(), d2);
            write_roots(q, 6.0 * d1, 2.0 * d3, q, t, s);
            return CubicType::Serpentine;
        }
        if discr < 0.0 {
            let q = d2 + copy_sign((-discr).sqrt(), d2);
            write_roots(q, 2.0 * d1, 2.0 * (d2 * d2 - d3 * d1), d1 * q, t, s);
            return CubicType::Loop;
        }
        write_roots(d2, 2.0 * d1, d2, 2.0 * d1, t, s);
        return CubicType::LocalCusp;
    }
    if d2 != 0.0 {
        write_roots(d3, 3.0 * d2, 1.0, 0.0, t, s);
        return CubicType::CuspAtInfinity;
    }
    write_roots(1.0, 0.0, 1.0, 0.0, t, s);
    if d3 != 0.0 {
        CubicType::Quadratic
    } else {
        CubicType::LineOrPoint
    }
}

fn derivative_at_t(a: f64, b: f64, c: f64, d: f64, t: f64) -> f64 {
    let one_t = 1.0 - t;
    3.0 * ((b - a) * one_t * one_t + 2.0 * (c - b) * t * one_t + (d - c) * t * t)
}

fn f1_dot_f2(s0: f64, s1: f64, s2: f64, s3: f64, coeff: &mut [f64; 4]) {
    let a = s1 - s0;
    let b = s2 - 2.0 * s1 + s0;
    let c = s3 + 3.0 * (s1 - s2) - s0;
    coeff[0] = c * c;
    coeff[1] = 3.0 * b * c;
    coeff[2] = 2.0 * b * b + c * a;
    coeff[3] = a * b;
}

fn complex_break(p: &[Pt; 4], t: &mut [f32; 3]) -> usize {
    let x = [p[0].0 as f64, p[1].0 as f64, p[2].0 as f64, p[3].0 as f64];
    let y = [p[0].1 as f64, p[1].1 as f64, p[2].1 as f64, p[3].1 as f64];
    let mono_x = precisely_between(x[0], x[1], x[3]) && precisely_between(x[0], x[2], x[3]);
    let mono_y = precisely_between(y[0], y[1], y[3]) && precisely_between(y[0], y[2], y[3]);
    if mono_x && mono_y {
        return 0;
    }
    let mut tt = [0f64; 2];
    let mut ss = [0f64; 2];
    let ty = classify_cubic(p, &mut tt, &mut ss);
    if ty == CubicType::Loop {
        let (td, te, sd, se) = (tt[0], tt[1], ss[0], ss[1]);
        if roughly_between(0.0, td, sd) && roughly_between(0.0, te, se) {
            t[0] = ((td * se + te * sd) / (2.0 * sd * se)) as f32;
            return if t[0] > 0.0 && t[0] < 1.0 { 1 } else { 0 };
        }
    }
    if matches!(ty, CubicType::Loop | CubicType::Serpentine | CubicType::LocalCusp | CubicType::CuspAtInfinity) {
        // findInflections
        let (ax, ay) = (x[1] - x[0], y[1] - y[0]);
        let (bx, by) = (x[2] - 2.0 * x[1] + x[0], y[2] - 2.0 * y[1] + y[0]);
        let (cx, cy) = (x[3] + 3.0 * (x[1] - x[2]) - x[0], y[3] + 3.0 * (y[1] - y[2]) - y[0]);
        let mut inflection_ts = [0f64; 2];
        let inf_t_count =
            quad_roots_valid_t(bx * cy - by * cx, ax * cy - ay * cx, ax * by - ay * bx, &mut inflection_ts);
        // findMaxCurvature
        let mut c_x = [0f64; 4];
        let mut c_y = [0f64; 4];
        f1_dot_f2(x[0], x[1], x[2], x[3], &mut c_x);
        f1_dot_f2(y[0], y[1], y[2], y[3], &mut c_y);
        for i in 0..4 {
            c_x[i] += c_y[i];
        }
        let mut max_curvature = [0f64; 3];
        let roots = cubic_roots_valid_t(c_x[0], c_x[1], c_x[2], c_x[3], &mut max_curvature);
        if inf_t_count == 2 {
            for &m in max_curvature.iter().take(roots) {
                if d_between(inflection_ts[0], m, inflection_ts[1]) {
                    t[0] = m as f32;
                    return if t[0] > 0.0 && t[0] < 1.0 { 1 } else { 0 };
                }
            }
        } else {
            let mut result_count = 0;
            let precision = (length(x[1] - x[0], y[1] - y[0])
                + length(x[2] - x[1], y[2] - y[1])
                + length(x[3] - x[2], y[3] - y[2]))
                / 256.0
                * 2.0;
            for &test_t in max_curvature.iter().take(roots) {
                if 0.0 >= test_t || test_t >= 1.0 {
                    continue;
                }
                let len = length(
                    derivative_at_t(x[0], x[1], x[2], x[3], test_t),
                    derivative_at_t(y[0], y[1], y[2], y[3], test_t),
                );
                if len < precision {
                    t[result_count] = test_t as f32;
                    result_count += 1;
                }
            }
            if result_count == 0 && inf_t_count == 1 {
                t[0] = inflection_ts[0] as f32;
                result_count = if t[0] > 0.0 && t[0] < 1.0 { 1 } else { 0 };
            }
            return result_count;
        }
    }
    0
}

fn interp_cubic(a: f64, b: f64, c: f64, d: f64, t: f64) -> f64 {
    fn i(x: f64, y: f64, t: f64) -> f64 {
        x + (y - x) * t
    }
    let (ab, bc, cd) = (i(a, b, t), i(b, c, t), i(c, d, t));
    i(i(ab, bc, t), i(bc, cd, t), t)
}

/// SkDCubic::SubDivide(points, t1, t2): the cubic between t1 and t2, in doubles.
fn sub_divide(p: &[Pt; 4], t1: f64, t2: f64) -> [f64; 8] {
    let x = [p[0].0 as f64, p[1].0 as f64, p[2].0 as f64, p[3].0 as f64];
    let y = [p[0].1 as f64, p[1].1 as f64, p[2].1 as f64, p[3].1 as f64];
    if t1 == 0.0 || t2 == 1.0 {
        if t1 == 0.0 && t2 == 1.0 {
            return [x[0], y[0], x[1], y[1], x[2], y[2], x[3], y[3]];
        }
        let t = if t1 == 0.0 { t2 } else { t1 };
        let cx = chop_at(&x, t);
        let cy = chop_at(&y, t);
        let o = if t1 == 0.0 { 0 } else { 3 };
        return [cx[o], cy[o], cx[o + 1], cy[o + 1], cx[o + 2], cy[o + 2], cx[o + 3], cy[o + 3]];
    }
    let mut r = [0f64; 8];
    let ax = interp_cubic(x[0], x[1], x[2], x[3], t1);
    let ay = interp_cubic(y[0], y[1], y[2], y[3], t1);
    r[0] = ax;
    r[1] = ay;
    let ex = interp_cubic(x[0], x[1], x[2], x[3], (t1 * 2.0 + t2) / 3.0);
    let ey = interp_cubic(y[0], y[1], y[2], y[3], (t1 * 2.0 + t2) / 3.0);
    let fx = interp_cubic(x[0], x[1], x[2], x[3], (t1 + t2 * 2.0) / 3.0);
    let fy = interp_cubic(y[0], y[1], y[2], y[3], (t1 + t2 * 2.0) / 3.0);
    let dx = interp_cubic(x[0], x[1], x[2], x[3], t2);
    let dy = interp_cubic(y[0], y[1], y[2], y[3], t2);
    r[6] = dx;
    r[7] = dy;
    let mx = ex * 27.0 - ax * 8.0 - dx;
    let my = ey * 27.0 - ay * 8.0 - dy;
    let nx = fx * 27.0 - ax - dx * 8.0;
    let ny = fy * 27.0 - ay - dy * 8.0;
    r[2] = (mx * 2.0 - nx) / 18.0;
    r[3] = (my * 2.0 - ny) / 18.0;
    r[4] = (nx * 2.0 - mx) / 18.0;
    r[5] = (ny * 2.0 - my) / 18.0;
    r
}

/// One coordinate of SkDCubic::chopAt: 7 values (the first cubic 0..3, the second 3..6).
fn chop_at(c: &[f64; 4], t: f64) -> [f64; 7] {
    if t == 0.5 {
        return [
            c[0],
            (c[0] + c[1]) / 2.0,
            (c[0] + 2.0 * c[1] + c[2]) / 4.0,
            (c[0] + 3.0 * (c[1] + c[2]) + c[3]) / 8.0,
            (c[1] + 2.0 * c[2] + c[3]) / 4.0,
            (c[2] + c[3]) / 2.0,
            c[3],
        ];
    }
    fn i(x: f64, y: f64, t: f64) -> f64 {
        x + (y - x) * t
    }
    let (ab, bc, cd) = (i(c[0], c[1], t), i(c[1], c[2], t), i(c[2], c[3], t));
    let (abc, bcd) = (i(ab, bc, t), i(bc, cd, t));
    let abcd = i(abc, bcd, t);
    [c[0], ab, abc, abcd, bcd, cd, c[3]]
}

fn to_float_points(d: &[f64; 8], pts: &mut [Pt; 4]) -> bool {
    let mut f = [0f32; 8];
    for i in 0..8 {
        f[i] = d[i] as f32;
        if (f[i] as f64).abs() < FLT_EPSILON_ORDERABLE_ERR {
            f[i] = 0.0;
        }
    }
    for i in 0..4 {
        pts[i] = (f[2 * i], f[2 * i + 1]);
    }
    f.iter().all(|v| v.is_finite())
}

// ---------------------------------------------------------------- segment bounds (SkDRect::setBounds)

fn rect(l: f64, t: f64, r: f64, b: f64) -> [f32; 4] {
    [l as f32, t as f32, r as f32, b as f32]
}

fn quad_extrema(a: f64, b: f64, c: f64, t: &mut [f64]) -> usize {
    let (mut numer, mut denom) = (a - b, a - b - b + c);
    if numer < 0.0 {
        numer = -numer;
        denom = -denom;
    }
    if denom == 0.0 || numer == 0.0 || numer >= denom {
        return 0;
    }
    let r = numer / denom;
    if r == 0.0 {
        return 0;
    }
    t[0] = r;
    1
}

fn quad_bounds(p0: Pt, p1: Pt, p2: Pt) -> [f32; 4] {
    let mut l = net_minf(p0.0, p2.0) as f64;
    let mut t = net_minf(p0.1, p2.1) as f64;
    let mut r = net_maxf(p0.0, p2.0) as f64;
    let mut b = net_maxf(p0.1, p2.1) as f64;
    let mut ts = [0f64; 2];
    let mut n = 0;
    if !d_between(p0.0 as f64, p1.0 as f64, p2.0 as f64) {
        n += quad_extrema(p0.0 as f64, p1.0 as f64, p2.0 as f64, &mut ts[n..]);
    }
    if !d_between(p0.1 as f64, p1.1 as f64, p2.1 as f64) {
        n += quad_extrema(p0.1 as f64, p1.1 as f64, p2.1 as f64, &mut ts[n..]);
    }
    for &tv in ts.iter().take(n) {
        let (x, y);
        if tv == 0.0 {
            x = p0.0 as f64;
            y = p0.1 as f64;
        } else if tv == 1.0 {
            x = p2.0 as f64;
            y = p2.1 as f64;
        } else {
            let u = 1.0 - tv;
            let (a, bb, c) = (u * u, 2.0 * u * tv, tv * tv);
            x = a * p0.0 as f64 + bb * p1.0 as f64 + c * p2.0 as f64;
            y = a * p0.1 as f64 + bb * p1.1 as f64 + c * p2.1 as f64;
        }
        l = dmin(l, x);
        t = dmin(t, y);
        r = dmax(r, x);
        b = dmax(b, y);
    }
    rect(l, t, r, b)
}

fn conic_extrema(p0: f64, p1: f64, p2: f64, w: f32, t: &mut [f64]) -> usize {
    let p20 = p2 - p0;
    let p10 = p1 - p0;
    let wp10 = w as f64 * p10;
    let mut roots = [0f64; 2];
    let n = quad_roots_valid_t(w as f64 * p20 - p20, p20 - 2.0 * wp10, wp10, &mut roots);
    if n == 1 {
        t[0] = roots[0];
        return 1;
    }
    0
}

fn conic_numerator(s0: f64, s1: f64, s2: f64, w: f32, t: f64) -> f64 {
    let s1w = s1 * w as f64;
    let c = s0;
    let a = s2 - 2.0 * s1w + c;
    let b = 2.0 * (s1w - c);
    (a * t + b) * t + c
}

fn conic_bounds(p0: Pt, p1: Pt, p2: Pt, w: f32) -> [f32; 4] {
    let mut l = net_minf(p0.0, p2.0) as f64;
    let mut t = net_minf(p0.1, p2.1) as f64;
    let mut r = net_maxf(p0.0, p2.0) as f64;
    let mut b = net_maxf(p0.1, p2.1) as f64;
    let mut ts = [0f64; 2];
    let mut n = 0;
    if !d_between(p0.0 as f64, p1.0 as f64, p2.0 as f64) {
        n += conic_extrema(p0.0 as f64, p1.0 as f64, p2.0 as f64, w, &mut ts[n..]);
    }
    if !d_between(p0.1 as f64, p1.1 as f64, p2.1 as f64) {
        n += conic_extrema(p0.1 as f64, p1.1 as f64, p2.1 as f64, w, &mut ts[n..]);
    }
    for &tv in ts.iter().take(n) {
        let (x, y);
        if tv == 0.0 {
            x = p0.0 as f64;
            y = p0.1 as f64;
        } else if tv == 1.0 {
            x = p2.0 as f64;
            y = p2.1 as f64;
        } else {
            // conic_eval_denominator: B in float arithmetic, then widened
            let bb = (2.0 * (w - 1.0)) as f64;
            let den = (-bb * tv + bb) * tv + 1.0;
            x = conic_numerator(p0.0 as f64, p1.0 as f64, p2.0 as f64, w, tv) / den;
            y = conic_numerator(p0.1 as f64, p1.1 as f64, p2.1 as f64, w, tv) / den;
        }
        l = dmin(l, x);
        t = dmin(t, y);
        r = dmax(r, x);
        b = dmax(b, y);
    }
    rect(l, t, r, b)
}

fn cubic_extrema(a: f64, b: f64, c: f64, d: f64, t: &mut [f64]) -> usize {
    let aa = d - a + 3.0 * (b - c);
    let bb = 2.0 * (a - b - b + c);
    let cc = b - a;
    quad_roots_valid_t(aa, bb, cc, t)
}

fn cubic_bounds(p0: Pt, p1: Pt, p2: Pt, p3: Pt) -> [f32; 4] {
    let mut l = net_minf(p0.0, p3.0) as f64;
    let mut t = net_minf(p0.1, p3.1) as f64;
    let mut r = net_maxf(p0.0, p3.0) as f64;
    let mut b = net_maxf(p0.1, p3.1) as f64;
    let mut ts = [0f64; 4];
    let mut n = 0;
    let (x0, x1, x2, x3) = (p0.0 as f64, p1.0 as f64, p2.0 as f64, p3.0 as f64);
    let (y0, y1, y2, y3) = (p0.1 as f64, p1.1 as f64, p2.1 as f64, p3.1 as f64);
    if !(precisely_between(x0, x1, x3) && precisely_between(x0, x2, x3)) {
        n += cubic_extrema(x0, x1, x2, x3, &mut ts[n..]);
    }
    if !(precisely_between(y0, y1, y3) && precisely_between(y0, y2, y3)) {
        n += cubic_extrema(y0, y1, y2, y3, &mut ts[n..]);
    }
    for &tv in ts.iter().take(n) {
        let (x, y);
        if tv == 0.0 {
            x = x0;
            y = y0;
        } else if tv == 1.0 {
            x = x3;
            y = y3;
        } else {
            let u = 1.0 - tv;
            let u2 = u * u;
            let a = u2 * u;
            let bb = 3.0 * u2 * tv;
            let t2 = tv * tv;
            let c = 3.0 * u * t2;
            let d = t2 * tv;
            x = a * x0 + bb * x1 + c * x2 + d * x3;
            y = a * y0 + bb * y1 + c * y2 + d * y3;
        }
        l = dmin(l, x);
        t = dmin(t, y);
        r = dmax(r, x);
        b = dmax(b, y);
    }
    rect(l, t, r, b)
}
