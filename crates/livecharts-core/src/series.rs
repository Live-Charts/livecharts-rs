//! Cartesian series: data points (DataFactory), bounds (CartesianSeries.GetBounds), the line series
//! (CoreLineSeries: spline, segments, vector paths, point geometries) and the column series (BarSeries +
//! VerticalBarSeries + BarMeasureHelper).

use crate::axis::{Axis, Scaler};
use crate::chart::{Bounds, ChartState};
use crate::drawing::{Closing, Geom, Kind, Paint, Segment, VectorManager, ZONE_DRAW_MARGIN};
use crate::motion::{Color, Pt};
use crate::netset::{FastMap, NetMap};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum SeriesKind {
    Line,
    Column,
}

/// An ObservableValue: identity follows the object, not its index.
pub struct Entity {
    pub value: Cell<Option<f64>>,
    pub point: RefCell<Option<Rc<Point>>>,
}

pub enum Item {
    Plain(Option<f64>),
    Entity(Rc<Entity>),
}

/// ChartPoint (+ its context: visual, segment, entity index).
pub struct Point {
    pub id: u32,
    pub entity_index: Cell<i32>,
    pub x: Cell<f64>,
    pub y: Cell<f64>,
    pub empty: bool,
    pub remove_on_completed: Cell<bool>,
    pub visual: RefCell<Option<Rc<Geom>>>,
    pub segment: RefCell<Option<Rc<Segment>>>,
    pub is_entity: bool,
}

impl Point {
    fn new(is_entity: bool) -> Rc<Point> {
        Rc::new(Point {
            id: crate::drawing::next_id(),
            entity_index: Cell::new(0),
            x: Cell::new(0.0),
            y: Cell::new(0.0),
            empty: false,
            remove_on_completed: Cell::new(false),
            visual: RefCell::new(None),
            segment: RefCell::new(None),
            is_entity,
        })
    }
    fn empty() -> Rc<Point> {
        Rc::new(Point {
            id: 0,
            entity_index: Cell::new(0),
            x: Cell::new(0.0),
            y: Cell::new(0.0),
            empty: true,
            remove_on_completed: Cell::new(false),
            visual: RefCell::new(None),
            segment: RefCell::new(None),
            is_entity: false,
        })
    }
}

pub struct Series {
    pub kind: SeriesKind,
    pub spec_id: Option<String>,
    pub name: Option<String>,
    pub values: Vec<Item>,
    pub entity_model: bool,
    index_points: FastMap<usize, Rc<Point>>,
    pub series_id: i32,
    pub themed: bool,
    pub user_set: Vec<&'static str>,
    pub zindex: f64,
    // paints
    pub stroke: Option<Rc<Paint>>,
    pub fill: Option<Rc<Paint>>,
    pub geometry_fill: Option<Rc<Paint>>,
    pub geometry_stroke: Option<Rc<Paint>>,
    // line
    pub geometry_size: f32,
    pub line_smoothness: f32,
    pub star: bool,
    // column
    pub rx: f64,
    pub ry: f64,
    pub padding: f64,
    pub max_bar_width: f64,
    /// Paints replaced since the last measure (ChartElement._deletingTasks), removed after the next Invalidate.
    pub deleting: Vec<Rc<Paint>>,
    // state
    ever_fetched: NetMap<u32, Rc<Point>>,
    fill_paths: Vec<Rc<Geom>>,
    stroke_paths: Vec<Rc<Geom>>,
}

pub const PALETTE: [Color; 9] = [
    Color::rgb(33, 150, 243),
    Color::rgb(244, 67, 54),
    Color::rgb(139, 195, 74),
    Color::rgb(0, 188, 212),
    Color::rgb(63, 81, 181),
    Color::rgb(255, 193, 7),
    Color::rgb(0, 150, 136),
    Color::rgb(233, 30, 99),
    Color::rgb(96, 125, 139),
];

/// The visible bounds and the bounds of a series (DimensionalBounds, the parts the cartesian chart reads).
pub struct SeriesBounds {
    pub secondary: Bounds,
    pub primary: Bounds,
    pub visible_secondary: Bounds,
    pub visible_primary: Bounds,
    pub is_empty: bool,
}

