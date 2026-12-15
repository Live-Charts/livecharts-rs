//! Cartesian series: data points (DataFactory and the default models), bounds (CartesianSeries.GetBounds +
//! DataFactory.GetCartesianBounds with the stackers), the line series (CoreLineSeries: spline, segments, vector
//! paths, point geometries), the step line series (CoreStepLineSeries), the column series (BarSeries +
//! VerticalBarSeries + BarMeasureHelper) and the scatter series (CoreScatterSeries); the stacked variants
//! (CoreStackedAreaSeries, CoreStackedStepAreaSeries, CoreStackedColumnSeries) are these with a stacker.

use crate::axis::{Axis, Scaler};
use crate::chart::{Bounds, ChartState};
use crate::drawing::{Closing, Geom, Kind, Paint, Segment, VectorManager, ZONE_DRAW_MARGIN};
use crate::expr::{Expr, Val};
use crate::json::Json;
use crate::motion::{Anim, Color, Easing, Pt};
use crate::netset::{FastMap, NetMap};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum SeriesKind {
    Line,
    StepLine,
    Column,
    Scatter,
}

/// The data model of a series' values (oracle Data.ModelType): plain numbers, or chart entities.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum ModelKind {
    Number,
    ObservableValue,
    ObservablePoint,
    WeightedPoint,
    /// SpecModel: an object read through the series mapping.
    Object,
    /// DateTimePoint (a Model::Point at the date's ticks).
    DateTimePoint,
    /// TimeSpanPoint (a Model::Point at the span's ticks).
    TimeSpanPoint,
}

/// The state of an IChartEntity model.
pub enum Model {
    /// ObservableValue: Coordinate(index, value).
    Value(Option<f64>),
    /// ObservablePoint: Coordinate(x, y).
    Point(Option<f64>, Option<f64>),
    /// WeightedPoint: Coordinate(x, y, weight).
    Weighted(Option<f64>, Option<f64>, Option<f64>),
    /// SpecModel: its fields, mapped by the series mapping.
    Object(Vec<(String, Json)>),
}

/// An IChartEntity: identity follows the object, not its index.
pub struct Entity {
    pub model: RefCell<Model>,
    pub point: RefCell<Option<Rc<Point>>>,
}

pub enum Item {
    Plain(Option<f64>),
    Entity(Rc<Entity>),
    /// A null item in a collection of entities (a MappedChartEntity: an empty point).
    Null,
}

/// Mappings.Build: the x, y and weight expressions of a SpecModel series.
pub struct Mapping {
    pub x: Option<Expr>,
    pub y: Option<Expr>,
    pub weight: Option<Expr>,
}

impl Mapping {
    /// The default mapping of SpecModel values: {"x": "=index", "y": "=model.value"}.
    pub fn default_object() -> Mapping {
        Mapping {
            x: Some(Expr::Name("index".into(), None)),
            y: Some(Expr::Name("model".into(), Some("value".into()))),
            weight: None,
        }
    }

    /// The coordinate (x, y, weight) of a model at an index, None when empty.
    pub fn map(&self, fields: &[(String, Json)], index: i32) -> Result<Option<(f64, f64, f64)>, String> {
        let names = |h: &str, m: Option<&str>| -> Result<Val, String> {
            match (h, m) {
                ("index", None) => Ok(Val::Num(index as f64)),
                ("model", Some(f)) => crate::expr::json_member(fields, f),
                _ => Err(format!("the name '{h}' in a mapping is step 3 (expressions)")),
            }
        };
        let y = match &self.y {
            None => return Ok(None),
            Some(e) => e.eval(&names)?,
        };
        if y == Val::Null {
            return Ok(None);
        }
        let x = match &self.x {
            None => index as f64,
            Some(e) => match e.eval(&names)? {
                Val::Null => index as f64,
                v => v.num()?,
            },
        };
        let w = match &self.weight {
            None => 0.0,
            Some(e) => match e.eval(&names)? {
                Val::Null => 0.0,
                v => v.num()?,
            },
        };
        Ok(Some((x, y.num()?, w)))
    }
}

/// "pointAnimation" (oracle Ext.Animation.cs): the transition every point visual takes when it is measured.
pub struct PointAnimation {
    pub duration: i64,
    pub easing: Easing,
    pub delay: Option<Expr>,
}

/// ChartPoint (+ its context: visual, segment, entity index).
pub struct Point {
    pub id: u32,
    pub entity_index: Cell<i32>,
    pub x: Cell<f64>,
    pub y: Cell<f64>,
    pub w: Cell<f64>,
    pub empty: Cell<bool>,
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
            w: Cell::new(0.0),
            empty: Cell::new(false),
            remove_on_completed: Cell::new(false),
            visual: RefCell::new(None),
            segment: RefCell::new(None),
            is_entity,
        })
    }
    /// ChartPoint.Empty.
    fn empty() -> Rc<Point> {
        Rc::new(Point {
            id: 0,
            entity_index: Cell::new(0),
            x: Cell::new(0.0),
            y: Cell::new(0.0),
            w: Cell::new(0.0),
            empty: Cell::new(true),
            remove_on_completed: Cell::new(false),
            visual: RefCell::new(None),
            segment: RefCell::new(None),
            is_entity: false,
        })
    }
    fn set_coordinate(&self, c: Option<(f64, f64, f64)>) {
        match c {
            // Coordinate: a NaN primary or secondary value is empty
            Some((x, y, w)) => {
                self.x.set(x);
                self.y.set(y);
                self.w.set(w);
                self.empty.set(x.is_nan() || y.is_nan());
            }
            None => {
                self.x.set(0.0);
                self.y.set(0.0);
                self.w.set(0.0);
                self.empty.set(true);
            }
        }
    }
}

/// Kernel.StackedValue.
#[derive(Clone, Copy, Default, Debug)]
pub struct StackedValue {
    pub start: f64,
    pub end: f64,
    pub negative_start: f64,
    pub negative_end: f64,
    pub cumulative_start: f64,
    pub cumulative_end: f64,
}

