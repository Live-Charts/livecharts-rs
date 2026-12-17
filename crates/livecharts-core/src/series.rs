//! Cartesian series: data points (DataFactory and the default models), bounds (CartesianSeries.GetBounds +
//! DataFactory.GetCartesianBounds with the stackers), the line series (CoreLineSeries: spline, segments, vector
//! paths, point geometries), the step line series (CoreStepLineSeries), the column series (BarSeries +
//! VerticalBarSeries + BarMeasureHelper) and the scatter series (CoreScatterSeries); the stacked variants
//! (CoreStackedAreaSeries, CoreStackedStepAreaSeries, CoreStackedColumnSeries) are these with a stacker.

use crate::axis::{Axis, Scaler};
use crate::chart::{Bounds, ChartState};
use crate::drawing::{Closing, Kind, Paint, Segment, VectorManager, ZONE_DRAW_MARGIN};
use crate::expr::{Expr, Val};
use crate::json::Json;
use crate::motion::{Anim, Color, Easing, Pt};
use crate::netset::{FastMap, NetMap};
use crate::scene::{Arena, GeomId, Id, Marker, PaintId, Scene, SegmentId};
use crate::template::Template;
use std::rc::Rc;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum SeriesKind {
    Line,
    StepLine,
    Column,
    Scatter,
    /// PieSeries (gauges and gauge backgrounds too: see [`crate::pie::PieProps`]).
    Pie,
    /// PolarLineSeries (see [`crate::polar::PolarProps`]).
    PolarLine,
    /// CandlesticksSeries and OhlcSeries (see [`crate::financial::FinancialProps`]).
    Financial,
    /// BoxSeries.
    BoxPlot,
    /// HeatSeries (see [`crate::heat::HeatProps`]).
    Heat,
    /// TreemapSeries (see [`crate::treemap::TreemapProps`]).
    Treemap,
    /// SankeySeries (see [`crate::sankey::SankeyProps`]).
    Sankey,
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
    /// RangeValue: Coordinate(high, index, low).
    RangeValue,
    /// ObservablePolarPoint: Coordinate(angle, radius) (a Model::Point), empty without one of them.
    PolarPoint,
    /// FinancialPoint: Coordinate(date, high, open, close, low).
    FinancialPoint,
    /// BoxValue: Coordinate(index, max, third quartile, first quartile, min, median).
    BoxValue,
    /// ErrorValue: Coordinate(index, y) with a y error.
    ErrorValue,
    /// ErrorPoint: Coordinate(x, y) with an x and a y error.
    ErrorPoint,
    /// ErrorDateTimePoint: Coordinate(date, y) with an x and a y error (a Model::ErrorPoint at the date's ticks).
    ErrorDateTimePoint,
    /// TreemapNode (a treemap series' nodes; no Coordinate: the series lays them out).
    TreemapNode,
    /// SankeyNode (a sankey series' nodes).
    SankeyNode,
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
    /// RangeValue (low, high).
    Range(Option<f64>, Option<f64>),
    /// FinancialPoint [date ticks, high, open, close, low].
    Financial([f64; 5]),
    /// BoxValue [max, third quartile, first quartile, min, median].
    Box([f64; 5]),
    /// ErrorValue (y, y error i, y error j).
    ErrorValue(Option<f64>, f64, f64),
    /// ErrorPoint and ErrorDateTimePoint (boxed: the largest model).
    ErrorPoint(Box<ErrorModel>),
    /// TreemapNode: its value, name and children.
    Treemap(Box<crate::treemap::TreeNode>),
    /// SankeyNode: its name.
    Sankey(Option<String>),
}

/// ErrorPoint's and ErrorDateTimePoint's fields: x (the date's ticks), y and the errors (xi, xj, yi, yj).
pub struct ErrorModel {
    pub x: Option<f64>,
    pub y: Option<f64>,
    pub error: [f64; 4],
}

/// An IChartEntity: identity follows the object, not its index. Entities live in their series' arena
/// ([`Series::entities`]); the values hold their ids, so a "set" by key that reuses an item (twice, for a repeated
/// key) shares it as the C# collection shares the object.
pub struct Entity {
    pub model: Model,
    /// The entity's point (ChartEntityMetadata), created when the entity is first fetched.
    pub point: Option<PointId>,
}

impl crate::scene::Timed for Entity {}

/// A point, in its chart's scene ([`Scene::points`]): the series, the entities and the chart's hovered points hold
/// it by id, and it lives while one of them reaches it.
pub type PointId = Id<Point>;
/// An entity, in its series' arena ([`Series::entities`]).
pub type EntityId = Id<Entity>;

impl Entity {
    pub fn new(model: Model) -> Entity {
        Entity { model, point: None }
    }
}

pub enum Item {
    Plain(Option<f64>),
    Entity(EntityId),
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