struct BezierData {
    target: Rc<Point>,
    x0: f64,
    y0: f64,
    x1: f64,
    y1: f64,
    x2: f64,
    y2: f64,
}

impl Series {
    pub fn new(kind: SeriesKind) -> Series {
        Series {
            kind,
            spec_id: None,
            name: None,
            values: Vec::new(),
            entity_model: false,
            index_points: FastMap::default(),
            series_id: -1,
            themed: false,
            user_set: Vec::new(),
            zindex: 0.0,
            stroke: None,
            fill: None,
            geometry_fill: None,
            geometry_stroke: None,
            geometry_size: 14.0,
            line_smoothness: 0.65,
            star: false,
            rx: 0.0,
            ry: 0.0,
            padding: 2.0,
            max_bar_width: 50.0,
            deleting: Vec::new(),
            ever_fetched: NetMap::new(),
            fill_paths: Vec::new(),
            stroke_paths: Vec::new(),
        }
    }

    fn can_set(&self, p: &str) -> bool {
        !self.user_set.contains(&p)
    }

    /// The light theme's rules for line and bar series.
    pub fn apply_theme(&mut self) {
        let palette = PALETTE[(self.series_id as usize) % PALETTE.len()];
        match self.kind {
            SeriesKind::Line => {
                if self.can_set("stroke") {
                    self.stroke = Some(crate::axis::stroke_paint(palette, 4.0));
                }
                let identity = match &self.stroke {
                    Some(p) => p.color.to_value(),
                    None => palette,
                };
                if self.can_set("fill") {
                    self.fill = Some(crate::axis::fill_paint(Color::rgba(identity.r, identity.g, identity.b, 50)));
                }
                if self.can_set("geometrySize") {
                    self.geometry_size = 12.0;
                }
                if self.can_set("geometryStroke") {
                    self.geometry_stroke = Some(crate::axis::stroke_paint(identity, 4.0));
                }
                if self.can_set("geometryFill") {
                    self.geometry_fill = Some(crate::axis::fill_paint(Color::rgb(250, 250, 250)));
                }
            }
            SeriesKind::Column => {
                if self.can_set("stroke") {
                    self.stroke = None;
                }
                if self.can_set("fill") {
                    self.fill = Some(crate::axis::fill_paint(palette));
                }
                if self.can_set("rx") {
                    self.rx = 3.0;
                }
                if self.can_set("ry") {
                    self.ry = 3.0;
                }
            }
        }
    }

    pub fn is_column(&self) -> bool {
        self.kind == SeriesKind::Column
    }

    /// DataFactory.Fetch: plain values keep a point per index, entities their own point.
    pub fn fetch(&mut self) -> Vec<Rc<Point>> {
        let mut out = Vec::with_capacity(self.values.len());
        for (index, item) in self.values.iter().enumerate() {
            match item {
                Item::Plain(None) => out.push(Point::empty()),
                Item::Plain(Some(v)) => {
                    let p = self.index_points.entry(index).or_insert_with(|| Point::new(false)).clone();
                    p.entity_index.set(index as i32);
                    p.x.set(index as f64);
                    p.y.set(*v);
                    out.push(p);
                }
                Item::Entity(e) => {
                    let p = e.point.borrow_mut().get_or_insert_with(|| Point::new(true)).clone();
                    p.entity_index.set(index as i32);
                    match e.value.get() {
                        Some(v) => {
                            p.x.set(index as f64);
                            p.y.set(v);
                            out.push(p);
                        }
                        None => out.push(Point::empty()),
                    }
                }
            }
        }
        out
    }

    /// DataFactory.DisposePoint: a plain value's point is forgotten (a new one is created at that index).
    fn dispose_point(&mut self, p: &Point) {
        if p.is_entity {
            return;
        }
        let idx = p.entity_index.get() as usize;
        self.index_points.remove(&idx);
    }