/// A Dictionary<double, ...> key: double.Equals (0 and -0 are one key).
fn dkey(v: f64) -> u64 {
    if v == 0.0 {
        0
    } else {
        v.to_bits()
    }
}

/// Kernel.Stacker.
#[derive(Default)]
pub struct Stacker {
    positions: Vec<(usize, usize)>,
    stack: Vec<FastMap<u64, StackedValue>>,
    totals: FastMap<u64, (f64, f64)>,
    pub max_series_id: i32,
}

impl Stacker {
    fn new() -> Stacker {
        Stacker { max_series_id: -1, ..Default::default() }
    }

    fn get_series_stack_position(&mut self, series: usize, series_id: i32) -> usize {
        if series_id > self.max_series_id {
            self.max_series_id = series_id;
        }
        if let Some(&(_, i)) = self.positions.iter().find(|(s, _)| *s == series) {
            return i;
        }
        self.stack.push(FastMap::default());
        let i = self.stack.len() - 1;
        self.positions.push((series, i));
        i
    }

    /// Stacker.StackPoint: the point's stacked end (its total for the sign of its value).
    fn stack_point(&mut self, p: &Point, pos: usize) -> f64 {
        let index = dkey(p.x.get());
        let value = p.y.get();
        let (mut positive_start, mut negative_start, mut cumulative_start) = (0.0, 0.0, 0.0);
        if pos > 0 {
            let mut ssp = pos as i64;
            let mut found = false;
            // `ssp >= 0 && !found && ssp - 1 >= 0`
            while !found && ssp > 0 {
                if let Some(prev) = self.stack[(ssp - 1) as usize].get(&index) {
                    positive_start = prev.end;
                    negative_start = prev.negative_end;
                    cumulative_start = prev.cumulative_end;
                    found = true;
                } else {
                    ssp -= 1;
                }
            }
        }
        let si = &mut self.stack[pos];
        let current = si.entry(index).or_insert_with(|| {
            self.totals.entry(index).or_insert((0.0, 0.0));
            StackedValue {
                start: positive_start,
                end: positive_start,
                negative_start,
                negative_end: negative_start,
                cumulative_start,
                cumulative_end: cumulative_start,
            }
        });
        current.cumulative_end += value;
        let total = self.totals.get_mut(&index).unwrap();
        if value >= 0.0 {
            current.end += value;
            total.0 += value;
            total.0
        } else {
            current.negative_end += value;
            total.1 += value;
            total.1
        }
    }

    /// Stacker.GetStack (the totals are not read by this port).
    pub fn get_stack(&self, p: &Point, pos: usize) -> StackedValue {
        self.stack[pos].get(&dkey(p.x.get())).copied().unwrap_or_default()
    }
}

/// Kernel.SeriesContext (cartesian): bar positions over the visible series, the stackers and the scatter weights.
#[derive(Default)]
pub struct SeriesContext {
    column_positions: Vec<(usize, usize)>,
    columns_count: usize,
    stacked_column_positions: Vec<(i32, usize)>,
    stacked_columns_count: usize,
    stackers: Vec<((SeriesKind, i32), Stacker)>,
    weight_bounds: Vec<(i32, (f64, f64))>,
}

impl SeriesContext {
    /// new SeriesContext(VisibleSeries) + IndexBars.
    pub fn new(series: &[Series]) -> SeriesContext {
        let mut c = SeriesContext::default();
        for (i, s) in series.iter().enumerate() {
            if !s.is_visible || s.kind != SeriesKind::Column {
                continue;
            }
            if !s.stacked {
                c.column_positions.push((i, c.columns_count));
                c.columns_count += 1;
                continue;
            }
            if !c.stacked_column_positions.iter().any(|(g, _)| *g == s.stack_group) {
                c.stacked_column_positions.push((s.stack_group, c.stacked_columns_count));
                c.stacked_columns_count += 1;
            }
        }
        c
    }

    /// The (position, count) of a column series (GetColumnPostion / GetStackedColumnPostion and the counts).
    fn bar_position(&self, index: usize, s: &Series) -> (usize, usize) {
        if s.stacked {
            let pos = if s.is_visible {
                self.stacked_column_positions.iter().find(|(g, _)| *g == s.stack_group).map(|x| x.1).unwrap_or(0)
            } else {
                0
            };
            (pos, self.stacked_columns_count)
        } else {
            let pos = if s.is_visible {
                self.column_positions.iter().find(|(i, _)| *i == index).map(|x| x.1).unwrap_or(0)
            } else {
                0
            };
            (pos, self.columns_count)
        }
    }

    /// GetStackPosition: the series' stacker (keyed by its properties and stack group) and its position in it.
    pub fn stack_position(&mut self, index: usize, s: &Series) -> usize {
        let key = (s.kind, s.stack_group());
        let i = match self.stackers.iter().position(|(k, _)| *k == key) {
            Some(i) => i,
            None => {
                self.stackers.push((key, Stacker::new()));
                self.stackers.len() - 1
            }
        };
        self.stackers[i].1.get_series_stack_position(index, s.series_id)
    }

    fn stacker(&self, s: &Series) -> Option<&Stacker> {
        let key = (s.kind, s.stack_group());
        self.stackers.iter().find(|(k, _)| *k == key).map(|(_, st)| st)
    }

    fn stacker_mut(&mut self, s: &Series) -> &mut Stacker {
        let key = (s.kind, s.stack_group());
        &mut self.stackers.iter_mut().find(|(k, _)| *k == key).unwrap().1
    }

    /// (stacker, position) of a stacked series, after stack_position registered it.
    fn stack_of(&self, index: usize, s: &Series) -> Option<(&Stacker, usize)> {
        if !s.stacked {
            return None;
        }
        let st = self.stacker(s)?;
        let pos = st.positions.iter().find(|(i, _)| *i == index)?.1;
        Some((st, pos))
    }