    /// The coordinate (x, y, weight) of a model at an index, None when empty (`now`: `now()`'s DateTime ticks).
    pub fn map(&self, fields: &[(String, Json)], index: i32, now: i64) -> Result<Option<(f64, f64, f64)>, String> {
        let names = |h: &str, m: Option<&str>| -> Result<Val, String> {
            match (h, m) {
                ("index", None) => Ok(Val::Num(index as f64)),
                ("model", Some(f)) => crate::expr::json_member(fields, f),
                _ => Err(format!("the name '{h}' in a mapping is step 3 (expressions)")),
            }
        };
        let y = match &self.y {
            None => return Ok(None),
            Some(e) => e.eval(&names, now)?,
        };
        if y == Val::Null {
            return Ok(None);
        }
        let x = match &self.x {
            None => index as f64,
            Some(e) => match e.eval(&names, now)? {
                Val::Null => index as f64,
                v => v.num()?,
            },
        };
        let w = match &self.weight {
            None => 0.0,
            Some(e) => match e.eval(&names, now)? {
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
    pub entity_index: i32,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub empty: bool,
    pub remove_on_completed: bool,
    pub visual: Option<GeomId>,
    /// ChartPointContext.Label: the data label.
    pub label: Option<GeomId>,
    pub segment: Option<SegmentId>,
    /// RangeCubicSegmentVisualPoint's LowGeometry and LowSegment (`visual` and `segment` are the high ones).
    pub visual_low: Option<GeomId>,
    pub segment_low: Option<SegmentId>,
    /// ChartPointContext.HoverArea (a RectangleHoverArea once measured; reused, so it keeps what it was set to).
    pub hover_area: Option<crate::hover::Area>,
    /// ChartPoint.HoverKey: (primary, secondary) when the pointer entered it.
    pub hover_key: (f64, f64),
    /// ChartPoint.StackedValue (set when the stack of a stacked point is read; boxed: few points are stacked).
    pub stacked: Option<Box<StackedValue>>,
    pub is_entity: bool,
    /// What only the financial, box and error points have (boxed: the other points carry one pointer).
    pub more: Option<Box<PointMore>>,
}

impl Point {
    /// A copy of what the template names read ([`Series::point_name`]): a template that builds elements while it
    /// reads them needs the scene, the point stays in it.
    pub fn names_copy(&self) -> Point {
        Point {
            id: self.id,
            entity_index: self.entity_index,
            x: self.x,
            y: self.y,
            w: self.w,
            empty: self.empty,
            remove_on_completed: false,
            visual: None,
            label: None,
            segment: None,
            visual_low: None,
            segment_low: None,
            hover_area: None,
            hover_key: self.hover_key,
            stacked: self.stacked.clone(),
            is_entity: self.is_entity,
            more: self.more.as_ref().map(|m| {
                Box::new(PointMore {
                    quaternary: m.quaternary,
                    quinary: m.quinary,
                    senary: m.senary,
                    error: m.error,
                    error_visuals: None,
                })
            }),
        }
    }
}

/// The coordinate values past the tertiary one, the point's error and its error bars: what only the points of
/// some models and series have.
#[derive(Default)]
pub struct PointMore {
    /// Coordinate.QuaternaryValue, QuinaryValue and SenaryValue (a financial point's close and low; a box's
    /// first quartile, min and median).
    pub quaternary: f64,
    pub quinary: f64,
    pub senary: f64,
    /// Coordinate.PointError (xi, xj, yi, yj); None is Error.Empty.
    pub error: Option<[f64; 4]>,
    /// The error bars (ErrorVisual, or the line point's YError and XError): (y error, x error) line geometries.
    pub error_visuals: Option<(GeomId, GeomId)>,
}

/// A Coordinate: (secondary, primary, tertiary), the values past it and the error.
#[derive(Clone, Copy)]
pub(crate) struct Coord {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    /// (quaternary, quinary, senary), the values past the tertiary one.
    pub more: Option<[f64; 3]>,
    pub error: Option<[f64; 4]>,
}

impl Coord {
    fn xyw(x: f64, y: f64, w: f64) -> Coord {
        Coord { x, y, w, more: None, error: None }
    }
}

impl Point {
    /// A point of a series (`id`: the series' next point id).
    pub(crate) fn new(id: u32, is_entity: bool) -> Point {
        Point {
            id,
            entity_index: 0,
            x: 0.0,
            y: 0.0,
            w: 0.0,
            empty: false,
            remove_on_completed: false,
            visual: None,
            label: None,
            segment: None,
            visual_low: None,
            segment_low: None,
            hover_area: None,
            hover_key: (0.0, 0.0),
            stacked: None,
            is_entity,
            more: None,
        }
    }
    /// ChartPoint.Empty.
    fn empty() -> Point {
        let mut p = Point::new(0, false);
        p.empty = true;
        p
    }
    /// The point's visuals (the collector's edges).
    pub fn trace(&self, m: &mut Marker) {
        m.geom_opt(self.visual);
        m.geom_opt(self.label);
        m.geom_opt(self.visual_low);
        m.segment_opt(self.segment);
        m.segment_opt(self.segment_low);
        if let Some((ye, xe)) = self.more.as_ref().and_then(|m| m.error_visuals) {
            m.geom(ye);
            m.geom(xe);
        }
    }
    fn set_coordinate(&mut self, c: Option<Coord>) {
        let (more, error) = match c {
            // Coordinate: a NaN primary or secondary value is empty
            Some(c) => {
                self.x = c.x;
                self.y = c.y;
                self.w = c.w;
                self.empty = c.x.is_nan() || c.y.is_nan();
                (c.more, c.error)
            }
            None => {
                self.x = 0.0;
                self.y = 0.0;
                self.w = 0.0;
                self.empty = true;
                (None, None)
            }
        };
        if more.is_none() && error.is_none() && self.more.is_none() {
            return;
        }
        let m = self.more.get_or_insert_with(Box::default);
        let [q, qq, s] = more.unwrap_or([0.0; 3]);
        m.quaternary = q;
        m.quinary = qq;
        m.senary = s;
        m.error = error;
    }
    /// Coordinate.QuaternaryValue.
    pub fn quaternary(&self) -> f64 {
        self.more.as_ref().map_or(0.0, |m| m.quaternary)
    }
    /// Coordinate.QuinaryValue.
    pub fn quinary(&self) -> f64 {
        self.more.as_ref().map_or(0.0, |m| m.quinary)
    }
    /// Coordinate.SenaryValue.
    pub fn senary(&self) -> f64 {
        self.more.as_ref().map_or(0.0, |m| m.senary)
    }
    /// Coordinate.PointError (None: Error.Empty).
    pub fn error(&self) -> Option<[f64; 4]> {
        self.more.as_ref().and_then(|m| m.error)
    }
    /// The point's error bars (y error, x error).
    pub fn error_visuals(&self) -> Option<(GeomId, GeomId)> {
        self.more.as_ref().and_then(|m| m.error_visuals)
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
    /// The totals at the point's index (positive, negative) and whether the point's value is negative.
    pub total: f64,
    pub negative_total: f64,
    pub is_negative: bool,
}

impl StackedValue {
    /// StackedValue.Share.
    pub fn share(&self) -> f64 {
        if self.is_negative {
            (self.negative_end - self.negative_start) / self.negative_total
        } else {
            (self.end - self.start) / self.total
        }
    }

    /// Templates.Member on a StackedValue.
    fn member(&self, m: &str) -> Result<Val, String> {
        Ok(Val::Num(match m.to_ascii_lowercase().as_str() {
            "start" => self.start,
            "end" => self.end,
            "total" => self.total,
            "negativestart" => self.negative_start,
            "negativeend" => self.negative_end,
            "negativetotal" => self.negative_total,
            "cumulativestart" => self.cumulative_start,
            "cumulativeend" => self.cumulative_end,
            "share" => self.share(),
            _ => return Err(format!("'StackedValue' has no member '{m}'")),
        }))
    }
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
    pub(crate) fn stack_point(&mut self, p: &Point, pos: usize) -> f64 {
        let index = dkey(p.x);
        let value = p.y;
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
                ..Default::default()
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

    /// StackPosition.GetStack: Stacker.GetStack (the stacked value with the totals at its index), the sign of the
    /// point's value, and the point's StackedValue.
    pub fn get_stack(&self, p: &mut Point, pos: usize) -> StackedValue {
        let index = dkey(p.x);
        let mut v = self.stack[pos].get(&index).copied().unwrap_or_default();
        let (t, nt) = self.totals.get(&index).copied().unwrap_or((0.0, 0.0));
        v.total = t;
        v.negative_total = nt;
        v.is_negative = p.y < 0.0;
        // a reference in C# (a new object each time): one box per point here, reused
        match p.stacked.as_deref_mut() {
            Some(s) => *s = v,
            None => p.stacked = Some(Box::new(v)),
        }
        v
    }
}

/// A stacker's key: `$"{SeriesProperties}.{stackGroup}"` (the kind, horizontal, the stack group and the gauge
/// flags of a pie series).
pub(crate) type StackKey = (SeriesKind, bool, i32, u8);

/// Kernel.SeriesContext (cartesian): bar positions over the visible series, the stackers and the scatter weights.
#[derive(Default)]
pub struct SeriesContext {
    column_positions: Vec<(usize, usize)>,
    columns_count: usize,
    stacked_column_positions: Vec<(i32, usize)>,
    stacked_columns_count: usize,
    row_positions: Vec<(usize, usize)>,
    rows_count: usize,
    stacked_row_positions: Vec<(i32, usize)>,
    stacked_rows_count: usize,
    stackers: Vec<(StackKey, Stacker)>,
    weight_bounds: Vec<(i32, (f64, f64))>,
    box_positions: Vec<(usize, usize)>,
    box_count: usize,
}

impl SeriesContext {
    /// new SeriesContext(VisibleSeries) + IndexBars.
    pub fn new(series: &[Series]) -> SeriesContext {
        let mut c = SeriesContext::default();
        for (i, s) in series.iter().enumerate() {
            if s.is_visible && s.kind == SeriesKind::BoxPlot {
                c.box_positions.push((i, c.box_count));
                c.box_count += 1;
                continue;
            }
            if !s.is_visible || s.kind != SeriesKind::Column {
                continue;
            }
            if s.horizontal {
                if !s.stacked {
                    c.row_positions.push((i, c.rows_count));
                    c.rows_count += 1;
                    continue;
                }
                if !c.stacked_row_positions.iter().any(|(g, _)| *g == s.stack_group) {
                    c.stacked_row_positions.push((s.stack_group, c.stacked_rows_count));
                    c.stacked_rows_count += 1;
                }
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
        let (stacked, stacked_count, single, single_count) = if s.horizontal {
            (&self.stacked_row_positions, self.stacked_rows_count, &self.row_positions, self.rows_count)
        } else {
            (&self.stacked_column_positions, self.stacked_columns_count, &self.column_positions, self.columns_count)
        };
        if s.stacked {
            let pos = if s.is_visible {
                stacked.iter().find(|(g, _)| *g == s.stack_group).map(|x| x.1).unwrap_or(0)
            } else {
                0
            };
            (pos, stacked_count)
        } else {
            let pos = if s.is_visible { single.iter().find(|(i, _)| *i == index).map(|x| x.1).unwrap_or(0) } else { 0 };
            (pos, single_count)
        }
    }

    /// GetBoxPosition and GetBoxSeriesCount (an invisible series is at 0).
    pub(crate) fn box_position(&self, index: usize, s: &Series) -> (usize, usize) {
        let pos =
            if s.is_visible { self.box_positions.iter().find(|(i, _)| *i == index).map_or(0, |x| x.1) } else { 0 };
        (pos, self.box_count)
    }

    /// GetStackPosition: the series' stacker (keyed by its properties and stack group) and its position in it.
    pub fn stack_position(&mut self, index: usize, s: &Series) -> usize {
        let key = s.stack_key();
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
        let key = s.stack_key();
        self.stackers.iter().find(|(k, _)| *k == key).map(|(_, st)| st)
    }

    pub(crate) fn stacker_mut(&mut self, key: StackKey) -> &mut Stacker {
        &mut self.stackers.iter_mut().find(|(k, _)| *k == key).unwrap().1
    }

    /// The (stacker, position) of a series registered by [`SeriesContext::stack_position`].
    pub(crate) fn stacker_at(&self, index: usize, s: &Series) -> Option<(&Stacker, usize)> {
        let st = self.stacker(s)?;
        let pos = st.positions.iter().find(|(i, _)| *i == index)?.1;
        Some((st, pos))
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

/// "dataLabel": the labels' program and the LabelGeometry properties set on every label when its point is measured.
#[derive(Default)]
pub struct DataLabel {
    pub program: Option<Rc<crate::program::Program>>,
    pub translate: Option<Pt>,
}

/// A series' GeometrySvg: an SVG path (a VariableSVGPathGeometry's), or the program of the spec's DrawnGeometry
/// (the oracle passes the program's text as the GeometrySvg). `Rc`: parsed once, immutable, shared with the visuals
/// (ARCHITECTURE.md, shared immutable values).
#[derive(Clone)]
pub enum GeometrySvg {
    Path(Rc<crate::path::SvgPath>),
    Program(Rc<crate::program::Program>),
}

pub struct Series {
    pub kind: SeriesKind,
    /// The spec's series type ("line", "stackedArea"...).
    pub type_name: String,
    pub stacked: bool,
    /// A bar series whose values go along the X axis (PrimaryAxisHorizontalOrientation: row series).
    pub horizontal: bool,
    /// A range series (RangeValue points: high and low).
    pub range: bool,
    pub scales_x_at: usize,
    pub scales_y_at: usize,
    // data labels
    pub show_data_labels: bool,
    pub data_labels_paint: Option<PaintId>,
    pub data_labels_size: f64,
    pub data_labels_rotation: f64,
    pub data_labels_padding: crate::motion::Padding,
    pub data_labels_max_width: f64,
    pub data_labels_position: LabelsPosition,
    pub data_labels_formatter: Option<Template>,
    pub data_labels_translate: Option<(f32, f32)>,
    /// The spec's "pointStyle": visual property -> template, applied when a point is measured.
    pub point_style: Vec<(String, Template)>,
    pub spec_id: Option<String>,
    /// The spec's "key": the field that identifies an item across a "set" of the values.
    pub key: Option<String>,
    pub name: Option<String>,
    pub values: Vec<Item>,
    pub model: ModelKind,
    pub mapping: Option<Mapping>,
    /// The points of the plain values, by index (DataFactory._byValueVisualMap).
    index_points: FastMap<usize, PointId>,
    /// The entities of the values ([`Item::Entity`]); [`Series::collect_entities`] frees the ones no value holds.
    pub entities: Arena<Entity>,
    /// ChartPoint.Empty, the point of a null value: one per series, never changed (the C# code creates a new one
    /// per fetch and only reads it).
    empty_point: Option<PointId>,
    pub series_id: i32,
    /// The series' identity in a polar chart's visuals collector (0 until it is measured there).
    pub uid: u32,
    pub themed: bool,
    pub user_set: Vec<&'static str>,
    pub zindex: f64,
    pub is_visible: bool,
    pub is_visible_at_legend: bool,
    /// ISeries.IsHoverable.
    pub is_hoverable: bool,
    /// Series.VisualStates.
    pub visual_states: crate::states::VisualStates,
    /// The spec's "visualStates" (registered when the first point is measured).
    pub spec_states: Option<Vec<SpecState>>,
    spec_states_registered: bool,
    /// XToolTipLabelFormatter / YToolTipLabelFormatter (the spec's templates).
    pub x_tooltip_formatter: Option<Template>,
    pub y_tooltip_formatter: Option<Template>,
    pub miniature_shape_size: f64,
    pub miniature_stroke_thickness: f64,
    // paints
    pub stroke: Option<PaintId>,
    pub fill: Option<PaintId>,
    pub geometry_fill: Option<PaintId>,
    pub geometry_stroke: Option<PaintId>,
    // line, step line
    pub geometry_size: f32,
    /// GeometryVisibility (line, step line, range line, polar line).
    pub geometry_visibility: crate::markers::GeometryVisibility,
    /// Hides the geometries while the points are too close (GeometryVisibility.Auto).
    pub(crate) auto_geometries: crate::markers::AutoGeometryVisibility,
    pub line_smoothness: f32,
    /// The point visual's type (TVisual) when the spec names one ("geometry"): None is the series' own (a circle,
    /// a rounded rectangle for bars).
    pub marker: Option<Kind>,
    /// GeometrySvg: the path a VariableSVGPathGeometry visual draws, or a DrawnGeometry's program.
    pub geometry_svg: Option<GeometrySvg>,
    /// Series._geometrySvgChanged: the measure gives the visuals the new GeometrySvg (then it is false again).
    pub geometry_svg_changed: bool,
    /// The spec's "dataLabel" (oracle Ext.Labels.cs): the data labels are DrawnLabelGeometry, set up when their
    /// point is measured.
    pub data_label: Option<Box<DataLabel>>,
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
    pub deleting: Vec<PaintId>,
    // state
    pub(crate) ever_fetched: NetMap<u32, PointId>,
    /// The buffers a measure fills and drops (the fetched points, their runs, the spline): kept between measures,
    /// so a measure that does not grow the series allocates none of them.
    pub(crate) scratch: LineScratch,
    /// The next point's id (0 is ChartPoint.Empty).
    pub(crate) next_point_id: u32,
    fill_paths: Vec<GeomId>,
    stroke_paths: Vec<GeomId>,
    /// A range line's low stroke paths (`stroke_paths` are the high ones, `fill_paths` the bands).
    low_stroke_paths: Vec<GeomId>,
    /// The properties only the series' kind has.
    pub props: KindProps,
}

/// The properties only one kind of series has. The cartesian series share theirs (they are the series' own fields);
/// a pie or a polar series boxes its own, so the other series do not carry them.
pub enum KindProps {
    /// A cartesian series; the error bars' settings when the spec sets them (line, column and scatter series).
    Cartesian(Option<Box<ErrorProps>>),
    Pie(Box<crate::pie::PieProps>),
    Polar(Box<crate::polar::PolarProps>),
    Financial(Box<crate::financial::FinancialProps>),
    Heat(Box<crate::heat::HeatProps>),
    Treemap(Box<crate::treemap::TreemapProps>),
    Sankey(Box<crate::sankey::SankeyProps>),
}

/// IErrorSeries: ShowError and ErrorPaint.
pub struct ErrorProps {
    pub show: bool,
    /// ErrorPaint (Paint.Default until set: then the theme sets it when the errors show).
    pub paint: Option<PaintId>,
}

/// LiveCharts.IgnoreSeriesName: the theme's name for a series without one.
pub const IGNORE_SERIES_NAME: &str = "{{Series Name not set}}";

/// ColorPalletes.Default: the default theme's colors, the same in light and dark.
pub const PALETTE: [Color; 9] = [
    Color::rgb(33, 150, 243), // blue
    Color::rgb(244, 67, 54),  // red
    Color::rgb(0, 188, 212),  // cyan
    Color::rgb(63, 81, 181),  // indigo
    Color::rgb(255, 193, 7),  // amber
    Color::rgb(0, 150, 136),  // teal
    Color::rgb(139, 195, 74), // light green
    Color::rgb(233, 30, 99),  // pink
    Color::rgb(96, 125, 139), // blue gray
];

/// The visible bounds and the bounds of a series (DimensionalBounds, the parts the cartesian chart reads).
/// DataLabelsPosition.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum LabelsPosition {
    End,
    Start,
    Middle,
    Top,
    Bottom,
    Left,
    Right,
}

impl LabelsPosition {
    pub fn parse(s: &str) -> Option<LabelsPosition> {
        Some(match s.to_ascii_lowercase().as_str() {
            "end" => LabelsPosition::End,
            "start" => LabelsPosition::Start,
            "middle" => LabelsPosition::Middle,
            "top" => LabelsPosition::Top,
            "bottom" => LabelsPosition::Bottom,
            "left" => LabelsPosition::Left,
            "right" => LabelsPosition::Right,
            _ => return None,
        })
    }
}

/// The names a point template sees (Templates.Names for a ChartPoint).
pub const POINT_NAMES: [&str; 11] = [
    "value",
    "secondary",
    "tertiary",
    "quaternary",
    "quinary",
    "index",
    "series",
    "model",
    "stacked",
    "point",
    "visual",
];

/// A spec visual state (oracle Ext.VisualStates).
pub struct SpecState {
    pub name: String,
    pub when: Option<crate::expr::Expr>,
    /// "element": "label" (the point's label instead of its visual).
    pub on_label: bool,
    pub setters: Vec<(crate::states::Prop, crate::states::Value)>,
}

pub struct SeriesBounds {
    pub secondary: Bounds,
    pub primary: Bounds,
    pub visible_secondary: Bounds,
    pub visible_primary: Bounds,
    pub is_empty: bool,
}

/// DataFactory.GetCartesianBounds' DimensionalBounds.
pub(crate) struct RawBounds {
    pub secondary: Bounds,
    pub primary: Bounds,
    pub tertiary: Bounds,
    pub visible_secondary: Bounds,
    pub visible_primary: Bounds,
    pub visible_tertiary: Bounds,
}

/// A point of a curve, as GetSpline reads it: its id, secondary value, value (high or low) and CumulativeStart.
struct SplinePoint {
    id: PointId,
    x: f64,
    y: f64,
    cs: f64,
}

/// A line series' measure buffers (see `Series::scratch`).
#[derive(Default)]
pub(crate) struct LineScratch {
    pub(crate) fetched: Vec<PointId>,
    /// SplitByNullGaps' runs (the first ones are this measure's, see `split_by_null_gaps`).
    runs: Vec<Vec<PointId>>,
    points: Vec<SplinePoint>,
    highs: Vec<BezierData>,
    lows: Vec<BezierData>,
}

struct BezierData {
    target: PointId,
    x0: f64,
    y0: f64,
    x1: f64,
    y1: f64,
    x2: f64,
    y2: f64,
}

/// ChartPointCleanupContext: every point fetched before is marked; what is not measured again goes.
pub(crate) struct Cleanup {
    pub(crate) to_delete: i32,
}

impl Cleanup {
    pub(crate) fn for_points(ever_fetched: &NetMap<u32, PointId>, points: &mut Arena<Point>) -> Cleanup {
        for &p in ever_fetched.values() {
            points[p].remove_on_completed = true;
        }
        Cleanup { to_delete: ever_fetched.len() as i32 }
    }
    pub(crate) fn clean(&mut self, p: &mut Point) {
        if !p.remove_on_completed {
            return;
        }
        self.to_delete -= 1;
        p.remove_on_completed = false;
    }
}

impl Series {
    /// A series of a spec type: line, stepLine, column, scatter, stackedArea, stackedStepArea, stackedColumn.
    pub fn of_type(type_name: &str) -> Option<Series> {
        let (kind, stacked, horizontal, range) = match type_name {
            "line" => (SeriesKind::Line, false, false, false),
            "stepLine" => (SeriesKind::StepLine, false, false, false),
            "column" => (SeriesKind::Column, false, false, false),
            "row" => (SeriesKind::Column, false, true, false),
            "rangeColumn" => (SeriesKind::Column, false, false, true),
            "rangeRow" => (SeriesKind::Column, false, true, true),
            "rangeLine" => (SeriesKind::Line, false, false, true),
            "scatter" => (SeriesKind::Scatter, false, false, false),
            "stackedArea" => (SeriesKind::Line, true, false, false),
            "stackedStepArea" => (SeriesKind::StepLine, true, false, false),
            "stackedColumn" => (SeriesKind::Column, true, false, false),
            "stackedRow" => (SeriesKind::Column, true, true, false),
            // CorePieSeries: SeriesProperties.Stacked
            "pie" | "gauge" | "gaugeBackground" | "angularGauge" => (SeriesKind::Pie, true, false, false),
            "polarLine" => (SeriesKind::PolarLine, false, false, false),
            "candlesticks" | "ohlc" => (SeriesKind::Financial, false, false, false),
            "box" => (SeriesKind::BoxPlot, false, false, false),
            "heat" => (SeriesKind::Heat, false, false, false),
            "treemap" => (SeriesKind::Treemap, false, false, false),
            "sankey" => (SeriesKind::Sankey, false, false, false),
            _ => return None,
        };
        let mut s = Series {
            kind,
            type_name: type_name.to_string(),
            stacked,
            horizontal,
            range,
            scales_x_at: 0,
            scales_y_at: 0,
            show_data_labels: false,
            data_labels_paint: None,
            data_labels_size: 16.0,
            data_labels_rotation: 0.0,
            data_labels_padding: crate::motion::Padding { l: 6.0, t: 8.0, r: 6.0, b: 8.0 },
            data_labels_max_width: crate::legend::MAX_LABELS_WIDTH,
            data_labels_position: LabelsPosition::End,
            data_labels_formatter: None,
            data_labels_translate: None,
            point_style: Vec::new(),
            spec_id: None,
            key: None,
            name: None,
            values: Vec::new(),
            model: ModelKind::Number,
            mapping: None,
            index_points: FastMap::default(),
            entities: Arena::default(),
            empty_point: None,
            series_id: -1,
            uid: 0,
            themed: false,
            user_set: Vec::new(),
            zindex: 0.0,
            is_visible: true,
            is_visible_at_legend: true,
            is_hoverable: true,
            visual_states: Default::default(),
            spec_states: None,
            spec_states_registered: false,
            x_tooltip_formatter: None,
            y_tooltip_formatter: None,
            miniature_shape_size: 12.0,
            miniature_stroke_thickness: 2.0,
            stroke: None,
            fill: None,
            geometry_fill: None,
            geometry_stroke: None,
            geometry_size: 14.0,
            line_smoothness: 0.65,
            marker: None,
            geometry_svg: None,
            geometry_svg_changed: false,
            data_label: None,
            data_padding: match kind {
                SeriesKind::Line | SeriesKind::StepLine => (0.5, 1.0),
                // HorizontalBarSeries: (1, 0)
                SeriesKind::Column if horizontal => (1.0, 0.0),
                SeriesKind::Column => (0.0, 1.0),
                SeriesKind::Scatter => (1.0, 1.0),
                SeriesKind::Pie | SeriesKind::Heat => (0.0, 0.0),
                // Series' default
                SeriesKind::Treemap | SeriesKind::Sankey => (0.5, 0.5),
                SeriesKind::PolarLine => (1.0, 1.5),
                // Series' default
                SeriesKind::Financial => (0.5, 0.5),
                SeriesKind::BoxPlot => (0.0, 1.0),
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
            geometry_visibility: crate::markers::GeometryVisibility::Auto,
            auto_geometries: crate::markers::AutoGeometryVisibility::default(),
            scratch: LineScratch::default(),
            next_point_id: 1,
            fill_paths: Vec::new(),
            stroke_paths: Vec::new(),
            low_stroke_paths: Vec::new(),
            props: match kind {
                SeriesKind::Pie => KindProps::Pie(Box::default()),
                SeriesKind::PolarLine => KindProps::Polar(Box::default()),
                SeriesKind::Financial => KindProps::Financial(Box::new(crate::financial::FinancialProps {
                    ohlc: type_name == "ohlc",
                    ..Default::default()
                })),
                SeriesKind::Heat => KindProps::Heat(Box::default()),
                SeriesKind::Treemap => KindProps::Treemap(Box::default()),
                SeriesKind::Sankey => KindProps::Sankey(Box::default()),
                _ => KindProps::Cartesian(None),
            },
        };
        match kind {
            SeriesKind::Financial => s.max_bar_width = 25.0,
            SeriesKind::BoxPlot => {
                s.max_bar_width = 25.0;
                s.padding = 5.0;
            }
            SeriesKind::Heat => s.data_labels_position = LabelsPosition::Middle,
            _ => {}
        }
        if kind == SeriesKind::Pie {
            s.data_labels_position = LabelsPosition::Middle;
            s.pie_init(type_name);
        } else if stacked && kind != SeriesKind::Column {
            // CoreStackedAreaSeries / CoreStackedStepAreaSeries constructors: user-level sets (the theme keeps them)
            s.geometry_fill = None;
            s.geometry_stroke = None;
            s.geometry_size = 0.0;
            s.user_set.extend(["geometryFill", "geometryStroke", "geometrySize"]);
        }
        Some(s)
    }

    /// The key of the series' stacker.
    pub(crate) fn stack_key(&self) -> StackKey {
        let flags = self.pie_props().map(|p| p.flags()).unwrap_or(0);
        (self.kind, self.horizontal, self.stack_group(), flags)
    }

    /// A pie series' properties, None for the other kinds.
    pub fn pie_props(&self) -> Option<&crate::pie::PieProps> {
        match &self.props {
            KindProps::Pie(p) => Some(p),
            _ => None,
        }
    }

    /// A pie series' properties (panics for the other kinds).
    pub fn pie(&self) -> &crate::pie::PieProps {
        self.pie_props().expect("a pie series")
    }

    /// A pie series' properties, to change (panics for the other kinds).
    pub fn pie_mut(&mut self) -> &mut crate::pie::PieProps {
        match &mut self.props {
            KindProps::Pie(p) => p,
            _ => panic!("a pie series"),
        }
    }

    /// GetStackGroup(): StackGroup for stacked columns, 0 for the rest.
    fn stack_group(&self) -> i32 {
        if self.kind == SeriesKind::Column {
            self.stack_group
        } else {
            0
        }
    }

    pub(crate) fn can_set(&self, p: &str) -> bool {
        !self.user_set.contains(&p)
    }

    /// The series' paints, points and paths (the collector's roots).
    pub fn trace(&self, m: &mut Marker) {
        for p in self.paints() {
            m.paint(p);
        }
        // the paints a kind's GetPaintTasks leaves out (a heat series' data labels) are still the series'
        for p in [self.stroke, self.fill, self.geometry_fill, self.geometry_stroke, self.data_labels_paint] {
            m.paint_opt(p);
        }
        for &p in self.deleting.iter() {
            m.paint(p);
        }
        for &g in self.fill_paths.iter().chain(self.stroke_paths.iter()).chain(self.low_stroke_paths.iter()) {
            m.geom(g);
        }
        for &p in self.ever_fetched.values().chain(self.index_points.values()).chain(self.empty_point.iter()) {
            m.point(p);
        }
        // the entities left after collect_entities are the values' ones
        for e in self.entities.values() {
            m.point_opt(e.point);
        }
        match &self.props {
            KindProps::Treemap(t) => t.trace(m),
            KindProps::Sankey(k) => k.trace(m),
            _ => {}
        }
        self.visual_states.trace(m);
    }

    /// Frees the entities no value holds any more (they were replaced or removed). Runs before the scene's
    /// collection, which then reaches the points of the ones left through [`Series::trace`].
    pub fn collect_entities(&mut self) {
        let mut marked = Vec::new();
        // the tree nodes' children are reached from their parents
        let mut stack: Vec<EntityId> = Vec::new();
        for item in self.values.iter() {
            if let Item::Entity(e) = item {
                if crate::scene::mark(&mut marked, *e) {
                    stack.push(*e);
                }
            }
        }
        if let Some(e) = self.pie_props().and_then(|p| p.ring) {
            crate::scene::mark(&mut marked, e);
        }
        // the nodes the treemap's and sankey's maps and links hold (C# references keep them alive)
        let held: Vec<EntityId> = match &self.props {
            KindProps::Treemap(t) => t.nodes().collect(),
            KindProps::Sankey(k) => k.nodes().collect(),
            _ => Vec::new(),
        };
        for e in held {
            if crate::scene::mark(&mut marked, e) {
                stack.push(e);
            }
        }
        if self.model == ModelKind::TreemapNode {
            while let Some(e) = stack.pop() {
                if let Some(Model::Treemap(n)) = self.entities.get(e).map(|x| &x.model) {
                    for &c in n.children.iter().flatten().flatten() {
                        if crate::scene::mark(&mut marked, c) {
                            stack.push(c);
                        }
                    }
                }
            }
        }
        self.entities.sweep(&marked);
    }

    /// The light theme's rules (ThemesExtensions): line / step line (+ stacked line / stacked step), bar (+ stacked
    /// bar), scatter.
    pub fn apply_theme(&mut self, sc: &mut Scene) {
        let palette = PALETTE[(self.series_id as usize) % PALETTE.len()];
        // HasRuleForAnySeries
        if self.can_set("name") {
            self.name = Some(IGNORE_SERIES_NAME.to_string());
        }
        if self.show_data_labels && self.can_set("dataLabelsPaint") {
            self.data_labels_paint = Some(crate::axis::text_paint(sc, Color::rgb(45, 45, 45)));
        }
        use crate::states::{Prop, State, Value};
        self.visual_states.has_state(State {
            name: "Hover".into(),
            setters: vec![(Prop::Opacity, Value::F32(0.8))],
            internal: true,
        });
        match self.kind {
            // HasRuleForLineSeries, HasRuleForPolarLineSeries (the same rule)
            SeriesKind::Line | SeriesKind::StepLine | SeriesKind::PolarLine => {
                self.visual_states.has_state(State {
                    name: "Hover".into(),
                    setters: vec![(Prop::ScaleTransform, Value::Pt(Pt::new(1.35, 1.35)))],
                    internal: true,
                });
                if self.can_set("stroke") {
                    self.stroke = Some(crate::axis::stroke_paint(sc, palette, 4.0));
                }
                let identity = match self.stroke {
                    Some(p) => sc.paints[p].color.to_value(),
                    None => palette,
                };
                if self.can_set("fill") {
                    self.fill = Some(crate::axis::fill_paint(sc, Color::rgba(identity.r, identity.g, identity.b, 50)));
                }
                if self.can_set("geometrySize") {
                    self.geometry_size = 12.0;
                }
                if self.can_set("geometryStroke") {
                    self.geometry_stroke = Some(crate::axis::stroke_paint(sc, identity, 4.0));
                }
                if self.can_set("geometryFill") {
                    self.geometry_fill = Some(crate::axis::fill_paint(sc, Color::rgb(250, 250, 250)));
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
                        self.fill = Some(crate::axis::fill_paint(sc, palette));
                    }
                }
            }
            SeriesKind::Column => {
                if self.can_set("stroke") {
                    self.stroke = None;
                }
                if self.can_set("fill") {
                    self.fill = Some(crate::axis::fill_paint(sc, palette));
                }
                let r = if self.stacked { 0.0 } else { 3.0 };
                if self.can_set("rx") {
                    self.rx = r;
                }
                if self.can_set("ry") {
                    self.ry = r;
                }
                if self.stacked && self.can_set("dataLabelsPosition") {
                    self.data_labels_position = LabelsPosition::Middle;
                }
                if self.show_data_labels && self.can_set("dataLabelsPaint") {
                    // the bar rule: light labels in the middle of a bar; the stacked bar rule: always light
                    let c = if self.stacked || self.data_labels_position == LabelsPosition::Middle {
                        Color::rgb(245, 245, 245)
                    } else {
                        Color::rgb(45, 45, 45)
                    };
                    self.data_labels_paint = Some(crate::axis::text_paint(sc, c));
                }
            }
            SeriesKind::Scatter => {
                if self.can_set("stroke") {
                    self.stroke = None;
                }
                if self.can_set("fill") {
                    self.fill = Some(crate::axis::fill_paint(sc, Color::rgba(palette.r, palette.g, palette.b, 200)));
                }
            }
            SeriesKind::Pie => self.apply_pie_theme(sc, palette),
            // HasRuleForBoxSeries
            SeriesKind::BoxPlot => {
                if self.can_set("maxBarWidth") {
                    self.max_bar_width = 60.0;
                }
                if self.can_set("stroke") {
                    self.stroke = Some(crate::axis::stroke_paint(sc, Color::rgb(30, 30, 30), 2.0));
                }
                if self.can_set("fill") {
                    self.fill = Some(crate::axis::fill_paint(sc, palette));
                }
            }
            // HasRuleForFinancialSeries
            SeriesKind::Financial => {
                let (up, down) = (Color::rgba(139, 195, 74, 255), Color::rgba(239, 83, 80, 255));
                if self.can_set("upFill") {
                    self.financial_mut().up_fill = Some(crate::axis::fill_paint(sc, up));
                }
                if self.can_set("upStroke") {
                    self.financial_mut().up_stroke = Some(crate::axis::stroke_paint(sc, up, 3.0));
                }
                if self.can_set("downFill") {
                    self.financial_mut().down_fill = Some(crate::axis::fill_paint(sc, down));
                }
                if self.can_set("downStroke") {
                    self.financial_mut().down_stroke = Some(crate::axis::stroke_paint(sc, down, 3.0));
                }
            }
            // HasRuleForHeatSeries: no rule; a treemap has none either
            SeriesKind::Heat | SeriesKind::Treemap => {}
            // HasRuleForSankeySeries
            SeriesKind::Sankey => {
                if self.can_set("stroke") {
                    self.stroke = None;
                }
                if self.can_set("fill") {
                    self.fill = Some(crate::axis::fill_paint(sc, palette));
                }
                if self.sankey().link_fill.is_none() && self.can_set("linkFill") {
                    let p = crate::axis::fill_paint(sc, Color::rgba(palette.r, palette.g, palette.b, 90));
                    self.sankey_mut().link_fill = Some(p);
                }
                if self.show_data_labels && self.can_set("dataLabelsPaint") {
                    self.data_labels_paint = Some(crate::axis::text_paint(sc, Color::rgb(45, 45, 45)));
                }
            }
        }
        // the line, bar and scatter rules: `if (ShowError) ErrorPaint = ...`
        if self.show_error() && self.can_set("errorPaint") {
            let p = Some(crate::axis::stroke_paint(sc, Color::rgb(45, 45, 45), 1.0));
            if let KindProps::Cartesian(Some(e)) = &mut self.props {
                e.paint = p;
            }
        }
    }

    /// IErrorSeries.ShowError (false for the series without error bars).
    pub fn show_error(&self) -> bool {
        matches!(&self.props, KindProps::Cartesian(Some(e)) if e.show)
    }

    /// ErrorPaint when the errors show.
    pub fn error_paint(&self) -> Option<PaintId> {
        match &self.props {
            KindProps::Cartesian(Some(e)) if e.show => e.paint,
            _ => None,
        }
    }

    /// `if (ctx.HasSvg && (_geometrySvgChanged || svgVisual.SVGPath is null)) svgVisual.SVGPath = GeometrySvg`.
    fn give_geometry_svg(&self, sc: &mut Scene, visual: GeomId) {
        if let Some(svg) = &self.geometry_svg {
            if self.geometry_svg_changed || !sc.geoms[visual].has_svg() {
                sc.geoms[visual].set_svg(svg);
            }
        }
    }

    /// The error settings, created when the spec first sets one.
    pub fn error_props_mut(&mut self) -> &mut ErrorProps {
        match &mut self.props {
            KindProps::Cartesian(e) => e.get_or_insert_with(|| Box::new(ErrorProps { show: false, paint: None })),
            _ => panic!("a cartesian series"),
        }
    }

    /// GetMiniatureGeometry: the series' shape in a legend or a tooltip (the point's visual paints first).
    pub fn miniature(&self, sc: &mut Scene, point: Option<PointId>) -> GeomId {
        let v = point.and_then(|p| sc.points[p].visual);
        let size = self.miniature_shape_size as f32;
        let thickness = self.miniature_stroke_thickness as f32;
        let v_fill = v.and_then(|v| sc.geoms[v].fill);
        let v_stroke = v.and_then(|v| sc.geoms[v].stroke);
        let v_rotate = v.map(|v| sc.geoms[v].rotate()).unwrap_or(0.0);
        let (kind, fill, stroke) = match self.kind {
            // CoreRangeLineSeries.GetMiniatureGeometry: always the marker
            SeriesKind::Line if self.range => (
                self.marker.unwrap_or(Kind::Circle),
                v_fill.or(self.geometry_fill).or(self.fill),
                v_stroke.or(self.geometry_stroke).or(self.stroke),
            ),
            SeriesKind::Line | SeriesKind::StepLine | SeriesKind::PolarLine => {
                let no_geometry_paint = self.geometry_stroke.is_none() && self.geometry_fill.is_none();
                let uses_line = (self.geometry_size < 1.0 || no_geometry_paint) && self.stroke.is_some();
                if uses_line {
                    let g = sc.geom(Kind::Line);
                    sc.geoms[g].relative = true;
                    sc.set_stroke(g, self.stroke);
                    let gm = &mut sc.geoms[g];
                    gm.set_stroke_thickness(thickness);
                    gm.set_x(0.0);
                    gm.set_y(0.0);
                    gm.set_x1(size);
                    gm.set_y1(0.0);
                    return g;
                }
                if self.kind == SeriesKind::PolarLine {
                    // CorePolarLineSeries.GetMiniatureGeometry: the marker takes the series' fill and stroke
                    (Kind::Circle, v_fill.or(self.fill), v_stroke.or(self.stroke))
                } else {
                    (
                        self.marker.unwrap_or(Kind::Circle),
                        v_fill.or(self.geometry_fill).or(self.fill),
                        v_stroke.or(self.geometry_stroke).or(self.stroke),
                    )
                }
            }
            SeriesKind::Column => {
                (self.marker.unwrap_or(Kind::RoundRect), v_fill.or(self.fill), v_stroke.or(self.stroke))
            }
            SeriesKind::Scatter => {
                (self.marker.unwrap_or(Kind::Circle), v_fill.or(self.fill), v_stroke.or(self.stroke))
            }
            SeriesKind::Pie => (Kind::Circle, v_fill.or(self.fill), v_stroke.or(self.stroke)),
            SeriesKind::Financial | SeriesKind::BoxPlot => return self.candle_miniature(sc, v),
            // CoreHeatSeries.GetMiniatureGeometry: an empty cell
            SeriesKind::Heat => return sc.geom(Kind::ColoredRect),
            // CoreTreemapSeries / CoreSankeySeries.GetMiniatureGeometry: a new visual with the series' paints
            SeriesKind::Treemap | SeriesKind::Sankey => (Kind::RoundRect, self.fill, self.stroke),
        };
        let g = sc.geom(kind);
        sc.set_fill(g, fill);
        sc.set_stroke(g, stroke);
        // `if (m is IVariableSvgPath svg) svg.SVGPath = GeometrySvg;`
        if let Some(svg) = &self.geometry_svg {
            sc.geoms[g].set_svg(svg);
        }
        let gm = &mut sc.geoms[g];
        gm.set_stroke_thickness(thickness);
        gm.set_width(size);
        gm.set_height(size);
        if !matches!(self.kind, SeriesKind::Column | SeriesKind::Pie | SeriesKind::Treemap | SeriesKind::Sankey) {
            gm.set_rotate(v_rotate);
        }
        g
    }

    /// SeriesProperties.PrefersXStrategyTooltips / PrefersYStrategyTooltips (a scatter prefers XY: neither).
    pub fn prefers_strategy(&self) -> (bool, bool) {
        match self.kind {
            SeriesKind::Line | SeriesKind::StepLine => (true, false),
            SeriesKind::Column if self.horizontal => (false, true),
            SeriesKind::Column | SeriesKind::Financial | SeriesKind::BoxPlot => (true, false),
            SeriesKind::Scatter
            | SeriesKind::Pie
            | SeriesKind::PolarLine
            | SeriesKind::Heat
            | SeriesKind::Treemap
            | SeriesKind::Sankey => (false, false),
        }
    }

    /// Series.FindPointsInPosition: the fetched points whose hover area is under the pointer (only the closest
    /// one with the "take closest" strategies).
    ///
    /// BarSeries overrides ExactMatch: the points whose drawn bar (its current, animated rectangle) contains the
    /// pointer, strictly.
    pub fn find_points_in_position(
        &mut self,
        sc: &mut Scene,
        pointer: (f32, f32),
        strategy: crate::hover::FindingStrategy,
        now: i64,
    ) -> Vec<PointId> {
        // CoreTreemapSeries / CoreSankeySeries.FindPointsInPosition: the node points under the pointer (a sankey
        // keeps the closest one with the "take closest" strategies)
        let nodes: Option<Vec<PointId>> = match &self.props {
            KindProps::Treemap(t) => Some(t.points().collect()),
            KindProps::Sankey(s) => Some(s.points().collect()),
            _ => None,
        };
        let mut found: Vec<PointId> = match nodes {
            Some(n) => {
                if self.kind == SeriesKind::Treemap {
                    let points = &sc.points;
                    let mut n = n;
                    n.retain(|&p| points[p].hover_area.is_some_and(|ha| ha.is_pointer_over(pointer, strategy)));
                    return n;
                }
                n
            }
            None => self.fetch(&mut sc.points, now),
        };
        if strategy == crate::hover::FindingStrategy::ExactMatch && self.kind == SeriesKind::Column {
            found.retain(|&p| {
                let Some(v) = sc.points[p].visual else { return false };
                let g = &mut sc.geoms[v];
                let (w, h) = (g.width(), g.height());
                let (x, y) = sc.xy(v);
                pointer.0 > x && pointer.0 < x + w && pointer.1 > y && pointer.1 < y + h
            });
            return found;
        }
        let points = &sc.points;
        found.retain(|&p| points[p].hover_area.map(|ha| ha.is_pointer_over(pointer, strategy)).unwrap_or(false));
        if strategy.takes_closest() && !found.is_empty() {
            // OrderBy (stable) on the distance, then the first
            let mut best = 0;
            let mut best_d = f64::NAN;
            for (i, &p) in found.iter().enumerate() {
                let d = points[p].hover_area.unwrap().distance_to(pointer, strategy);
                // Comparer<double>.Default: NaN sorts first
                if i == 0 || d < best_d || (d.is_nan() && !best_d.is_nan()) {
                    best = i;
                    best_d = d;
                }
            }
            let p = found.swap_remove(best);
            found = vec![p];
        }
        found
    }

    /// Series.OnPointerEnter: the visual takes the "Hover" state.
    pub fn on_pointer_enter(&self, sc: &mut Scene, point: PointId) {
        let v = sc.points[point].visual;
        if let Some(v) = v {
            self.visual_states.set_state("Hover", sc, v);
        }
        // the line series show a hidden geometry under the pointer (GeometryVisibility.Auto)
        self.auto_geometries.on_pointer_enter(sc, v, self.geometry_visibility);
    }

    /// Series.OnPointerLeft (a step line first resets the visual's scale).
    pub fn on_pointer_left(&self, sc: &mut Scene, point: PointId) {
        let v = sc.points[point].visual;
        if self.kind == SeriesKind::StepLine {
            let Some(v) = v else { return };
            sc.geoms[v].set_scale(Pt::new(1.0, 1.0));
        }
        if let Some(v) = v {
            self.visual_states.clear_state("Hover", sc, v);
        }
        self.auto_geometries.on_pointer_left(sc, v, self.geometry_visibility);
    }

    /// Runtime.ToJson of the item at `index` (a point's DataSource): a plain value is its number, an entity its
    /// model's scalar properties (camelCase, in the oracle's reflection order), a SpecModel its fields.
    pub fn model_json(&self, index: i32) -> Json {
        let num = |v: Option<f64>| match v {
            Some(v) if v.is_finite() => Json::Num(v),
            _ => Json::Null,
        };
        let Some(item) = usize::try_from(index).ok().and_then(|i| self.values.get(i)) else { return Json::Null };
        let e = match item {
            Item::Plain(v) => return num(*v),
            Item::Null => return Json::Null,
            Item::Entity(e) => *e,
        };
        self.entity_json(e)
    }

    /// Runtime.ToJson of a point's DataSource: a node of a treemap or sankey series (its point is not at an index
    /// of the values), else the item at the point's index.
    pub fn point_model_json(&self, point: PointId, index: i32) -> Json {
        let node = match &self.props {
            KindProps::Treemap(t) => t.node_of(point),
            KindProps::Sankey(s) => s.node_of(point),
            _ => return self.model_json(index),
        };
        node.map(|e| self.entity_json(e)).unwrap_or(Json::Null)
    }

    /// Runtime.ToJson of an entity: its model's scalar properties (camelCase, in the oracle's reflection order).
    fn entity_json(&self, e: EntityId) -> Json {
        let num = |v: Option<f64>| match v {
            Some(v) if v.is_finite() => Json::Num(v),
            _ => Json::Null,
        };
        let date = |t: Option<f64>| match t {
            Some(t) => crate::format::date_time(t as i64, "yyyy'-'MM'-'dd'T'HH':'mm':'ss'.'fffffff")
                .map(Json::Str)
                .unwrap_or(Json::Null),
            None => Json::Null,
        };
        let obj = |fields: Vec<(&str, Json)>| Json::Obj(fields.into_iter().map(|(k, v)| (k.to_string(), v)).collect());
        let text = |t: &Option<String>| t.as_ref().map(|t| Json::Str(t.clone())).unwrap_or(Json::Null);
        let Some(entity) = self.entities.get(e) else { return Json::Null };
        match (&entity.model, self.model) {
            (Model::Treemap(n), _) => obj(vec![("value", num(Some(n.value))), ("name", text(&n.name))]),
            (Model::Sankey(name), _) => obj(vec![("name", text(name))]),
            (Model::Value(v), _) => obj(vec![("value", num(*v))]),
            (Model::Point(x, y), ModelKind::DateTimePoint) => obj(vec![("dateTime", date(*x)), ("value", num(*y))]),
            (Model::Point(_, y), ModelKind::TimeSpanPoint) => obj(vec![("value", num(*y))]),
            (Model::Point(a, r), ModelKind::PolarPoint) => obj(vec![("angle", num(*a)), ("radius", num(*r))]),
            (Model::Point(x, y), _) => obj(vec![("x", num(*x)), ("y", num(*y))]),
            (Model::Weighted(x, y, w), _) => obj(vec![("x", num(*x)), ("y", num(*y)), ("weight", num(*w))]),
            (Model::Object(fields), _) => Json::Obj(fields.clone()),
            (Model::Range(low, high), _) => obj(vec![("low", num(*low)), ("high", num(*high))]),
            (Model::Financial([d, h, o, c, l]), _) => obj(vec![
                ("date", date(Some(*d))),
                ("high", num(Some(*h))),
                ("open", num(Some(*o))),
                ("close", num(Some(*c))),
                ("low", num(Some(*l))),
            ]),
            (Model::Box([max, q3, q1, min, median]), _) => obj(vec![
                ("max", num(Some(*max))),
                ("thirdQuartile", num(Some(*q3))),
                ("firtQuartile", num(Some(*q1))), // sic: BoxValue.FirtQuartile
                ("min", num(Some(*min))),
                ("median", num(Some(*median))),
            ]),
            (Model::ErrorValue(y, i, j), _) => {
                obj(vec![("y", num(*y)), ("yErrorI", num(Some(*i))), ("yErrorJ", num(Some(*j)))])
            }
            (Model::ErrorPoint(m), kind) => {
                let x = if kind == ModelKind::ErrorDateTimePoint { ("dateTime", date(m.x)) } else { ("x", num(m.x)) };
                obj(vec![
                    x,
                    ("y", num(m.y)),
                    ("xErrorI", num(Some(m.error[0]))),
                    ("xErrorJ", num(Some(m.error[1]))),
                    ("yErrorI", num(Some(m.error[2]))),
                    ("yErrorJ", num(Some(m.error[3]))),
                ])
            }
        }
    }

    pub fn is_column(&self) -> bool {
        self.kind == SeriesKind::Column
    }

    /// DataFactory.Fetch: plain values keep a point per index, entities their own point.
    /// (`now`: `now()`'s DateTime ticks, for a mapping.)
    pub fn fetch(&mut self, points: &mut Arena<Point>, now: i64) -> Vec<PointId> {
        let mut out = Vec::with_capacity(self.values.len());
        self.fetch_into(points, now, &mut out);
        out
    }

    /// [`Series::fetch`] into `out` (cleared first).
    pub(crate) fn fetch_into(&mut self, points: &mut Arena<Point>, now: i64, out: &mut Vec<PointId>) {
        out.clear();
        out.reserve(self.values.len());
        self.fetch_each(points, now, |_, p| out.push(p));
    }

    /// DataFactory.Fetch as C# enumerates it, lazily: `f` sees each point right after its coordinate is set. An item
    /// that is twice in the values (the same object) is one point, seen twice, each time with that position's
    /// coordinate (what the bounds count).
    fn fetch_each(&mut self, points: &mut Arena<Point>, now: i64, mut f: impl FnMut(&Arena<Point>, PointId)) {
        for (index, item) in self.values.iter().enumerate() {
            match item {
                Item::Plain(None) | Item::Null => {
                    let e = *self.empty_point.get_or_insert_with(|| points.add(Point::empty()));
                    f(points, e);
                }
                Item::Plain(Some(v)) => {
                    let next_id = &mut self.next_point_id;
                    let p = *self.index_points.entry(index).or_insert_with(|| {
                        *next_id += 1;
                        points.add(Point::new(*next_id - 1, false))
                    });
                    let pm = &mut points[p];
                    pm.entity_index = index as i32;
                    pm.set_coordinate(Some(Coord::xyw(index as f64, *v, 0.0)));
                    f(points, p);
                }
                Item::Entity(e) => {
                    let next_id = &mut self.next_point_id;
                    let e = &mut self.entities[*e];
                    let p = *e.point.get_or_insert_with(|| {
                        *next_id += 1;
                        points.add(Point::new(*next_id - 1, true))
                    });
                    let i = index as f64;
                    let c = match &e.model {
                        Model::Value(v) => v.map(|v| Coord::xyw(i, v, 0.0)),
                        // the treemap and sankey series lay their nodes out themselves (never fetched)
                        Model::Treemap(_) | Model::Sankey(_) => None,
                        Model::Point(x, y) => match (x, y) {
                            (Some(x), Some(y)) => Some(Coord::xyw(*x, *y, 0.0)),
                            _ => None,
                        },
                        Model::Weighted(x, y, w) => match (x, y) {
                            (Some(x), Some(y)) => Some(Coord::xyw(*x, *y, w.filter(|w| !w.is_nan()).unwrap_or(0.0))),
                            _ => None,
                        },
                        Model::Object(fields) => {
                            let m = self.mapping.as_ref().expect("an object series has a mapping");
                            m.map(fields, index as i32, now).unwrap_or(None).map(|(x, y, w)| Coord::xyw(x, y, w))
                        }
                        // RangeValue.OnCoordinateChanged: (high, index, low), empty without high or low (or a NaN low)
                        Model::Range(low, high) => match (low, high) {
                            (Some(l), Some(h)) if !l.is_nan() => Some(Coord::xyw(i, *h, *l)),
                            _ => None,
                        },
                        // FinancialPoint: Coordinate(date.Ticks, high, open, close, low)
                        Model::Financial([date, high, open, close, low]) => {
                            Some(Coord { x: *date, y: *high, w: *open, more: Some([*close, *low, 0.0]), error: None })
                        }
                        // BoxValue: Coordinate(index, max, third, first, min, median)
                        Model::Box([max, third, first, min, median]) => {
                            Some(Coord { x: i, y: *max, w: *third, more: Some([*first, *min, *median]), error: None })
                        }
                        // ErrorValue: Coordinate(y, index, 0, 0, 0, 0, Error(0, 0, yi, yj)), empty without y
                        Model::ErrorValue(y, yi, yj) => y.map(|y| Coord {
                            x: i,
                            y,
                            w: 0.0,
                            more: Some([0.0; 3]),
                            error: Some([0.0, 0.0, *yi, *yj]),
                        }),
                        // ErrorPoint / ErrorDateTimePoint: empty without x or y
                        Model::ErrorPoint(m) => match (m.x, m.y) {
                            (Some(x), Some(y)) => {
                                Some(Coord { x, y, w: 0.0, more: Some([0.0; 3]), error: Some(m.error) })
                            }
                            _ => None,
                        },
                    };
                    let pm = &mut points[p];
                    pm.entity_index = index as i32;
                    pm.set_coordinate(c);
                    f(points, p);
                }
            }
        }
    }

    /// DataFactory.DisposePoint: a plain value's point is forgotten (a new one is created at that index).
    pub(crate) fn dispose_point(&mut self, p: &Point) {
        if p.is_entity {
            return;
        }
        let idx = p.entity_index as usize;
        self.index_points.remove(&idx);
    }

    fn requested_geometry_size(&self, sc: &Scene) -> f64 {
        match self.kind {
            SeriesKind::Line => {
                (self.geometry_size as f64
                    + self.geometry_stroke.map(|p| sc.paints[p].stroke_thickness.to_value() as f64).unwrap_or(0.0))
                    * 0.5f32 as f64
            }
            _ => 0.0,
        }
    }

    fn requested_secondary_offset(&self) -> f64 {
        match self.kind {
            SeriesKind::Column | SeriesKind::Heat => 0.5f32 as f64,
            _ => 0.0,
        }
    }

    /// DataFactory.GetCartesianBounds: the bounds of the points (stacked at `stack`), and the visible ones (inside
    /// the limits: secondary min, max, primary min, max).
    pub(crate) fn data_bounds(
        &mut self,
        sc: &mut Scene,
        stack: Option<(&mut SeriesContext, usize)>,
        (x_min, x_max, y_min, y_max): (f64, f64, f64, f64),
    ) -> RawBounds {
        let mut b = RawBounds {
            secondary: Bounds::new(),
            primary: Bounds::new(),
            tertiary: Bounds::new(),
            visible_secondary: Bounds::new(),
            visible_primary: Bounds::new(),
            visible_tertiary: Bounds::new(),
        };
        let mut previous: Option<(f64, f64)> = None;
        let key = self.stack_key();
        let mut stack = stack;
        // lazily, as C# does: an object twice in the values counts at both of its positions
        let now = sc.time.now_ticks();
        self.fetch_each(&mut sc.points, now, |points, p| {
            let p = &points[p];
            if p.empty {
                return;
            }
            let (mut primary, secondary, tertiary) = (p.y, p.x, p.w);
            if let Some((ctx, pos)) = stack.as_mut() {
                primary = ctx.stacker_mut(key).stack_point(p, *pos);
            }
            b.primary.append_value(primary);
            b.secondary.append_value(secondary);
            b.tertiary.append_value(tertiary);
            let error = p.error();
            if let Some([xi, xj, yi, yj]) = error {
                b.primary.append_value(primary + yi);
                b.primary.append_value(primary - yj);
                b.secondary.append_value(secondary - xi);
                b.secondary.append_value(secondary + xj);
            }
            if primary >= y_min && primary <= y_max && secondary >= x_min && secondary <= x_max {
                b.visible_primary.append_value(primary);
                b.visible_secondary.append_value(secondary);
                b.visible_tertiary.append_value(tertiary);
                if let Some([xi, xj, yi, yj]) = error {
                    b.visible_primary.append_value(primary + yi);
                    b.visible_primary.append_value(primary - yj);
                    b.visible_secondary.append_value(secondary - xi);
                    b.visible_secondary.append_value(secondary + xj);
                }
            }
            if let Some((prev_x, prev_y)) = previous {
                let dx = (prev_x - secondary).abs();
                let dy = (prev_y - p.y).abs();
                if dx < b.secondary.min_delta {
                    b.secondary.min_delta = dx;
                }
                if dy < b.primary.min_delta {
                    b.primary.min_delta = dy;
                }
            }
            previous = Some((p.x, p.y));
        });
        b
    }

    /// CartesianSeries.GetBounds (DataFactory.GetCartesianBounds, stacked, + the series' paddings and offsets);
    /// a scatter series appends its weights to the context (CoreScatterSeries.GetBounds).
    pub fn get_bounds(
        &mut self,
        st: &mut ChartState,
        ctx: &mut SeriesContext,
        index: usize,
        x: &mut Axis,
        y: &mut Axis,
    ) -> SeriesBounds {
        let stack = if self.stacked { Some(ctx.stack_position(index, self)) } else { None };
        // DataFactory.GetCartesianBounds(plane1, plane2): plane1's limits apply to the secondary values (the
        // category axis of a row series is Y), plane2's to the primary values
        let horizontal = self.horizontal;
        let (plane1, plane2): (&Axis, &Axis) = if horizontal { (&*y, &*x) } else { (&*x, &*y) };
        let limits = (
            plane1.min_limit.unwrap_or(f64::MIN),
            plane1.max_limit.unwrap_or(f64::MAX),
            plane2.min_limit.unwrap_or(f64::MIN),
            plane2.max_limit.unwrap_or(f64::MAX),
        );
        if self.kind == SeriesKind::Heat {
            // CoreHeatSeries.GetBounds: the cell steps first
            self.compute_cell_steps(&mut st.scene, x.unit_width, y.unit_width);
        }
        let raw = self.data_bounds(&mut st.scene, stack.map(|pos| (&mut *ctx, pos)), limits);
        let RawBounds {
            secondary: sec,
            primary: pri,
            tertiary: ter,
            visible_secondary: vsec,
            visible_primary: vpri,
            visible_tertiary: vter,
        } = raw;
        let is_empty = pri.is_empty; // SeriesBounds.IsEmpty: no point appended
        let dp = self.data_padding;
        let rgs = self.requested_geometry_size(&st.scene);
        let rso = self.requested_secondary_offset();
        let rpo = if self.kind == SeriesKind::Heat { 0.5f32 as f64 } else { 0.0 };
        if self.kind == SeriesKind::Heat {
            let h = self.heat_mut();
            h.weight_bounds = (h.min_value.unwrap_or(ter.min), h.max_value.unwrap_or(ter.max));
        }
        if self.kind == SeriesKind::Scatter {
            ctx.append_weight_bounds(self.scatter_stack_group.unwrap_or(self.series_id), ter.max, ter.min);
        }
        // the bounds of an axis: the values (the offset `o` in unit widths of that axis) with the padding of its
        // tick
        let make = |raw: &Bounds, vis: &Bounds, o: f64, axis: &Axis, padding: f64| {
            let mut b = Bounds::new();
            b.max = raw.max + o * axis.unit_width;
            b.min = raw.min - o * axis.unit_width;
            b.min_delta = raw.min_delta;
            b.padding_max = padding;
            b.padding_min = padding;
            b.requested_geometry_size = rgs;
            let mut v = Bounds::new();
            v.max = vis.max + o * axis.unit_width;
            v.min = vis.min - o * axis.unit_width;
            (b, v)
        };
        if !horizontal {
            let (tick_primary, _) = y.get_tick(&mut st.scene, st.control_size, Some(&vpri));
            let (tick_secondary, _) = x.get_tick(&mut st.scene, st.control_size, Some(&vsec));
            let (s, vs) = make(&sec, &vsec, rso, x, tick_secondary * dp.0 as f64);
            let (mut pr, mut vp) = make(&pri, &vpri, rpo, y, tick_primary * dp.1 as f64);
            if self.range {
                // CoreRangeColumnSeries.GetBounds: the lows join the values, the padding is the tick of both
                pr.append_bounds(&ter);
                vp.append_bounds(&vter);
                let tp = y.get_tick(&mut st.scene, st.control_size, Some(&vp)).0 * dp.1 as f64;
                pr.padding_max = tp;
                pr.padding_min = tp;
            }
            let (mut s, mut vs) = (s, vs);
            if self.kind == SeriesKind::Heat {
                // the offsets in cell steps, not in unit widths
                let (x_step, y_step) = self.heat_steps();
                let dx = (x_step - x.unit_width) * rso;
                let dy = (y_step - y.unit_width) * rpo;
                for (b, d) in [(&mut s, dx), (&mut vs, dx), (&mut pr, dy), (&mut vp, dy)] {
                    b.max += d;
                    b.min -= d;
                }
                // cells a whole unit apart are slots, the axis then never labels half a cell; a finer grid (a cell
                // every 0.1) is a measurement
                const SLOT_TOLERANCE: f64 = 0.999;
                s.holds_slots = x_step >= x.unit_width * SLOT_TOLERANCE;
                pr.holds_slots = y_step >= y.unit_width * SLOT_TOLERANCE;
            }
            return SeriesBounds { secondary: s, primary: pr, visible_secondary: vs, visible_primary: vp, is_empty };
        }
        // HorizontalBarSeries.GetBounds: the values go to X, the categories to Y
        let (tick_primary, _) = y.get_tick(&mut st.scene, st.control_size, Some(&vsec));
        let (tick_secondary, _) = x.get_tick(&mut st.scene, st.control_size, Some(&vpri));
        let (mut s, mut vs) = make(&pri, &vpri, rpo, x, tick_secondary * dp.0 as f64);
        let (pr, vp) = make(&sec, &vsec, rso, y, tick_primary * dp.1 as f64);
        if self.range {
            s.append_bounds(&ter);
            vs.append_bounds(&vter);
            let ts = x.get_tick(&mut st.scene, st.control_size, Some(&vs)).0 * dp.0 as f64;
            s.padding_max = ts;
            s.padding_min = ts;
        }
        SeriesBounds { secondary: s, primary: pr, visible_secondary: vs, visible_primary: vp, is_empty }
    }

    /// Series.OnPointMeasured with the spec's handlers: "pointStyle", "visualStates", then "pointAnimation" (the
    /// visual takes the point's transition).
    pub(crate) fn on_point_measured(&mut self, sc: &mut Scene, point: PointId) {
        if let Some(d) = &self.data_label {
            // LabelTypes.Attach's PointMeasured handler: label.Program = program, then the properties
            if let Some(label) = sc.points[point].label {
                let lm = &mut sc.geoms[label];
                lm.label_mut().program = d.program.clone();
                if let Some(t) = d.translate {
                    lm.set_translate(t);
                }
            }
        }
        if !self.point_style.is_empty() {
            self.apply_point_style(sc, point);
        }
        if self.spec_states.is_some() {
            self.apply_spec_states(sc, point);
        }
        let now = sc.time.now_ticks();
        let point = &sc.points[point];
        let Some(pa) = &self.point_animation else { return };
        let Some(g) = point.visual else { return };
        let mut anim = Anim::new(pa.duration, pa.easing);
        if let Some(e) = &pa.delay {
            let count = self.values.len() as f64;
            let names = |h: &str, m: Option<&str>| -> Result<Val, String> {
                Ok(match (h, m) {
                    ("count", None) => Val::Num(count),
                    ("index", None) => Val::Num(point.entity_index as f64),
                    ("value", None) => Val::Num(point.y),
                    ("secondary", None) => Val::Num(point.x),
                    ("tertiary", None) => Val::Num(point.w),
                    _ => Val::Null,
                })
            };
            let delay = e.eval(&names, now).and_then(|v| v.num()).unwrap_or(f64::NAN) as f32;
            anim.easing = Some(pa.easing.delayed(delay));
        }
        sc.geoms[g].set_transition_all(Some(anim));
    }

    /// The oracle's "visualStates" handler: the states are defined when the first point is measured (a state whose
    /// element the point does not have is skipped), then each state with a "when" is set or cleared.
    fn apply_spec_states(&mut self, sc: &mut Scene, point: PointId) {
        let Some(states) = &self.spec_states else { return };
        let (label, visual) = (sc.points[point].label, sc.points[point].visual);
        let element = |s: &SpecState| if s.on_label { label } else { visual };
        if !self.spec_states_registered {
            for s in states.iter() {
                if element(s).is_none() {
                    continue;
                }
                let state = crate::states::State { name: s.name.clone(), setters: s.setters.clone(), internal: false };
                self.visual_states.insert(state);
            }
            self.spec_states_registered = true;
        }
        for s in states.iter() {
            let Some(when) = &s.when else { continue };
            let Some(e) = element(s) else { continue };
            let now = sc.time.now_ticks();
            let p = &sc.points[point];
            let on = when.eval(&|h, m| self.point_name(p, h, m), now).and_then(|v| v.truthy()).unwrap_or(false);
            if on {
                self.visual_states.set_state(&s.name, sc, e);
            } else {
                self.visual_states.clear_state(&s.name, sc, e);
            }
        }
    }

    /// The spec's "pointStyle" (oracle PointStyles): every rule's template sets a property of the point's visual; a
    /// color becomes a solid paint (one per color text, shared), "null" removes the paint.
    fn apply_point_style(&self, sc: &mut Scene, point: PointId) {
        let Some(visual) = sc.points[point].visual else { return };
        for (name, template) in self.point_style.iter() {
            let now = sc.time.now_ticks();
            let p = &sc.points[point];
            let value = match template.eval_val(&|h, m| self.point_name(p, h, m), now) {
                Ok(v) => v,
                Err(_) => continue,
            };
            if matches!(name.as_str(), "fill" | "stroke") {
                // a color text becomes a solid paint, "null" (or null) removes the paint
                let text = value.text();
                let paint = match text.as_deref() {
                    None | Some("null") => None,
                    Some(t) => style_paint(sc, t),
                };
                match name.as_str() {
                    "fill" => sc.set_fill(visual, paint),
                    _ => sc.set_stroke(visual, paint),
                }
                continue;
            }
            // a float property: (float)Expr.Num(value) (null leaves... sets null: not a float, skipped)
            if matches!(&value, crate::expr::Val::Null) || value.text().as_deref() == Some("null") {
                continue;
            }
            let Ok(v) = value.num() else { continue };
            let gm = &mut sc.geoms[visual];
            match name.as_str() {
                "rotateTransform" => gm.set_rotate(v as f32),
                "opacity" => gm.set_opacity(v as f32),
                _ => gm.set_stroke_thickness(v as f32),
            }
        }
    }

    /// The series' paints, in GetPaintTasks' order.
    pub(crate) fn paints(&self) -> Vec<PaintId> {
        match &self.props {
            KindProps::Financial(_) => self.financial_paints().into_iter().flatten().collect(),
            KindProps::Heat(h) => h.paint.into_iter().collect(),
            KindProps::Treemap(_) => [self.fill, self.stroke, self.data_labels_paint].into_iter().flatten().collect(),
            KindProps::Sankey(k) => {
                [self.fill, self.stroke, k.link_fill, self.data_labels_paint].into_iter().flatten().collect()
            }
            KindProps::Cartesian(e) => {
                let error = e.as_ref().and_then(|e| e.paint);
                [self.stroke, self.fill, self.geometry_fill, self.geometry_stroke, self.data_labels_paint, error]
                    .into_iter()
                    .flatten()
                    .collect()
            }
            _ => [self.stroke, self.fill, self.geometry_fill, self.geometry_stroke, self.data_labels_paint]
                .into_iter()
                .flatten()
                .collect(),
        }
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

    /// SplitByNullGaps: runs of non-empty points (one empty run when there is none), into `runs` (its vectors are
    /// reused); returns how many runs this call made.
    fn split_by_null_gaps(points: &Arena<Point>, fetched: &[PointId], runs: &mut Vec<Vec<PointId>>) -> usize {
        fn open(runs: &mut Vec<Vec<PointId>>, n: usize) {
            if runs.len() <= n {
                runs.push(Vec::new());
            }
            runs[n].clear();
        }
        let mut n = 0;
        let mut cur = 0;
        for &p in fetched {
            if points[p].empty {
                if cur > 0 {
                    n += 1;
                    cur = 0;
                }
            } else {
                if cur == 0 {
                    open(runs, n);
                }
                runs[n].push(p);
                cur += 1;
            }
        }
        if cur > 0 || n == 0 {
            if cur == 0 {
                open(runs, n);
            }
            n += 1;
        }
        n
    }

    /// AsSplineData + GetSpline over a segment's points; `cs` is a point's stacked CumulativeStart (0 unstacked;
    /// reading a stack stores it in the point, ChartPoint.StackedValue).
    fn spline(
        points: &mut Arena<Point>,
        segment: &[PointId],
        smoothness: f32,
        cs: &dyn Fn(&mut Point) -> f64,
        pts: &mut Vec<SplinePoint>,
        out: &mut Vec<BezierData>,
    ) {
        Self::spline_of(points, segment, smoothness, cs, |p: &Point| p.y, pts, out)
    }

    /// GetSpline over the values `yv` reads (a range line's low curve reads the tertiary values: ToLowCoordinate).
    fn spline_of(
        points: &mut Arena<Point>,
        segment: &[PointId],
        smoothness: f32,
        cs: &dyn Fn(&mut Point) -> f64,
        yv: impl Fn(&Point) -> f64,
        pts: &mut Vec<SplinePoint>,
        out: &mut Vec<BezierData>,
    ) {
        // every point of the segment is read (its stack too) before the curve is computed: the C# code reads the
        // stack of a point once per window it is in, and every read gives the same value
        pts.clear();
        out.clear();
        pts.reserve(segment.len());
        out.reserve(segment.len());
        for &id in segment {
            let p = &mut points[id];
            if !p.empty {
                let cs = cs(p);
                pts.push(SplinePoint { id, x: p.x, y: yv(p), cs });
            }
        }
        if pts.is_empty() {
            return;
        }
        // LineSplineMath.SeedFirstSegment(data, Current, sc), target Next
        let seed = |target: &SplinePoint, current: &SplinePoint| {
            let (x, y) = (current.x, current.y + current.cs);
            BezierData { target: target.id, x0: x, y0: y, x1: x, y1: y, x2: x, y2: y }
        };
        if pts.len() == 1 {
            out.push(seed(&pts[0], &pts[0]));
            return;
        }
        // (previous, current, next, afterNext)
        let mut s = [0usize, 0, 0, 1];
        let mut first = true;
        let emit = |s: &[usize; 4], first: bool, out: &mut Vec<BezierData>| {
            if first {
                out.push(seed(&pts[s[2]], &pts[s[1]]));
            } else {
                out.push(compute_segment(&pts[s[0]], &pts[s[1]], &pts[s[2]], &pts[s[3]], smoothness));
            }
        };
        let go_next = |s: &mut [usize; 4], k: usize| {
            s[0] = s[1];
            s[1] = s[2];
            s[2] = s[3];
            s[3] = k;
        };
        for k in 2..pts.len() {
            emit(&s, first, out);
            first = false;
            go_next(&mut s, k);
        }
        emit(&s, false, out);
        let next = s[2];
        go_next(&mut s, next);
        emit(&s, false, out);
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
        let cs = |p: &mut Point| stack.map(|(st, pos)| st.get_stack(p, pos).cumulative_start).unwrap_or(0.0);
        let uwx = Self::unit_width_x(&secondary_scale, x, gs);
        // MarkerHoverArea: the geometry's stroke and the hover state's scale
        let marker = (self.paint_thickness(&st.scene, self.geometry_stroke), self.hover_scale());

        let mut cleanup = Cleanup::for_points(&self.ever_fetched, &mut st.scene.points);
        let mut scratch = std::mem::take(&mut self.scratch);
        let LineScratch { fetched, runs, points: spline_points, highs, .. } = &mut scratch;
        self.fetch_into(&mut st.scene.points, st.scene.time.now_ticks(), fetched);
        let runs_len = Self::split_by_null_gaps(&st.scene.points, fetched, runs);

        let mode = self.geometry_visibility;
        self.auto_geometries.begin();
        let mut segment_i = 0usize;
        for segment in runs[..runs_len].iter() {
            let mut has_paths = false;
            let mut is_segment_empty = true;
            // a segment of a single point has no line, see AutoGeometryVisibility::keep_visible
            let mut segment_points = 0;
            let mut segment_geometry: Option<(GeomId, Option<GeomId>)> = None;
            let mut stroke_vector: Option<VectorManager> = None;
            let mut fill_vector: Option<VectorManager> = None;
            Self::spline(&mut st.scene.points, segment, self.line_smoothness, &cs, spline_points, highs);
            for data in highs.iter() {
                if !has_paths {
                    has_paths = true;
                    let (fv, sv) = self.attach_segment_paths(
                        segment_i,
                        st,
                        actual_zindex,
                        Some(pivot_px),
                        animation,
                        Kind::Vector,
                    );
                    fill_vector = Some(fv);
                    stroke_vector = Some(sv);
                }
                let sc = &mut st.scene;
                is_segment_empty = false;
                let pid = data.target;
                let point = &mut sc.points[pid];
                let (point_x, point_id) = (point.x, point.id);
                let is_visual_new = point.visual.is_none();
                if !self.is_visible {
                    // CollapseInvisibleLinePoint
                    if let Some(g) = point.visual.take() {
                        let s = point.segment.take().unwrap();
                        let gm = &mut sc.geoms[g];
                        gm.set_x(secondary_scale.to_pixels(point_x));
                        gm.set_y(pivot_px);
                        gm.set_opacity(0.0);
                        gm.remove_on_completed = true;
                        let sm = &mut sc.segments[s];
                        sm.set_xi(secondary_scale.to_pixels(data.x0));
                        sm.set_xm(secondary_scale.to_pixels(data.x1));
                        sm.set_xj(secondary_scale.to_pixels(data.x2));
                        sm.set_yi(pivot_px);
                        sm.set_ym(pivot_px);
                        sm.set_yj(pivot_px);
                    }
                    cleanup.clean(&mut sc.points[pid]);
                    continue;
                }
                if is_visual_new {
                    // EnsureLineVisualForPoint
                    let g = sc.geom(self.marker.unwrap_or(Kind::Circle));
                    let gm = &mut sc.geoms[g];
                    gm.set_x(secondary_scale.to_pixels(point_x));
                    gm.set_y(pivot_px);
                    gm.set_width(0.0);
                    gm.set_height(0.0);
                    let mut sm = Segment::new();
                    sm.set_xi(secondary_scale.to_pixels(data.x0));
                    sm.set_xm(secondary_scale.to_pixels(data.x1));
                    sm.set_xj(secondary_scale.to_pixels(data.x2));
                    sm.set_yi(pivot_px);
                    sm.set_ym(pivot_px);
                    sm.set_yj(pivot_px);
                    // OnPointCreated -> SetDefaultPointTransitions
                    sc.animate_all(g, animation);
                    sm.animate_all(animation);
                    self.create_error_visuals(sc, pid, secondary_scale.to_pixels(point_x), pivot_px, animation);
                    let s = sc.add_segment(sm);
                    let point = &mut sc.points[pid];
                    point.visual = Some(g);
                    point.segment = Some(s);
                }
                let point = &sc.points[pid];
                let g = point.visual.unwrap();
                let s = point.segment.unwrap();
                let entity_index = point.entity_index;
                self.auto_geometries.apply(sc, Some(g), mode);
                self.give_geometry_svg(sc, g);
                self.ever_fetched.add(point_id, pid);
                if let Some(p) = self.geometry_fill {
                    sc.paints[p].add_geometry(g);
                }
                if let Some(p) = self.geometry_stroke {
                    sc.paints[p].add_geometry(g);
                }
                self.attach_error_visuals(sc, pid);
                sc.segments[s].id = entity_index;
                if self.fill.is_some() {
                    fill_vector.as_mut().unwrap().add_consecutive_segment(sc, s, is_visual_new && !is_first_draw);
                }
                if self.stroke.is_some() {
                    stroke_vector.as_mut().unwrap().add_consecutive_segment(sc, s, is_visual_new && !is_first_draw);
                }
                let sm = &mut sc.segments[s];
                sm.set_xi(secondary_scale.to_pixels(data.x0));
                sm.set_xm(secondary_scale.to_pixels(data.x1));
                sm.set_xj(secondary_scale.to_pixels(data.x2));
                sm.set_yi(primary_scale.to_pixels(data.y0));
                sm.set_ym(primary_scale.to_pixels(data.y1));
                sm.set_yj(primary_scale.to_pixels(data.y2));
                let (xj, yj) = (sm.xj, sm.yj);
                let gm = &mut sc.geoms[g];
                gm.x.copy_from(&xj);
                gm.y.copy_from(&yj);
                gm.set_translate(Pt::new(-hgs, -hgs));
                gm.set_width(gs);
                gm.set_height(gs);
                gm.remove_on_completed = false;
                // MeasureLineErrorBars (in values, not in pixels)
                let (x2, y2) = (data.x2, data.y2);
                self.measure_error_bars(sc, pid, |[xi, xj, yi, yj]| {
                    let (ps, ss) = (&primary_scale, &secondary_scale);
                    let (px, py) = (ss.to_pixels(x2), ps.to_pixels(y2));
                    (
                        (px, px, ps.to_pixels(y2 + yi), ps.to_pixels(y2 - yj)),
                        (ss.to_pixels(x2 - xi), ss.to_pixels(x2 + xj), py, py),
                    )
                });
                let point = &mut sc.points[pid];
                let px = secondary_scale.to_pixels(point.x);
                let py = primary_scale.to_pixels(point.y + cs(point));
                self.auto_geometries.add(px, py, false);
                Self::line_hover_area(point, px, py, uwx, gs, marker);
                cleanup.clean(point);
                self.on_point_measured(sc, pid);
                segment_points += 1;
                segment_geometry = Some((g, None));
            }
            if segment_points == 1 {
                self.keep_segment_geometry_visible(&mut st.scene, segment_geometry);
            }
            self.add_geometry_tasks(st, actual_zindex);
            if !is_segment_empty {
                segment_i += 1;
            }
            if let Some(v) = fill_vector.as_mut() {
                v.trim_tail(&mut st.scene);
            }
            if let Some(v) = stroke_vector.as_mut() {
                v.trim_tail(&mut st.scene);
            }
        }
        self.scratch = scratch;
        self.cleanup_orphan_segment_paths(&mut st.scene, segment_i);
        // the data labels' task, then the error paint's
        self.add_error_task(st, actual_zindex);
        // the geometries that were measured before the visibility changed take the new opacity
        self.end_auto_geometries(&mut st.scene, false);
        self.collect_points(&mut st.scene, cleanup, &primary_scale, &secondary_scale);
        self.geometry_svg_changed = false;
    }

    /// A paint's StrokeThickness, 0 without the paint.
    pub(crate) fn paint_thickness(&self, sc: &Scene, paint: Option<PaintId>) -> f32 {
        paint.map(|p| sc.paints[p].stroke_thickness.to_value()).unwrap_or(0.0)
    }

    /// MarkerHoverArea.GetHoverScale: the absolute ScaleTransform of the series' "Hover" state, 1 without one.
    pub(crate) fn hover_scale(&self) -> (f32, f32) {
        match self.visual_states.setter("Hover", crate::states::Prop::ScaleTransform) {
            Some(crate::states::Value::Pt(p)) => (p.x.abs(), p.y.abs()),
            _ => (1.0, 1.0),
        }
    }

    /// GetGeometryDiameter: the size of a geometry, its stroke included.
    fn geometry_diameter(&self, sc: &Scene) -> f32 {
        self.geometry_size + self.geometry_stroke.map(|p| sc.paints[p].stroke_thickness.to_value()).unwrap_or(0.0)
    }

    /// AutoGeometryVisibility.KeepVisible of a segment's only point (its geometry, and a range line's low one).
    pub(crate) fn keep_segment_geometry_visible(&mut self, sc: &mut Scene, g: Option<(GeomId, Option<GeomId>)>) {
        let mode = self.geometry_visibility;
        let Some((g, low)) = g else { return };
        self.auto_geometries.keep_visible(sc, Some(g), mode);
        if low.is_some() {
            self.auto_geometries.keep_visible(sc, low, mode);
        }
    }

    /// AutoGeometryVisibility.End, then the geometries of every fetched point take the new opacity when the
    /// visibility changed (a range line's high geometry, then its low one).
    pub(crate) fn end_auto_geometries(&mut self, sc: &mut Scene, along_path: bool) {
        let mode = self.geometry_visibility;
        let diameter = self.geometry_diameter(sc);
        if !self.auto_geometries.end(mode, diameter, along_path) {
            return;
        }
        for &p in self.ever_fetched.values() {
            let (g, low) = (sc.points[p].visual, sc.points[p].visual_low);
            self.auto_geometries.apply(sc, g, mode);
            if low.is_some() {
                self.auto_geometries.apply(sc, low, mode);
            }
        }
    }

    /// The line context's UnitWidthX: the secondary axis' unit width in pixels, at least the geometry size.
    fn unit_width_x(secondary_scale: &Scaler, x: &Axis, gs: f32) -> f32 {
        let uwx = secondary_scale.measure_in_pixels(x.unit_width);
        if uwx < gs {
            gs
        } else {
            uwx
        }
    }

    /// The line and step line points' hover area: a unit wide, a geometry tall, the tooltip at its top (its
    /// bottom below the pivot).
    fn line_hover_area(point: &mut Point, x: f32, y: f32, uwx: f32, gs: f32, marker: (f32, (f32, f32))) {
        let mut ha = crate::hover::Area::rect(point.hover_area);
        ha.set_marker(x, y, gs, gs, marker.0, marker.1);
        ha.set_dimensions(x - uwx * 0.5, y - gs / 2.0, uwx, gs).center_x_tooltip();
        if point.y >= 0.0 {
            ha.start_y_tooltip();
        } else {
            ha.end_y_tooltip().is_less_than_pivot();
        }
        point.hover_area = Some(crate::hover::Area::Rect(ha));
    }

    /// The geometry paints join the canvas after every segment.
    fn add_geometry_tasks(&self, st: &mut ChartState, actual_zindex: f64) {
        if let Some(p) = self.geometry_fill {
            st.canvas.add_task(p, ZONE_DRAW_MARGIN);
            st.scene.paints[p].zindex = actual_zindex + 0.3;
        }
        if let Some(p) = self.geometry_stroke {
            st.canvas.add_task(p, ZONE_DRAW_MARGIN);
            st.scene.paints[p].zindex = actual_zindex + 0.4;
        }
    }

    /// ChartPointCleanupContext.CollectPoints: the points not measured again are soft deleted.
    pub(crate) fn collect_points(&mut self, sc: &mut Scene, cleanup: Cleanup, primary: &Scaler, secondary: &Scaler) {
        if cleanup.to_delete == 0 {
            return;
        }
        let doomed: Vec<PointId> =
            self.ever_fetched.values().filter(|&&p| sc.points[p].remove_on_completed).copied().collect();
        for p in doomed {
            self.soft_delete_point(sc, p, primary, secondary);
            self.ever_fetched.remove(&sc.points[p].id);
        }
    }

    fn soft_delete_point(&mut self, sc: &mut Scene, p: PointId, primary: &Scaler, secondary: &Scaler) {
        match self.kind {
            SeriesKind::Line if self.range => self.soft_delete_range_line_point(sc, p, primary, secondary),
            SeriesKind::Line | SeriesKind::StepLine => self.soft_delete_line_point(sc, p, primary, secondary),
            SeriesKind::Column => self.soft_delete_bar_point(sc, p, primary, secondary),
            SeriesKind::Scatter => self.soft_delete_scatter_point(sc, p, primary, secondary),
            SeriesKind::Pie => self.soft_delete_pie_point(sc, p),
            SeriesKind::PolarLine => unreachable!("a polar series soft deletes with its polar scaler"),
            SeriesKind::Treemap | SeriesKind::Sankey => {
                unreachable!("a treemap or sankey series has no fetched points")
            }
            SeriesKind::Financial | SeriesKind::BoxPlot => self.soft_delete_financial_point(sc, p, primary, secondary),
            SeriesKind::Heat => self.soft_delete_heat_point(sc, p),
        }
    }

    /// AttachSegmentPaths: the segment's fill and stroke paths (new ones animated); the fill closes to the pivot
    /// when there is one (a polar line's does not close).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn attach_segment_paths(
        &mut self,
        segment_i: usize,
        st: &mut ChartState,
        actual_zindex: f64,
        pivot_px: Option<f32>,
        animation: Anim,
        kind: Kind,
    ) -> (VectorManager, VectorManager) {
        let sc = &mut st.scene;
        let mut fill_new = false;
        if segment_i >= self.fill_paths.len() {
            fill_new = true;
            let g = sc.geom(kind);
            sc.geoms[g].closing = if pivot_px.is_some() { Closing::CloseToPivot } else { Closing::NotClosed };
            self.fill_paths.push(g);
        }
        let fill_path = self.fill_paths[segment_i];
        sc.geoms[fill_path].valid = false;
        let mut stroke_new = false;
        if segment_i >= self.stroke_paths.len() {
            stroke_new = true;
            let g = sc.geom(kind);
            sc.geoms[g].closing = Closing::NotClosed;
            self.stroke_paths.push(g);
        }
        let stroke_path = self.stroke_paths[segment_i];
        sc.geoms[stroke_path].valid = false;
        let is_new = fill_new || stroke_new;
        if let Some(fill) = self.fill {
            sc.paints[fill].add_geometry(fill_path);
            st.canvas.add_task(fill, ZONE_DRAW_MARGIN);
            sc.paints[fill].zindex = actual_zindex + 0.1;
            if let Some(pivot_px) = pivot_px {
                sc.geoms[fill_path].set_pivot(pivot_px);
            }
            if is_new {
                sc.animate_all(fill_path, animation);
            }
        }
        if let Some(stroke) = self.stroke {
            sc.paints[stroke].add_geometry(stroke_path);
            st.canvas.add_task(stroke, ZONE_DRAW_MARGIN);
            sc.paints[stroke].zindex = actual_zindex + 0.2;
            if let Some(pivot_px) = pivot_px {
                sc.geoms[stroke_path].set_pivot(pivot_px);
            }
            if is_new {
                sc.animate_all(stroke_path, animation);
            }
        }
        let opacity = if self.is_visible { 1.0 } else { 0.0 };
        sc.geoms[stroke_path].set_opacity(opacity);
        sc.geoms[fill_path].set_opacity(opacity);
        (VectorManager::new(fill_path), VectorManager::new(stroke_path))
    }

    pub(crate) fn cleanup_orphan_segment_paths(&mut self, sc: &mut Scene, segment_i: usize) {
        let max_segment = self.fill_paths.len().max(self.stroke_paths.len());
        let mut i = max_segment as i64 - 1;
        while i >= segment_i as i64 {
            let iu = i as usize;
            if iu < self.fill_paths.len() {
                let p = self.fill_paths.remove(iu);
                if let Some(f) = self.fill {
                    sc.paints[f].remove_geometry(p);
                }
                sc.geoms[p].commands.clear();
            }
            if iu < self.stroke_paths.len() {
                let p = self.stroke_paths.remove(iu);
                if let Some(s) = self.stroke {
                    sc.paints[s].remove_geometry(p);
                }
                sc.geoms[p].commands.clear();
            }
            i -= 1;
        }
    }

    /// CoreLineSeries / CoreStepLineSeries.SoftDeleteOrDisposePoint.
    fn soft_delete_line_point(&mut self, sc: &mut Scene, pid: PointId, primary: &Scaler, secondary: &Scaler) {
        let point = &sc.points[pid];
        let Some(g) = point.visual else { return };
        let segment = point.segment;
        let x = secondary.to_pixels(point.x);
        let y = primary.to_pixels(point.y);
        let gm = &mut sc.geoms[g];
        let w = gm.width();
        gm.set_x(x + w * 0.5);
        let h = gm.height();
        gm.set_y(y + h * 0.5);
        gm.set_height(0.0);
        gm.set_width(0.0);
        gm.set_opacity(0.0);
        gm.remove_on_completed = true;
        Self::soft_delete_error_visuals(sc, pid, x, y);
        if let Some(s) = segment {
            for &path in self.stroke_paths.iter().chain(self.fill_paths.iter()) {
                let cmds = &mut sc.geoms[path].commands;
                if let Some(i) = cmds.iter().position(|&c| c == s) {
                    cmds.remove(i);
                }
            }
        }
        self.dispose_point(&sc.points[pid]);
    }

    // ------------------------------------------------------------------------------------------ range line

    /// CoreRangeLineSeries.Invalidate: a high and a low curve (stroked), the band between them (filled) and a
    /// marker at both ends of every point.
    pub fn invalidate_range_line(&mut self, st: &mut ChartState, x: &Axis, y: &Axis, is_first_draw: bool) {
        let animation = st.animation;
        let secondary_scale = x.next_scaler(st);
        let primary_scale = y.next_scaler(st);
        let _ = x.actual_scaler(st);
        let _ = y.actual_scaler(st);
        let actual_zindex = if self.zindex == 0.0 { self.series_id as f64 } else { self.zindex };
        let gs = self.geometry_size;
        let hgs = gs / 2.0;
        let uwx = Self::unit_width_x(&secondary_scale, x, gs);
        let no_stack = |_: &mut Point| 0.0;

        let mut cleanup = Cleanup::for_points(&self.ever_fetched, &mut st.scene.points);
        let mut scratch = std::mem::take(&mut self.scratch);
        let LineScratch { fetched, runs, points: spline_points, highs, lows } = &mut scratch;
        self.fetch_into(&mut st.scene.points, st.scene.time.now_ticks(), fetched);
        let runs_len = Self::split_by_null_gaps(&st.scene.points, fetched, runs);

        let mode = self.geometry_visibility;
        self.auto_geometries.begin();
        let mut segment_i = 0usize;
        for segment in runs[..runs_len].iter() {
            let mut has_paths = false;
            let mut is_segment_empty = true;
            // a segment of a single point has no line, see AutoGeometryVisibility::keep_visible
            let mut segment_points = 0;
            let mut segment_geometry: Option<(GeomId, Option<GeomId>)> = None;
            let mut vectors: Option<[VectorManager; 4]> = None;
            let points = &mut st.scene.points;
            let smoothness = self.line_smoothness;
            Self::spline_of(points, segment, smoothness, &no_stack, |p: &Point| p.y, spline_points, highs);
            Self::spline_of(points, segment, smoothness, &no_stack, |p: &Point| p.w, spline_points, lows);
            for (high, low) in highs.iter().zip(lows.iter()) {
                if !has_paths {
                    has_paths = true;
                    vectors = Some(self.attach_range_segment_paths(segment_i, st, actual_zindex, animation));
                }
                let sc = &mut st.scene;
                is_segment_empty = false;
                let pid = high.target;
                let point = &mut sc.points[pid];
                let (point_x, point_y, point_w, point_id) = (point.x, point.y, point.w, point.id);
                let is_visual_new = point.visual.is_none();
                let px = |v: f64| secondary_scale.to_pixels(v);
                let py = |v: f64| primary_scale.to_pixels(v);
                let set_segment = |sg: &mut Segment, d: &BezierData, ys: Option<f32>| {
                    sg.set_xi(px(d.x0));
                    sg.set_xm(px(d.x1));
                    sg.set_xj(px(d.x2));
                    sg.set_yi(ys.unwrap_or_else(|| py(d.y0)));
                    sg.set_ym(ys.unwrap_or_else(|| py(d.y1)));
                    sg.set_yj(ys.unwrap_or_else(|| py(d.y2)));
                };
                if !self.is_visible {
                    // CollapseInvisibleLinePoint
                    let hg = point.visual.take();
                    if let Some(hg) = hg {
                        let lg = point.visual_low.take().unwrap();
                        let hs = point.segment.take().unwrap();
                        let ls = point.segment_low.take().unwrap();
                        let high_y = py(point_y);
                        let low_y = py(point_w);
                        let mid_y = (high_y + low_y) * 0.5;
                        let x = px(point_x);
                        for g in [hg, lg] {
                            let gm = &mut sc.geoms[g];
                            gm.set_x(x);
                            gm.set_y(mid_y);
                            gm.set_opacity(0.0);
                            gm.remove_on_completed = true;
                        }
                        set_segment(&mut sc.segments[hs], high, Some(mid_y));
                        set_segment(&mut sc.segments[ls], low, Some(mid_y));
                    }
                    cleanup.clean(&mut sc.points[pid]);
                    continue;
                }
                if is_visual_new {
                    // EnsureVisualForPoint: both markers and segments start at the band's middle
                    let x = px(point_x);
                    let high_y = py(point_y);
                    let low_y = py(point_w);
                    let mid_y = (high_y + low_y) * 0.5;
                    let kind = self.marker.unwrap_or(Kind::Circle);
                    let hg = sc.geom(kind);
                    let lg = sc.geom(kind);
                    let mut hs = Segment::new();
                    let mut ls = Segment::new();
                    for g in [hg, lg] {
                        let gm = &mut sc.geoms[g];
                        gm.set_x(x);
                        gm.set_y(mid_y);
                        gm.set_width(0.0);
                        gm.set_height(0.0);
                    }
                    set_segment(&mut hs, high, Some(mid_y));
                    set_segment(&mut ls, low, Some(mid_y));
                    // OnPointCreated -> SetDefaultPointTransitions
                    sc.animate_all(hg, animation);
                    sc.animate_all(lg, animation);
                    hs.animate_all(animation);
                    ls.animate_all(animation);
                    let hs = sc.add_segment(hs);
                    let ls = sc.add_segment(ls);
                    let point = &mut sc.points[pid];
                    point.visual = Some(hg);
                    point.visual_low = Some(lg);
                    point.segment = Some(hs);
                    point.segment_low = Some(ls);
                }
                let point = &sc.points[pid];
                let hg = point.visual.unwrap();
                let lg = point.visual_low.unwrap();
                let hs = point.segment.unwrap();
                let ls = point.segment_low.unwrap();
                let segment_id = point.entity_index;
                self.auto_geometries.apply(sc, Some(hg), mode);
                self.auto_geometries.apply(sc, Some(lg), mode);
                self.ever_fetched.add(point_id, pid);
                if let Some(p) = self.geometry_fill {
                    sc.paints[p].add_geometry(hg);
                    sc.paints[p].add_geometry(lg);
                }
                if let Some(p) = self.geometry_stroke {
                    sc.paints[p].add_geometry(hg);
                    sc.paints[p].add_geometry(lg);
                }
                sc.segments[hs].id = segment_id;
                sc.segments[ls].id = segment_id;
                let animated_as_new = is_visual_new && !is_first_draw;
                let v = vectors.as_mut().unwrap();
                if self.stroke.is_some() {
                    v[0].add_consecutive_segment(sc, hs, animated_as_new);
                    v[1].add_consecutive_segment(sc, ls, animated_as_new);
                }
                if self.fill.is_some() {
                    v[2].add_consecutive_segment(sc, hs, animated_as_new);
                    v[3].add_consecutive_segment(sc, ls, animated_as_new);
                }
                set_segment(&mut sc.segments[hs], high, None);
                set_segment(&mut sc.segments[ls], low, None);
                for (g, s) in [(hg, hs), (lg, ls)] {
                    let (xj, yj) = (sc.segments[s].xj, sc.segments[s].yj);
                    let gm = &mut sc.geoms[g];
                    gm.x.copy_from(&xj);
                    gm.y.copy_from(&yj);
                }
                for g in [hg, lg] {
                    let gm = &mut sc.geoms[g];
                    gm.set_translate(Pt::new(-hgs, -hgs));
                    gm.set_width(gs);
                    gm.set_height(gs);
                    gm.remove_on_completed = false;
                }
                let x = px(point_x);
                let high_y = py(point_y);
                let low_y = py(point_w);
                let min_y = high_y.min(low_y);
                let band_h = (high_y - low_y).abs();
                let point = &mut sc.points[pid];
                let mut ha = crate::hover::Area::rect(point.hover_area);
                ha.set_dimensions(x - uwx * 0.5, min_y, uwx, band_h).center_x_tooltip().start_y_tooltip();
                point.hover_area = Some(crate::hover::Area::Rect(ha));
                cleanup.clean(point);
                self.auto_geometries.add(x, 0.0, false);
                self.on_point_measured(sc, pid);
                segment_points += 1;
                segment_geometry = Some((hg, Some(lg)));
            }
            if segment_points == 1 {
                self.keep_segment_geometry_visible(&mut st.scene, segment_geometry);
            }
            self.add_geometry_tasks(st, actual_zindex);
            if !is_segment_empty {
                segment_i += 1;
            }
            if let Some(v) = vectors.as_mut() {
                for m in v.iter_mut() {
                    m.trim_tail(&mut st.scene);
                }
            }
        }
        self.cleanup_orphan_range_paths(&mut st.scene, segment_i);
        self.scratch = scratch;
        // the geometries that were measured before the visibility changed take the new opacity
        self.end_auto_geometries(&mut st.scene, false);
        self.collect_points(&mut st.scene, cleanup, &primary_scale, &secondary_scale);
    }

    /// CoreRangeLineSeries.AttachSegmentPaths: the vector managers of the high stroke, the low stroke, the band's
    /// high commands and the band's low commands.
    fn attach_range_segment_paths(
        &mut self,
        segment_i: usize,
        st: &mut ChartState,
        actual_zindex: f64,
        animation: Anim,
    ) -> [VectorManager; 4] {
        let sc = &mut st.scene;
        let mut is_new = false;
        for (list, kind) in [
            (&mut self.stroke_paths, Kind::Vector),
            (&mut self.low_stroke_paths, Kind::Vector),
            (&mut self.fill_paths, Kind::Band),
        ] {
            if segment_i >= list.len() {
                is_new = true;
                let g = sc.geom(kind);
                sc.geoms[g].closing = Closing::NotClosed;
                list.push(g);
            }
            sc.geoms[list[segment_i]].valid = false;
        }
        let high = self.stroke_paths[segment_i];
        let low = self.low_stroke_paths[segment_i];
        let band = self.fill_paths[segment_i];
        if let Some(fill) = self.fill {
            sc.paints[fill].add_geometry(band);
            st.canvas.add_task(fill, ZONE_DRAW_MARGIN);
            sc.paints[fill].zindex = actual_zindex + 0.1;
            if is_new {
                sc.animate_all(band, animation);
            }
        }
        if let Some(stroke) = self.stroke {
            sc.paints[stroke].add_geometry(high);
            sc.paints[stroke].add_geometry(low);
            st.canvas.add_task(stroke, ZONE_DRAW_MARGIN);
            sc.paints[stroke].zindex = actual_zindex + 0.2;
            if is_new {
                sc.animate_all(high, animation);
                sc.animate_all(low, animation);
            }
        }
        let opacity = if self.is_visible { 1.0 } else { 0.0 };
        sc.geoms[high].set_opacity(opacity);
        sc.geoms[low].set_opacity(opacity);
        sc.geoms[band].set_opacity(opacity);
        [VectorManager::new(high), VectorManager::new(low), VectorManager::new(band), VectorManager::new_low(band)]
    }

    fn cleanup_orphan_range_paths(&mut self, sc: &mut Scene, segment_i: usize) {
        let max_segment = self.stroke_paths.len().max(self.low_stroke_paths.len()).max(self.fill_paths.len());
        let mut i = max_segment as i64 - 1;
        while i >= segment_i as i64 {
            let iu = i as usize;
            for low in [false, true] {
                let list = if low { &mut self.low_stroke_paths } else { &mut self.stroke_paths };
                if iu < list.len() {
                    let p = list.remove(iu);
                    if let Some(s) = self.stroke {
                        sc.paints[s].remove_geometry(p);
                    }
                    sc.geoms[p].commands.clear();
                }
            }
            if iu < self.fill_paths.len() {
                let p = self.fill_paths.remove(iu);
                if let Some(f) = self.fill {
                    sc.paints[f].remove_geometry(p);
                }
                sc.geoms[p].commands.clear();
                sc.geoms[p].low_commands.clear();
            }
            i -= 1;
        }
    }

    /// CoreRangeLineSeries.SoftDeleteOrDisposePoint: both markers collapse to the band's middle.
    fn soft_delete_range_line_point(&mut self, sc: &mut Scene, pid: PointId, primary: &Scaler, secondary: &Scaler) {
        let point = &sc.points[pid];
        let Some(hg) = point.visual else { return };
        let lg = point.visual_low.unwrap();
        let hs = point.segment.unwrap();
        let ls = point.segment_low.unwrap();
        let x = secondary.to_pixels(point.x);
        let high_y = primary.to_pixels(point.y);
        let low_y = primary.to_pixels(point.w);
        let mid_y = (high_y + low_y) * 0.5;
        for g in [hg, lg] {
            let gm = &mut sc.geoms[g];
            let w = gm.width();
            gm.set_x(x + w * 0.5);
            let h = gm.height();
            gm.set_y(mid_y + h * 0.5);
            gm.set_height(0.0);
            gm.set_width(0.0);
            gm.set_opacity(0.0);
            gm.remove_on_completed = true;
        }
        let remove = |cmds: &mut Vec<SegmentId>, s: SegmentId| {
            if let Some(i) = cmds.iter().position(|&c| c == s) {
                cmds.remove(i);
            }
        };
        for &path in self.stroke_paths.iter() {
            remove(&mut sc.geoms[path].commands, hs);
        }
        for &path in self.low_stroke_paths.iter() {
            remove(&mut sc.geoms[path].commands, ls);
        }
        for &path in self.fill_paths.iter() {
            remove(&mut sc.geoms[path].commands, hs);
            remove(&mut sc.geoms[path].low_commands, ls);
        }
        self.dispose_point(&sc.points[pid]);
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
        let cs = |p: &mut Point| stack.map(|(st, pos)| st.get_stack(p, pos).cumulative_start).unwrap_or(0.0);
        let uwx = Self::unit_width_x(&secondary_scale, x, gs);
        // MarkerHoverArea: the geometry's stroke and the hover state's scale
        let marker = (self.paint_thickness(&st.scene, self.geometry_stroke), self.hover_scale());

        let mut cleanup = Cleanup::for_points(&self.ever_fetched, &mut st.scene.points);
        let mut scratch = std::mem::take(&mut self.scratch);
        let LineScratch { fetched, runs, .. } = &mut scratch;
        self.fetch_into(&mut st.scene.points, st.scene.time.now_ticks(), fetched);
        let runs_len = Self::split_by_null_gaps(&st.scene.points, fetched, runs);

        let mode = self.geometry_visibility;
        self.auto_geometries.begin();
        let mut segment_i = 0usize;
        for segment in runs[..runs_len].iter() {
            let mut has_paths = false;
            let mut is_segment_empty = true;
            // a segment of a single point has no line, see AutoGeometryVisibility::keep_visible
            let mut segment_points = 0;
            let mut segment_geometry: Option<(GeomId, Option<GeomId>)> = None;
            let mut stroke_vector: Option<VectorManager> = None;
            let mut fill_vector: Option<VectorManager> = None;
            let (mut previous_primary, mut previous_secondary) = (0f64, 0f64);
            for &pid in segment.iter() {
                if !has_paths {
                    has_paths = true;
                    let (fv, sv) = self.attach_segment_paths(
                        segment_i,
                        st,
                        actual_zindex,
                        Some(pivot_px),
                        animation,
                        Kind::StepVector,
                    );
                    fill_vector = Some(fv);
                    stroke_vector = Some(sv);
                }
                let sc = &mut st.scene;
                is_segment_empty = false;
                let point = &mut sc.points[pid];
                let (px, py, point_id) = (point.x, point.y, point.id);
                let s = cs(point);
                let is_visual_new = point.visual.is_none();
                let dp = py + s - previous_primary;
                let ds = px - previous_secondary;
                if !self.is_visible {
                    // CollapseInvisibleStepLinePoint
                    if let Some(g) = point.visual.take() {
                        let sg = point.segment.take().unwrap();
                        let gm = &mut sc.geoms[g];
                        gm.set_x(secondary_scale.to_pixels(px));
                        gm.set_y(pivot_px);
                        gm.set_opacity(0.0);
                        gm.remove_on_completed = true;
                        let sm = &mut sc.segments[sg];
                        sm.set_xi(secondary_scale.to_pixels(px - ds));
                        sm.set_xj(secondary_scale.to_pixels(px));
                        sm.set_yi(pivot_px);
                        sm.set_yj(pivot_px);
                    }
                    cleanup.clean(&mut sc.points[pid]);
                    continue;
                }
                if is_visual_new {
                    // EnsureStepLineVisualForPoint
                    let g = sc.geom(self.marker.unwrap_or(Kind::Circle));
                    let gm = &mut sc.geoms[g];
                    gm.set_x(secondary_scale.to_pixels(px));
                    gm.set_y(pivot_px);
                    gm.set_width(0.0);
                    gm.set_height(0.0);
                    let mut sm = Segment::new();
                    sm.set_xi(secondary_scale.to_pixels(px - ds));
                    sm.set_xj(secondary_scale.to_pixels(px));
                    sm.set_yi(pivot_px);
                    sm.set_yj(pivot_px);
                    sc.animate_all(g, animation);
                    sm.animate_all(animation);
                    let sg = sc.add_segment(sm);
                    let point = &mut sc.points[pid];
                    point.visual = Some(g);
                    point.segment = Some(sg);
                }
                let point = &sc.points[pid];
                let g = point.visual.unwrap();
                let sg = point.segment.unwrap();
                let entity_index = point.entity_index;
                self.auto_geometries.apply(sc, Some(g), mode);
                self.give_geometry_svg(sc, g);
                self.ever_fetched.add(point_id, pid);
                if let Some(p) = self.geometry_fill {
                    sc.paints[p].add_geometry(g);
                }
                if let Some(p) = self.geometry_stroke {
                    sc.paints[p].add_geometry(g);
                }
                sc.segments[sg].id = entity_index;
                if self.fill.is_some() {
                    fill_vector.as_mut().unwrap().add_consecutive_segment(sc, sg, is_visual_new && !is_first_draw);
                }
                if self.stroke.is_some() {
                    stroke_vector.as_mut().unwrap().add_consecutive_segment(sc, sg, is_visual_new && !is_first_draw);
                }
                let sm = &mut sc.segments[sg];
                sm.set_xi(secondary_scale.to_pixels(px - ds));
                sm.set_xj(secondary_scale.to_pixels(px));
                sm.set_yi(primary_scale.to_pixels(py + s - dp));
                sm.set_yj(primary_scale.to_pixels(py + s));
                let (xj, yj) = (sm.xj, sm.yj);
                let gm = &mut sc.geoms[g];
                gm.x.copy_from(&xj);
                gm.y.copy_from(&yj);
                gm.set_translate(Pt::new(-hgs, -hgs));
                gm.set_width(gs);
                gm.set_height(gs);
                gm.remove_on_completed = false;
                let hx = secondary_scale.to_pixels(px);
                let hy = primary_scale.to_pixels(py + s);
                let point = &mut sc.points[pid];
                Self::line_hover_area(point, hx, hy, uwx, gs, marker);
                cleanup.clean(point);
                self.auto_geometries.add(hx, hy, false);
                self.on_point_measured(sc, pid);
                segment_points += 1;
                segment_geometry = Some((g, None));
                previous_primary = py + s;
                previous_secondary = px;
            }
            if segment_points == 1 {
                self.keep_segment_geometry_visible(&mut st.scene, segment_geometry);
            }
            self.add_geometry_tasks(st, actual_zindex);
            if !is_segment_empty {
                segment_i += 1;
            }
            if let Some(v) = fill_vector.as_mut() {
                v.trim_tail(&mut st.scene);
            }
            if let Some(v) = stroke_vector.as_mut() {
                v.trim_tail(&mut st.scene);
            }
        }
        self.scratch = scratch;
        self.cleanup_orphan_segment_paths(&mut st.scene, segment_i);
        // the geometries that were measured before the visibility changed take the new opacity
        self.end_auto_geometries(&mut st.scene, false);
        self.collect_points(&mut st.scene, cleanup, &primary_scale, &secondary_scale);
        self.geometry_svg_changed = false;
    }

    // ------------------------------------------------------------------------------------------ columns

    #[allow(clippy::too_many_arguments)]
    /// BarSeries.Invalidate with VerticalBarSeries / HorizontalBarSeries (and the range bars' layouts): column,
    /// row, stacked column, stacked row, range column and range row series.
    pub fn invalidate_bar(
        &mut self,
        st: &mut ChartState,
        ctx: &SeriesContext,
        index: usize,
        x: &Axis,
        y: &Axis,
        is_first_draw: bool,
    ) {
        let animation = st.animation;
        let horizontal = self.horizontal;
        // BeginMeasure: the primary axis is the value axis (Y for a column, X for a row)
        let (primary_axis, secondary_axis) = if horizontal { (x, y) } else { (y, x) };
        let secondary_scale = secondary_axis.next_scaler(st);
        let primary_scale = primary_axis.next_scaler(st);
        let previous_primary = primary_axis.actual_scaler(st);
        let previous_secondary = secondary_axis.actual_scaler(st);
        let (min_p, max_p) = if horizontal {
            (st.draw_margin_location.0, st.draw_margin_location.0 + st.draw_margin_size.0)
        } else {
            (st.draw_margin_location.1, st.draw_margin_location.1 + st.draw_margin_size.1)
        };
        let pivot = 0.0;
        let (pos, count) = ctx.bar_position(index, self);
        let helper = BarHelper::new(
            &secondary_scale,
            secondary_axis,
            primary_scale.to_pixels(pivot),
            min_p,
            max_p,
            self,
            pos,
            count,
        );
        let p_helper = BarHelper::new(
            &previous_secondary,
            secondary_axis,
            previous_primary.to_pixels(pivot),
            min_p,
            max_p,
            self,
            pos,
            count,
        );
        let stack = ctx.stack_of(index, self);
        let inverted = primary_axis.is_inverted;
        let data_labels_size = self.data_labels_size as f32;

        let mut cleanup = Cleanup::for_points(&self.ever_fetched, &mut st.scene.points);

        // InitializePaints
        let actual_zindex = if self.zindex == 0.0 { self.series_id as f64 } else { self.zindex };
        self.initialize_fill_and_stroke(st, actual_zindex);
        self.add_error_task(st, actual_zindex);
        let labels_paint = if self.show_data_labels { self.data_labels_paint } else { None };
        if let Some(p) = labels_paint {
            st.scene.paints[p].zindex = actual_zindex + 0.4; // SeriesGeometryStrokeZIndexOffset
            st.canvas.add_task(p, ZONE_DRAW_MARGIN);
        }
        let sc = &mut st.scene;
        let rx = self.rx as f32;
        let ry = self.ry as f32;
        let mut fetched = std::mem::take(&mut self.scratch.fetched);
        self.fetch_into(&mut sc.points, sc.time.now_ticks(), &mut fetched);
        for &pid in fetched.iter() {
            let point = &mut sc.points[pid];
            let (point_x, point_y, point_w, point_id) = (point.x, point.y, point.w, point.id);
            if point.empty || !self.is_visible {
                // CollapseEmptyVisual
                let secondary = secondary_scale.to_pixels(point_x);
                let c = secondary - helper.uwm + helper.cp;
                let (lx, ly) = if horizontal { (helper.p, c) } else { (c, helper.p) };
                if let Some(v) = point.visual.take() {
                    let vm = &mut sc.geoms[v];
                    vm.set_x(lx);
                    vm.set_y(ly);
                    if horizontal {
                        vm.set_width(0.0);
                        vm.set_height(helper.uw);
                    } else {
                        vm.set_width(helper.uw);
                        vm.set_height(0.0);
                    }
                    vm.remove_on_completed = true;
                }
                if let Some(l) = point.label.take() {
                    let lm = &mut sc.geoms[l];
                    lm.set_x(lx);
                    lm.set_y(ly);
                    lm.set_opacity(0.0);
                    lm.remove_on_completed = true;
                }
                cleanup.clean(point);
                continue;
            }
            // EnsureVisualForPoint
            let existing = point.visual;
            let visual = match existing {
                Some(v) => {
                    self.attach_error_visuals(sc, pid);
                    v
                }
                None => {
                    let (h, ss, pc) = if is_first_draw {
                        (&helper, &secondary_scale, &primary_scale)
                    } else {
                        (&p_helper, &previous_secondary, &previous_primary)
                    };
                    let c = ss.to_pixels(point_x) - h.uwm + h.cp;
                    let r = sc.geom(self.marker.unwrap_or(Kind::RoundRect));
                    let rm = &mut sc.geoms[r];
                    if self.range {
                        // the range bars enter at the middle of [low, high]
                        let mid = (pc.to_pixels(point_y) + pc.to_pixels(point_w)) * 0.5;
                        if horizontal {
                            rm.set_x(mid);
                            rm.set_y(c);
                            rm.set_width(0.0);
                            rm.set_height(h.uw);
                        } else {
                            rm.set_x(c);
                            rm.set_y(mid);
                            rm.set_width(h.uw);
                            rm.set_height(0.0);
                        }
                    } else if horizontal {
                        rm.set_x(h.p);
                        rm.set_y(c);
                        rm.set_width(0.0);
                        rm.set_height(h.uw);
                    } else {
                        rm.set_x(c);
                        rm.set_y(h.p);
                        rm.set_width(h.uw);
                        rm.set_height(0.0);
                    }
                    if rm.kind == Kind::RoundRect {
                        rm.set_border_radius(Pt::new(rx, ry));
                    }
                    // the error bars enter at the bar's center, at the pivot
                    self.create_error_visuals(sc, pid, c + h.uw * 0.5, h.p, animation);
                    sc.points[pid].visual = Some(r);
                    sc.animate_all(r, animation); // OnPointCreated
                    self.ever_fetched.add(point_id, pid);
                    self.attach_error_visuals(sc, pid);
                    r
                }
            };
            self.give_geometry_svg(sc, visual);
            if let Some(f) = self.fill {
                sc.paints[f].add_geometry(visual);
            }
            if let Some(s) = self.stroke {
                sc.paints[s].add_geometry(visual);
            }
            // MeasureBarLayout
            let primary = primary_scale.to_pixels(point_y);
            let secondary = secondary_scale.to_pixels(point_x);
            let c = secondary - helper.uwm + helper.cp;
            let value = point_y;
            let (lx, ly, lw, lh) = if self.range {
                let low = primary_scale.to_pixels(point_w);
                let m = if primary < low { primary } else { low }; // Math.Min(high, low)
                let size = (primary - low).abs();
                if horizontal {
                    (m, c, size, helper.uw)
                } else {
                    (c, m, helper.uw, size)
                }
            } else {
                let mut b = (primary - helper.p).abs();
                let mut cp = if horizontal {
                    if inverted {
                        if value > pivot {
                            primary
                        } else {
                            primary - b
                        }
                    } else if value > pivot {
                        primary - b
                    } else {
                        primary
                    }
                } else if inverted {
                    if value > pivot {
                        primary - b
                    } else {
                        primary
                    }
                } else if value > pivot {
                    primary
                } else {
                    primary - b
                };
                if let Some((stacker, pos)) = stack {
                    let sv = stacker.get_stack(&mut sc.points[pid], pos);
                    let (pi, pj) = if value >= 0.0 {
                        (primary_scale.to_pixels(sv.start), primary_scale.to_pixels(sv.end))
                    } else {
                        (primary_scale.to_pixels(sv.negative_start), primary_scale.to_pixels(sv.negative_end))
                    };
                    cp = pj;
                    b = pi - pj;
                }
                if horizontal {
                    (cp, c, b, helper.uw)
                } else {
                    (c, cp, helper.uw, b)
                }
            };
            let vm = &mut sc.geoms[visual];
            vm.set_x(lx);
            vm.set_y(ly);
            vm.set_width(lw);
            vm.set_height(lh);
            // VerticalBarSeries.MeasureErrorBars
            let xe = c + helper.uw * 0.5;
            // yi is the top (Y+) error and yj the bottom (Y-) one: convert values, pixel Y grows downwards
            self.measure_error_bars(sc, pid, |[xi, xj, yi, yj]| {
                let (ps, ss) = (&primary_scale, &secondary_scale);
                (
                    (xe, xe, ps.to_pixels(point_y + yi), ps.to_pixels(point_y - yj)),
                    (xe - ss.measure_in_pixels(xi), xe + ss.measure_in_pixels(xj), primary, primary),
                )
            });
            let vm = &mut sc.geoms[visual];
            if vm.kind == Kind::RoundRect {
                vm.set_border_radius(Pt::new(rx, ry));
            }
            vm.remove_on_completed = false;
            // the hover area: the category strip (the drawn bar with ExactMatch), the tooltip at the bar's end
            let auw = secondary_scale.measure_in_pixels(secondary_axis.unit_width);
            let point = &mut sc.points[pid];
            let mut ha = crate::hover::Area::rect(point.hover_area);
            if horizontal {
                ha.set_dimensions(lx, secondary - auw * 0.5, lw, auw).center_x_tooltip();
            } else {
                ha.set_dimensions(secondary - auw * 0.5, ly, auw, lh).center_x_tooltip();
            }
            if st.finding_strategy == crate::hover::FindingStrategy::ExactMatch {
                ha.set_dimensions(lx, ly, lw, lh).center_x_tooltip();
            }
            ha.sy = if value >= pivot { ly } else { ly + lh };
            if value < pivot {
                ha.is_less_than_pivot();
            }
            point.hover_area = Some(crate::hover::Area::Rect(ha));
            cleanup.clean(point);
            // MeasureDataLabel
            if let Some(paint) = labels_paint {
                let existing = point.label;
                let label = match existing {
                    Some(l) => l,
                    None => {
                        let l = sc.geom(Kind::Label);
                        let (vx, vy) = (sc.x(visual), sc.y(visual));
                        let lm = &mut sc.geoms[l];
                        lm.set_x(vx);
                        lm.set_y(vy);
                        lm.set_rotate(self.data_labels_rotation as f32);
                        lm.label_mut().max_width = self.data_labels_max_width as f32;
                        lm.animate_xy(animation);
                        sc.points[pid].label = Some(l);
                        l
                    }
                };
                sc.paints[paint].add_geometry(label);
                let text = self.data_label_text(&sc.points[pid], sc.time.now_ticks());
                let lm = &mut sc.geoms[label];
                lm.label_mut().text = text;
                lm.set_text_size(data_labels_size);
                lm.set_padding(self.data_labels_padding);
                sc.set_fill(label, Some(paint));
                if is_first_draw {
                    let lm = &mut sc.geoms[label];
                    lm.text_size.finish();
                    lm.x.finish();
                    lm.y.finish();
                    lm.rotate.finish();
                }
                let m = sc.measure(label);
                let position =
                    label_position(lx, ly, lw, lh, m, self.data_labels_position, horizontal, point_y > pivot);
                let lm = &mut sc.geoms[label];
                if let Some((tx, ty)) = self.data_labels_translate {
                    lm.set_translate(Pt::new(m.0 * tx, m.1 * ty));
                }
                lm.set_x(position.0);
                lm.set_y(position.1);
            }
            self.on_point_measured(sc, pid);
        }
        self.scratch.fetched = fetched;
        self.collect_points(sc, cleanup, &primary_scale, &secondary_scale);
        self.geometry_svg_changed = false;
    }

    /// InitializePaints of a bar or scatter series: the fill and the stroke join the canvas.
    pub(crate) fn initialize_fill_and_stroke(&self, st: &mut ChartState, actual_zindex: f64) {
        if let Some(f) = self.fill {
            st.scene.paints[f].zindex = actual_zindex + 0.1;
            st.canvas.add_task(f, ZONE_DRAW_MARGIN);
        }
        if let Some(s) = self.stroke {
            st.scene.paints[s].zindex = actual_zindex + 0.2;
            st.canvas.add_task(s, ZONE_DRAW_MARGIN);
        }
    }

    /// The data label of a point: DataLabelsFormatter, by default the primary value's ToString().
    pub(crate) fn data_label_text(&self, point: &Point, now: i64) -> String {
        match &self.data_labels_formatter {
            None if matches!(self.kind, SeriesKind::Financial | SeriesKind::BoxPlot) => self.candle_text(point, false),
            None => crate::expr::Val::Num(point.y).text().unwrap_or_default(),
            Some(t) => t.eval(&|h, m| self.point_name(point, h, m), now).unwrap_or_default(),
        }
    }

    /// Templates.Names for a chart point (the names a series template sees).
    pub fn point_name(&self, point: &Point, head: &str, member: Option<&str>) -> Result<Val, String> {
        let v = match head {
            "value" => Val::Num(point.y),
            "secondary" => Val::Num(point.x),
            "tertiary" => Val::Num(point.w),
            "quaternary" => Val::Num(point.quaternary()),
            "quinary" => Val::Num(point.quinary()),
            "index" => Val::Num(point.entity_index as f64),
            // ChartPoint.Empty (a null value's point) has no series
            "series" if point.id == 0 => Val::Null,
            "series" => self.name.as_deref().map(Val::str).unwrap_or(Val::Null),
            "model" => return self.model_member(point, member),
            "stacked" => {
                let stacked = point.stacked.as_deref().copied();
                return match (stacked, member) {
                    (None, _) => Ok(Val::Null),
                    (Some(sv), Some(m)) => sv.member(m),
                    (Some(_), None) => Err("'stacked' is an object".into()),
                };
            }
            _ => return Err(format!("the name '{head}' is not in the Rust port yet")),
        };
        match member {
            None => Ok(v),
            Some(m) => Err(format!("'{head}' has no member '{m}'")),
        }
    }

    /// `model` and its members (Templates.Member): the item of the point.
    fn model_member(&self, point: &Point, member: Option<&str>) -> Result<Val, String> {
        let i = point.entity_index as usize;
        let item = self.values.get(i);
        match item {
            Some(Item::Entity(e)) => match (&self.entities[*e].model, member) {
                (Model::Object(fields), Some(m)) => crate::expr::json_member(fields, m),
                (Model::Value(v), Some(m)) if m.eq_ignore_ascii_case("value") => {
                    Ok(v.map(Val::Num).unwrap_or(Val::Null))
                }
                (Model::Range(l, h), Some(m)) if m.eq_ignore_ascii_case("low") => {
                    Ok(l.map(Val::Num).unwrap_or(Val::Null))
                }
                (Model::Range(l, h), Some(m)) if m.eq_ignore_ascii_case("high") => {
                    let _ = l;
                    Ok(h.map(Val::Num).unwrap_or(Val::Null))
                }
                _ => Err("this model member is not in the Rust port yet".into()),
            },
            Some(Item::Plain(v)) if member.is_none() => Ok(v.map(Val::Num).unwrap_or(Val::Null)),
            _ => Err("this model is not in the Rust port yet".into()),
        }
    }

    fn soft_delete_bar_point(&mut self, sc: &mut Scene, pid: PointId, primary: &Scaler, secondary: &Scaler) {
        let point = &sc.points[pid];
        let Some(v) = point.visual else { return };
        let s = secondary.to_pixels(point.x);
        let mid = (primary.to_pixels(point.y) + primary.to_pixels(point.w)) * 0.5;
        let vm = &mut sc.geoms[v];
        if self.range {
            if self.horizontal {
                vm.set_x(mid);
                let h = vm.height();
                vm.set_y(s - h * 0.5);
                vm.set_width(0.0);
            } else {
                let w = vm.width();
                vm.set_x(s - w * 0.5);
                vm.set_y(mid);
                vm.set_height(0.0);
            }
        } else {
            let p = primary.to_pixels(0.0);
            if self.horizontal {
                vm.set_x(p);
                let h = vm.height();
                vm.set_y(s - h * 0.5);
                vm.set_width(0.0);
            } else {
                let w = vm.width();
                vm.set_x(s - w * 0.5);
                vm.set_y(p);
                vm.set_height(0.0);
                vm.remove_on_completed = true;
                Self::soft_delete_error_visuals(sc, pid, s - w * 0.5, p);
            }
        }
        sc.geoms[v].remove_on_completed = true;
        let point = &sc.points[pid];
        self.dispose_point(point);
        let Some(label) = point.label else { return };
        let lm = &mut sc.geoms[label];
        lm.set_text_size(1.0);
        lm.remove_on_completed = true;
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

        let mut cleanup = Cleanup::for_points(&self.ever_fetched, &mut st.scene.points);

        // InitializePaints
        let actual_zindex = if self.zindex == 0.0 { self.series_id as f64 } else { self.zindex };
        self.initialize_fill_and_stroke(st, actual_zindex);
        self.add_error_task(st, actual_zindex);
        let sc = &mut st.scene;
        // MarkerHoverArea: the series' stroke and the hover state's scale
        let marker_stroke = self.paint_thickness(sc, self.stroke);
        let hover_scale = self.hover_scale();
        let mut fetched = std::mem::take(&mut self.scratch.fetched);
        self.fetch_into(&mut sc.points, sc.time.now_ticks(), &mut fetched);
        for &pid in fetched.iter() {
            let point = &mut sc.points[pid];
            let (point_x, point_y, point_w, point_id) = (point.x, point.y, point.w, point.id);
            if point.empty || !self.is_visible {
                // CollapseEmptyVisual
                let px = x_scale.to_pixels(point_x);
                let py = y_scale.to_pixels(point_y);
                let hgs = base_gs * 0.5;
                if let Some(v) = point.visual.take() {
                    let vm = &mut sc.geoms[v];
                    vm.set_x(px - hgs);
                    vm.set_y(py - hgs);
                    vm.set_width(0.0);
                    vm.set_height(0.0);
                    vm.remove_on_completed = true;
                }
                cleanup.clean(point);
                continue;
            }
            // EnsureVisualForPoint
            let existing = point.visual;
            let visual = match existing {
                Some(v) => {
                    self.attach_error_visuals(sc, pid);
                    v
                }
                None => {
                    let (x0, y0) = (x_scale.to_pixels(point_x), y_scale.to_pixels(point_y));
                    let r = sc.geom(self.marker.unwrap_or(Kind::Circle));
                    let rm = &mut sc.geoms[r];
                    rm.set_x(x0);
                    rm.set_y(y0);
                    rm.set_width(0.0);
                    rm.set_height(0.0);
                    self.create_error_visuals(sc, pid, x0, y0, animation);
                    sc.points[pid].visual = Some(r);
                    sc.animate_all(r, animation); // OnPointCreated
                    self.ever_fetched.add(point_id, pid);
                    self.attach_error_visuals(sc, pid);
                    r
                }
            };
            self.give_geometry_svg(sc, visual);
            if let Some(f) = self.fill {
                sc.paints[f].add_geometry(visual);
            }
            if let Some(s) = self.stroke {
                sc.paints[s].add_geometry(visual);
            }
            // MeasureScatterLayout
            let data_x = x_scale.to_pixels(point_x);
            let data_y = y_scale.to_pixels(point_y);
            let mut gs = base_gs;
            if is_weighted {
                gs = (wm * (wmax - point_w) + self.scatter_geometry_size) as f32;
            }
            let hgs = gs * 0.5;
            let vm = &mut sc.geoms[visual];
            vm.set_x(data_x - hgs);
            vm.set_y(data_y - hgs);
            vm.set_width(gs);
            vm.set_height(gs);
            // yi is the top (Y+) error and yj the bottom (Y-) one: convert values, pixel Y grows downwards
            self.measure_error_bars(sc, pid, |[xi, xj, yi, yj]| {
                (
                    (data_x, data_x, y_scale.to_pixels(point_y + yi), y_scale.to_pixels(point_y - yj)),
                    (data_x - x_scale.measure_in_pixels(xi), data_x + x_scale.measure_in_pixels(xj), data_y, data_y),
                )
            });
            sc.geoms[visual].remove_on_completed = false;
            let point = &mut sc.points[pid];
            let mut ha = crate::hover::Area::rect(point.hover_area);
            let (lx, ly) = (data_x - hgs, data_y - hgs);
            ha.set_marker(lx + gs * 0.5, ly + gs * 0.5, gs, gs, marker_stroke, hover_scale);
            ha.set_dimensions(lx, ly, gs, gs).center_x_tooltip().center_y_tooltip();
            point.hover_area = Some(crate::hover::Area::Rect(ha));
            cleanup.clean(point);
            self.on_point_measured(sc, pid);
        }
        self.scratch.fetched = fetched;
        self.collect_points(sc, cleanup, &y_scale, &x_scale);
        self.geometry_svg_changed = false;
    }

    fn soft_delete_scatter_point(&mut self, sc: &mut Scene, pid: PointId, primary: &Scaler, secondary: &Scaler) {
        let point = &sc.points[pid];
        let Some(v) = point.visual else { return };
        let x = secondary.to_pixels(point.x);
        let y = primary.to_pixels(point.y);
        let vm = &mut sc.geoms[v];
        vm.set_x(x);
        vm.set_y(y);
        vm.set_height(0.0);
        vm.set_width(0.0);
        vm.remove_on_completed = true;
        Self::soft_delete_error_visuals(sc, pid, x, y);
        self.dispose_point(&sc.points[pid]);
    }

    /// ChartElement.RemoveOldPaints.
    pub fn remove_old_paints(&mut self, st: &mut ChartState) {
        for p in std::mem::take(&mut self.deleting) {
            st.canvas.remove_task(p);
            st.scene.paints[p].release_canvas();
        }
    }

    /// CartesianSeries.SoftDeleteOrDispose (+ CoreLineSeries'): the points go, the paints leave the canvas.
    pub fn soft_delete_or_dispose(&mut self, st: &mut ChartState, x: Option<&Axis>, y: Option<&Axis>) {
        match self.kind {
            SeriesKind::Treemap => return self.soft_delete_treemap(st),
            SeriesKind::Sankey => return self.soft_delete_sankey(st),
            _ => {}
        }
        let secondary = x.map(|a| a.next_scaler(st)).unwrap_or_else(Scaler::default_scaler);
        let primary = y.map(|a| a.next_scaler(st)).unwrap_or_else(Scaler::default_scaler);
        let points: Vec<PointId> = self.ever_fetched.values().copied().collect();
        for &p in points.iter() {
            self.soft_delete_point(&mut st.scene, p, &primary, &secondary);
        }
        for p in self.paints() {
            st.canvas.remove_task(p);
            st.scene.paints[p].release_canvas();
        }
        for p in points {
            self.ever_fetched.remove(&st.scene.points[p].id);
        }
    }
}

/// LineSplineMath.ComputeSegment, with the stack offsets of the four points.
fn compute_segment(
    previous: &SplinePoint,
    current: &SplinePoint,
    next: &SplinePoint,
    after_next: &SplinePoint,
    smoothness: f32,
) -> BezierData {
    let (px, py, pys) = (previous.x, previous.y, previous.cs);
    let (cx, cy, cys) = (current.x, current.y, current.cs);
    let (nx, ny, nys) = (next.x, next.y, next.cs);
    let (ax, ay, nnys) = (after_next.x, after_next.y, after_next.cs);
    let two = 2.0f32 as f64;
    let xc1 = (px + cx) / two;
    let yc1 = (py + pys + cy + cys) / two;
    let xc2 = (cx + nx) / two;
    let yc2 = (cy + cys + ny + nys) / two;
    let xc3 = (nx + ax) / two;
    let yc3 = (ny + nys + ay + nnys) / two;
    let len1 = ((cx - px) * (cx - px) + (cy + cys - (py + pys)) * (cy + cys - (py + pys))).sqrt() as f32;
    let len2 = ((nx - cx) * (nx - cx) + (ny + nys - (cy + cys)) * (ny + nys - (cy + cys))).sqrt() as f32;
    let len3 = ((ax - nx) * (ax - nx) + (ay + nnys - (ny + nys)) * (ay + nnys - (ny + nys))).sqrt() as f32;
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
        target: next.id,
        x0: xm1 + (xc2 - xm1) * s + cx - xm1,
        y0: ym1 + (yc2 - ym1) * s + cy + cys - ym1,
        x1: xm2 + (xc2 - xm2) * s + nx - xm2,
        y1: ym2 + (yc2 - ym2) * s + ny + nys - ym2,
        x2: nx,
        y2: ny + nys,
    }
}

/// The shared paint of a pointStyle color (None when the text is not a color): PointStyles.s_paints, one
/// SolidColorPaint per color text, kept by the chart's scene (see `Scene::style_paints`).
fn style_paint(sc: &mut Scene, color: &str) -> Option<PaintId> {
    if let Some((_, p)) = sc.style_paints.iter().find(|(k, _)| k == color) {
        return Some(*p);
    }
    let p = sc.add_paint(Paint::solid(crate::spec::parse_color(color).ok()?, 1.0));
    sc.style_paints.push((color.to_string(), p));
    Some(p)
}

/// CartesianSeries.GetLabelPosition.
#[allow(clippy::too_many_arguments)]
pub(crate) fn label_position(
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    size: (f32, f32),
    position: LabelsPosition,
    horizontal: bool,
    greater_than_pivot: bool,
) -> (f32, f32) {
    let middle_x = (x + x + width) * 0.5;
    let middle_y = (y + y + height) * 0.5;
    let top = (middle_x, y - size.1 * 0.5);
    let bottom = (middle_x, y + height + size.1 * 0.5);
    let left = (x - size.0 * 0.5, middle_y);
    let right = (x + width + size.0 * 0.5, middle_y);
    match position {
        LabelsPosition::Middle => (middle_x, middle_y),
        LabelsPosition::Top => top,
        LabelsPosition::Bottom => bottom,
        LabelsPosition::Left => left,
        LabelsPosition::Right => right,
        LabelsPosition::End => match (horizontal, greater_than_pivot) {
            (true, true) => right,
            (true, false) => left,
            (false, true) => top,
            (false, false) => bottom,
        },
        LabelsPosition::Start => match (horizontal, greater_than_pivot) {
            (true, true) => left,
            (true, false) => right,
            (false, true) => bottom,
            (false, false) => top,
        },
    }
}

/// BarMeasureHelper.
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