    fn requested_geometry_size(&self) -> f64 {
        match self.kind {
            SeriesKind::Line => {
                (self.geometry_size as f64
                    + self.geometry_stroke.as_ref().map(|p| p.stroke_thickness.to_value() as f64).unwrap_or(0.0))
                    * 0.5f32 as f64
            }
            SeriesKind::Column => 0.0,
        }
    }

    fn requested_secondary_offset(&self) -> f64 {
        match self.kind {
            SeriesKind::Line => 0.0,
            SeriesKind::Column => 0.5f32 as f64,
        }
    }

    fn data_padding(&self) -> (f32, f32) {
        match self.kind {
            SeriesKind::Line => (0.5, 1.0),
            SeriesKind::Column => (0.0, 1.0),
        }
    }

    /// CartesianSeries.GetBounds (DataFactory.GetCartesianBounds + the series' paddings and offsets).
    pub fn get_bounds(&mut self, st: &ChartState, x: &mut Axis, y: &mut Axis) -> SeriesBounds {
        let x_min = x.min_limit.unwrap_or(f64::MIN);
        let x_max = x.max_limit.unwrap_or(f64::MAX);
        let y_min = y.min_limit.unwrap_or(f64::MIN);
        let y_max = y.max_limit.unwrap_or(f64::MAX);
        let mut sec = Bounds::new();
        let mut pri = Bounds::new();
        let mut vsec = Bounds::new();
        let mut vpri = Bounds::new();
        let mut previous: Option<Rc<Point>> = None;
        for p in self.fetch() {
            if p.empty {
                continue;
            }
            let (primary, secondary) = (p.y.get(), p.x.get());
            pri.append_value(primary);
            sec.append_value(secondary);
            if primary >= y_min && primary <= y_max && secondary >= x_min && secondary <= x_max {
                vpri.append_value(primary);
                vsec.append_value(secondary);
            }
            if let Some(prev) = &previous {
                let dx = (prev.x.get() - secondary).abs();
                let dy = (prev.y.get() - primary).abs();
                if dx < sec.min_delta {
                    sec.min_delta = dx;
                }
                if dy < pri.min_delta {
                    pri.min_delta = dy;
                }
            }
            previous = Some(p);
        }
        let (tick_primary, _) = y.get_tick(st.control_size, Some(&vpri));
        let (tick_secondary, _) = x.get_tick(st.control_size, Some(&vsec));
        let dp = self.data_padding();
        let ts = tick_secondary * dp.0 as f64;
        let tp = tick_primary * dp.1 as f64;
        let rgs = self.requested_geometry_size();
        let rso = self.requested_secondary_offset();
        let rpo = 0.0;
        let is_empty = pri.is_empty; // SeriesBounds.IsEmpty: no point appended
        let mut s = Bounds::new();
        s.max = sec.max + rso * x.unit_width;
        s.min = sec.min - rso * x.unit_width;
        s.min_delta = sec.min_delta;
        s.padding_max = ts;
        s.padding_min = ts;
        s.requested_geometry_size = rgs;
        let mut pr = Bounds::new();
        pr.max = pri.max + rpo * y.unit_width;
        pr.min = pri.min - rpo * y.unit_width;
        pr.min_delta = pri.min_delta;
        pr.padding_max = tp;
        pr.padding_min = tp;
        pr.requested_geometry_size = rgs;
        let mut vs = Bounds::new();
        vs.max = vsec.max + rso * x.unit_width;
        vs.min = vsec.min - rso * x.unit_width;
        let mut vp = Bounds::new();
        vp.max = vpri.max + rpo * y.unit_width;
        vp.min = vpri.min - rpo * y.unit_width;
        SeriesBounds { secondary: s, primary: pr, visible_secondary: vs, visible_primary: vp, is_empty }
    }

    fn paints(&self) -> Vec<Rc<Paint>> {
        [&self.stroke, &self.fill, &self.geometry_fill, &self.geometry_stroke]
            .iter()
            .filter_map(|p| (*p).clone())
            .collect()
    }

    // ------------------------------------------------------------------------------------------ line