    /// GetWeightBounds: (max, min), an empty Bounds when the key has none.
    fn weight_bounds(&self, key: i32) -> (f64, f64) {
        self.weight_bounds.iter().find(|(k, _)| *k == key).map(|(_, b)| *b).unwrap_or((f64::MIN, f64::MAX))
    }

    fn append_weight_bounds(&mut self, key: i32, max: f64, min: f64) {
        let i = match self.weight_bounds.iter().position(|(k, _)| *k == key) {
            Some(i) => i,
            None => {
                self.weight_bounds.push((key, (f64::MIN, f64::MAX)));
                self.weight_bounds.len() - 1
            }
        };
        let b = &mut self.weight_bounds[i].1;
        if max > b.0 {
            b.0 = max;
        }
        if min < b.1 {
            b.1 = min;
        }
    }
}

pub struct Series {
    pub kind: SeriesKind,
    /// The spec's series type ("line", "stackedArea"...).
    pub type_name: String,
    pub stacked: bool,
    pub spec_id: Option<String>,
    pub name: Option<String>,
    pub values: Vec<Item>,
    pub model: ModelKind,
    pub mapping: Option<Mapping>,
    index_points: FastMap<usize, Rc<Point>>,
    pub series_id: i32,
    pub themed: bool,
    pub user_set: Vec<&'static str>,
    pub zindex: f64,
    pub is_visible: bool,
    pub is_visible_at_legend: bool,
    pub miniature_shape_size: f64,
    pub miniature_stroke_thickness: f64,
    // paints
    pub stroke: Option<Rc<Paint>>,
    pub fill: Option<Rc<Paint>>,
    pub geometry_fill: Option<Rc<Paint>>,
    pub geometry_stroke: Option<Rc<Paint>>,
    // line, step line
    pub geometry_size: f32,
    pub line_smoothness: f32,
    pub star: bool,
    pub data_padding: (f32, f32),
    // column
    pub rx: f64,
    pub ry: f64,
    pub padding: f64,
    pub max_bar_width: f64,
    pub ignores_bar_position: bool,
    /// StackGroup of a stacked column series.
    pub stack_group: i32,
    // scatter
    pub scatter_geometry_size: f64,
    pub min_geometry_size: f64,
    pub scatter_stack_group: Option<i32>,
    pub point_animation: Option<PointAnimation>,
    /// Paints replaced since the last measure (ChartElement._deletingTasks), removed after the next Invalidate.
    pub deleting: Vec<Rc<Paint>>,
    // state
    ever_fetched: NetMap<u32, Rc<Point>>,
    fill_paths: Vec<Rc<Geom>>,
    stroke_paths: Vec<Rc<Geom>>,
}

/// LiveCharts.IgnoreSeriesName: the theme's name for a series without one.
pub const IGNORE_SERIES_NAME: &str = "{{Series Name not set}}";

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

/// ChartPointCleanupContext: every point fetched before is marked; what is not measured again goes.
struct Cleanup {
    to_delete: i32,
}

impl Cleanup {
    fn for_points(points: &NetMap<u32, Rc<Point>>) -> Cleanup {
        for p in points.values() {
            p.remove_on_completed.set(true);
        }
        Cleanup { to_delete: points.len() as i32 }
    }
    fn clean(&mut self, p: &Point) {
        if !p.remove_on_completed.get() {
            return;
        }
        self.to_delete -= 1;
        p.remove_on_completed.set(false);
    }
}

impl Series {
    /// A series of a spec type: line, stepLine, column, scatter, stackedArea, stackedStepArea, stackedColumn.
    pub fn of_type(type_name: &str) -> Option<Series> {
        let (kind, stacked) = match type_name {
            "line" => (SeriesKind::Line, false),
            "stepLine" => (SeriesKind::StepLine, false),
            "column" => (SeriesKind::Column, false),
            "scatter" => (SeriesKind::Scatter, false),
            "stackedArea" => (SeriesKind::Line, true),
            "stackedStepArea" => (SeriesKind::StepLine, true),
            "stackedColumn" => (SeriesKind::Column, true),
            _ => return None,
        };
        let mut s = Series {
            kind,
            type_name: type_name.to_string(),
            stacked,
            spec_id: None,
            name: None,
            values: Vec::new(),
            model: ModelKind::Number,
            mapping: None,
            index_points: FastMap::default(),
            series_id: -1,
            themed: false,
            user_set: Vec::new(),
            zindex: 0.0,
            is_visible: true,
            is_visible_at_legend: true,
            miniature_shape_size: 12.0,
            miniature_stroke_thickness: 2.0,
            stroke: None,
            fill: None,
            geometry_fill: None,
            geometry_stroke: None,
            geometry_size: 14.0,
            line_smoothness: 0.65,
            star: false,
            data_padding: match kind {
                SeriesKind::Line | SeriesKind::StepLine => (0.5, 1.0),
                SeriesKind::Column => (0.0, 1.0),
                SeriesKind::Scatter => (1.0, 1.0),
            },
            rx: 0.0,
            ry: 0.0,
            padding: 2.0,
            max_bar_width: 50.0,
            ignores_bar_position: false,
            stack_group: 0,
            scatter_geometry_size: 24.0,
            min_geometry_size: 6.0,
            scatter_stack_group: None,
            point_animation: None,
            deleting: Vec::new(),
            ever_fetched: NetMap::new(),
            fill_paths: Vec::new(),
            stroke_paths: Vec::new(),
        };
        if stacked && kind != SeriesKind::Column {
            // CoreStackedAreaSeries / CoreStackedStepAreaSeries constructors: user-level sets (the theme keeps them)
            s.geometry_fill = None;
            s.geometry_stroke = None;
            s.geometry_size = 0.0;
            s.user_set.extend(["geometryFill", "geometryStroke", "geometrySize"]);
        }
        Some(s)
    }