    /// AsSplineData + GetSpline over a segment's points (no stacking).
    fn spline(points: &[Rc<Point>], smoothness: f32) -> Vec<BezierData> {
        let pts: Vec<&Rc<Point>> = points.iter().filter(|p| !p.empty).collect();
        let mut out = Vec::new();
        if pts.is_empty() {
            return out;
        }
        let seed = |p: &Rc<Point>| BezierData {
            target: p.clone(),
            x0: p.x.get(),
            y0: p.y.get(),
            x1: p.x.get(),
            y1: p.y.get(),
            x2: p.x.get(),
            y2: p.y.get(),
        };
        if pts.len() == 1 {
            out.push(seed(pts[0]));
            return out;
        }
        // (previous, current, next, afterNext)
        let mut s = [0usize, 0, 0, 1];
        let mut first = true;
        let emit = |s: &[usize; 4], first: bool, out: &mut Vec<BezierData>| {
            if first {
                out.push(seed(pts[s[2]])); // target: Next (= the first point), seeded from Current
            } else {
                out.push(compute_segment(pts[s[0]], pts[s[1]], pts[s[2]], pts[s[3]], smoothness));
            }
        };
        let go_next = |s: &mut [usize; 4], k: usize| {
            s[0] = s[1];
            s[1] = s[2];
            s[2] = s[3];
            s[3] = k;
        };
        for k in 2..pts.len() {
            emit(&s, first, &mut out);
            first = false;
            go_next(&mut s, k);
        }
        emit(&s, false, &mut out);
        let next = s[2];
        go_next(&mut s, next);
        emit(&s, false, &mut out);
        out
    }

    pub fn invalidate_line(&mut self, st: &mut ChartState, x: &Axis, y: &Axis, is_first_draw: bool) {
        let animation = st.animation;
        let secondary_scale = x.next_scaler(st);
        let primary_scale = y.next_scaler(st);
        let _ = x.actual_scaler(st);
        let _ = y.actual_scaler(st);
        let actual_zindex = if self.zindex != 0.0 { self.zindex } else { self.series_id as f64 };
        let gs = self.geometry_size;
        let hgs = gs / 2.0;
        let pivot_px = primary_scale.to_pixels(0.0);

        // ChartPointCleanupContext.For(everFetched)
        let mut to_delete = self.ever_fetched.len() as i32;
        for p in self.ever_fetched.values() {
            p.remove_on_completed.set(true);
        }
        let clean = |p: &Point, n: &mut i32| {
            if p.remove_on_completed.get() {
                *n -= 1;
                p.remove_on_completed.set(false);
            }
        };

        // SplitByNullGaps: runs of non-null points
        let fetched = self.fetch();
        let mut segments: Vec<Vec<Rc<Point>>> = Vec::new();
        let mut cur: Vec<Rc<Point>> = Vec::new();
        for p in fetched {
            if p.empty {
                if !cur.is_empty() {
                    segments.push(std::mem::take(&mut cur));
                }
            } else {
                cur.push(p);
            }
        }
        if !cur.is_empty() || segments.is_empty() {
            segments.push(cur);
        }

        let mut segment_i = 0usize;
        for segment in segments.iter() {
            let mut has_paths = false;
            let mut is_segment_empty = true;
            let mut stroke_vector: Option<VectorManager> = None;
            let mut fill_vector: Option<VectorManager> = None;
            for data in Self::spline(segment, self.line_smoothness) {
                if !has_paths {
                    has_paths = true;
                    let (fv, sv) = self.attach_segment_paths(segment_i, st, actual_zindex, pivot_px, animation);
                    fill_vector = Some(fv);
                    stroke_vector = Some(sv);
                }
                is_segment_empty = false;
                let point = data.target.clone();
                let is_visual_new = point.visual.borrow().is_none();
                if is_visual_new {
                    // EnsureLineVisualForPoint
                    let g = Geom::new(if self.star { Kind::Star } else { Kind::Circle });
                    g.set_x(secondary_scale.to_pixels(point.x.get()));
                    g.set_y(pivot_px);
                    g.set_width(0.0);
                    g.set_height(0.0);
                    let s = Segment::new();
                    s.set(&s.xi, secondary_scale.to_pixels(data.x0));
                    s.set(&s.xm, secondary_scale.to_pixels(data.x1));
                    s.set(&s.xj, secondary_scale.to_pixels(data.x2));
                    s.set(&s.yi, pivot_px);
                    s.set(&s.ym, pivot_px);
                    s.set(&s.yj, pivot_px);
                    // OnPointCreated -> SetDefaultPointTransitions
                    g.animate_all(animation);
                    s.animate_all(animation);
                    *point.visual.borrow_mut() = Some(g);
                    *point.segment.borrow_mut() = Some(s);
                }
                let g = point.visual.borrow().clone().unwrap();
                let s = point.segment.borrow().clone().unwrap();
                g.set_opacity(1.0);
                self.ever_fetched.add(point.id, point.clone());
                if let Some(p) = &self.geometry_fill {
                    p.add_geometry(&g);
                }
                if let Some(p) = &self.geometry_stroke {
                    p.add_geometry(&g);
                }
                s.id.set(point.entity_index.get());
                if self.fill.is_some() {
                    fill_vector.as_mut().unwrap().add_consecutive_segment(&s, is_visual_new && !is_first_draw);
                }
                if self.stroke.is_some() {
                    stroke_vector.as_mut().unwrap().add_consecutive_segment(&s, is_visual_new && !is_first_draw);
                }
                s.set(&s.xi, secondary_scale.to_pixels(data.x0));
                s.set(&s.xm, secondary_scale.to_pixels(data.x1));
                s.set(&s.xj, secondary_scale.to_pixels(data.x2));
                s.set(&s.yi, primary_scale.to_pixels(data.y0));
                s.set(&s.ym, primary_scale.to_pixels(data.y1));
                s.set(&s.yj, primary_scale.to_pixels(data.y2));
                g.x.copy_from(&s.xj);
                g.y.copy_from(&s.yj);
                g.set_translate(Pt::new(-hgs, -hgs));
                g.set_width(gs);
                g.set_height(gs);
                g.remove_on_completed.set(false);
                clean(&point, &mut to_delete);
            }
            if let Some(p) = &self.geometry_fill {
                st.canvas.add_task(p, ZONE_DRAW_MARGIN);
                p.zindex.set(actual_zindex + 0.3);
            }
            if let Some(p) = &self.geometry_stroke {
                st.canvas.add_task(p, ZONE_DRAW_MARGIN);
                p.zindex.set(actual_zindex + 0.4);
            }
            if !is_segment_empty {
                segment_i += 1;
            }
            if let Some(v) = fill_vector.as_mut() {
                v.trim_tail();
            }
            if let Some(v) = stroke_vector.as_mut() {
                v.trim_tail();
            }
        }
        self.cleanup_orphan_segment_paths(segment_i);
        if to_delete != 0 {
            let doomed: Vec<Rc<Point>> =
                self.ever_fetched.values().filter(|p| p.remove_on_completed.get()).cloned().collect();
            for p in doomed {
                self.soft_delete_line_point(&p, &primary_scale, &secondary_scale);
                self.ever_fetched.remove(&p.id);
            }
        }
    }