    /// GetStackGroup(): StackGroup for stacked columns, 0 for the rest.
    fn stack_group(&self) -> i32 {
        if self.kind == SeriesKind::Column {
            self.stack_group
        } else {
            0
        }
    }

    fn can_set(&self, p: &str) -> bool {
        !self.user_set.contains(&p)
    }

    /// The light theme's rules (ThemesExtensions): line / step line (+ stacked line / stacked step), bar (+ stacked
    /// bar), scatter.
    pub fn apply_theme(&mut self) {
        let palette = PALETTE[(self.series_id as usize) % PALETTE.len()];
        // HasRuleForAnySeries
        if self.can_set("name") {
            self.name = Some(IGNORE_SERIES_NAME.to_string());
        }
        match self.kind {
            SeriesKind::Line | SeriesKind::StepLine => {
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
                if self.stacked {
                    if self.can_set("geometrySize") {
                        self.geometry_size = 0.0;
                    }
                    if self.can_set("geometryStroke") {
                        self.geometry_stroke = None;
                    }
                    if self.can_set("geometryFill") {
                        self.geometry_fill = None;
                    }
                    if self.can_set("stroke") {
                        self.stroke = None;
                    }
                    if self.can_set("fill") {
                        self.fill = Some(crate::axis::fill_paint(palette));
                    }
                }
            }
            SeriesKind::Column => {
                if self.can_set("stroke") {
                    self.stroke = None;
                }
                if self.can_set("fill") {
                    self.fill = Some(crate::axis::fill_paint(palette));
                }
                let r = if self.stacked { 0.0 } else { 3.0 };
                if self.can_set("rx") {
                    self.rx = r;
                }
                if self.can_set("ry") {
                    self.ry = r;
                }
            }
            SeriesKind::Scatter => {
                if self.can_set("stroke") {
                    self.stroke = None;
                }
                if self.can_set("fill") {
                    self.fill = Some(crate::axis::fill_paint(Color::rgba(palette.r, palette.g, palette.b, 200)));
                }
            }
        }
    }

    /// GetMiniatureGeometry: the series' shape in a legend or a tooltip (the point's visual paints first).
    pub fn miniature(&self, point: Option<&Point>) -> Rc<Geom> {
        let v = point.and_then(|p| p.visual.borrow().clone());
        let size = self.miniature_shape_size as f32;
        let thickness = self.miniature_stroke_thickness as f32;
        let v_fill = v.as_ref().and_then(|v| v.fill.borrow().clone());
        let v_stroke = v.as_ref().and_then(|v| v.stroke.borrow().clone());
        let v_rotate = v.as_ref().map(|v| v.rotate()).unwrap_or(0.0);
        let (kind, fill, stroke) = match self.kind {
            SeriesKind::Line | SeriesKind::StepLine => {
                let no_geometry_paint = self.geometry_stroke.is_none() && self.geometry_fill.is_none();
                let uses_line = (self.geometry_size < 1.0 || no_geometry_paint) && self.stroke.is_some();
                if uses_line {
                    let g = Geom::new(Kind::Line);
                    g.relative.set(true);
                    g.set_stroke(self.stroke.clone());
                    g.set_stroke_thickness(thickness);
                    g.set_x(0.0);
                    g.set_y(0.0);
                    g.set_x1(size);
                    g.set_y1(0.0);
                    return g;
                }
                (
                    if self.star { Kind::Star } else { Kind::Circle },
                    v_fill.or_else(|| self.geometry_fill.clone()).or_else(|| self.fill.clone()),
                    v_stroke.or_else(|| self.geometry_stroke.clone()).or_else(|| self.stroke.clone()),
                )
            }
            SeriesKind::Column => {
                (Kind::RoundRect, v_fill.or_else(|| self.fill.clone()), v_stroke.or_else(|| self.stroke.clone()))
            }
            SeriesKind::Scatter => {
                (Kind::Circle, v_fill.or_else(|| self.fill.clone()), v_stroke.or_else(|| self.stroke.clone()))
            }
        };
        let g = Geom::new(kind);
        g.set_fill(fill);
        g.set_stroke(stroke);
        g.set_stroke_thickness(thickness);
        g.set_width(size);
        g.set_height(size);
        if self.kind != SeriesKind::Column {
            g.set_rotate(v_rotate);
        }
        g
    }

    pub fn is_column(&self) -> bool {
        self.kind == SeriesKind::Column
    }