    fn attach_segment_paths(
        &mut self,
        segment_i: usize,
        st: &mut ChartState,
        actual_zindex: f64,
        pivot_px: f32,
        animation: crate::motion::Anim,
    ) -> (VectorManager, VectorManager) {
        let mut fill_new = false;
        if segment_i >= self.fill_paths.len() {
            fill_new = true;
            let g = Geom::new(Kind::Vector);
            g.closing.set(Closing::CloseToPivot);
            self.fill_paths.push(g);
        }
        let fill_path = self.fill_paths[segment_i].clone();
        fill_path.valid.set(false);
        let mut stroke_new = false;
        if segment_i >= self.stroke_paths.len() {
            stroke_new = true;
            let g = Geom::new(Kind::Vector);
            g.closing.set(Closing::NotClosed);
            self.stroke_paths.push(g);
        }
        let stroke_path = self.stroke_paths[segment_i].clone();
        stroke_path.valid.set(false);
        let is_new = fill_new || stroke_new;
        if let Some(fill) = &self.fill {
            fill.add_geometry(&fill_path);
            st.canvas.add_task(fill, ZONE_DRAW_MARGIN);
            fill.zindex.set(actual_zindex + 0.1);
            fill_path.set_pivot(pivot_px);
            if is_new {
                fill_path.animate_all(animation);
            }
        }
        if let Some(stroke) = &self.stroke {
            stroke.add_geometry(&stroke_path);
            st.canvas.add_task(stroke, ZONE_DRAW_MARGIN);
            stroke.zindex.set(actual_zindex + 0.2);
            stroke_path.set_pivot(pivot_px);
            if is_new {
                stroke_path.animate_all(animation);
            }
        }
        stroke_path.set_opacity(1.0);
        fill_path.set_opacity(1.0);
        (VectorManager::new(fill_path), VectorManager::new(stroke_path))
    }

    fn cleanup_orphan_segment_paths(&mut self, segment_i: usize) {
        let max_segment = self.fill_paths.len().max(self.stroke_paths.len());
        let mut i = max_segment as i64 - 1;
        while i >= segment_i as i64 {
            let iu = i as usize;
            if iu < self.fill_paths.len() {
                let p = self.fill_paths.remove(iu);
                if let Some(f) = &self.fill {
                    f.remove_geometry(&p);
                }
                p.commands.borrow_mut().clear();
            }
            if iu < self.stroke_paths.len() {
                let p = self.stroke_paths.remove(iu);
                if let Some(s) = &self.stroke {
                    s.remove_geometry(&p);
                }
                p.commands.borrow_mut().clear();
            }
            i -= 1;
        }
    }

    fn soft_delete_line_point(&mut self, point: &Rc<Point>, primary: &Scaler, secondary: &Scaler) {
        let Some(g) = point.visual.borrow().clone() else { return };
        let x = secondary.to_pixels(point.x.get());
        let y = primary.to_pixels(point.y.get());
        let w = g.width();
        g.set_x(x + w * 0.5);
        let h = g.height();
        g.set_y(y + h * 0.5);
        g.set_height(0.0);
        g.set_width(0.0);
        g.set_opacity(0.0);
        g.remove_on_completed.set(true);
        if let Some(s) = point.segment.borrow().as_ref() {
            for path in self.stroke_paths.iter().chain(self.fill_paths.iter()) {
                let mut cmds = path.commands.borrow_mut();
                if let Some(i) = cmds.iter().position(|c| Rc::ptr_eq(c, s)) {
                    cmds.remove(i);
                }
            }
        }
        self.dispose_point(point);
    }

    // ------------------------------------------------------------------------------------------ columns

    pub fn invalidate_column(
        &mut self,
        st: &mut ChartState,
        x: &Axis,
        y: &Axis,
        is_first_draw: bool,
        pos: usize,
        count: usize,
    ) {
        let animation = st.animation;
        let secondary_scale = x.next_scaler(st);
        let primary_scale = y.next_scaler(st);
        let previous_primary = y.actual_scaler(st);
        let previous_secondary = x.actual_scaler(st);
        let min_p = st.draw_margin_location.1;
        let max_p = st.draw_margin_location.1 + st.draw_margin_size.1;
        let helper = BarHelper::new(&secondary_scale, x, primary_scale.to_pixels(0.0), min_p, max_p, self, pos, count);
        let p_helper =
            BarHelper::new(&previous_secondary, x, previous_primary.to_pixels(0.0), min_p, max_p, self, pos, count);

        let mut to_delete = self.ever_fetched.len() as i32;
        for p in self.ever_fetched.values() {
            p.remove_on_completed.set(true);
        }

        // InitializePaints
        let actual_zindex = if self.zindex == 0.0 { self.series_id as f64 } else { self.zindex };
        if let Some(f) = &self.fill {
            f.zindex.set(actual_zindex + 0.1);
            st.canvas.add_task(f, ZONE_DRAW_MARGIN);
        }
        if let Some(s) = &self.stroke {
            s.zindex.set(actual_zindex + 0.2);
            st.canvas.add_task(s, ZONE_DRAW_MARGIN);
        }
        let rx = self.rx as f32;
        let ry = self.ry as f32;
        for point in self.fetch() {
            if point.empty {
                continue; // CollapseEmptyVisual: a null value has no visual in this slice
            }
            // EnsureVisualForPoint
            let existing = point.visual.borrow().clone();
            let visual = match existing {
                Some(v) => v,
                None => {
                    let (h, sc) =
                        if is_first_draw { (&helper, &secondary_scale) } else { (&p_helper, &previous_secondary) };
                    let r = Geom::new(Kind::RoundRect);
                    r.set_x(sc.to_pixels(point.x.get()) - h.uwm + h.cp);
                    r.set_y(h.p);
                    r.set_width(h.uw);
                    r.set_height(0.0);
                    r.set_border_radius(Pt::new(rx, ry));
                    *point.visual.borrow_mut() = Some(r.clone());
                    r.animate_all(animation); // OnPointCreated
                    self.ever_fetched.add(point.id, point.clone());
                    r
                }
            };
            if let Some(f) = &self.fill {
                f.add_geometry(&visual);
            }
            if let Some(s) = &self.stroke {
                s.add_geometry(&visual);
            }
            // MeasureBarLayout
            let primary = primary_scale.to_pixels(point.y.get());
            let secondary = secondary_scale.to_pixels(point.x.get());
            let b = (primary - helper.p).abs();
            let cy = if point.y.get() > 0.0 { primary } else { primary - b };
            let xx = secondary - helper.uwm + helper.cp;
            visual.set_x(xx);
            visual.set_y(cy);
            visual.set_width(helper.uw);
            visual.set_height(b);
            visual.set_border_radius(Pt::new(rx, ry));
            visual.remove_on_completed.set(false);
            if point.remove_on_completed.get() {
                to_delete -= 1;
                point.remove_on_completed.set(false);
            }
        }
        if to_delete != 0 {
            let doomed: Vec<Rc<Point>> =
                self.ever_fetched.values().filter(|p| p.remove_on_completed.get()).cloned().collect();
            for p in doomed {
                self.soft_delete_column_point(&p, &primary_scale, &secondary_scale);
                self.ever_fetched.remove(&p.id);
            }
        }
    }

    fn soft_delete_column_point(&mut self, point: &Rc<Point>, primary: &Scaler, secondary: &Scaler) {
        let Some(v) = point.visual.borrow().clone() else { return };
        let p = primary.to_pixels(0.0);
        let s = secondary.to_pixels(point.x.get());
        let w = v.width();
        v.set_x(s - w * 0.5);
        v.set_y(p);
        v.set_height(0.0);
        v.remove_on_completed.set(true);
        self.dispose_point(point);
    }

    /// ChartElement.RemoveOldPaints.
    pub fn remove_old_paints(&mut self, st: &mut ChartState) {
        for p in std::mem::take(&mut self.deleting) {
            st.canvas.remove_task(&p);
            p.release_canvas();
        }
    }

    /// CartesianSeries.SoftDeleteOrDispose (+ CoreLineSeries'): the points go, the paints leave the canvas.
    pub fn soft_delete_or_dispose(&mut self, st: &mut ChartState, x: Option<&Axis>, y: Option<&Axis>) {
        let secondary = x.map(|a| a.next_scaler(st)).unwrap_or_else(Scaler::default_scaler);
        let primary = y.map(|a| a.next_scaler(st)).unwrap_or_else(Scaler::default_scaler);
        let points: Vec<Rc<Point>> = self.ever_fetched.values().cloned().collect();
        for p in points.iter() {
            match self.kind {
                SeriesKind::Line => self.soft_delete_line_point(p, &primary, &secondary),
                SeriesKind::Column => self.soft_delete_column_point(p, &primary, &secondary),
            }
        }
        for p in self.paints() {
            st.canvas.remove_task(&p);
            p.release_canvas();
        }
        for p in points {
            self.ever_fetched.remove(&p.id);
        }
    }
}