    /// DataFactory.Fetch: plain values keep a point per index, entities their own point.
    pub fn fetch(&mut self) -> Vec<Rc<Point>> {
        let mut out = Vec::with_capacity(self.values.len());
        for (index, item) in self.values.iter().enumerate() {
            match item {
                Item::Plain(None) | Item::Null => out.push(Point::empty()),
                Item::Plain(Some(v)) => {
                    let p = self.index_points.entry(index).or_insert_with(|| Point::new(false)).clone();
                    p.entity_index.set(index as i32);
                    p.set_coordinate(Some((index as f64, *v, 0.0)));
                    out.push(p);
                }
                Item::Entity(e) => {
                    let p = e.point.borrow_mut().get_or_insert_with(|| Point::new(true)).clone();
                    p.entity_index.set(index as i32);
                    let c = match &*e.model.borrow() {
                        Model::Value(v) => v.map(|v| (index as f64, v, 0.0)),
                        Model::Point(x, y) => match (x, y) {
                            (Some(x), Some(y)) => Some((*x, *y, 0.0)),
                            _ => None,
                        },
                        Model::Weighted(x, y, w) => match (x, y) {
                            (Some(x), Some(y)) => Some((*x, *y, w.filter(|w| !w.is_nan()).unwrap_or(0.0))),
                            _ => None,
                        },
                        Model::Object(fields) => {
                            let m = self.mapping.as_ref().expect("an object series has a mapping");
                            m.map(fields, index as i32).unwrap_or(None)
                        }
                    };
                    p.set_coordinate(c);
                    out.push(p);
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
            _ => 0.0,
        }
    }

    fn requested_secondary_offset(&self) -> f64 {
        match self.kind {
            SeriesKind::Column => 0.5f32 as f64,
            _ => 0.0,
        }
    }

    /// CartesianSeries.GetBounds (DataFactory.GetCartesianBounds, stacked, + the series' paddings and offsets);
    /// a scatter series appends its weights to the context (CoreScatterSeries.GetBounds).
    pub fn get_bounds(
        &mut self,
        st: &ChartState,
        ctx: &mut SeriesContext,
        index: usize,
        x: &mut Axis,
        y: &mut Axis,
    ) -> SeriesBounds {
        let stack = if self.stacked { Some(ctx.stack_position(index, self)) } else { None };
        let x_min = x.min_limit.unwrap_or(f64::MIN);
        let x_max = x.max_limit.unwrap_or(f64::MAX);
        let y_min = y.min_limit.unwrap_or(f64::MIN);
        let y_max = y.max_limit.unwrap_or(f64::MAX);
        let mut sec = Bounds::new();
        let mut pri = Bounds::new();
        let mut ter = Bounds::new();
        let mut vsec = Bounds::new();
        let mut vpri = Bounds::new();
        let mut previous: Option<Rc<Point>> = None;
        for p in self.fetch() {
            if p.empty.get() {
                continue;
            }
            let (mut primary, secondary, tertiary) = (p.y.get(), p.x.get(), p.w.get());
            if let Some(pos) = stack {
                primary = ctx.stacker_mut(self).stack_point(&p, pos);
            }
            pri.append_value(primary);
            sec.append_value(secondary);
            ter.append_value(tertiary);
            if primary >= y_min && primary <= y_max && secondary >= x_min && secondary <= x_max {
                vpri.append_value(primary);
                vsec.append_value(secondary);
            }
            if let Some(prev) = &previous {
                let dx = (prev.x.get() - secondary).abs();
                let dy = (prev.y.get() - p.y.get()).abs();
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
        let dp = self.data_padding;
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
        if self.kind == SeriesKind::Scatter {
            ctx.append_weight_bounds(self.scatter_stack_group.unwrap_or(self.series_id), ter.max, ter.min);
        }
        SeriesBounds { secondary: s, primary: pr, visible_secondary: vs, visible_primary: vp, is_empty }
    }

    /// Series.OnPointMeasured with the spec's "pointAnimation" handler: the visual takes the point's transition.
    /// OnPointMeasured: the spec's pointAnimation (callers check that there is one).
    fn on_point_measured(&self, point: &Point) {
        let Some(pa) = &self.point_animation else { return };
        let Some(g) = point.visual.borrow().clone() else { return };
        let mut anim = Anim::new(pa.duration, pa.easing);
        if let Some(e) = &pa.delay {
            let count = self.values.len() as f64;
            let names = |h: &str, m: Option<&str>| -> Result<Val, String> {
                Ok(match (h, m) {
                    ("count", None) => Val::Num(count),
                    ("index", None) => Val::Num(point.entity_index.get() as f64),
                    ("value", None) => Val::Num(point.y.get()),
                    ("secondary", None) => Val::Num(point.x.get()),
                    ("tertiary", None) => Val::Num(point.w.get()),
                    _ => Val::Null,
                })
            };
            let delay = e.eval(&names).and_then(|v| v.num()).unwrap_or(f64::NAN) as f32;
            anim.easing = Some(pa.easing.delayed(delay));
        }
        g.set_transition_all(Some(anim));
    }

    fn paints(&self) -> Vec<Rc<Paint>> {
        [&self.stroke, &self.fill, &self.geometry_fill, &self.geometry_stroke]
            .iter()
            .filter_map(|p| (*p).clone())
            .collect()
    }

    /// The (stacker, position) of this series when it is stacked.
    fn actual_zindex_line(&self, stack: Option<(&Stacker, usize)>) -> f64 {
        if self.zindex != 0.0 {
            self.zindex
        } else if let Some((st, pos)) = stack {
            (st.max_series_id - pos as i32) as f64
        } else {
            self.series_id as f64
        }
    }

    // ------------------------------------------------------------------------------------------ line

    /// SplitByNullGaps: runs of non-empty points (one empty run when there is none).
    fn split_by_null_gaps(fetched: Vec<Rc<Point>>) -> Vec<Vec<Rc<Point>>> {
        let mut segments: Vec<Vec<Rc<Point>>> = Vec::new();
        let mut cur: Vec<Rc<Point>> = Vec::new();
        for p in fetched {
            if p.empty.get() {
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
        segments
    }

    /// AsSplineData + GetSpline over a segment's points; `cs` is a point's stacked CumulativeStart (0 unstacked).
    fn spline(points: &[Rc<Point>], smoothness: f32, cs: &dyn Fn(&Point) -> f64) -> Vec<BezierData> {
        let pts: Vec<&Rc<Point>> = points.iter().filter(|p| !p.empty.get()).collect();
        let mut out = Vec::new();
        if pts.is_empty() {
            return out;
        }
        // LineSplineMath.SeedFirstSegment(data, Current, sc), target Next
        let seed = |target: &Rc<Point>, current: &Rc<Point>| {
            let sc = cs(current);
            let (x, y) = (current.x.get(), current.y.get() + sc);
            BezierData { target: target.clone(), x0: x, y0: y, x1: x, y1: y, x2: x, y2: y }
        };
        if pts.len() == 1 {
            out.push(seed(pts[0], pts[0]));
            return out;
        }
        // (previous, current, next, afterNext)
        let mut s = [0usize, 0, 0, 1];
        let mut first = true;
        let emit = |s: &[usize; 4], first: bool, out: &mut Vec<BezierData>| {
            if first {
                out.push(seed(pts[s[2]], pts[s[1]]));
            } else {
                let (p, c, n, a) = (pts[s[0]], pts[s[1]], pts[s[2]], pts[s[3]]);
                out.push(compute_segment(p, cs(p), c, cs(c), n, cs(n), a, cs(a), smoothness));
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

    pub fn invalidate_line(
        &mut self,
        st: &mut ChartState,
        ctx: &SeriesContext,
        index: usize,
        x: &Axis,
        y: &Axis,
        is_first_draw: bool,
    ) {
        let animation = st.animation;
        let secondary_scale = x.next_scaler(st);
        let primary_scale = y.next_scaler(st);
        let _ = x.actual_scaler(st);
        let _ = y.actual_scaler(st);
        let stack = ctx.stack_of(index, self);
        let actual_zindex = self.actual_zindex_line(stack);
        let gs = self.geometry_size;
        let hgs = gs / 2.0;
        let pivot_px = primary_scale.to_pixels(0.0);
        let cs = |p: &Point| stack.map(|(st, pos)| st.get_stack(p, pos).cumulative_start).unwrap_or(0.0);

        let mut cleanup = Cleanup::for_points(&self.ever_fetched);
        let segments = Self::split_by_null_gaps(self.fetch());

        let mut segment_i = 0usize;
        for segment in segments.iter() {
            let mut has_paths = false;
            let mut is_segment_empty = true;
            let mut stroke_vector: Option<VectorManager> = None;
            let mut fill_vector: Option<VectorManager> = None;
            for data in Self::spline(segment, self.line_smoothness, &cs) {
                if !has_paths {
                    has_paths = true;
                    let (fv, sv) =
                        self.attach_segment_paths(segment_i, st, actual_zindex, pivot_px, animation, Kind::Vector);
                    fill_vector = Some(fv);
                    stroke_vector = Some(sv);
                }
                is_segment_empty = false;
                let point = data.target.clone();
                let is_visual_new = point.visual.borrow().is_none();
                if !self.is_visible {
                    // CollapseInvisibleLinePoint
                    if let Some(g) = point.visual.borrow_mut().take() {
                        let s = point.segment.borrow_mut().take().unwrap();
                        g.set_x(secondary_scale.to_pixels(point.x.get()));
                        g.set_y(pivot_px);
                        g.set_opacity(0.0);
                        g.remove_on_completed.set(true);
                        s.set(&s.xi, secondary_scale.to_pixels(data.x0));
                        s.set(&s.xm, secondary_scale.to_pixels(data.x1));
                        s.set(&s.xj, secondary_scale.to_pixels(data.x2));
                        s.set(&s.yi, pivot_px);
                        s.set(&s.ym, pivot_px);
                        s.set(&s.yj, pivot_px);
                    }
                    cleanup.clean(&point);
                    continue;
                }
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
                cleanup.clean(&point);
                if self.point_animation.is_some() {
                    self.on_point_measured(&point);
                }
            }
            self.add_geometry_tasks(st, actual_zindex);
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
        self.collect_points(cleanup, &primary_scale, &secondary_scale);
    }

    /// The geometry paints join the canvas after every segment.
    fn add_geometry_tasks(&self, st: &mut ChartState, actual_zindex: f64) {
        if let Some(p) = &self.geometry_fill {
            st.canvas.add_task(p, ZONE_DRAW_MARGIN);
            p.zindex.set(actual_zindex + 0.3);
        }
        if let Some(p) = &self.geometry_stroke {
            st.canvas.add_task(p, ZONE_DRAW_MARGIN);
            p.zindex.set(actual_zindex + 0.4);
        }
    }

    /// ChartPointCleanupContext.CollectPoints: the points not measured again are soft deleted.
    fn collect_points(&mut self, cleanup: Cleanup, primary: &Scaler, secondary: &Scaler) {
        if cleanup.to_delete == 0 {
            return;
        }
        let doomed: Vec<Rc<Point>> =
            self.ever_fetched.values().filter(|p| p.remove_on_completed.get()).cloned().collect();
        for p in doomed {
            self.soft_delete_point(&p, primary, secondary);
            self.ever_fetched.remove(&p.id);
        }
    }

    fn soft_delete_point(&mut self, p: &Rc<Point>, primary: &Scaler, secondary: &Scaler) {
        match self.kind {
            SeriesKind::Line | SeriesKind::StepLine => self.soft_delete_line_point(p, primary, secondary),
            SeriesKind::Column => self.soft_delete_column_point(p, primary, secondary),
            SeriesKind::Scatter => self.soft_delete_scatter_point(p, primary, secondary),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn attach_segment_paths(
        &mut self,
        segment_i: usize,
        st: &mut ChartState,
        actual_zindex: f64,
        pivot_px: f32,
        animation: Anim,
        kind: Kind,
    ) -> (VectorManager, VectorManager) {
        let mut fill_new = false;
        if segment_i >= self.fill_paths.len() {
            fill_new = true;
            let g = Geom::new(kind);
            g.closing.set(Closing::CloseToPivot);
            self.fill_paths.push(g);
        }
        let fill_path = self.fill_paths[segment_i].clone();
        fill_path.valid.set(false);
        let mut stroke_new = false;
        if segment_i >= self.stroke_paths.len() {
            stroke_new = true;
            let g = Geom::new(kind);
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
        let opacity = if self.is_visible { 1.0 } else { 0.0 };
        stroke_path.set_opacity(opacity);
        fill_path.set_opacity(opacity);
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

    /// CoreLineSeries / CoreStepLineSeries.SoftDeleteOrDisposePoint.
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

    // ------------------------------------------------------------------------------------------ step line

    pub fn invalidate_step_line(
        &mut self,
        st: &mut ChartState,
        ctx: &SeriesContext,
        index: usize,
        x: &Axis,
        y: &Axis,
        is_first_draw: bool,
    ) {
        let animation = st.animation;
        let secondary_scale = x.next_scaler(st);
        let primary_scale = y.next_scaler(st);
        let _ = x.actual_scaler(st);
        let _ = y.actual_scaler(st);
        let stack = ctx.stack_of(index, self);
        let actual_zindex = self.actual_zindex_line(stack);
        let gs = self.geometry_size;
        let hgs = gs / 2.0;
        let pivot_px = primary_scale.to_pixels(0.0);
        let cs = |p: &Point| stack.map(|(st, pos)| st.get_stack(p, pos).cumulative_start).unwrap_or(0.0);

        let mut cleanup = Cleanup::for_points(&self.ever_fetched);
        let segments = Self::split_by_null_gaps(self.fetch());

        let mut segment_i = 0usize;
        for segment in segments.iter() {
            let mut has_paths = false;
            let mut is_segment_empty = true;
            let mut stroke_vector: Option<VectorManager> = None;
            let mut fill_vector: Option<VectorManager> = None;
            let (mut previous_primary, mut previous_secondary) = (0f64, 0f64);
            for point in segment.iter() {
                if !has_paths {
                    has_paths = true;
                    let (fv, sv) =
                        self.attach_segment_paths(segment_i, st, actual_zindex, pivot_px, animation, Kind::StepVector);
                    fill_vector = Some(fv);
                    stroke_vector = Some(sv);
                }
                is_segment_empty = false;
                let (px, py) = (point.x.get(), point.y.get());
                let s = cs(point);
                let is_visual_new = point.visual.borrow().is_none();
                let dp = py + s - previous_primary;
                let ds = px - previous_secondary;
                if !self.is_visible {
                    // CollapseInvisibleStepLinePoint
                    if let Some(g) = point.visual.borrow_mut().take() {
                        let sg = point.segment.borrow_mut().take().unwrap();
                        g.set_x(secondary_scale.to_pixels(px));
                        g.set_y(pivot_px);
                        g.set_opacity(0.0);
                        g.remove_on_completed.set(true);
                        sg.set(&sg.xi, secondary_scale.to_pixels(px - ds));
                        sg.set(&sg.xj, secondary_scale.to_pixels(px));
                        sg.set(&sg.yi, pivot_px);
                        sg.set(&sg.yj, pivot_px);
                    }
                    cleanup.clean(point);
                    continue;
                }
                if is_visual_new {
                    // EnsureStepLineVisualForPoint
                    let g = Geom::new(if self.star { Kind::Star } else { Kind::Circle });
                    g.set_x(secondary_scale.to_pixels(px));
                    g.set_y(pivot_px);
                    g.set_width(0.0);
                    g.set_height(0.0);
                    let sg = Segment::new();
                    sg.set(&sg.xi, secondary_scale.to_pixels(px - ds));
                    sg.set(&sg.xj, secondary_scale.to_pixels(px));
                    sg.set(&sg.yi, pivot_px);
                    sg.set(&sg.yj, pivot_px);
                    g.animate_all(animation);
                    sg.animate_all(animation);
                    *point.visual.borrow_mut() = Some(g);
                    *point.segment.borrow_mut() = Some(sg);
                }
                let g = point.visual.borrow().clone().unwrap();
                let sg = point.segment.borrow().clone().unwrap();
                g.set_opacity(1.0);
                self.ever_fetched.add(point.id, point.clone());
                if let Some(p) = &self.geometry_fill {
                    p.add_geometry(&g);
                }
                if let Some(p) = &self.geometry_stroke {
                    p.add_geometry(&g);
                }
                sg.id.set(point.entity_index.get());
                if self.fill.is_some() {
                    fill_vector.as_mut().unwrap().add_consecutive_segment(&sg, is_visual_new && !is_first_draw);
                }
                if self.stroke.is_some() {
                    stroke_vector.as_mut().unwrap().add_consecutive_segment(&sg, is_visual_new && !is_first_draw);
                }
                sg.set(&sg.xi, secondary_scale.to_pixels(px - ds));
                sg.set(&sg.xj, secondary_scale.to_pixels(px));
                sg.set(&sg.yi, primary_scale.to_pixels(py + s - dp));
                sg.set(&sg.yj, primary_scale.to_pixels(py + s));
                g.x.copy_from(&sg.xj);
                g.y.copy_from(&sg.yj);
                g.set_translate(Pt::new(-hgs, -hgs));
                g.set_width(gs);
                g.set_height(gs);
                g.remove_on_completed.set(false);
                cleanup.clean(point);
                if self.point_animation.is_some() {
                    self.on_point_measured(point);
                }
                previous_primary = py + s;
                previous_secondary = px;
            }
            self.add_geometry_tasks(st, actual_zindex);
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
        self.collect_points(cleanup, &primary_scale, &secondary_scale);
    }

    // ------------------------------------------------------------------------------------------ columns

    #[allow(clippy::too_many_arguments)]
    pub fn invalidate_column(
        &mut self,
        st: &mut ChartState,
        ctx: &SeriesContext,
        index: usize,
        x: &Axis,
        y: &Axis,
        is_first_draw: bool,
    ) {
        let animation = st.animation;
        let secondary_scale = x.next_scaler(st);
        let primary_scale = y.next_scaler(st);
        let previous_primary = y.actual_scaler(st);
        let previous_secondary = x.actual_scaler(st);
        let min_p = st.draw_margin_location.1;
        let max_p = st.draw_margin_location.1 + st.draw_margin_size.1;
        let (pos, count) = ctx.bar_position(index, self);
        let helper = BarHelper::new(&secondary_scale, x, primary_scale.to_pixels(0.0), min_p, max_p, self, pos, count);
        let p_helper =
            BarHelper::new(&previous_secondary, x, previous_primary.to_pixels(0.0), min_p, max_p, self, pos, count);
        let stack = ctx.stack_of(index, self);

        let mut cleanup = Cleanup::for_points(&self.ever_fetched);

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
            if point.empty.get() || !self.is_visible {
                // CollapseEmptyVisual
                let secondary = secondary_scale.to_pixels(point.x.get());
                if let Some(v) = point.visual.borrow_mut().take() {
                    v.set_x(secondary - helper.uwm + helper.cp);
                    v.set_y(helper.p);
                    v.set_width(helper.uw);
                    v.set_height(0.0);
                    v.remove_on_completed.set(true);
                }
                cleanup.clean(&point);
                continue;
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
            let mut b = (primary - helper.p).abs();
            let mut cy = if point.y.get() > 0.0 { primary } else { primary - b };
            let xx = secondary - helper.uwm + helper.cp;
            if let Some((stacker, pos)) = stack {
                let sy = stacker.get_stack(&point, pos);
                let (pi, pj) = if point.y.get() >= 0.0 {
                    (primary_scale.to_pixels(sy.start), primary_scale.to_pixels(sy.end))
                } else {
                    (primary_scale.to_pixels(sy.negative_start), primary_scale.to_pixels(sy.negative_end))
                };
                cy = pj;
                b = pi - pj;
            }
            visual.set_x(xx);
            visual.set_y(cy);
            visual.set_width(helper.uw);
            visual.set_height(b);
            visual.set_border_radius(Pt::new(rx, ry));
            visual.remove_on_completed.set(false);
            cleanup.clean(&point);
            if self.point_animation.is_some() {
                self.on_point_measured(&point);
            }
        }
        self.collect_points(cleanup, &primary_scale, &secondary_scale);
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

    // ------------------------------------------------------------------------------------------ scatter

    pub fn invalidate_scatter(&mut self, st: &mut ChartState, ctx: &SeriesContext, x: &Axis, y: &Axis) {
        let animation = st.animation;
        let x_scale = x.next_scaler(st);
        let y_scale = y.next_scaler(st);
        let (wmax, wmin) = ctx.weight_bounds(self.scatter_stack_group.unwrap_or(self.series_id));
        let is_weighted = wmax - wmin > 0.0;
        let wm = -(self.scatter_geometry_size - self.min_geometry_size) / (wmax - wmin);
        let base_gs = self.scatter_geometry_size as f32;

        let mut cleanup = Cleanup::for_points(&self.ever_fetched);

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
        for point in self.fetch() {
            if point.empty.get() || !self.is_visible {
                // CollapseEmptyVisual
                let px = x_scale.to_pixels(point.x.get());
                let py = y_scale.to_pixels(point.y.get());
                let hgs = base_gs * 0.5;
                if let Some(v) = point.visual.borrow_mut().take() {
                    v.set_x(px - hgs);
                    v.set_y(py - hgs);
                    v.set_width(0.0);
                    v.set_height(0.0);
                    v.remove_on_completed.set(true);
                }
                cleanup.clean(&point);
                continue;
            }
            // EnsureVisualForPoint
            let existing = point.visual.borrow().clone();
            let visual = match existing {
                Some(v) => v,
                None => {
                    let r = Geom::new(Kind::Circle);
                    r.set_x(x_scale.to_pixels(point.x.get()));
                    r.set_y(y_scale.to_pixels(point.y.get()));
                    r.set_width(0.0);
                    r.set_height(0.0);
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
            // MeasureScatterLayout
            let data_x = x_scale.to_pixels(point.x.get());
            let data_y = y_scale.to_pixels(point.y.get());
            let mut gs = base_gs;
            if is_weighted {
                gs = (wm * (wmax - point.w.get()) + self.scatter_geometry_size) as f32;
            }
            let hgs = gs * 0.5;
            visual.set_x(data_x - hgs);
            visual.set_y(data_y - hgs);
            visual.set_width(gs);
            visual.set_height(gs);
            visual.remove_on_completed.set(false);
            cleanup.clean(&point);
            if self.point_animation.is_some() {
                self.on_point_measured(&point);
            }
        }
        self.collect_points(cleanup, &y_scale, &x_scale);
    }

    fn soft_delete_scatter_point(&mut self, point: &Rc<Point>, primary: &Scaler, secondary: &Scaler) {
        let Some(v) = point.visual.borrow().clone() else { return };
        let x = secondary.to_pixels(point.x.get());
        let y = primary.to_pixels(point.y.get());
        v.set_x(x);
        v.set_y(y);
        v.set_height(0.0);
        v.set_width(0.0);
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
            self.soft_delete_point(p, &primary, &secondary);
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

/// LineSplineMath.ComputeSegment, with the stack offsets of the four points (the `+ pys` in the first length is
/// LiveCharts' own sign, kept).
#[allow(clippy::too_many_arguments)]
fn compute_segment(
    previous: &Point,
    pys: f64,
    current: &Point,
    cys: f64,
    next_rc: &Rc<Point>,
    nys: f64,
    after_next: &Point,
    nnys: f64,
    smoothness: f32,
) -> BezierData {
    let next: &Point = next_rc;
    let (px, py) = (previous.x.get(), previous.y.get());
    let (cx, cy) = (current.x.get(), current.y.get());
    let (nx, ny) = (next.x.get(), next.y.get());
    let (ax, ay) = (after_next.x.get(), after_next.y.get());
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

/// BarMeasureHelper (columns).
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
        let padding = series.padding as f32;
        let count = if series.ignores_bar_position { 1 } else { count };
        uw /= count as f32;
        let mw = series.max_bar_width as f32;
        if uw > mw {
            uw = mw;
        }
        let mut uwm = 0.5 * uw;
        let mut cp = if series.ignores_bar_position { 0.0 } else { (pos as f32 - count as f32 / 2.0) * uw + uwm };
        uw -= padding;
        cp += padding * 0.5;
        if uw < 1.0 {
            uw = 1.0;
            uwm = 0.5;
        }
        BarHelper { uw, uwm, cp, p: pp }
    }
}