/// LineSplineMath.ComputeSegment (no stacking: the y offsets are 0).
fn compute_segment(
    previous: &Point,
    current: &Point,
    next_rc: &Rc<Point>,
    after_next: &Point,
    smoothness: f32,
) -> BezierData {
    let next: &Point = next_rc;
    let (px, py) = (previous.x.get(), previous.y.get());
    let (cx, cy) = (current.x.get(), current.y.get());
    let (nx, ny) = (next.x.get(), next.y.get());
    let (ax, ay) = (after_next.x.get(), after_next.y.get());
    let (pys, cys, nys, nnys) = (0.0f64, 0.0f64, 0.0f64, 0.0f64);
    let two = 2.0f32 as f64;
    let xc1 = (px + cx) / two;
    let yc1 = (py + pys + cy + cys) / two;
    let xc2 = (cx + nx) / two;
    let yc2 = (cy + cys + ny + nys) / two;
    let xc3 = (nx + ax) / two;
    let yc3 = (ny + nys + ay + nnys) / two;
    let len1 = ((cx - px) * (cx - px) + (cy + cys - py + pys) * (cy + cys - py + pys)).sqrt() as f32;
    let len2 = ((nx - cx) * (nx - cx) + (ny + nys - cy + cys) * (ny + nys - cy + cys)).sqrt() as f32;
    let len3 = ((ax - nx) * (ax - nx) + (ay + nnys - ny + nys) * (ay + nnys - ny + nys)).sqrt() as f32;
    let mut k1 = len1 / (len1 + len2);
    let mut k2 = len2 / (len2 + len3);
    if k1.is_nan() {
        k1 = 0.0;
    }
    if k2.is_nan() {
        k2 = 0.0;
    }
    let xm1 = xc1 + (xc2 - xc1) * k1 as f64;
    let ym1 = yc1 + (yc2 - yc1) * k1 as f64;
    let xm2 = xc2 + (xc3 - xc2) * k2 as f64;
    let ym2 = yc2 + (yc3 - yc2) * k2 as f64;
    let s = smoothness as f64;
    BezierData {
        target: next_rc.clone(),
        x0: xm1 + (xc2 - xm1) * s + cx - xm1,
        y0: ym1 + (yc2 - ym1) * s + cy + cys - ym1,
        x1: xm2 + (xc2 - xm2) * s + nx - xm2,
        y1: ym2 + (yc2 - ym2) * s + ny + nys - ym2,
        x2: nx,
        y2: ny + nys,
    }
}

/// BarMeasureHelper (not stacked, columns).
struct BarHelper {
    uw: f32,
    uwm: f32,
    cp: f32,
    p: f32,
}

impl BarHelper {
    #[allow(clippy::too_many_arguments)]
    fn new(
        scaler: &Scaler,
        axis: &Axis,
        p: f32,
        min_p: f32,
        max_p: f32,
        series: &Series,
        pos: usize,
        count: usize,
    ) -> BarHelper {
        let mut pp = p;
        if p < min_p {
            pp = min_p;
        }
        if p > max_p {
            pp = max_p;
        }
        let mut uw = scaler.measure_in_pixels(axis.unit_width);
        let mut gp = series.padding as f32;
        if uw - gp < 1.0 {
            gp -= uw - gp;
        }
        uw -= gp;
        let count = count.max(1);
        let padding = series.padding as f32;
        uw /= count as f32;
        let mw = series.max_bar_width as f32;
        if uw > mw {
            uw = mw;
        }
        let mut uwm = 0.5 * uw;
        let mut cp = (pos as f32 - count as f32 / 2.0) * uw + uwm;
        uw -= padding;
        cp += padding * 0.5;
        if uw < 1.0 {
            uw = 1.0;
            uwm = 0.5;
        }
        BarHelper { uw, uwm, cp, p: pp }
    }
}
