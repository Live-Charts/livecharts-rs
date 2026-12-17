//! The drawn side: geometries (LiveChartsCore/Drawing + SkiaSharpView/Drawing/Geometries), segments, paints
//! (Paint + SkiaPaint + SolidColorPaint + DrawnTask), the motion canvas and its frame (CoreMotionCanvas.DrawFrame,
//! CanvasZone) and the drawing context (SkiaSharpDrawingContext), recording into buffer v2.

use crate::motion::{Anim, Background, Color, Motion, Padding, Pt, Transitions};
use crate::netset::NetMap;
use crate::path::SvgPath;
use crate::program::Program;
use crate::recorder::{verb, PaintState, Recorder};
use crate::scene::{GeomId, Keys, Marker, PaintId, Scene, SegmentId};
use crate::text::{self, BlobArray};
use std::rc::Rc;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Align {
    Start,
    Middle,
    End,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Line,
    Label,
    Circle,
    /// StarGeometry, DiamondGeometry and HeartGeometry: a static SVG path (SVGPoints) fitted to the bounds.
    Star,
    Diamond,
    Heart,
    /// VariableSVGPathGeometry: its own SVG path ([`KindState::Svg`]) fitted to the bounds.
    Svg,
    /// The spec's DrawnGeometry (oracle Ext.Geometries.cs): a C# class deriving BoundedDrawnGeometry, as drawing
    /// commands ([`KindState::Drawn`]).
    Drawn,
    RoundRect,
    /// RectangleGeometry (the draw margin frame).
    Rect,
    /// CubicBezierAreaGeometry.
    Vector,
    /// StepLineAreaGeometry.
    StepVector,
    /// CubicBezierBandGeometry (a range line's band: the high curve, then the low curve backwards).
    Band,
    /// StackLayout (CoreStackLayout).
    Stack,
    /// TableLayout (CoreTableLayout).
    Table,
    /// Container (BaseContainer with a RectangleGeometry or a PopUpGeometry shape).
    Container,
    /// AbsoluteLayout (CoreAbsoluteLayout: the children where they are).
    Absolute,
    /// PopUpGeometry (the default tooltip's shape).
    PopUp,
    /// DoughnutGeometry (a pie slice; its own motion properties in [`DoughnutState`]).
    Doughnut,
    /// CandlestickGeometry (Open, Close and Low in [`KindState::Values`]).
    Candlestick,
    /// OhlcGeometry (Open, Close and Low in [`KindState::Values`]).
    Ohlc,
    /// BoxGeometry (Third, First, Min and Median in [`KindState::Values`]).
    BoxPlot,
    /// ColoredRectangleGeometry (its Color in [`KindState::Color`]).
    ColoredRect,
    /// SankeyRibbonGeometry (its ends in [`KindState::Ribbon`]): a band between two vertical spans, the edges
    /// cubic curves with their control points at the middle X. Its Color stays LvcColor.Empty (the paint's color):
    /// the link and node color mappers are functions, not in the spec.
    Ribbon,
    /// NeedleGeometry (an angular gauge's needle): its Radius is the height motion (Measure is (Width, Radius)),
    /// its TransformOrigin (0, 0).
    Needle,
    /// ArcGeometry (an angular gauge's ticks arc): CenterX, CenterY, StartAngle and SweepAngle in
    /// [`KindState::OpenArc`] (plain properties, not animated).
    OpenArc,
    /// LandAreaGeometry: a map's land contour (or the globe's disc), a path the map builds when it measures
    /// ([`KindState::Land`]).
    Land,
}

/// The recorder's per-frame path key of a land geometry (CommandBuffer.Path caches an SKPath per frame by its
/// identity: a land drawn by its fill and its stroke is defined once).
const LAND_PATH_KEY: u32 = 0x8000_0000;

/// The indexes of BaseCandlestickGeometry's own motion properties in [`KindState::Values`].
pub const OPEN: usize = 0;
/// The indexes of BaseSankeyRibbonGeometry's own motion properties in [`KindState::Ribbon`].
pub const SOURCE_X: usize = 0;
pub const SOURCE_Y0: usize = 1;
pub const SOURCE_Y1: usize = 2;
pub const TARGET_X: usize = 3;
pub const TARGET_Y0: usize = 4;
pub const TARGET_Y1: usize = 5;
pub const CLOSE: usize = 1;
pub const LOW: usize = 2;
/// The indexes of BaseBoxGeometry's own motion properties in [`KindState::Values`].
pub const THIRD: usize = 0;
pub const FIRST: usize = 1;
pub const MIN: usize = 2;
pub const MEDIAN: usize = 3;

/// BaseDoughnutGeometry's motion properties (indexes of [`DoughnutState::m`]), in their declaration order.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum DProp {
    CenterX = 0,
    CenterY = 1,
    StartAngle = 2,
    SweepAngle = 3,
    PushOut = 4,
    InnerRadius = 5,
    CornerRadius = 6,
}

/// A DoughnutGeometry's own state (in its geometry's [`KindState`]).
pub struct DoughnutState {
    pub m: [Motion<f32>; 7],
    pub inverted_corner_radius: bool,
}

/// ContainerOrientation.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Orientation {
    Horizontal,
    Vertical,
}

/// CoreStackLayout's state.
pub struct StackState {
    pub children: Vec<GeomId>,
    pub orientation: Orientation,
    pub v_align: Align,
    pub h_align: Align,
    pub max_width: f64,
    pub max_height: f64,
}

/// CoreTableLayout.TableCell.
pub struct TableCell {
    pub row: i32,
    pub column: i32,
    pub drawable: GeomId,
    pub v_align: Option<Align>,
    pub h_align: Option<Align>,
}

/// CoreTableLayout's state: the rows in the dictionary's order, each with its cells in their dictionary's order.
pub struct TableState {
    pub rows: Vec<(i32, Vec<TableCell>)>,
    pub h_align: Align,
    pub v_align: Align,
    max_row: i32,
    max_column: i32,
    /// _measuredSizes, (maxRow + 2) x (maxColumn + 2), row major.
    sizes: Vec<(f32, f32)>,
}

impl TableState {
    /// CoreTableLayout.AddChild.
    pub fn add_child(&mut self, child: GeomId, row: i32, column: i32, h: Option<Align>, v: Option<Align>) {
        let cell = TableCell { row, column, drawable: child, v_align: v, h_align: h };
        let r = match self.rows.iter().position(|(k, _)| *k == row) {
            Some(i) => i,
            None => {
                self.rows.push((row, Vec::new()));
                self.rows.len() - 1
            }
        };
        let cells = &mut self.rows[r].1;
        // r[column] = cell: a replaced key keeps its slot
        match cells.iter().position(|c| c.column == column) {
            Some(i) => cells[i] = cell,
            None => cells.push(cell),
        }
        if row > self.max_row {
            self.max_row = row;
        }
        if column > self.max_column {
            self.max_column = column;
        }
    }
}

/// BaseContainer's state: its content and its shape (a RectangleGeometry, or a PopUpGeometry).
pub struct ContainerState {
    pub content: Option<GeomId>,
    pub shape: GeomId,
}

/// The drawn layouts (Layout subclasses).
pub enum LayoutState {
    Stack(StackState),
    Table(TableState),
    Container(ContainerState),
    /// CoreAbsoluteLayout's children, Width and Height (double.MaxValue unless set: they bound its measure).
    Absolute(AbsoluteState),
}

/// CoreAbsoluteLayout's state.
pub struct AbsoluteState {
    pub children: Vec<GeomId>,
    pub width: f64,
    pub height: f64,
}

/// PopUpGeometry's settings.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct PopUpState {
    pub wedge: f64,
    pub wedge_thickness: f64,
    pub border_radius: f64,
    pub placement: Placement,
}

/// PopUpPlacement.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Placement {
    Top,
    Bottom,
    Left,
    Right,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Closing {
    NotClosed,
    CloseToPivot,
}

/// LabelGeometry's non-motion state and its blob cache.
pub struct LabelState {
    pub text: String,
    pub h_align: Align,
    pub v_align: Align,
    pub lines_alignment: Align,
    pub paint: Option<PaintId>,
    pub max_width: f32,
    /// BaseLabelGeometry.Background (LvcColor.Empty until set: then a rectangle is drawn under the text).
    pub background: Motion<Background>,
    /// The laid-out text, shared with the callers that measure and draw it: `Rc` because it is immutable once
    /// built and holds no scene ids (a cache, not a part of the scene graph).
    blobs: Option<Rc<BlobArray>>,
    key: Option<(String, u32, [u32; 4], u32)>,
    prev_paint: Option<PaintId>,
    /// The spec's DrawnLabelGeometry ("dataLabel": {"draw": [...]}): drawn by a program instead of as text.
    pub program: Option<Rc<Program>>,
}

/// One geometry. The motion properties of every kind live here; a kind only reads its own.
pub struct Geom {
    /// The transitions its motion properties use.
    pub transitions: Transitions,
    /// The engine call's time (CoreMotionCanvas.ElapsedMilliseconds), handed over by the scene ([`crate::scene::Timed`]).
    pub now: i64,
    pub kind: Kind,
    pub valid: bool,
    pub remove_on_completed: bool,
    pub has_transform: bool,
    pub x: Motion<f32>,
    pub y: Motion<f32>,
    pub opacity: Motion<f32>,
    pub rotate: Motion<f32>,
    pub stroke_thickness: Motion<f32>,
    pub width: Motion<f32>,
    pub height: Motion<f32>,
    pub x1: Motion<f32>,
    pub y1: Motion<f32>,
    pub pivot: Motion<f32>,
    pub text_size: Motion<f32>,
    pub origin: Motion<Pt>,
    pub translate: Motion<Pt>,
    pub scale: Motion<Pt>,
    pub skew: Motion<Pt>,
    pub border_radius: Motion<Pt>,
    pub padding: Motion<Padding>,
    /// IDrawnElement.DropShadow (a motion property of geometries and labels), created when it is first set: until
    /// then it is null and keeps only its transition (few elements ever have a shadow).
    drop_shadow: Option<Box<Motion<Option<Shadow>>>>,
    /// The transition (index) of the drop shadow, kept until the shadow is created.
    drop_shadow_anim: u8,
    /// The state only the geometry's kind has.
    pub state: KindState,
    pub commands: Vec<SegmentId>,
    /// IBandVectorGeometry.LowCommands.
    pub low_commands: Vec<SegmentId>,
    pub closing: Closing,
    /// IDrawnElement.Parent: X and Y are relative to it (the layouts set it when they draw). Not traced by the
    /// collector (a weak reference): a collected parent counts as none.
    parent: Option<GeomId>,
    /// DrawnGeometry.Fill / Stroke: the element's own paints (a label's Fill is its Paint, in `label`).
    pub fill: Option<PaintId>,
    pub stroke: Option<PaintId>,
    /// BaseLineGeometry.IsRelativeToLocation: X1 and Y1 are relative to X and Y.
    pub relative: bool,
    /// Animatable._statesTracker: the visual states active on the element.
    pub states: Option<Box<crate::states::StatesTracker>>,
}

/// The state only one kind of geometry has, boxed, so a geometry carries one pointer (and a tag) for all of them.
pub enum KindState {
    None,
    /// ArcGeometry's CenterX, CenterY, StartAngle and SweepAngle.
    OpenArc(Box<[f32; 4]>),
    /// LabelGeometry's text, paint and blob cache.
    Label(Box<LabelState>),
    /// The layouts' state (Stack, Table, Container kinds), set when the layout is created.
    Layout(Box<LayoutState>),
    /// PopUpGeometry's settings.
    PopUp(Box<PopUpState>),
    /// DoughnutGeometry's motion properties.
    Doughnut(Box<DoughnutState>),
    /// A candlestick's or an OHLC's Open, Close and Low ([`OPEN`]...), a box's Third, First, Min and Median
    /// ([`THIRD`]...).
    Values(Box<[Motion<f32>; 4]>),
    /// ColoredRectangleGeometry's Color (LvcColor.Empty until set).
    Color(Box<Motion<Color>>),
    /// A sankey ribbon's SourceX, SourceY0, SourceY1, TargetX, TargetY0 and TargetY1 ([`SOURCE_X`]...).
    Ribbon(Box<[Motion<f32>; 6]>),
    /// A land's path (LandAreaGeometry's base SKPath), in the recorder's verbs: MOVE, LINE, CLOSE, ADD_CIRCLE.
    Land(Box<Vec<f32>>),
    /// VariableSVGPathGeometry's path (null until the series or the spec sets SVGPath).
    Svg(Option<Rc<SvgPath>>),
    /// DrawnGeometry's program and variables.
    Drawn(Box<DrawnState>),
}

/// The spec's DrawnGeometry: its program (its SVGPath, the program's text) and its "vars", animatable numbers the
/// commands read by name (a C# geometry's own [MotionProperty] floats, outside its MotionProperties dictionary: a
/// geometry's SetTransition and CompleteTransition leave them alone).
#[derive(Default)]
pub struct DrawnState {
    pub program: Option<Rc<Program>>,
    pub vars: Vec<(String, Motion<f32>)>,
    /// The vars' own transition table (each FloatMotionProperty holds its Animation: the geometry's table is
    /// reset by its SetTransition, the vars keep theirs).
    pub transitions: Transitions,
}

/// A doughnut geometry's state, from its geometry's [`KindState`] (a field, so the other fields stay borrowable).
fn doughnut_of(state: &mut KindState) -> &mut DoughnutState {
    match state {
        KindState::Doughnut(d) => d,
        _ => panic!("a doughnut geometry"),
    }
}

impl Geom {
    pub fn new(kind: Kind) -> Geom {
        let label = kind == Kind::Label;
        Geom {
            kind,
            now: 0,
            transitions: Transitions::default(),
            valid: true,
            remove_on_completed: false,
            has_transform: false,
            x: Motion::new(0.0),
            y: Motion::new(0.0),
            opacity: Motion::new(1.0),
            rotate: Motion::new(0.0),
            stroke_thickness: Motion::new(1.0),
            width: Motion::new(0.0),
            height: Motion::new(0.0),
            x1: Motion::new(0.0),
            y1: Motion::new(0.0),
            pivot: Motion::new(0.0),
            text_size: Motion::new(11.0),
            // DrawnGeometry / BaseVectorGeometry: (0.5, 0.5); BaseLabelGeometry: not set, (0, 0); NeedleGeometry's
            // constructor: (0, 0)
            origin: Motion::new(if label || kind == Kind::Needle { Pt::new(0.0, 0.0) } else { Pt::new(0.5, 0.5) }),
            translate: Motion::new(Pt::new(0.0, 0.0)),
            scale: Motion::new(Pt::new(1.0, 1.0)),
            skew: Motion::new(Pt::new(1.0, 1.0)),
            border_radius: Motion::new(Pt::new(8.0, 8.0)),
            padding: Motion::new(Padding::all(0.0)),
            drop_shadow: None,
            drop_shadow_anim: 0,
            commands: Vec::new(),
            low_commands: Vec::new(),
            closing: Closing::NotClosed,
            parent: None,
            fill: None,
            stroke: None,
            relative: false,
            states: None,
            state: match kind {
                Kind::Label => KindState::Label(Box::new(LabelState {
                    text: String::new(),
                    h_align: Align::Middle,
                    v_align: Align::Middle,
                    lines_alignment: Align::Start,
                    paint: None,
                    max_width: f32::MAX,
                    background: Motion::new(Background::EMPTY),
                    blobs: None,
                    key: None,
                    prev_paint: None,
                    program: None,
                })),
                Kind::OpenArc => KindState::OpenArc(Box::new([0.0; 4])),
                Kind::PopUp => KindState::PopUp(Box::new(PopUpState {
                    wedge: 15.0,
                    wedge_thickness: 2.0,
                    border_radius: 10.0,
                    placement: Placement::Bottom,
                })),
                Kind::Doughnut => KindState::Doughnut(Box::new(DoughnutState {
                    m: std::array::from_fn(|_| Motion::new(0.0)),
                    inverted_corner_radius: false,
                })),
                Kind::Candlestick | Kind::Ohlc | Kind::BoxPlot => {
                    KindState::Values(Box::new(std::array::from_fn(|_| Motion::new(0.0))))
                }
                Kind::ColoredRect => KindState::Color(Box::new(Motion::new(Background::EMPTY.color))),
                Kind::Ribbon => KindState::Ribbon(Box::new(std::array::from_fn(|_| Motion::new(0.0)))),
                Kind::Land => KindState::Land(Box::default()),
                Kind::Svg => KindState::Svg(None),
                Kind::Drawn => KindState::Drawn(Box::default()),
                _ => KindState::None,
            },
        }
    }

    /// The objects this geometry keeps alive (the collector's edges).
    pub fn trace(&self, m: &mut Marker) {
        m.paint_opt(self.fill);
        m.paint_opt(self.stroke);
        if let KindState::Label(l) = &self.state {
            m.paint_opt(l.paint);
        }
        for &s in self.commands.iter().chain(self.low_commands.iter()) {
            m.segment(s);
        }
        match self.layout() {
            Some(LayoutState::Stack(s)) => s.children.iter().for_each(|&c| m.geom(c)),
            Some(LayoutState::Table(t)) => t.rows.iter().flat_map(|(_, r)| r.iter()).for_each(|c| m.geom(c.drawable)),
            Some(LayoutState::Container(c)) => {
                m.geom_opt(c.content);
                m.geom(c.shape);
            }
            Some(LayoutState::Absolute(a)) => a.children.iter().for_each(|&c| m.geom(c)),
            None => {}
        }
        if let Some(t) = &self.states {
            t.trace(m);
        }
    }

    pub fn is_layout(&self) -> bool {
        matches!(self.kind, Kind::Stack | Kind::Table | Kind::Container | Kind::Absolute)
    }

    /// The stack layout's state (panics for other kinds).
    pub fn stack_mut(&mut self) -> &mut StackState {
        match self.layout_mut() {
            Some(LayoutState::Stack(s)) => s,
            _ => panic!("not a stack layout"),
        }
    }

    pub fn table_mut(&mut self) -> &mut TableState {
        match self.layout_mut() {
            Some(LayoutState::Table(s)) => s,
            _ => panic!("not a table layout"),
        }
    }

    /// The container's shape.
    pub fn shape(&self) -> GeomId {
        match self.layout() {
            Some(LayoutState::Container(c)) => c.shape,
            _ => panic!("not a container"),
        }
    }

    pub fn set_content(&mut self, content: Option<GeomId>) {
        match self.layout_mut() {
            Some(LayoutState::Container(c)) => c.content = content,
            _ => panic!("not a container"),
        }
    }

    pub fn is_vector(&self) -> bool {
        matches!(self.kind, Kind::Vector | Kind::StepVector | Kind::Band)
    }

    // ---- motion accessors (getter/setter pairs of the generated properties; X and Y with the parent are
    // Scene::x and Scene::y)
    pub fn set_x(&mut self, v: f32) {
        self.x.set(v, self.now, &self.transitions, &mut self.valid)
    }
    pub fn set_y(&mut self, v: f32) {
        self.y.set(v, self.now, &self.transitions, &mut self.valid)
    }
    pub fn set_x1(&mut self, v: f32) {
        self.x1.set(v, self.now, &self.transitions, &mut self.valid)
    }
    pub fn set_y1(&mut self, v: f32) {
        self.y1.set(v, self.now, &self.transitions, &mut self.valid)
    }
    pub fn opacity(&mut self) -> f32 {
        self.opacity.get(self.now, &self.transitions, &mut self.valid)
    }
    pub fn set_opacity(&mut self, v: f32) {
        self.opacity.set(v, self.now, &self.transitions, &mut self.valid)
    }
    /// CompleteTransition(Opacity).
    pub fn complete_opacity_transition(&mut self) {
        self.opacity.finish();
    }
    pub fn width(&mut self) -> f32 {
        self.width.get(self.now, &self.transitions, &mut self.valid)
    }
    pub fn set_width(&mut self, v: f32) {
        self.width.set(v, self.now, &self.transitions, &mut self.valid)
    }
    pub fn height(&mut self) -> f32 {
        self.height.get(self.now, &self.transitions, &mut self.valid)
    }
    pub fn set_height(&mut self, v: f32) {
        self.height.set(v, self.now, &self.transitions, &mut self.valid)
    }
    pub fn set_pivot(&mut self, v: f32) {
        self.pivot.set(v, self.now, &self.transitions, &mut self.valid)
    }
    pub fn pivot(&mut self) -> f32 {
        self.pivot.get(self.now, &self.transitions, &mut self.valid)
    }
    pub fn set_text_size(&mut self, v: f32) {
        self.text_size.set(v, self.now, &self.transitions, &mut self.valid)
    }
    pub fn text_size(&mut self) -> f32 {
        self.text_size.get(self.now, &self.transitions, &mut self.valid)
    }
    pub fn padding(&mut self) -> Padding {
        self.padding.get(self.now, &self.transitions, &mut self.valid)
    }
    pub fn set_padding(&mut self, v: Padding) {
        self.padding.set(v, self.now, &self.transitions, &mut self.valid)
    }
    pub fn set_border_radius(&mut self, v: Pt) {
        self.border_radius.set(v, self.now, &self.transitions, &mut self.valid)
    }
    pub fn set_translate(&mut self, v: Pt) {
        self.translate.set(v, self.now, &self.transitions, &mut self.valid);
        if !self.is_layout() {
            self.has_transform = true;
        }
    }
    pub fn set_stroke_thickness(&mut self, v: f32) {
        self.stroke_thickness.set(v, self.now, &self.transitions, &mut self.valid)
    }
    /// ScaleTransform (a geometry's OnScaleTransformChanged marks the transform; a layout's HasTransform stays false).
    pub fn set_scale(&mut self, v: Pt) {
        self.scale.set(v, self.now, &self.transitions, &mut self.valid);
        if !self.is_layout() {
            self.has_transform = true;
        }
    }
    pub fn set_skew(&mut self, v: Pt) {
        self.skew.set(v, self.now, &self.transitions, &mut self.valid);
        if !self.is_layout() {
            self.has_transform = true;
        }
    }
    pub fn rotate(&mut self) -> f32 {
        self.rotate.get(self.now, &self.transitions, &mut self.valid)
    }
    /// RotateTransform (OnRotateTransformChanged: any set marks the transform).
    pub fn set_rotate(&mut self, v: f32) {
        self.rotate.set(v, self.now, &self.transitions, &mut self.valid);
        if !self.is_layout() {
            self.has_transform = true;
        }
    }

    fn all_motions_f32(&mut self) -> [&mut Motion<f32>; 11] {
        [
            &mut self.x,
            &mut self.y,
            &mut self.opacity,
            &mut self.rotate,
            &mut self.stroke_thickness,
            &mut self.width,
            &mut self.height,
            &mut self.x1,
            &mut self.y1,
            &mut self.pivot,
            &mut self.text_size,
        ]
    }

    /// Animatable.SetTransition(animation) for every property (null property list).
    pub fn set_transition_all(&mut self, a: Option<Anim>) {
        let a = self.transitions.reset(a);
        for m in self.all_motions_f32() {
            m.set_anim(a);
        }
        for m in [&mut self.origin, &mut self.translate, &mut self.scale, &mut self.skew, &mut self.border_radius] {
            m.set_anim(a);
        }
        self.padding.set_anim(a);
        self.drop_shadow_anim = a;
        if let Some(m) = self.drop_shadow.as_mut() {
            m.set_anim(a);
        }
        match &mut self.state {
            KindState::Doughnut(d) => d.m.iter_mut().for_each(|m| m.set_anim(a)),
            KindState::Label(l) => l.background.set_anim(a),
            KindState::Values(v) => v.iter_mut().for_each(|m| m.set_anim(a)),
            KindState::Ribbon(v) => v.iter_mut().for_each(|m| m.set_anim(a)),
            KindState::Color(c) => c.set_anim(a),
            _ => {}
        }
    }

    /// The transitions the properties use, as [`Transitions::index`] marks them.
    fn used_transitions(&self) -> u64 {
        let f32s = [
            &self.x,
            &self.y,
            &self.opacity,
            &self.rotate,
            &self.stroke_thickness,
            &self.width,
            &self.height,
            &self.x1,
            &self.y1,
            &self.pivot,
            &self.text_size,
        ];
        let pts = [&self.origin, &self.translate, &self.scale, &self.skew, &self.border_radius];
        let mut used = 1u64 << self.padding.anim() | 1u64 << self.drop_shadow_anim;
        for i in f32s.iter().map(|m| m.anim()).chain(pts.iter().map(|m| m.anim())) {
            used |= 1 << i;
        }
        if let Some(m) = &self.drop_shadow {
            used |= 1 << m.anim();
        }
        match &self.state {
            KindState::Doughnut(d) => {
                for m in d.m.iter() {
                    used |= 1 << m.anim();
                }
            }
            KindState::Label(l) => used |= 1 << l.background.anim(),
            KindState::Values(v) => {
                for m in v.iter() {
                    used |= 1 << m.anim();
                }
            }
            KindState::Ribbon(v) => {
                for m in v.iter() {
                    used |= 1 << m.anim();
                }
            }
            KindState::Color(c) => used |= 1 << c.anim(),
            _ => {}
        }
        used
    }

    /// The index of a transition some of the properties take.
    fn transition(&mut self, a: Anim) -> u8 {
        let used = self.used_transitions();
        self.transitions.index(Some(a), || used)
    }

    /// CompleteTransition(null) of the geometry's own properties (Scene::complete_transition_all completes a
    /// vector geometry's segments too).
    fn complete_own_transitions(&mut self) {
        for m in self.all_motions_f32() {
            m.finish();
        }
        for m in [&mut self.origin, &mut self.translate, &mut self.scale, &mut self.skew, &mut self.border_radius] {
            m.finish();
        }
        self.padding.finish();
        if let Some(m) = self.drop_shadow.as_mut() {
            m.finish();
        }
        match &mut self.state {
            KindState::Doughnut(d) => d.m.iter_mut().for_each(|m| m.finish()),
            KindState::Label(l) => l.background.finish(),
            KindState::Values(v) => v.iter_mut().for_each(|m| m.finish()),
            KindState::Ribbon(v) => v.iter_mut().for_each(|m| m.finish()),
            KindState::Color(c) => c.finish(),
            _ => {}
        }
    }

    /// A doughnut property's value (Doughnut kind only).
    pub fn dget(&mut self, p: DProp) -> f32 {
        let d = doughnut_of(&mut self.state);
        d.m[p as usize].get(self.now, &self.transitions, &mut self.valid)
    }

    /// Sets a doughnut property (Doughnut kind only).
    pub fn dset(&mut self, p: DProp, v: f32) {
        let d = doughnut_of(&mut self.state);
        d.m[p as usize].set(v, self.now, &self.transitions, &mut self.valid)
    }

    /// A candlestick's, OHLC's or box's own property ([`OPEN`], [`THIRD`]...).
    pub fn vget(&mut self, i: usize) -> f32 {
        let KindState::Values(v) = &mut self.state else { panic!("a candlestick, OHLC or box geometry") };
        v[i].get(self.now, &self.transitions, &mut self.valid)
    }

    /// Sets a candlestick's, OHLC's or box's own property.
    pub fn vset(&mut self, i: usize, value: f32) {
        let KindState::Values(v) = &mut self.state else { panic!("a candlestick, OHLC or box geometry") };
        v[i].set(value, self.now, &self.transitions, &mut self.valid)
    }

    /// A sankey ribbon's own property ([`SOURCE_X`]...).
    pub fn rget(&mut self, i: usize) -> f32 {
        let KindState::Ribbon(v) = &mut self.state else { panic!("a sankey ribbon") };
        v[i].get(self.now, &self.transitions, &mut self.valid)
    }

    /// Sets a sankey ribbon's own property.
    pub fn rset(&mut self, i: usize, value: f32) {
        let KindState::Ribbon(v) = &mut self.state else { panic!("a sankey ribbon") };
        v[i].set(value, self.now, &self.transitions, &mut self.valid)
    }

    /// DrawnGeometry.DefineVariable: a var at a value (no transition).
    pub fn define_var(&mut self, name: &str, value: f32) {
        let KindState::Drawn(d) = &mut self.state else { panic!("a drawn geometry") };
        // a Dictionary with OrdinalIgnoreCase: a name defined again replaces the var
        match d.vars.iter_mut().find(|(k, _)| k.eq_ignore_ascii_case(name)) {
            Some((_, m)) => *m = Motion::new(value),
            None => d.vars.push((name.to_string(), Motion::new(value))),
        }
    }

    /// DrawnGeometry.HasVariable.
    pub fn has_var(&self, name: &str) -> bool {
        matches!(&self.state, KindState::Drawn(d) if d.vars.iter().any(|(k, _)| k.eq_ignore_ascii_case(name)))
    }

    /// DrawnGeometry.SetVariable: SetMovement (a transition from where it is), and the geometry is not valid.
    pub fn set_var(&mut self, name: &str, value: f32) {
        let now = self.now;
        let KindState::Drawn(d) = &mut self.state else { panic!("a drawn geometry") };
        let Some((_, m)) = d.vars.iter_mut().find(|(k, _)| k.eq_ignore_ascii_case(name)) else { return };
        let mut valid = true;
        m.set(value, now, &d.transitions, &mut valid);
        self.valid = false;
    }

    /// DrawnGeometry.AnimateVariables: every var takes the animation (Animation = animation; Finish()).
    pub fn animate_vars(&mut self, a: Anim) {
        let KindState::Drawn(d) = &mut self.state else { panic!("a drawn geometry") };
        let i = d.transitions.reset(Some(a));
        for (_, m) in d.vars.iter_mut() {
            m.set_anim(i);
            m.finish();
        }
    }

    /// IVariableSvgPath.SVGPath is not null (a VariableSVGPathGeometry's path, a DrawnGeometry's program).
    pub fn has_svg(&self) -> bool {
        match &self.state {
            KindState::Svg(p) => p.is_some(),
            KindState::Drawn(d) => d.program.is_some(),
            _ => false,
        }
    }

    /// IVariableSvgPath.SVGPath = value: a VariableSVGPathGeometry parses it again only when the text changed; a
    /// DrawnGeometry takes the program. Other geometries are not IVariableSvgPath: nothing changes.
    pub fn set_svg(&mut self, svg: &crate::series::GeometrySvg) {
        use crate::series::GeometrySvg;
        match (&mut self.state, svg) {
            (KindState::Svg(p), GeometrySvg::Path(new)) => {
                if p.as_ref().is_none_or(|old| old.text != new.text) {
                    *p = Some(new.clone());
                }
            }
            (KindState::Drawn(d), GeometrySvg::Program(new)) => d.program = Some(new.clone()),
            _ => {}
        }
    }

    /// A VariableSVGPathGeometry's SVGPath set to data that does not parse: no path (nothing is drawn).
    pub fn clear_svg(&mut self) {
        if let KindState::Svg(p) = &mut self.state {
            *p = None;
        }
    }

    /// A ColoredRectangleGeometry's Color.
    pub fn color(&mut self) -> Color {
        let KindState::Color(c) = &mut self.state else { panic!("a colored rectangle") };
        c.get(self.now, &self.transitions, &mut self.valid)
    }

    /// Sets a ColoredRectangleGeometry's Color.
    pub fn set_color(&mut self, value: Color) {
        let KindState::Color(c) = &mut self.state else { panic!("a colored rectangle") };
        c.set(value, self.now, &self.transitions, &mut self.valid)
    }

    /// A doughnut property's motion target (ToValue).
    pub fn dtarget(&self, p: DProp) -> f32 {
        self.doughnut().expect("a doughnut geometry").m[p as usize].to_value()
    }

    /// Animate(animation, StartAngle, SweepAngle): a gauge's slices.
    pub fn animate_angles(&mut self, a: Anim) {
        let d = doughnut_of(&mut self.state);
        for i in [DProp::StartAngle as usize, DProp::SweepAngle as usize] {
            d.m[i].set_anim(0);
        }
        let a = self.transition(a);
        let d = doughnut_of(&mut self.state);
        for i in [DProp::StartAngle as usize, DProp::SweepAngle as usize] {
            d.m[i].set_anim(a);
            d.m[i].finish();
        }
    }

    /// Animate(animation, X, Y): the section labels.
    pub fn animate_xy(&mut self, a: Anim) {
        // the properties' old transitions are dropped first, so their slots can take the new one
        for m in [&mut self.x, &mut self.y] {
            m.set_anim(0);
        }
        let a = self.transition(a);
        for m in [&mut self.x, &mut self.y] {
            m.set_anim(a);
            m.finish();
        }
    }

    /// Animate(animation, X, Y, Opacity): the axis labels.
    pub fn animate_xy_opacity(&mut self, a: Anim) {
        for m in [&mut self.x, &mut self.y, &mut self.opacity] {
            m.set_anim(0);
        }
        let a = self.transition(a);
        for m in [&mut self.x, &mut self.y, &mut self.opacity] {
            m.set_anim(a);
            m.finish();
        }
    }

    /// Animate(animation, Opacity, ScaleTransform, X, Y): the tooltip.
    pub fn animate_opacity_scale_xy(&mut self, a: Anim) {
        for m in [&mut self.opacity, &mut self.x, &mut self.y] {
            m.set_anim(0);
        }
        self.scale.set_anim(0);
        let a = self.transition(a);
        for m in [&mut self.opacity, &mut self.x, &mut self.y] {
            m.set_anim(a);
            m.finish();
        }
        self.scale.set_anim(a);
        self.scale.finish();
    }

    /// DropShadow's getter.
    pub fn drop_shadow(&mut self) -> Option<Shadow> {
        let (now, transitions, valid) = (self.now, &self.transitions, &mut self.valid);
        self.drop_shadow.as_mut().and_then(|m| m.get(now, transitions, valid))
    }

    /// DropShadow's motion target (ToValue).
    pub fn drop_shadow_target(&self) -> Option<Shadow> {
        self.drop_shadow.as_ref().and_then(|m| m.to_value())
    }

    /// DropShadow's setter (the motion starts from null, with the element's transition).
    pub fn set_drop_shadow(&mut self, v: Option<Shadow>) {
        let anim = self.drop_shadow_anim;
        let m = self.drop_shadow.get_or_insert_with(|| {
            let mut m = Motion::new(None);
            m.set_anim(anim);
            Box::new(m)
        });
        m.set(v, self.now, &self.transitions, &mut self.valid);
    }

    /// IDrawnElement.StrokeThickness: a motion property of geometries, a constant 1 for labels.
    fn element_stroke_thickness(&mut self) -> f32 {
        if self.kind == Kind::Label {
            1.0
        } else {
            self.stroke_thickness.get(self.now, &self.transitions, &mut self.valid)
        }
    }

    // ---- labels

    pub fn label_mut(&mut self) -> &mut LabelState {
        match &mut self.state {
            KindState::Label(l) => l,
            _ => panic!("a label geometry"),
        }
    }

    /// A label's Background (Label kind only).
    pub fn background(&mut self) -> Background {
        let KindState::Label(l) = &mut self.state else { panic!("a label geometry") };
        l.background.get(self.now, &self.transitions, &mut self.valid)
    }

    /// Sets a label's Background (Label kind only).
    pub fn set_background(&mut self, c: Color) {
        let KindState::Label(l) = &mut self.state else { panic!("a label geometry") };
        l.background.set(Background { color: c, empty: false }, self.now, &self.transitions, &mut self.valid)
    }

    /// Sets a label's Background to a color, or to LvcColor.Empty (None) (Label kind only).
    pub fn set_background_opt(&mut self, c: Option<Color>) {
        let KindState::Label(l) = &mut self.state else { panic!("a label geometry") };
        let b = match c {
            Some(color) => Background { color, empty: false },
            None => Background::EMPTY,
        };
        l.background.set(b, self.now, &self.transitions, &mut self.valid)
    }

    pub fn label_ref(&self) -> &LabelState {
        match &self.state {
            KindState::Label(l) => l,
            _ => panic!("a label geometry"),
        }
    }

    // ---- the other kinds' own state

    /// A layout's state (None before the layout is created, and for the other kinds).
    pub fn layout(&self) -> Option<&LayoutState> {
        match &self.state {
            KindState::Layout(l) => Some(l),
            _ => None,
        }
    }

    pub fn layout_mut(&mut self) -> Option<&mut LayoutState> {
        match &mut self.state {
            KindState::Layout(l) => Some(l),
            _ => None,
        }
    }

    /// A PopUpGeometry's settings (panics for the other kinds).
    pub fn popup(&self) -> &PopUpState {
        match &self.state {
            KindState::PopUp(p) => p,
            _ => panic!("a pop-up geometry"),
        }
    }

    pub fn popup_mut(&mut self) -> &mut PopUpState {
        match &mut self.state {
            KindState::PopUp(p) => p,
            _ => panic!("a pop-up geometry"),
        }
    }

    /// A doughnut's state (None for the other kinds).
    pub fn doughnut(&self) -> Option<&DoughnutState> {
        match &self.state {
            KindState::Doughnut(d) => Some(d),
            _ => None,
        }
    }

    pub fn doughnut_mut(&mut self) -> Option<&mut DoughnutState> {
        match &mut self.state {
            KindState::Doughnut(d) => Some(d),
            _ => None,
        }
    }
}

/// The geometries' operations that read other objects of the scene (the parent, the children, the paints).
impl Scene {
    pub fn geom(&mut self, kind: Kind) -> GeomId {
        self.add_geom(Geom::new(kind))
    }

    /// A layout element: a StackLayout (vertical/horizontal, middle aligned, no max size).
    pub fn stack(&mut self, orientation: Orientation) -> GeomId {
        let g = self.geom(Kind::Stack);
        self.geoms[g].state = KindState::Layout(Box::new(LayoutState::Stack(StackState {
            children: Vec::new(),
            orientation,
            v_align: Align::Middle,
            h_align: Align::Middle,
            max_width: f64::MAX,
            max_height: f64::MAX,
        })));
        g
    }

    /// A TableLayout (middle aligned).
    pub fn table(&mut self) -> GeomId {
        let g = self.geom(Kind::Table);
        self.geoms[g].state = KindState::Layout(Box::new(LayoutState::Table(TableState {
            rows: Vec::new(),
            h_align: Align::Middle,
            v_align: Align::Middle,
            max_row: 0,
            max_column: 0,
            sizes: Vec::new(),
        })));
        g
    }

    /// An AbsoluteLayout.
    pub fn absolute(&mut self) -> GeomId {
        let g = self.geom(Kind::Absolute);
        self.geoms[g].state = KindState::Layout(Box::new(LayoutState::Absolute(AbsoluteState {
            children: Vec::new(),
            width: f64::MAX,
            height: f64::MAX,
        })));
        g
    }

    /// An AbsoluteLayout's children.
    pub fn absolute_mut(&mut self, g: GeomId) -> &mut Vec<GeomId> {
        &mut self.absolute_state(g).children
    }

    /// An AbsoluteLayout's state.
    pub fn absolute_state(&mut self, g: GeomId) -> &mut AbsoluteState {
        match self.geoms[g].layout_mut() {
            Some(LayoutState::Absolute(a)) => a,
            _ => panic!("not an absolute layout"),
        }
    }

    /// A Container with a shape (Kind::Rect for Container, Kind::PopUp for the default tooltip).
    pub fn container(&mut self, shape: Kind) -> GeomId {
        let shape = self.geom(shape);
        let g = self.geom(Kind::Container);
        self.geoms[g].state =
            KindState::Layout(Box::new(LayoutState::Container(ContainerState { content: None, shape })));
        g
    }

    /// IDrawnElement.Parent = parent.
    pub fn set_parent(&mut self, g: GeomId, parent: GeomId) {
        self.geoms[g].parent = Some(parent);
    }

    /// X, plus the parent's X when the element has a parent (while the parent is alive: the link is weak).
    pub fn x(&mut self, g: GeomId) -> f32 {
        let gm = &mut self.geoms[g];
        let v = gm.x.get(gm.now, &gm.transitions, &mut gm.valid);
        let parent = gm.parent;
        match parent {
            Some(p) if self.geoms.contains(p) => v + self.x(p),
            _ => v,
        }
    }

    pub fn y(&mut self, g: GeomId) -> f32 {
        let gm = &mut self.geoms[g];
        let v = gm.y.get(gm.now, &gm.transitions, &mut gm.valid);
        let parent = gm.parent;
        match parent {
            Some(p) if self.geoms.contains(p) => v + self.y(p),
            _ => v,
        }
    }

    /// (X, Y) with one lookup: what x() and y() return (a motion read only changes its own object, so the order
    /// of the reads does not matter).
    #[inline]
    pub fn xy(&mut self, g: GeomId) -> (f32, f32) {
        let gm = &mut self.geoms[g];
        let (x, y) =
            (gm.x.get(gm.now, &gm.transitions, &mut gm.valid), gm.y.get(gm.now, &gm.transitions, &mut gm.valid));
        let parent = gm.parent;
        match parent {
            Some(p) if self.geoms.contains(p) => {
                let (px, py) = self.xy(p);
                (x + px, y + py)
            }
            _ => (x, y),
        }
    }

    pub fn x1(&mut self, g: GeomId) -> f32 {
        let gm = &mut self.geoms[g];
        let v = gm.x1.get(gm.now, &gm.transitions, &mut gm.valid);
        if gm.relative {
            v + self.x(g)
        } else {
            v
        }
    }

    pub fn y1(&mut self, g: GeomId) -> f32 {
        let gm = &mut self.geoms[g];
        let v = gm.y1.get(gm.now, &gm.transitions, &mut gm.valid);
        if gm.relative {
            v + self.y(g)
        } else {
            v
        }
    }

    /// DrawnGeometry.Stroke = paint (the setter sets the paint's style).
    pub fn set_stroke(&mut self, g: GeomId, p: Option<PaintId>) {
        if let Some(p) = p {
            self.paints[p].style = STYLE_STROKE;
        }
        self.geoms[g].stroke = p;
    }

    /// DrawnGeometry.Fill = paint (the setter sets the paint's style); a label's Fill is its Paint.
    pub fn set_fill(&mut self, g: GeomId, p: Option<PaintId>) {
        let gm = &mut self.geoms[g];
        if gm.kind == Kind::Label {
            // BaseLabelGeometry's Fill is its Paint (whose setter leaves the style)
            gm.label_mut().paint = p;
            return;
        }
        gm.fill = p;
        if let Some(p) = p {
            self.paints[p].style = STYLE_FILL;
        }
    }

    /// CompleteTransition(null) (a vector geometry completes its segments too).
    pub fn complete_transition_all(&mut self, g: GeomId) {
        let gm = &mut self.geoms[g];
        if gm.is_vector() {
            for &s in gm.commands.iter() {
                self.segments[s].complete_transition_all();
            }
        }
        gm.complete_own_transitions();
    }

    /// Animatable.Animate(animation) = SetTransition + CompleteTransition, every property.
    pub fn animate_all(&mut self, g: GeomId, a: Anim) {
        self.geoms[g].set_transition_all(Some(a));
        self.complete_transition_all(g);
    }

    /// LabelGeometry.BlobArray: rebuilt when the (text, size, padding, max width) key or the paint changed; an empty
    /// text is cached like any other text (no blobs), so the blobs of the previous text are not drawn or measured.
    pub fn blob_array(&mut self, g: GeomId) -> Rc<BlobArray> {
        let gm = &mut self.geoms[g];
        let text_size = gm.text_size.get(gm.now, &gm.transitions, &mut gm.valid);
        let padding = gm.padding.get(gm.now, &gm.transitions, &mut gm.valid);
        let KindState::Label(ls) = &mut gm.state else { panic!("a label geometry") };
        let key = (
            ls.text.clone(),
            text_size.to_bits(),
            [padding.l.to_bits(), padding.t.to_bits(), padding.r.to_bits(), padding.b.to_bits()],
            ls.max_width.to_bits(),
        );
        let changed = ls.blobs.is_none() || ls.key.as_ref() != Some(&key) || ls.prev_paint != ls.paint;
        if !changed {
            return ls.blobs.clone().unwrap_or_else(|| Rc::new(BlobArray::default()));
        }
        if ls.text.is_empty() {
            let b = Rc::new(BlobArray::default());
            ls.blobs = Some(b.clone());
            ls.key = Some(key);
            ls.prev_paint = ls.paint;
            return b;
        }
        let backend = &mut self.text;
        let tf = match ls.paint {
            Some(p) => self.paints[p].typeface(backend),
            None => backend.default_typeface(),
        };
        let b = Rc::new(text::blob_array(backend, &ls.text, &tf, text_size, padding, ls.max_width));
        ls.blobs = Some(b.clone());
        ls.key = Some(key);
        ls.prev_paint = ls.paint;
        b
    }

    /// IDrawnElement.Measure().
    pub fn measure(&mut self, g: GeomId) -> (f32, f32) {
        match self.geoms[g].kind {
            Kind::Label => {
                let b = self.blob_array(g);
                rotated_size(b.width, b.height, self.geoms[g].rotate())
            }
            Kind::Line => {
                let (x1, x) = (self.x1(g), self.x(g));
                let (y1, y) = (self.y1(g), self.y(g));
                ((x1 - x).abs(), (y1 - y).abs())
            }
            Kind::Vector | Kind::StepVector | Kind::Band => (0.0, 0.0),
            // BaseCandlestickGeometry: (Width, |Low - Y|); BaseBoxGeometry: (Width, |Min - Y|)
            Kind::Candlestick | Kind::Ohlc | Kind::BoxPlot => {
                let y = self.y(g);
                let gm = &mut self.geoms[g];
                let w = gm.width();
                (w, (gm.vget(LOW) - y).abs())
            }
            Kind::Stack => self.measure_stack(g),
            Kind::Table => self.measure_table(g),
            Kind::Absolute => {
                // CoreAbsoluteLayout.Measure: the largest child (the padding is not read)
                let children = self.absolute_mut(g).clone();
                let (mut w, mut h) = (0f32, 0f32);
                for c in children {
                    let s = self.measure(c);
                    if s.0 > w {
                        w = s.0;
                    }
                    if s.1 > h {
                        h = s.1;
                    }
                }
                let a = self.absolute_state(g);
                if w as f64 > a.width {
                    w = a.width as f32;
                }
                if h as f64 > a.height {
                    h = a.height as f32;
                }
                (w, h)
            }
            Kind::Container => {
                let content = match self.geoms[g].layout() {
                    Some(LayoutState::Container(c)) => c.content,
                    _ => None,
                };
                self.measure(content.expect("Content not found"))
            }
            _ => {
                let gm = &mut self.geoms[g];
                (gm.width(), gm.height())
            }
        }
    }

    /// CoreStackLayout.Measure: places the children (X along the line, Y aligned in the line, or the transpose).
    fn measure_stack(&mut self, g: GeomId) -> (f32, f32) {
        let gm = &mut self.geoms[g];
        let padding = gm.padding();
        let (children, orientation, v_align, h_align, max_width, max_height) = match gm.layout() {
            Some(LayoutState::Stack(s)) => {
                (s.children.clone(), s.orientation, s.v_align, s.h_align, s.max_width, s.max_height)
            }
            _ => unreachable!(),
        };
        let mut xl = padding.l;
        let mut yl = padding.t;
        let mut row_height = -1f32;
        let mut column_width = -1f32;
        let mut mx = 0f32;
        let mut my = 0f32;
        let mut line: Vec<(GeomId, (f32, f32))> = Vec::new();
        let align_current_line = |sc: &mut Scene,
                                  line: &mut Vec<(GeomId, (f32, f32))>,
                                  xl: f32,
                                  yl: f32,
                                  row_height: f32,
                                  column_width: f32| {
            let mut mx = -1f32;
            let mut my = -1f32;
            for &(child, size) in line.iter() {
                if orientation == Orientation::Horizontal {
                    sc.geoms[child].set_y(match v_align {
                        Align::Start => yl,
                        Align::Middle => yl + (row_height - size.1) / 2.0,
                        Align::End => yl + row_height - size.1,
                    });
                } else {
                    sc.geoms[child].set_x(match h_align {
                        Align::Start => xl,
                        Align::Middle => xl + (column_width - size.0) / 2.0,
                        Align::End => xl + column_width - size.0,
                    });
                }
                let cs = sc.measure(child);
                if cs.0 > mx {
                    mx = cs.0;
                }
                if cs.1 > my {
                    my = cs.1;
                }
            }
            line.clear();
            (mx, my)
        };
        for &child in children.iter() {
            let cs = self.measure(child);
            if orientation == Orientation::Horizontal {
                if ((xl + cs.0) as f64) > max_width {
                    let ls = align_current_line(self, &mut line, xl, yl, row_height, column_width);
                    xl = padding.l;
                    yl += ls.1;
                    row_height = -1.0;
                }
                if row_height < cs.1 {
                    row_height = cs.1;
                }
                self.geoms[child].set_x(xl);
                xl += cs.0;
            } else {
                if ((yl + cs.1) as f64) > max_height {
                    let ls = align_current_line(self, &mut line, xl, yl, row_height, column_width);
                    yl = padding.t;
                    xl += ls.0;
                    column_width = -1.0;
                }
                if column_width < cs.0 {
                    column_width = cs.0;
                }
                self.geoms[child].set_y(yl);
                yl += cs.1;
            }
            if xl > mx {
                mx = xl;
            }
            if yl > my {
                my = yl;
            }
            line.push((child, cs));
        }
        if !line.is_empty() {
            let ls = align_current_line(self, &mut line, xl, yl, row_height, column_width);
            if orientation == Orientation::Horizontal {
                yl += ls.1;
            } else {
                xl += ls.0;
            }
            if xl > mx {
                mx = xl;
            }
            if yl > my {
                my = yl;
            }
        }
        (mx + padding.r, my + padding.b)
    }

    /// CoreTableLayout.Measure: the size of every cell, row (last column) and column (last row).
    fn measure_table(&mut self, g: GeomId) -> (f32, f32) {
        let padding = self.geoms[g].padding();
        let (max_row, max_column, cells) = {
            let t = self.geoms[g].table_mut();
            let cells: Vec<(i32, Vec<(i32, GeomId)>)> =
                t.rows.iter().map(|(k, r)| (*k, r.iter().map(|c| (c.column, c.drawable)).collect())).collect();
            (t.max_row, t.max_column, cells)
        };
        let cols = (max_column + 2) as usize;
        let mut sizes = vec![(0f32, 0f32); ((max_row + 2) as usize) * cols];
        let mut max_h = padding.t;
        let mr = (max_row + 1) as usize;
        let mc = (max_column + 1) as usize;
        for r in 0..=max_row {
            let Some((_, row)) = cells.iter().find(|(k, _)| *k == r) else { continue };
            let ru = r as usize;
            for c in 0..=max_column {
                let cu = c as usize;
                let cell_size = sizes[ru * cols + cu];
                let row_size = sizes[ru * cols + mc];
                let column_size = sizes[mr * cols + cu];
                let Some(&(_, drawable)) = row.iter().find(|x| x.0 == c) else { continue };
                let child = self.measure(drawable);
                if cell_size.0 < child.0 {
                    sizes[ru * cols + cu] = (child.0, sizes[ru * cols + cu].1);
                }
                if cell_size.1 < child.1 {
                    sizes[ru * cols + cu] = (sizes[ru * cols + cu].0, child.1);
                }
                if row_size.1 < child.1 {
                    sizes[ru * cols + mc] = (0.0, child.1);
                }
                if column_size.0 < child.0 {
                    sizes[mr * cols + cu] = (child.0, 0.0);
                }
            }
            max_h += sizes[ru * cols + mc].1;
        }
        let mut max_w = padding.l;
        for c in 0..=max_column {
            max_w += sizes[mr * cols + c as usize].0;
        }
        self.geoms[g].table_mut().sizes = sizes;
        (max_w + padding.r, max_h + padding.b)
    }
}

/// Segment / CubicBezierSegment.
#[derive(Clone)]
pub struct Segment {
    /// The transitions its motion properties use.
    pub transitions: Transitions,
    /// The engine call's time (CoreMotionCanvas.ElapsedMilliseconds), handed over by the scene ([`crate::scene::Timed`]).
    pub now: i64,
    pub id: i32,
    pub valid: bool,
    pub remove_on_completed: bool,
    pub xi: Motion<f32>,
    pub yi: Motion<f32>,
    pub xm: Motion<f32>,
    pub ym: Motion<f32>,
    pub xj: Motion<f32>,
    pub yj: Motion<f32>,
}

impl Segment {
    pub fn new() -> Segment {
        Segment {
            id: 0,
            now: 0,
            transitions: Transitions::default(),
            valid: true,
            remove_on_completed: false,
            xi: Motion::new(0.0),
            yi: Motion::new(0.0),
            xm: Motion::new(0.0),
            ym: Motion::new(0.0),
            xj: Motion::new(0.0),
            yj: Motion::new(0.0),
        }
    }
    fn all(&mut self) -> [&mut Motion<f32>; 6] {
        [&mut self.xi, &mut self.yi, &mut self.xm, &mut self.ym, &mut self.xj, &mut self.yj]
    }
    pub fn animate_all(&mut self, a: Anim) {
        let a = self.transitions.reset(Some(a));
        for m in self.all() {
            m.set_anim(a);
        }
        self.complete_transition_all();
    }
    pub fn complete_transition_all(&mut self) {
        for m in self.all() {
            m.finish();
        }
    }
    pub fn xi(&mut self) -> f32 {
        self.xi.get(self.now, &self.transitions, &mut self.valid)
    }
    pub fn yi(&mut self) -> f32 {
        self.yi.get(self.now, &self.transitions, &mut self.valid)
    }
    pub fn xm(&mut self) -> f32 {
        self.xm.get(self.now, &self.transitions, &mut self.valid)
    }
    pub fn ym(&mut self) -> f32 {
        self.ym.get(self.now, &self.transitions, &mut self.valid)
    }
    pub fn xj(&mut self) -> f32 {
        self.xj.get(self.now, &self.transitions, &mut self.valid)
    }
    pub fn yj(&mut self) -> f32 {
        self.yj.get(self.now, &self.transitions, &mut self.valid)
    }
    pub fn set_xi(&mut self, v: f32) {
        self.xi.set(v, self.now, &self.transitions, &mut self.valid)
    }
    pub fn set_yi(&mut self, v: f32) {
        self.yi.set(v, self.now, &self.transitions, &mut self.valid)
    }
    pub fn set_xm(&mut self, v: f32) {
        self.xm.set(v, self.now, &self.transitions, &mut self.valid)
    }
    pub fn set_ym(&mut self, v: f32) {
        self.ym.set(v, self.now, &self.transitions, &mut self.valid)
    }
    pub fn set_xj(&mut self, v: f32) {
        self.xj.set(v, self.now, &self.transitions, &mut self.valid)
    }
    pub fn set_yj(&mut self, v: f32) {
        self.yj.set(v, self.now, &self.transitions, &mut self.valid)
    }
    /// CubicBezierSegment.Follows(segment).
    pub fn follows(&mut self, s: &Segment) {
        // every property is copied from `s`, with its transition index: the transitions are s'
        self.transitions.clone_from(&s.transitions);
        self.valid = s.valid;
        self.remove_on_completed = s.remove_on_completed;
        self.xi.copy_from(&s.xj);
        self.xj.copy_from(&s.xj);
        self.yi.copy_from(&s.yj);
        self.yj.copy_from(&s.yj);
        self.xm.copy_from(&s.xj);
        self.ym.copy_from(&s.yj);
    }
    /// CubicBezierSegment.Copy(segment).
    pub fn copy(&mut self, s: &Segment) {
        self.transitions.clone_from(&s.transitions);
        self.valid = s.valid;
        self.remove_on_completed = s.remove_on_completed;
        self.xi.copy_from(&s.xi);
        self.xj.copy_from(&s.xj);
        self.yi.copy_from(&s.yi);
        self.yj.copy_from(&s.yj);
        self.xm.copy_from(&s.xm);
        self.ym.copy_from(&s.ym);
    }
}

/// VectorManager over a geometry's Commands (a LinkedList in C#, a Vec here; `last` is _lastTouched).
pub struct VectorManager {
    pub geom: GeomId,
    last: Option<usize>,
    /// Over the band's LowCommands instead of its Commands.
    low: bool,
}

impl VectorManager {
    pub fn new(geom: GeomId) -> VectorManager {
        VectorManager { geom, last: None, low: false }
    }

    /// new VectorManager(band.LowCommands).
    pub fn new_low(geom: GeomId) -> VectorManager {
        VectorManager { geom, last: None, low: true }
    }

    pub fn add_consecutive_segment(&mut self, sc: &mut Scene, segment: SegmentId, is_new: bool) {
        let Scene { geoms, segments, .. } = sc;
        let g = &mut geoms[self.geom];
        let list = if self.low { &mut g.low_commands } else { &mut g.commands };
        let cur = match self.last {
            None => 0,
            Some(i) => i + 1,
        };
        let segment_id = segments[segment].id;
        while cur < list.len() {
            if list[cur] == segment {
                self.last = Some(cur);
                return;
            }
            if segments[list[cur]].id >= segment_id {
                break;
            }
            list.remove(cur);
        }
        let mut did_copy = false;
        if cur < list.len() && segments[list[cur]].id == segment_id {
            if is_new {
                let src = segments[list[cur]].clone();
                segments[segment].copy(&src);
                did_copy = true;
            }
            list.remove(cur);
        }
        if cur >= list.len() {
            if is_new && !did_copy {
                if let Some(&last) = list.last() {
                    let src = segments[last].clone();
                    segments[segment].follows(&src);
                }
            }
            list.push(segment);
            self.last = Some(list.len() - 1);
        } else {
            if is_new && !did_copy && cur > 0 {
                let src = segments[list[cur - 1]].clone();
                segments[segment].follows(&src);
            }
            list.insert(cur, segment);
            self.last = Some(cur);
        }
    }

    pub fn trim_tail(&mut self, sc: &mut Scene) {
        if let Some(i) = self.last {
            let g = &mut sc.geoms[self.geom];
            if self.low { &mut g.low_commands } else { &mut g.commands }.truncate(i + 1);
        }
        self.last = None;
    }
}

// ------------------------------------------------------------------------------------------------ paints

pub const STYLE_STROKE: u8 = 1;
pub const STYLE_FILL: u8 = 2;
pub const STYLE_TEXT: u8 = 6;

/// The native SKPaint a SkiaPaint keeps.
#[derive(Clone, Copy)]
struct SkiaState {
    style: u8,
    color: Color,
    stroke_width: f32,
    antialias: bool,
    miter: f32,
    cap: u8,
    /// SKPaint.Shader: (shader object, start, end).
    shader: Option<(u32, (f32, f32), (f32, f32))>,
    /// SKPaint.ColorFilter: (filter object, color) of a BlendMode DstIn filter.
    color_filter: Option<(u32, Color)>,
    /// SKPaint.ImageFilter: (filter object, drop shadow).
    image_filter: Option<(u32, Shadow)>,
}

/// SKImageFilter.CreateDropShadow's arguments (DropShadow image filter, IDrawnElement.DropShadow).
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Shadow {
    pub dx: f32,
    pub dy: f32,
    pub sigma_x: f32,
    pub sigma_y: f32,
    pub color: Color,
}

impl crate::motion::Lerp for Option<Shadow> {
    // DropShadowMotionProperty: a null end is LvcDropShadow.Empty; the same object on both ends is returned as is
    // (two nulls are two Empty objects: the result is an empty shadow, not null)
    fn lerp(from: Self, to: Self, p: f32) -> Self {
        if from.is_some() && from == to {
            return from;
        }
        let empty = Shadow { dx: 0.0, dy: 0.0, sigma_x: 0.0, sigma_y: 0.0, color: Color::rgba(0, 0, 0, 0) };
        let (f, t) = (from.unwrap_or(empty), to.unwrap_or(empty));
        Some(Shadow {
            dx: f.dx + p * (t.dx - f.dx),
            dy: f.dy + p * (t.dy - f.dy),
            sigma_x: f.sigma_x + p * (t.sigma_x - f.sigma_x),
            sigma_y: f.sigma_y + p * (t.sigma_y - f.sigma_y),
            color: Color::lerp(f.color, t.color, p),
        })
    }
}

/// LinearGradientPaint's or RadialGradientPaint's stops and geometry (relative to the clip bounds).
pub struct Gradient {
    pub stops: Vec<Color>,
    pub shape: GradientShape,
    /// SKShaderTileMode.
    pub tile: u8,
}

/// Where a gradient goes, in fractions of the canvas' local clip bounds.
#[derive(Clone, Copy)]
pub enum GradientShape {
    /// LinearGradientPaint: from start to end.
    Linear { start: (f32, f32), end: (f32, f32) },
    /// RadialGradientPaint: the center, and the radius in fractions of the clip's smaller side.
    Radial { center: (f32, f32), radius: f32 },
}

/// DashEffect (SkiaSharpView's PathEffect): the dash intervals and the phase.
pub struct DashEffect {
    pub intervals: Vec<f32>,
    pub phase: f32,
}

impl DashEffect {
    /// SKPathEffect.CreateDash is null for an invalid pattern (fewer than 2 or an odd number of intervals, a
    /// negative or non-finite interval, or a sum that is not positive).
    fn is_valid(&self) -> bool {
        let n = self.intervals.len();
        if n < 2 || n & 1 != 0 {
            return false;
        }
        let mut sum = 0f32;
        for &i in &self.intervals {
            if i < 0.0 || !i.is_finite() {
                return false;
            }
            sum += i;
        }
        sum > 0.0 && sum.is_finite()
    }
}

/// SolidColorPaint (or a DrawnTask when `drawn_task`).
pub struct Paint {
    /// The transitions its motion properties use.
    pub transitions: Transitions,
    /// The engine call's time (CoreMotionCanvas.ElapsedMilliseconds), handed over by the scene ([`crate::scene::Timed`]).
    pub now: i64,
    pub drawn_task: bool,
    pub valid: bool,
    pub style: u8,
    pub zindex: f64,
    pub color: Motion<Color>,
    pub stroke_thickness: Motion<f32>,
    pub stroke_miter: Motion<f32>,
    /// SKStrokeCap: 0 butt, 1 round, 2 square.
    pub stroke_cap: u8,
    /// SkiaPaint.PathEffect (dashes only); the native effect is keyed by the paint.
    pub path_effect: Option<DashEffect>,
    /// SkiaPaint.SKTypeface (null = the fallback, the default typeface). An interned typeface: immutable, shared.
    pub typeface: Option<Rc<text::Typeface>>,
    /// The geometries the paint draws (a set: the enumeration order is LiveCharts' draw order).
    pub geometries: NetMap<GeomId, ()>,
    skia: Option<SkiaState>,
    /// A LinearGradientPaint.
    pub gradient: Option<Gradient>,
    /// The cached shader: (shader object, the clip it was built for).
    shader: Option<(u32, [f32; 4], (f32, f32), (f32, f32))>,
    /// LinearGradientPaint._opacityFilter: (alpha, filter object).
    opacity_filter: Option<(u8, u32)>,
    /// SkiaPaint.ImageFilter (a DropShadow; its native filter is built once).
    pub image_filter: Option<(Shadow, u32)>,
}

impl Paint {
    fn base(color: Color, stroke_thickness: f32) -> Paint {
        Paint {
            drawn_task: false,
            now: 0,
            transitions: Transitions::default(),
            valid: true,
            style: 0,
            zindex: 0.0,
            color: Motion::new(color),
            stroke_thickness: Motion::new(stroke_thickness),
            stroke_miter: Motion::new(0.0),
            stroke_cap: 0,
            path_effect: None,
            typeface: None,
            geometries: NetMap::new(),
            skia: None,
            gradient: None,
            shader: None,
            opacity_filter: None,
            image_filter: None,
        }
    }

    pub fn solid(color: Color, stroke_thickness: f32) -> Paint {
        Paint::base(color, stroke_thickness)
    }

    /// LinearGradientPaint(stops, start, end): the SKPaint's color is the default black.
    pub fn linear_gradient(stops: Vec<Color>, start: (f32, f32), end: (f32, f32), tile: u8) -> Paint {
        let mut p = Paint::base(Color::rgba(0, 0, 0, 255), 1.0);
        p.gradient = Some(Gradient { stops, shape: GradientShape::Linear { start, end }, tile });
        p
    }

    /// RadialGradientPaint(stops, center, radius): the SKPaint's color is the default black.
    pub fn radial_gradient(stops: Vec<Color>, center: (f32, f32), radius: f32, tile: u8) -> Paint {
        let mut p = Paint::base(Color::rgba(0, 0, 0, 255), 1.0);
        p.gradient = Some(Gradient { stops, shape: GradientShape::Radial { center, radius }, tile });
        p
    }

    /// A DrawnTask: the paint of one drawn element (a layout), which draws with its own paints.
    pub fn drawn_task(g: GeomId) -> Paint {
        let mut p = Paint::base(Color::default(), 1.0);
        p.drawn_task = true;
        p.add_geometry(g);
        p
    }

    /// The objects this paint keeps alive (the collector's edges).
    pub fn trace(&self, m: &mut Marker) {
        for (&g, _) in self.geometries.iter() {
            m.geom(g);
        }
    }

    /// SkiaPaint.ImageFilter = a DropShadow.
    pub fn set_drop_shadow(&mut self, s: Option<Shadow>, keys: &mut Keys) {
        self.image_filter = s.map(|s| (s, keys.take()));
    }

    /// SkiaPaint.GetSKTypeface(): the paint's typeface, or the fallback (the default typeface).
    pub fn typeface(&self, backend: &mut text::Text) -> Rc<text::Typeface> {
        self.typeface.clone().unwrap_or_else(|| backend.default_typeface())
    }

    pub fn add_geometry(&mut self, g: GeomId) {
        self.geometries.add(g, ());
        self.valid = false;
    }

    pub fn remove_geometry(&mut self, g: GeomId) {
        self.geometries.remove(&g);
        self.valid = false;
    }

    /// Paint.ReleaseCanvas: the paint forgets its geometry set for the canvas.
    pub fn release_canvas(&mut self) {
        self.geometries = NetMap::new();
    }

    pub fn clear_geometries(&mut self) {
        if self.geometries.is_empty() {
            return;
        }
        self.geometries.clear();
        self.valid = false;
    }

    fn color_now(&mut self) -> Color {
        self.color.get(self.now, &self.transitions, &mut self.valid)
    }

    /// SkiaPaint.UpdateSkiaPaint(context, drawnElement): `element_stroke` is the drawn element's StrokeThickness.
    fn update_skia(&mut self, element_stroke: Option<f32>) -> SkiaState {
        let mut s = self.skia.unwrap_or(SkiaState {
            style: if self.style & STYLE_STROKE != 0 { 1 } else { 0 },
            color: Color::rgba(0, 0, 0, 255),
            stroke_width: 0.0,
            antialias: false,
            miter: 4.0,
            cap: 0,
            shader: None,
            color_filter: None,
            image_filter: None,
        });
        s.antialias = true;
        s.cap = self.stroke_cap;
        s.miter = self.stroke_miter.get(self.now, &self.transitions, &mut self.valid);
        s.stroke_width = self.stroke_thickness.get(self.now, &self.transitions, &mut self.valid);
        s.image_filter = self.image_filter.map(|(f, key)| (key, f));
        if let Some(w) = element_stroke {
            s.stroke_width = w;
        }
        self.skia = Some(s);
        s
    }

    /// SolidColorPaint.OnPaintStarted (UpdateSkiaPaint, then the color), LinearGradientPaint.OnPaintStarted
    /// (UpdateSkiaPaint, then the shader for the canvas' local clip bounds).
    fn on_paint_started(&mut self, element_stroke: Option<f32>, rec: &Recorder, keys: &mut Keys) {
        let mut s = self.update_skia(element_stroke);
        if let Some(g) = &self.gradient {
            let clip = rec.local_clip_bounds();
            let shader = match self.shader {
                Some((key, built, start, end)) if built == clip => (key, start, end),
                _ => {
                    let (start, end) = match g.shape {
                        GradientShape::Linear { start, end } => {
                            let (xf, yf) = (clip[0], clip[1]);
                            let xt = xf + (clip[2] - clip[0]);
                            let yt = yf + (clip[3] - clip[1]);
                            (
                                (xf + (xt - xf) * start.0, yf + (yt - yf) * start.1),
                                (xf + (xt - xf) * end.0, yf + (yt - yf) * end.1),
                            )
                        }
                        // RadialGradientPaint.GetShader: (center, (radius, 0))
                        GradientShape::Radial { center, radius } => {
                            let (w, h) = (clip[2] - clip[0], clip[3] - clip[1]);
                            let c = (clip[0] + center.0 * w, clip[1] + center.1 * h);
                            (c, ((if w < h { w } else { h }) * radius, 0.0))
                        }
                    };
                    let key = keys.take();
                    self.shader = Some((key, clip, start, end));
                    (key, start, end)
                }
            };
            s.shader = Some(shader);
        } else {
            let c = self.color_now();
            if s.color != c {
                s.color = c;
            }
        }
        self.skia = Some(s);
    }

    /// ApplyOpacityMask: a solid paint's color takes the opacity; a gradient takes a DstIn color filter (cached
    /// by its alpha).
    fn apply_opacity_mask(&mut self, opacity: f32, keys: &mut Keys) {
        let Some(mut s) = self.skia else { return };
        if self.gradient.is_some() {
            if opacity > 0.99 {
                return;
            }
            let a = (255.0 * opacity) as u8;
            let key = match self.opacity_filter {
                Some((alpha, key)) if alpha == a => key,
                _ => {
                    let key = keys.take();
                    self.opacity_filter = Some((a, key));
                    key
                }
            };
            s.color_filter = Some((key, Color::rgba(255, 255, 255, a)));
        } else {
            let base = self.color_now();
            s.color = Color::rgba(base.r, base.g, base.b, (base.a as f32 * opacity) as u8);
        }
        self.skia = Some(s);
    }

    /// DrawElement's per-element shadow: a new SKImageFilter on the native paint (floored by the paint's own drop
    /// shadow: its radius grows from the base's, the offset and color are the base's). Returns the filter it
    /// replaced.
    fn element_shadow(&mut self, shadow: Shadow, keys: &mut Keys) -> Option<(u32, Shadow)> {
        let mut s = self.skia?;
        let original = s.image_filter;
        let mut f = shadow;
        if let Some((base, _)) = self.image_filter {
            // Math.Max(float, float): NaN wins
            let max = |a: f32, b: f32| if a.is_nan() || b.is_nan() { f32::NAN } else { a.max(b) };
            f.sigma_x = max(f.sigma_x, base.sigma_x);
            f.sigma_y = max(f.sigma_y, base.sigma_y);
            f.dx = base.dx;
            f.dy = base.dy;
            f.color = base.color;
        }
        s.image_filter = Some((keys.take(), f));
        self.skia = Some(s);
        original
    }

    fn restore_image_filter(&mut self, original: Option<(u32, Shadow)>) {
        let Some(mut s) = self.skia else { return };
        s.image_filter = original;
        self.skia = Some(s);
    }

    /// SKPaint.Color = color (ColoredRectangleGeometry changes the active paint).
    fn set_skia_color(&mut self, c: Color) {
        let Some(mut s) = self.skia else { return };
        s.color = c;
        self.skia = Some(s);
    }

    fn restore_opacity_mask(&mut self) {
        let Some(mut s) = self.skia else { return };
        if self.gradient.is_some() {
            s.color_filter = None;
        } else {
            s.color = self.color_now();
        }
        self.skia = Some(s);
    }

    /// The SKPaint as CommandBuffer.UsePaint reads it (its path effect defined in the frame on first use; `key` is
    /// the paint's, unique among the frame's paints).
    fn state(&self, key: u32, rec: &mut Recorder) -> PaintState {
        let s = self.skia.unwrap();
        // CommandBuffer.UsePaint: the shader, the color filter, the image filter, the path effect
        let shader = match (s.shader, &self.gradient) {
            (Some((key, a, b)), Some(g)) => match g.shape {
                GradientShape::Linear { .. } => rec.linear_gradient(key, a, b, &g.stops, g.tile),
                GradientShape::Radial { .. } => rec.radial_gradient(key, a, b.0, &g.stops, g.tile),
            },
            _ => -1,
        };
        let color_filter = match s.color_filter {
            Some((key, c)) => rec.blend_color_filter(key, c, 6), // SKBlendMode.DstIn
            None => -1,
        };
        let image_filter = match s.image_filter {
            Some((key, f)) => rec.drop_shadow(key, f.dx, f.dy, f.sigma_x, f.sigma_y, f.color),
            None => -1,
        };
        let path_effect = match &self.path_effect {
            Some(e) if e.is_valid() => rec.dash_effect(key, &e.intervals, e.phase),
            _ => -1,
        };
        PaintState {
            style: s.style,
            color: s.color,
            stroke_width: s.stroke_width,
            cap: s.cap,
            join: 0,
            miter: s.miter,
            antialias: s.antialias,
            shader,
            color_filter,
            image_filter,
            path_effect,
        }
    }

    pub fn complete_transition_all(&mut self) {
        self.color.finish();
        self.stroke_thickness.finish();
        self.stroke_miter.finish();
    }
}

// ------------------------------------------------------------------------------------------------ canvas

pub const ZONE_DRAW_MARGIN: usize = 0;
pub const ZONE_NO_CLIP: usize = 1;
pub const ZONE_X_CROSSHAIR: usize = 2;
pub const ZONE_Y_CROSSHAIR: usize = 3;
pub const ZONE_OVERLAY: usize = 4;
pub const ZONE_UNDERLAY: usize = 5;
const DRAW_ORDER: [usize; 6] = [5, 0, 1, 2, 3, 4];

#[derive(Default)]
pub struct Zone {
    pub clip: Option<(f32, f32, f32, f32)>, // x, y, w, h; None = LvcRectangle.Empty
    pub tasks: NetMap<PaintId, ()>,
}

/// CoreMotionCanvas.
#[derive(Default)]
pub struct MotionCanvas {
    pub zones: [Zone; 6],
    pub valid: bool,
    pub disable_animations: bool,
    /// DrawFrame's lists (a zone's sorted tasks, a task's geometries, what to remove), kept between frames.
    scratch: FrameScratch,
}

#[derive(Default)]
struct FrameScratch {
    tasks: Vec<PaintId>,
    geoms: Vec<GeomId>,
    to_remove: Vec<(PaintId, GeomId)>,
}

impl MotionCanvas {
    pub fn add_task(&mut self, task: PaintId, zone: usize) {
        self.zones[zone].tasks.add(task, ());
    }

    pub fn remove_task(&mut self, task: PaintId) {
        for z in self.zones.iter_mut() {
            if z.tasks.remove(&task).is_some() {
                break;
            }
        }
    }

    pub fn invalidate(&mut self) {
        self.valid = false;
    }

    /// CoreMotionCanvas.Dispose (Clean): each paint task forgets its geometries on this canvas (ReleaseCanvas), the
    /// zones are new (no tasks, no clips), and the canvas is valid (no frame until something invalidates it).
    pub fn dispose(&mut self, sc: &mut Scene) {
        for z in self.zones.iter() {
            for (&p, _) in z.tasks.iter() {
                if let Some(paint) = sc.paints.get_mut(p) {
                    paint.release_canvas();
                }
            }
        }
        self.zones = Default::default();
        self.valid = true;
    }

    /// The paints the canvas draws (the collector's roots).
    pub fn trace(&self, m: &mut Marker) {
        for z in self.zones.iter() {
            for (&p, _) in z.tasks.iter() {
                m.paint(p);
            }
        }
    }

    /// CoreMotionCanvas.DrawFrame with a SkiaSharpDrawingContext (background cleared first).
    pub fn draw_frame(&mut self, sc: &mut Scene, rec: &mut Recorder, background: Color) {
        rec.background(background); // OnBeginDraw
        let mut ctx = Ctx { rec, sc, active_paint: None, active_skia: None, active_opacity: 1.0 };
        let mut is_valid = true;
        let mut scratch = std::mem::take(&mut self.scratch);
        let FrameScratch { tasks, geoms, to_remove } = &mut scratch;
        for &zi in DRAW_ORDER.iter() {
            let zone = &self.zones[zi];
            let mut state_id = 0;
            if let Some((x, y, w, h)) = zone.clip {
                state_id = ctx.rec.save();
                ctx.rec.clip_rect(x, y, x + w, y + h);
            }
            // EnumerateTasks: the zone's paints ordered by ZIndex (a stable sort of the set's order)
            tasks.clear();
            tasks.extend(zone.tasks.iter().map(|(&p, _)| p));
            let paints = &ctx.sc.paints;
            tasks
                .sort_by(|&a, &b| paints[a].zindex.partial_cmp(&paints[b].zindex).unwrap_or(std::cmp::Ordering::Equal));
            for &task in tasks.iter() {
                let t = &mut ctx.sc.paints[task];
                if self.disable_animations {
                    t.complete_transition_all();
                }
                t.valid = true;
                ctx.select_paint(task);
                geoms.clear();
                geoms.extend(ctx.sc.paints[task].geometries.iter().map(|(&g, _)| g));
                for &g in geoms.iter() {
                    if self.disable_animations {
                        ctx.sc.complete_transition_all(g);
                    }
                    let gm = &mut ctx.sc.geoms[g];
                    gm.valid = true;
                    ctx.active_opacity = gm.opacity();
                    ctx.draw(g);
                    let gm = &ctx.sc.geoms[g];
                    is_valid = is_valid && gm.valid;
                    if gm.valid && gm.remove_on_completed {
                        to_remove.push((task, g));
                    }
                }
                is_valid = is_valid && ctx.sc.paints[task].valid;
                ctx.active_paint = None;
                ctx.active_skia = None;
            }
            if zone.clip.is_some() {
                ctx.rec.restore_to_count(state_id);
            }
        }
        for (task, g) in to_remove.drain(..) {
            ctx.sc.paints[task].remove_geometry(g);
            is_valid = false;
        }
        self.scratch = scratch;
        self.valid = is_valid;
    }
}

/// SkiaSharpDrawingContext's drawing state.
struct Ctx<'a> {
    rec: &'a mut Recorder,
    sc: &'a mut Scene,
    active_paint: Option<PaintId>,
    active_skia: Option<PaintId>,
    active_opacity: f32,
}

impl Ctx<'_> {
    fn select_paint(&mut self, paint: PaintId) {
        self.active_paint = Some(paint);
        self.on_paint_started(paint, None);
    }

    fn on_paint_started(&mut self, paint: PaintId, element: Option<GeomId>) {
        if self.sc.paints[paint].drawn_task {
            self.active_paint = None; // DrawnTask: the elements draw with their own paints
            return;
        }
        let element_stroke = element.map(|e| self.sc.geoms[e].element_stroke_thickness());
        let Scene { paints, keys, .. } = &mut *self.sc;
        paints[paint].on_paint_started(element_stroke, self.rec, keys);
        self.active_skia = Some(paint);
    }

    fn skia_state(&mut self) -> PaintState {
        let p = self.active_skia.unwrap();
        self.sc.paints[p].state(p.key(), self.rec)
    }

    fn draw(&mut self, g: GeomId) {
        let opacity = self.active_opacity;
        let mut canvas_state = 0;
        let has_transform = self.sc.geoms[g].has_transform;
        if has_transform {
            canvas_state = self.rec.save();
            let m = build_transform(self.sc, g);
            self.rec.concat(&m);
        }
        let gm = &self.sc.geoms[g];
        if gm.is_layout() {
            // a layout's Stroke is MeasureTask.Instance (its Fill and Paint are null): DrawByPaint(MeasureTask) draws
            // the element without starting a paint (the layouts are drawn by drawn tasks, no active paint)
            self.draw_element(g, opacity);
        } else {
            // element.Fill (a label's Paint), element.Stroke, element.Paint (a label's is its Fill: drawn once)
            let fill = if gm.kind == Kind::Label { gm.label_ref().paint } else { gm.fill };
            let stroke = gm.stroke;
            match self.active_paint.map(|p| self.sc.paints[p].style) {
                None => {
                    if let Some(fill) = fill {
                        self.draw_by_paint(fill, g, opacity);
                    }
                    if let Some(stroke) = stroke {
                        self.draw_by_paint(stroke, g, opacity);
                    }
                }
                Some(style) => {
                    if style & STYLE_FILL != 0 {
                        match fill {
                            None => self.draw_element(g, opacity),
                            Some(fill) => self.draw_by_paint(fill, g, opacity),
                        }
                    }
                    if style & STYLE_STROKE != 0 {
                        match stroke {
                            None => self.draw_element(g, opacity),
                            Some(stroke) => self.draw_by_paint(stroke, g, opacity),
                        }
                    }
                }
            }
        }
        if has_transform {
            self.rec.restore_to_count(canvas_state);
        }
    }

    fn draw_by_paint(&mut self, paint: PaintId, g: GeomId, opacity: f32) {
        let original_skia = self.active_skia;
        let original_task = self.active_paint;
        self.active_paint = Some(paint);
        self.sc.paints[paint].valid = true;
        self.on_paint_started(paint, Some(g));
        self.draw_element(g, opacity);
        let paint_valid = self.sc.paints[paint].valid;
        let gm = &mut self.sc.geoms[g];
        gm.valid = gm.valid && paint_valid;
        self.active_skia = original_skia;
        self.active_paint = original_task;
    }

    fn draw_element(&mut self, g: GeomId, opacity: f32) {
        let has_geometry_opacity = self.active_paint.is_some() && opacity < 1.0;
        // `DropShadow != LvcDropShadow.Empty` compares references: any shadow
        let shadow = if self.active_paint.is_some() { self.sc.geoms[g].drop_shadow() } else { None };
        let Scene { paints, keys, .. } = &mut *self.sc;
        if has_geometry_opacity {
            paints[self.active_paint.unwrap()].apply_opacity_mask(opacity, keys);
        }
        let mut original_filter = None;
        if let Some(shadow) = shadow {
            original_filter = Some(paints[self.active_paint.unwrap()].element_shadow(shadow, keys));
        }
        self.draw_geometry(g);
        if let Some(original) = original_filter {
            self.sc.paints[self.active_paint.unwrap()].restore_image_filter(original);
        }
        if has_geometry_opacity {
            self.sc.paints[self.active_paint.unwrap()].restore_opacity_mask();
        }
    }

    /// The geometries' Draw(context).
    fn draw_geometry(&mut self, g: GeomId) {
        match self.sc.geoms[g].kind {
            Kind::Line => {
                let (x, y, x1, y1) = (self.sc.x(g), self.sc.y(g), self.sc.x1(g), self.sc.y1(g));
                let p = self.skia_state();
                self.rec.draw_line(&p, x, y, x1, y1);
            }
            Kind::Circle => {
                let (x, y) = self.sc.xy(g);
                let rx = self.sc.geoms[g].width() / 2.0;
                let p = self.skia_state();
                self.rec.draw_circle(&p, x + rx, y + rx, rx);
            }
            Kind::RoundRect => {
                let (x, y) = self.sc.xy(g);
                let gm = &mut self.sc.geoms[g];
                let br = gm.border_radius.get(gm.now, &gm.transitions, &mut gm.valid);
                let (w, h) = (gm.width(), gm.height());
                let p = self.skia_state();
                self.rec.draw_round_rect(&p, x, y, x + w, y + h, br.x, br.y);
            }
            Kind::Rect => {
                // RectangleGeometry: new SKRect { Top = Y, Left = X, Size = (Width, Height) }
                let (x, y) = self.sc.xy(g);
                let gm = &mut self.sc.geoms[g];
                let (w, h) = (gm.width(), gm.height());
                let p = self.skia_state();
                self.rec.draw_rect(&p, x, y, x + w, y + h);
            }
            Kind::Star | Kind::Diamond | Kind::Heart => {
                let kind = self.sc.geoms[g].kind;
                self.draw_svg(g, shape(kind), kind as u64);
            }
            Kind::Svg => {
                let KindState::Svg(path) = &self.sc.geoms[g].state else { unreachable!() };
                if let Some(path) = path.clone() {
                    self.draw_svg(g, &path, SVG_PATH_KEY | g.key() as u64);
                }
            }
            Kind::Drawn => self.draw_drawn(g),
            Kind::Needle => {
                // NeedleGeometry.Draw: a triangle from (X, Y + Radius) to the base's ends, and the hub
                let (x, y) = self.sc.xy(g);
                let gm = &mut self.sc.geoms[g];
                let w = gm.width() / 2.0;
                let radius = gm.height();
                let c = [verb::MOVE, x, y + radius, verb::LINE, x - w, y, verb::LINE, x + w, y, verb::CLOSE];
                let p = self.skia_state();
                let id = self.rec.path(&c);
                self.rec.draw_path(&p, id);
                self.rec.draw_circle(&p, x, y, w);
            }
            Kind::OpenArc => {
                // ArcGeometry.Draw: MoveTo the start on the circle of radius Width / 2, ArcTo the bounds
                let (x, y) = self.sc.xy(g);
                let gm = &mut self.sc.geoms[g];
                let (w, h) = (gm.width(), gm.height());
                let KindState::OpenArc(a) = &gm.state else { unreachable!() };
                let [cx, cy, start, sweep] = **a;
                let r = w * 0.5;
                const TO_RADIANS: f32 = (std::f64::consts::PI / 180.0) as f32;
                let a = (start * TO_RADIANS) as f64;
                let c = [
                    verb::MOVE,
                    (cx as f64 + a.cos() * r as f64) as f32,
                    (cy as f64 + a.sin() * r as f64) as f32,
                    verb::ARC_TO_OVAL,
                    x,
                    y,
                    x + w,
                    y + h,
                    start,
                    sweep,
                    0.0,
                ];
                let p = self.skia_state();
                let id = self.rec.path(&c);
                self.rec.draw_path(&p, id);
            }
            Kind::Vector => self.draw_vector(g),
            Kind::StepVector => self.draw_step_vector(g),
            Kind::Band => self.draw_band(g),
            Kind::Label => match self.sc.geoms[g].label_ref().program.clone() {
                // DrawnLabelGeometry.Draw: Program.Run(context, X, Y, 0, 0, text, textSize)
                Some(program) => {
                    let (x, y) = self.sc.xy(g);
                    let gm = &mut self.sc.geoms[g];
                    let size = gm.text_size() as f64;
                    let text = crate::expr::Val::str(&gm.label_ref().text);
                    self.run_program(
                        &program,
                        [x, y, 0.0, 0.0],
                        &[("text", text), ("textSize", crate::expr::Val::Num(size))],
                        &[],
                    );
                }
                None => self.draw_label(g),
            },
            Kind::Stack => self.draw_stack(g),
            Kind::Absolute => {
                // CoreAbsoluteLayout.Draw: the children where they are
                let active_opacity = self.active_opacity;
                let children = self.sc.absolute_mut(g).clone();
                for child in children {
                    self.sc.set_parent(child, g);
                    self.active_opacity = active_opacity * self.sc.geoms[child].opacity();
                    self.draw(child);
                }
            }
            Kind::Table => self.draw_table(g),
            Kind::Container => self.draw_container(g),
            Kind::PopUp => self.draw_popup(g),
            Kind::Doughnut => self.draw_doughnut(g),
            Kind::Candlestick | Kind::Ohlc | Kind::BoxPlot => self.draw_candle(g),
            Kind::Ribbon => {
                // SankeyRibbonGeometry.Draw (Color is Empty: the paint's color)
                let gm = &mut self.sc.geoms[g];
                let (sx, sy0, sy1) = (gm.rget(SOURCE_X), gm.rget(SOURCE_Y0), gm.rget(SOURCE_Y1));
                let (tx, ty0, ty1) = (gm.rget(TARGET_X), gm.rget(TARGET_Y0), gm.rget(TARGET_Y1));
                let mx = (sx + tx) * 0.5;
                let path = self.rec.begin_path();
                self.rec.path_commands(&[verb::MOVE, sx, sy0, verb::CUBIC, mx, sy0, mx, ty0, tx, ty0]);
                self.rec.path_commands(&[verb::LINE, tx, ty1, verb::CUBIC, mx, ty1, mx, sy1, sx, sy1, verb::CLOSE]);
                let id = self.rec.end_path(path);
                let p = self.skia_state();
                self.rec.draw_path(&p, id);
            }
            Kind::Land => {
                // LandAreaGeometry.Draw: the cached base path (the viewport transform is the identity: no zoom or
                // pan in this port)
                let KindState::Land(path) = &self.sc.geoms[g].state else { unreachable!() };
                if path.is_empty() {
                    return;
                }
                let id = self.rec.static_path((LAND_PATH_KEY | g.key()) as u64, path);
                let p = self.skia_state();
                self.rec.draw_path(&p, id);
            }
            Kind::ColoredRect => {
                // ColoredRectangleGeometry.Draw: the active paint takes the geometry's color
                let (x, y) = self.sc.xy(g);
                let gm = &mut self.sc.geoms[g];
                let c = gm.color();
                let (w, h) = (gm.width(), gm.height());
                let p = self.active_skia.unwrap();
                self.sc.paints[p].set_skia_color(c);
                let p = self.skia_state();
                self.rec.draw_rect(&p, x, y, x + w, y + h);
            }
        }
    }

    /// CandlestickGeometry.Draw, OhlcGeometry.Draw and BoxGeometry.Draw.
    fn draw_candle(&mut self, g: GeomId) {
        let (x, y) = self.sc.xy(g);
        let gm = &mut self.sc.geoms[g];
        let kind = gm.kind;
        let w = gm.width();
        let cx = x + w * 0.5;
        let p = self.skia_state();
        match kind {
            Kind::Candlestick => {
                let gm = &mut self.sc.geoms[g];
                let (o, c, l) = (gm.vget(OPEN), gm.vget(CLOSE), gm.vget(LOW));
                let (yi, yj) = if o > c { (c, o) } else { (o, c) };
                self.rec.draw_line(&p, cx, y, cx, yi);
                // DrawRect(x, y, w, h): SKRect.Create
                self.rec.draw_rect(&p, x, yi, x + w, yi + (o - c).abs());
                self.rec.draw_line(&p, cx, yj, cx, l);
            }
            Kind::Ohlc => {
                let gm = &mut self.sc.geoms[g];
                let (l, o, c) = (gm.vget(LOW), gm.vget(OPEN), gm.vget(CLOSE));
                self.rec.draw_line(&p, cx, y, cx, l);
                self.rec.draw_line(&p, x, o, cx, o);
                self.rec.draw_line(&p, cx, c, x + w, c);
            }
            _ => {
                let gm = &mut self.sc.geoms[g];
                let (o, c, l, m) = (gm.vget(THIRD), gm.vget(FIRST), gm.vget(MIN), gm.vget(MEDIAN));
                let (yi, yj) = if o > c { (c, o) } else { (o, c) };
                let h = (o - c).abs();
                if p.style == 1 {
                    self.rec.draw_line(&p, cx, y, cx, yi);
                    self.rec.draw_line(&p, x, m, x + w, m);
                    self.rec.draw_line(&p, cx, yj, cx, l);
                } else {
                    self.rec.draw_rect(&p, x, yi, x + w, yi + h);
                }
                // LiveCharts draws the box once more, with either style
                self.rec.draw_rect(&p, x, yi, x + w, yi + h);
            }
        }
    }

    /// DoughnutGeometry.Draw: ClassicDraw, or RoundedDraw with a corner radius; a pushed out slice is drawn
    /// translated along its middle angle.
    fn draw_doughnut(&mut self, g: GeomId) {
        let (x, y) = self.sc.xy(g);
        let gm = &mut self.sc.geoms[g];
        let (w, h) = (gm.width(), gm.height());
        let cx = gm.dget(DProp::CenterX);
        let cy = gm.dget(DProp::CenterY);
        let start_angle = gm.dget(DProp::StartAngle);
        let sweep_angle = gm.dget(DProp::SweepAngle);
        let pushout = gm.dget(DProp::PushOut);
        let inner_radius = gm.dget(DProp::InnerRadius);
        let corner_radius = gm.dget(DProp::CornerRadius);
        let inverted = gm.doughnut().unwrap().inverted_corner_radius;
        const TO_RADIANS: f32 = (std::f64::consts::PI / 180.0) as f32;
        let r = w * 0.5;
        // (float)(c + Math.Cos(angle) * radius): the angle in float, the rest in double
        let at = |c: f32, cos: bool, angle: f64, radius: f64| -> f32 {
            (c as f64 + if cos { angle.cos() } else { angle.sin() } * radius) as f32
        };
        let mut c: Vec<f32> = Vec::with_capacity(48);
        let draw = if corner_radius == 0.0 {
            // ClassicDraw
            let wedge = inner_radius;
            let a0 = (start_angle * TO_RADIANS) as f64;
            let a1 = ((sweep_angle + start_angle) * TO_RADIANS) as f64;
            let (wx, wy) = (at(cx, true, a0, wedge as f64), at(cy, false, a0, wedge as f64));
            c.extend_from_slice(&[verb::MOVE, wx, wy]);
            c.extend_from_slice(&[verb::LINE, at(cx, true, a0, r as f64), at(cy, false, a0, r as f64)]);
            c.extend_from_slice(&[verb::ARC_TO_OVAL, x, y, x + w, y + h, start_angle, sweep_angle, 0.0]);
            c.extend_from_slice(&[verb::LINE, at(cx, true, a1, wedge as f64), at(cy, false, a1, wedge as f64)]);
            let large = if sweep_angle > 180.0 { 1.0 } else { 0.0 };
            // SKPathDirection.CounterClockwise = 1
            c.extend_from_slice(&[verb::ARC_TO_SVG, wedge, wedge, 0.0, large, 1.0, wx, wy]);
            c.push(verb::CLOSE);
            true
        } else {
            // RoundedDraw
            let mut cr = corner_radius;
            let mut cr_dir: f64 = if inverted { -1.0 } else { 1.0 };
            let h_max = (r + pushout - inner_radius) * 0.5;
            if cr > h_max {
                cr = h_max;
            }
            let sa = (start_angle * TO_RADIANS) as f64;
            let ea = ((start_angle + sweep_angle) * TO_RADIANS) as f64;
            let ea2 = ((sweep_angle + start_angle) * TO_RADIANS) as f64;
            let ir_ = inner_radius as f64;
            let px1 = at(cx, true, sa, ir_);
            let py1 = at(cy, false, sa, ir_);
            let px2 = at(cx, true, sa, r as f64);
            let py2 = at(cy, false, sa, r as f64);
            let or = (((cx - px2) as f64).powf(2.0) + ((cy - py2) as f64).powf(2.0)).sqrt();
            let mut coa = cr_dir * (cr as f64 / (or - cr as f64)).atan();
            if ((sweep_angle * TO_RADIANS) as f64) < (2.0 * coa).abs() {
                cr = 0.01;
                coa = cr_dir * (cr as f64 / (or - cr as f64)).atan();
                cr_dir = 1.0;
            }
            let a1 = (start_angle * TO_RADIANS) as f64 + coa;
            let xic1 = at(cx, true, sa, (r - cr) as f64);
            let yic1 = at(cy, false, sa, (r - cr) as f64);
            let xjc1 = at(cx, true, a1, r as f64);
            let yjc1 = at(cy, false, a1, r as f64);
            let xmc2 = at(cx, true, ea, r as f64);
            let ymc2 = at(cy, false, ea, r as f64);
            let xjc2 = at(cx, true, ea, (r - cr) as f64);
            let yjc2 = at(cy, false, ea, (r - cr) as f64);
            let px3 = at(cx, true, ea2, ir_);
            let py3 = at(cy, false, ea2, ir_);
            let ir = (((cx - px3) as f64).powf(2.0) + ((cy - py3) as f64).powf(2.0)).sqrt();
            let cia = cr_dir * (cr as f64 / (ir + cr as f64)).atan();
            let a3 = ((start_angle + sweep_angle) * TO_RADIANS) as f64 - cia;
            let xic3 = at(cx, true, ea, (inner_radius + cr) as f64);
            let yic3 = at(cy, false, ea, (inner_radius + cr) as f64);
            let xjc3 = at(cx, true, a3, ir_);
            let yjc3 = at(cy, false, a3, ir_);
            let a4 = (start_angle * TO_RADIANS) as f64 + cia;
            let xic4 = at(cx, true, a4, ir_);
            let yic4 = at(cy, false, a4, ir_);
            let xjc4 = at(cx, true, sa, (inner_radius + cr) as f64);
            let yjc4 = at(cy, false, sa, (inner_radius + cr) as f64);
            let to_r = TO_RADIANS as f64;
            c.extend_from_slice(&[verb::MOVE, xjc4, yjc4]);
            c.extend_from_slice(&[verb::LINE, xic1, yic1]);
            c.extend_from_slice(&[verb::ARC_TO_TANGENT, px2, py2, xjc1, yjc1, cr]);
            c.extend_from_slice(&[
                verb::ARC_TO_OVAL,
                x,
                y,
                x + w,
                y + h,
                (a1 / to_r) as f32,
                sweep_angle - 2.0 * ((coa / to_r) as f32),
                0.0,
            ]);
            c.extend_from_slice(&[verb::ARC_TO_TANGENT, xmc2, ymc2, xjc2, yjc2, cr]);
            c.extend_from_slice(&[verb::LINE, xic3, yic3]);
            if cr < inner_radius {
                c.extend_from_slice(&[verb::ARC_TO_TANGENT, px3, py3, xjc3, yjc3, cr]);
                let large = if sweep_angle as f64 - 2.0 * cia / to_r > 180.0 { 1.0 } else { 0.0 };
                c.extend_from_slice(&[verb::ARC_TO_SVG, inner_radius, inner_radius, 0.0, large, 1.0, xic4, yic4]);
                c.extend_from_slice(&[verb::ARC_TO_TANGENT, px1, py1, xjc4, yjc4, cr]);
            } else {
                c.extend_from_slice(&[verb::ARC_TO_TANGENT, cx, cy, xjc4, yjc4, inner_radius]);
            }
            c.push(verb::CLOSE);
            sweep_angle as f64 > 0.01
        };
        let pushed = pushout > 0.0;
        if pushed {
            let pushout_angle = start_angle + 0.5 * sweep_angle;
            let tx = pushout * ((pushout_angle * TO_RADIANS) as f64).cos() as f32;
            let ty = pushout * ((pushout_angle * TO_RADIANS) as f64).sin() as f32;
            self.rec.save();
            self.rec.translate(tx, ty);
        }
        if draw {
            let id = self.rec.path(&c);
            let p = self.skia_state();
            self.rec.draw_path(&p, id);
        }
        if pushed {
            self.rec.restore();
        }
    }

    /// CoreStackLayout.Draw.
    fn draw_stack(&mut self, g: GeomId) {
        let _ = self.sc.measure(g);
        let active_opacity = self.active_opacity;
        let children = self.sc.geoms[g].stack_mut().children.clone();
        for &child in children.iter() {
            self.sc.set_parent(child, g);
            self.active_opacity = active_opacity * self.sc.geoms[child].opacity();
            self.draw(child);
        }
    }

    /// CoreTableLayout.Draw: places every cell, then draws the children in the dictionaries' order.
    fn draw_table(&mut self, g: GeomId) {
        let _ = self.sc.measure(g);
        let padding = self.sc.geoms[g].padding();
        let mut placed: Vec<(GeomId, f32, f32)> = Vec::new();
        let children: Vec<GeomId> = {
            let t = self.sc.geoms[g].table_mut();
            let cols = (t.max_column + 2) as usize;
            let mr = (t.max_row + 1) as usize;
            let mc = (t.max_column + 1) as usize;
            let mut h = padding.t;
            for r in 0..=t.max_row {
                let Some((_, row)) = t.rows.iter().find(|(k, _)| *k == r) else { continue };
                let ru = r as usize;
                let row_height = t.sizes[ru * cols + mc].1;
                let mut w = padding.l;
                for c in 0..=t.max_column {
                    let cu = c as usize;
                    let column_width = t.sizes[mr * cols + cu].0;
                    let Some(cell) = row.iter().find(|x| x.column == c) else {
                        w += column_width;
                        continue;
                    };
                    let size = t.sizes[ru * cols + cu];
                    let x = match cell.h_align.unwrap_or(t.h_align) {
                        Align::Start => w,
                        Align::Middle => w + (column_width - size.0) * 0.5,
                        Align::End => w + column_width - size.0,
                    };
                    let y = match cell.v_align.unwrap_or(t.v_align) {
                        Align::Start => h,
                        Align::Middle => h + (row_height - size.1) * 0.5,
                        Align::End => h + row_height - size.1,
                    };
                    placed.push((cell.drawable, x, y));
                    w += column_width;
                }
                h += row_height;
            }
            t.rows.iter().flat_map(|(_, cells)| cells.iter().map(|c| c.drawable)).collect()
        };
        for (child, x, y) in placed {
            let c = &mut self.sc.geoms[child];
            c.set_x(x);
            c.set_y(y);
            self.sc.set_parent(child, g);
        }
        let active_opacity = self.active_opacity;
        for &child in children.iter() {
            self.sc.set_parent(child, g);
            self.active_opacity = active_opacity * self.sc.geoms[child].opacity();
            self.draw(child);
        }
    }

    /// BaseContainer.Draw: the shape at the content's size, then the content.
    fn draw_container(&mut self, g: GeomId) {
        let (content, shape) = match self.sc.geoms[g].layout() {
            Some(LayoutState::Container(c)) => (c.content.expect("Content not found"), c.shape),
            _ => unreachable!(),
        };
        let size = self.sc.measure(content);
        self.sc.set_parent(shape, g);
        let s = &mut self.sc.geoms[shape];
        s.set_width(size.0);
        s.set_height(size.1);
        self.draw(shape);
        self.sc.set_parent(content, g);
        self.draw(content);
    }

    /// PopUpGeometry.Draw: a rounded rectangle with a wedge on the side of its placement.
    fn draw_popup(&mut self, g: GeomId) {
        let st = *self.sc.geoms[g].popup();
        let wedge = st.wedge as f32;
        let br = st.border_radius as f32;
        let wf = st.wedge_thickness as f32;
        let pl = st.placement;
        let one = |b: bool| if b { 1.0f32 } else { 0.0 };
        let x = self.sc.x(g) + one(pl == Placement::Right) * wedge;
        let y = self.sc.y(g) + one(pl == Placement::Bottom) * wedge;
        let gm = &mut self.sc.geoms[g];
        let w = gm.width() - one(matches!(pl, Placement::Right | Placement::Left)) * wedge;
        let h = gm.height() - one(matches!(pl, Placement::Bottom | Placement::Top)) * wedge;
        let mut c: Vec<f32> = Vec::with_capacity(96);
        c.extend_from_slice(&[verb::MOVE, x + br, y]);
        if pl == Placement::Bottom {
            c.extend_from_slice(&[verb::LINE, x + (w * 0.5 - wedge * wf * 0.5), y]);
            c.extend_from_slice(&[verb::LINE, x + w * 0.5, y - wedge]);
            c.extend_from_slice(&[verb::LINE, x + (w * 0.5 + wedge * wf * 0.5), y]);
        }
        c.extend_from_slice(&[verb::LINE, x + w - br, y]);
        c.extend_from_slice(&[verb::ARC_TO_OVAL, x + w - br, y, x + w, y + br, 270.0, 90.0, 0.0]);
        if pl == Placement::Left {
            c.extend_from_slice(&[verb::LINE, x + w, y + (h * 0.5 - wedge * wf * 0.5)]);
            c.extend_from_slice(&[verb::LINE, x + w + wedge, y + h * 0.5]);
            c.extend_from_slice(&[verb::LINE, x + w, y + (h * 0.5 + wedge * wf * 0.5)]);
        }
        c.extend_from_slice(&[verb::LINE, x + w, y + h - br]);
        c.extend_from_slice(&[verb::ARC_TO_OVAL, x + w - br, y + h - br, x + w, y + h, 0.0, 90.0, 0.0]);
        if pl == Placement::Top {
            c.extend_from_slice(&[verb::LINE, x + (w * 0.5 + wedge * wf * 0.5), y + h]);
            c.extend_from_slice(&[verb::LINE, x + w * 0.5, y + h + wedge]);
            c.extend_from_slice(&[verb::LINE, x + (w * 0.5 - wedge * wf * 0.5), y + h]);
        }
        c.extend_from_slice(&[verb::LINE, x + br, y + h]);
        c.extend_from_slice(&[verb::ARC_TO_OVAL, x, y + h - br, x + br, y + h, 90.0, 90.0, 0.0]);
        if pl == Placement::Right {
            c.extend_from_slice(&[verb::LINE, x, y + (h * 0.5 + wedge * wf * 0.5)]);
            c.extend_from_slice(&[verb::LINE, x - wedge, y + h * 0.5]);
            c.extend_from_slice(&[verb::LINE, x, y + (h * 0.5 - wedge * wf * 0.5)]);
        }
        c.extend_from_slice(&[verb::LINE, x, y + br]);
        c.extend_from_slice(&[verb::ARC_TO_OVAL, x, y, x + br, y + br, 180.0, 90.0, 0.0]);
        c.push(verb::CLOSE);
        let id = self.rec.path(&c);
        let p = self.skia_state();
        self.rec.draw_path(&p, id);
    }

    /// Svg.Draw (FitToSize false): fit the path's tight bounds to the max dimension.
    /// BaseSVGPathGeometry.Draw: the path fitted to the geometry's bounds (FitToSize false), with the active paint.
    fn draw_svg(&mut self, g: GeomId, path: &SvgPath, key: u64) {
        let (x, y) = (self.sc.x(g), self.sc.y(g));
        let gm = &mut self.sc.geoms[g];
        let (w, h) = (gm.width(), gm.height());
        let p = self.skia_state();
        self.svg(&p, path, key, (x, y, w, h), false);
    }

    /// Svg.Draw: the path translated and scaled into the box, by its tight bounds (`fit`: on both axes, else by its
    /// larger side), the paint's stroke width added to the bounds.
    fn svg(&mut self, p: &PaintState, path: &SvgPath, key: u64, (x, y, w, h): (f32, f32, f32, f32), fit: bool) {
        self.rec.save();
        let b = path.bounds;
        let bw = b[2] - b[0];
        let bh = b[3] - b[1];
        self.rec.translate(x + w / 2.0, y + h / 2.0);
        if fit {
            self.rec.scale(w / (bw + p.stroke_width), h / (bh + p.stroke_width));
        } else {
            let max_b = if bw < bh { bh } else { bw };
            self.rec.scale(w / (max_b + p.stroke_width), h / (max_b + p.stroke_width));
        }
        // SKRect.MidX / MidY: left + Width / 2
        self.rec.translate(-(b[0] + bw / 2.0), -(b[1] + bh / 2.0));
        let id = self.rec.static_path(key, &path.commands);
        self.rec.draw_path(p, id);
        self.rec.restore();
    }

    /// The legacy canvas.DrawText(text, x, y, paint) of a drawing command: the paint's own font (an SKPaint's: the
    /// default typeface, 12 unless the command sizes it, LinearMetrics and BaselineSnap, its edging from its
    /// antialiasing), FakeBoldText when the command is bold.
    fn draw_legacy_text(&mut self, p: &PaintState, text: &str, x: f32, y: f32, size: Option<f32>, bold: bool) {
        if text.is_empty() {
            return; // SKTextBlob.Create gives null: nothing is drawn
        }
        let tf = self.sc.text.default_typeface();
        let mut flags = crate::recorder::FONT_LINEAR_METRICS | crate::recorder::FONT_BASELINE_SNAP;
        if bold {
            flags |= crate::recorder::FONT_EMBOLDEN;
        }
        let edging = if p.antialias { 1 } else { 0 };
        let font = self.rec.font_with(&tf, size.unwrap_or(12.0), edging, flags);
        let units: Vec<u16> = text.encode_utf16().collect();
        self.rec.draw_text(p, x, y, font, &units);
    }

    /// DrawnGeometry.Draw: its program over its bounds and its variables.
    fn draw_drawn(&mut self, g: GeomId) {
        let (x, y) = (self.sc.x(g), self.sc.y(g));
        let gm = &mut self.sc.geoms[g];
        let (w, h) = (gm.width(), gm.height());
        let now = gm.now;
        let KindState::Drawn(d) = &mut gm.state else { unreachable!() };
        let Some(program) = d.program.clone() else { return };
        let mut valid = true;
        let transitions = &d.transitions;
        let vars: Vec<(String, f32)> =
            d.vars.iter_mut().map(|(k, m)| (k.clone(), m.get(now, transitions, &mut valid))).collect();
        if !valid {
            self.sc.geoms[g].valid = false;
        }
        self.run_program(&program, [x, y, w, h], &[], &vars);
    }

    /// DrawProgram.Run: the commands with the active paint (or their own), x y width height and the extra names.
    pub(crate) fn run_program(
        &mut self,
        program: &Program,
        base: [f32; 4],
        extra: &[(&str, crate::expr::Val)],
        vars: &[(String, f32)],
    ) {
        let paint = self.active_skia.map(|_| self.skia_state());
        let mut scope = crate::program::Scope { base: base.map(|v| v as f64), extra, vars, locals: Vec::new() };
        for step in program.steps.iter() {
            self.run_step(program, step, &mut scope, paint);
        }
    }

    fn run_step(
        &mut self,
        program: &Program,
        step: &crate::program::Step,
        s: &mut crate::program::Scope,
        paint: Option<PaintState>,
    ) {
        use crate::program::Step;
        let now = self.sc.time.now_ticks();
        let a = |s: &crate::program::Scope, x: &crate::program::Arg| s.arg(x, now).unwrap_or(f32::NAN);
        match step {
            Step::Painted(own, inner) => {
                let p = PaintState {
                    style: own.style,
                    color: own.color,
                    stroke_width: own.stroke_width.unwrap_or(0.0),
                    cap: 0,
                    join: 0,
                    miter: 4.0,
                    antialias: true,
                    shader: -1,
                    color_filter: -1,
                    image_filter: -1,
                    path_effect: -1,
                };
                self.run_step(program, inner, s, Some(p));
            }
            Step::For { name, from, to, step, body } => {
                let inc = step.as_ref().map(|x| a(s, x)).unwrap_or(1.0);
                if inc == 0.0 {
                    return;
                }
                let end = a(s, to);
                let mut i = a(s, from);
                while if inc > 0.0 { i < end } else { i > end } {
                    s.locals.push((name.clone(), i as f64));
                    for b in body.iter() {
                        self.run_step(program, b, s, paint);
                    }
                    s.locals.pop();
                    i += inc;
                }
            }
            _ => {
                let Some(p) = paint else { return };
                match step {
                    Step::Rect(r) => {
                        let (x, y, w, h) = (a(s, &r[0]), a(s, &r[1]), a(s, &r[2]), a(s, &r[3]));
                        self.rec.draw_rect(&p, x, y, x + w, y + h);
                    }
                    Step::Line(l) => {
                        let (x0, y0, x1, y1) = (a(s, &l[0]), a(s, &l[1]), a(s, &l[2]), a(s, &l[3]));
                        self.rec.draw_line(&p, x0, y0, x1, y1);
                    }
                    Step::Circle(c) => {
                        let (cx, cy, r) = (a(s, &c[0]), a(s, &c[1]), a(s, &c[2]));
                        self.rec.draw_circle(&p, cx, cy, r);
                    }
                    Step::Oval(o) => {
                        // SKRect.Create(x, y, w, h)
                        let (x, y, w, h) = (a(s, &o[0]), a(s, &o[1]), a(s, &o[2]), a(s, &o[3]));
                        self.rec.draw_oval(&p, x, y, x + w, y + h);
                    }
                    Step::Path { path, bounds, fit, index } => {
                        let b = match bounds {
                            Some(b) => (a(s, &b[0]), a(s, &b[1]), a(s, &b[2]), a(s, &b[3])),
                            None => (s.base[0] as f32, s.base[1] as f32, s.base[2] as f32, s.base[3] as f32),
                        };
                        let key = PROGRAM_PATH_KEY | (program.key.wrapping_add(*index as u64) & !PROGRAM_PATH_KEY);
                        self.svg(&p, path, key, b, *fit);
                    }
                    Step::Text { text, at, size, bold } => {
                        let Ok(t) = s.text(text, now) else { return };
                        let (x, y) = (a(s, &at[0]), a(s, &at[1]));
                        self.draw_legacy_text(&p, &t, x, y, *size, *bold);
                    }
                    Step::Painted(..) | Step::For { .. } => unreachable!(),
                }
            }
        }
    }

    /// Removes the completed segments a vector geometry drew (from its Commands and LowCommands).
    fn remove_segments(&mut self, g: GeomId, to_remove: &[SegmentId]) {
        let gm = &mut self.sc.geoms[g];
        for s in to_remove {
            for list in [&mut gm.commands, &mut gm.low_commands] {
                if let Some(i) = list.iter().position(|x| x == s) {
                    list.remove(i);
                }
            }
        }
    }

    /// VectorGeometry.Draw with CubicBezierAreaGeometry's open / segment / close.
    fn draw_vector(&mut self, g: GeomId) {
        if self.sc.geoms[g].commands.is_empty() {
            return;
        }
        // the list is lent while the segments draw (nothing reads it then), and given back before it changes
        let segments = std::mem::take(&mut self.sc.geoms[g].commands);
        let path = self.rec.begin_path();
        let mut is_valid = true;
        let mut to_remove: Vec<SegmentId> = Vec::new();
        let closing = self.sc.geoms[g].closing;
        for (i, &sid) in segments.iter().enumerate() {
            let s = &mut self.sc.segments[sid];
            s.valid = true;
            if i == 0 {
                match closing {
                    Closing::NotClosed => {
                        let (xi, yi) = (s.xi(), s.yi());
                        self.rec.path_commands(&[verb::MOVE, xi, yi]);
                    }
                    Closing::CloseToPivot => {
                        let xi = s.xi();
                        let pivot = self.sc.geoms[g].pivot();
                        self.rec.path_commands(&[verb::MOVE, xi, pivot]);
                        let s = &mut self.sc.segments[sid];
                        let (xi, yi) = (s.xi(), s.yi());
                        self.rec.path_commands(&[verb::LINE, xi, yi]);
                    }
                }
            }
            let s = &mut self.sc.segments[sid];
            let (xi, yi, xm, ym, xj, yj) = (s.xi(), s.yi(), s.xm(), s.ym(), s.xj(), s.yj());
            self.rec.path_commands(&[verb::CUBIC, xi, yi, xm, ym, xj, yj]);
            is_valid = is_valid && s.valid;
            if s.valid && s.remove_on_completed {
                to_remove.push(sid);
            }
        }
        let last = *segments.last().unwrap();
        self.sc.geoms[g].commands = segments;
        if !to_remove.is_empty() {
            let list = &mut self.sc.geoms[g].commands;
            for s in to_remove {
                if let Some(i) = list.iter().position(|&x| x == s) {
                    list.remove(i);
                }
                is_valid = false;
            }
        }
        if closing == Closing::CloseToPivot {
            let xj = self.sc.segments[last].xj();
            let pivot = self.sc.geoms[g].pivot();
            self.rec.path_commands(&[verb::LINE, xj, pivot, verb::CLOSE]);
        }
        let id = self.rec.end_path(path);
        let p = self.skia_state();
        self.rec.draw_path(&p, id);
        if !is_valid {
            self.sc.geoms[g].valid = false;
        }
    }

    /// CubicBezierBandGeometry.Draw: the high curve, a line to the low curve's end, the low curve backwards, closed.
    fn draw_band(&mut self, g: GeomId) {
        let gm = &self.sc.geoms[g];
        if gm.commands.is_empty() || gm.low_commands.is_empty() {
            return;
        }
        // the lists are lent while the segments draw (nothing reads them then), and given back before they change
        let high = std::mem::take(&mut self.sc.geoms[g].commands);
        let low = std::mem::take(&mut self.sc.geoms[g].low_commands);
        let path = self.rec.begin_path();
        let mut is_valid = true;
        let mut to_remove: Vec<SegmentId> = Vec::new();
        let segs = &mut self.sc.segments;
        for (i, &sid) in high.iter().enumerate() {
            let s = &mut segs[sid];
            s.valid = true;
            let (xi, yi, xm, ym, xj, yj) = (s.xi(), s.yi(), s.xm(), s.ym(), s.xj(), s.yj());
            if i == 0 {
                self.rec.path_commands(&[verb::MOVE, xi, yi]);
            }
            self.rec.path_commands(&[verb::CUBIC, xi, yi, xm, ym, xj, yj]);
            is_valid = is_valid && s.valid;
            if s.valid && s.remove_on_completed {
                to_remove.push(sid);
            }
        }
        let last_low = &mut segs[*low.last().unwrap()];
        let (lx, ly) = (last_low.xj(), last_low.yj());
        self.rec.path_commands(&[verb::LINE, lx, ly]);
        for k in (0..low.len()).rev() {
            segs[low[k]].valid = true;
            let (end_x, end_y) = match k {
                0 => {
                    let s = &mut segs[low[k]];
                    (s.xi(), s.yi())
                }
                _ => {
                    let prev = &mut segs[low[k - 1]];
                    (prev.xj(), prev.yj())
                }
            };
            let s = &mut segs[low[k]];
            let (xm, ym, xi, yi) = (s.xm(), s.ym(), s.xi(), s.yi());
            self.rec.path_commands(&[verb::CUBIC, xm, ym, xi, yi, end_x, end_y]);
            is_valid = is_valid && s.valid;
            if s.valid && s.remove_on_completed {
                to_remove.push(low[k]);
            }
        }
        self.rec.path_commands(&[verb::CLOSE]);
        let gm = &mut self.sc.geoms[g];
        gm.commands = high;
        gm.low_commands = low;
        if !to_remove.is_empty() {
            self.remove_segments(g, &to_remove);
            is_valid = false;
        }
        let id = self.rec.end_path(path);
        let p = self.skia_state();
        self.rec.draw_path(&p, id);
        if !is_valid {
            self.sc.geoms[g].valid = false;
        }
    }

    /// VectorGeometry.Draw with StepLineAreaGeometry's open / segment / close: the first segment only opens the
    /// path (at its end point), the next ones draw a horizontal then a vertical line to their end.
    fn draw_step_vector(&mut self, g: GeomId) {
        if self.sc.geoms[g].commands.is_empty() {
            return;
        }
        // the list is lent while the segments draw (nothing reads it then), and given back before it changes
        let segments = std::mem::take(&mut self.sc.geoms[g].commands);
        let path = self.rec.begin_path();
        let mut is_valid = true;
        let mut to_remove: Vec<SegmentId> = Vec::new();
        let closing = self.sc.geoms[g].closing;
        for (i, &sid) in segments.iter().enumerate() {
            let s = &mut self.sc.segments[sid];
            s.valid = true;
            if i == 0 {
                match closing {
                    Closing::NotClosed => {
                        let (xj, yj) = (s.xj(), s.yj());
                        self.rec.path_commands(&[verb::MOVE, xj, yj]);
                    }
                    Closing::CloseToPivot => {
                        let xj = s.xj();
                        let pivot = self.sc.geoms[g].pivot();
                        self.rec.path_commands(&[verb::MOVE, xj, pivot]);
                        let s = &mut self.sc.segments[sid];
                        let (xj, yj) = (s.xj(), s.yj());
                        self.rec.path_commands(&[verb::LINE, xj, yj]);
                    }
                }
            } else {
                let (xj, yi) = (s.xj(), s.yi());
                self.rec.path_commands(&[verb::LINE, xj, yi]);
                let (xj, yj) = (s.xj(), s.yj());
                self.rec.path_commands(&[verb::LINE, xj, yj]);
            }
            let s = &self.sc.segments[sid];
            is_valid = is_valid && s.valid;
            if s.valid && s.remove_on_completed {
                to_remove.push(sid);
            }
        }
        let last = *segments.last().unwrap();
        self.sc.geoms[g].commands = segments;
        if !to_remove.is_empty() {
            let list = &mut self.sc.geoms[g].commands;
            for s in to_remove {
                if let Some(i) = list.iter().position(|&x| x == s) {
                    list.remove(i);
                }
                is_valid = false;
            }
        }
        if closing == Closing::CloseToPivot {
            let xj = self.sc.segments[last].xj();
            let pivot = self.sc.geoms[g].pivot();
            self.rec.path_commands(&[verb::LINE, xj, pivot, verb::CLOSE]);
        }
        let id = self.rec.end_path(path);
        let p = self.skia_state();
        self.rec.draw_path(&p, id);
        if !is_valid {
            self.sc.geoms[g].valid = false;
        }
    }

    /// DrawingTextExtensions.DrawLabel (no background, LTR).
    fn draw_label(&mut self, g: GeomId) {
        let paint = self.sc.geoms[g].label_ref().paint.expect("a paint is required to draw a label");
        // PeekPaintInfo: UpdateSkiaPaint(null, null) + the font builder (the font only)
        let p = &mut self.sc.paints[paint];
        let mut s = p.update_skia(None);
        if let Some(cur) = p.skia {
            s.color = cur.color;
        }
        p.skia = Some(s);
        let blobs = self.sc.blob_array(g);
        let (w, h) = (blobs.width, blobs.height);
        let (x, y) = (self.sc.x(g), self.sc.y(g));
        let l = self.sc.geoms[g].label_ref();
        let (h_align, v_align, lines_alignment) = (l.h_align, l.v_align, l.lines_alignment);
        let rha = match h_align {
            Align::Start => 0.0,
            Align::Middle => -w / 2.0,
            Align::End => -w,
        };
        let rva = match v_align {
            Align::Start => 0.0,
            Align::Middle => -h / 2.0,
            Align::End => -h,
        };
        let rax = x + rha;
        let ray = y + rva;
        let pad = self.sc.geoms[g].padding();
        let content_width = w - pad.l - pad.r;
        let state = self.sc.paints[paint].state(paint.key(), self.rec);
        // LabelGeometry.Draw: DrawLabel(this, Opacity * context.ActiveOpacity), the background's alpha scaled by it
        let gm = &mut self.sc.geoms[g];
        let bg = gm.background();
        if !bg.empty {
            let opacity = gm.opacity() * self.active_opacity;
            let c = bg.color;
            let bg_paint = PaintState {
                style: 0,
                color: Color { r: c.r, g: c.g, b: c.b, a: (c.a as f32 * opacity) as u8 },
                stroke_width: 0.0,
                cap: 0,
                join: 0,
                miter: 4.0,
                antialias: false,
                shader: -1,
                color_filter: -1,
                image_filter: -1,
                path_effect: -1,
            };
            self.rec.draw_rect(&bg_paint, rax, ray, rax + w, ray + h);
        }
        for pb in blobs.blobs.iter() {
            if pb.is_new_line {
                continue;
            }
            let lw = blobs.line_widths[pb.line];
            let lao = match lines_alignment {
                Align::Middle => (content_width - lw) * 0.5,
                Align::End => content_width - lw,
                Align::Start => 0.0,
            };
            let font = self.rec.font(&pb.typeface, pb.font_size);
            let dx = (rax + pb.px + lao) as i32 as f32;
            let dy = (ray + pb.py) as i32 as f32;
            self.rec.draw_text_blob(&state, dx, dy, font, &pb.glyphs, &pb.positions, &pb.text);
        }
    }
}

/// LvcSize.GetRotatedSize(degrees).
pub fn rotated_size(width: f32, height: f32, degrees: f32) -> (f32, f32) {
    if degrees.abs() < 0.001 {
        return (width, height);
    }
    const TO_RADIANS: f64 = std::f64::consts::PI / 180.0;
    let mut degrees = degrees % 360.0;
    if degrees < 0.0 {
        degrees += 360.0;
    }
    if degrees > 180.0 {
        degrees = 360.0 - degrees;
    }
    if degrees > 90.0 && degrees <= 180.0 {
        degrees = 180.0 - degrees;
    }
    let r = degrees as f64 * TO_RADIANS;
    let w = (r.cos() * width as f64 + r.sin() * height as f64) as f32;
    let h = (r.sin() * width as f64 + r.cos() * height as f64) as f32;
    (w, h)
}

const IDENTITY: [f32; 9] = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];

/// SkMatrix::computeTypeMask, the bits the shim's Concat reads (translate 1, scale 2, affine 4, perspective 8).
fn type_mask(m: &[f32; 9]) -> u8 {
    if m[6] != 0.0 || m[7] != 0.0 || m[8] != 1.0 {
        return 15;
    }
    let mut mask = 0;
    if m[2] != 0.0 || m[5] != 0.0 {
        mask |= 1;
    }
    if m[1] != 0.0 || m[3] != 0.0 {
        mask |= 4 | 2;
    } else if m[0] != 1.0 || m[4] != 1.0 {
        mask |= 2;
    }
    mask
}

/// SKMatrix.Concat(a, b) = a * b, as the oracle's shim computes it (SkMatrix::setConcat of Skia m88: the
/// scale/translate fast path, else the double-precision products; perspective is not used here).
pub fn concat(a: &[f32; 9], b: &[f32; 9]) -> [f32; 9] {
    let (at, bt) = (type_mask(a), type_mask(b));
    if (at | bt) & (4 | 8) == 0 {
        return [a[0] * b[0], 0.0, a[0] * b[2] + a[2], 0.0, a[4] * b[4], a[4] * b[5] + a[5], 0.0, 0.0, 1.0];
    }
    let mam = |a: f32, b: f32, c: f32, d: f32| (a as f64 * b as f64 + c as f64 * d as f64) as f32;
    [
        mam(a[0], b[0], a[1], b[3]),
        mam(a[0], b[1], a[1], b[4]),
        mam(a[0], b[2], a[1], b[5]) + a[2],
        mam(a[3], b[0], a[4], b[3]),
        mam(a[3], b[1], a[4], b[4]),
        mam(a[3], b[2], a[4], b[5]) + a[5],
        0.0,
        0.0,
        1.0,
    ]
}

/// SKMatrix.CreateRotationDegrees(degrees, pivotX, pivotY).
fn rotation_degrees(degrees: f32, px: f32, py: f32) -> [f32; 9] {
    if degrees == 0.0 {
        return IDENTITY;
    }
    let radians = degrees * (std::f64::consts::PI as f32 / 180.0);
    let sin = (radians as f64).sin() as f32;
    let cos = (radians as f64).cos() as f32;
    let c = 1.0 - cos;
    [cos, -sin, sin * py + c * px, sin, cos, -sin * px + c * py, 0.0, 0.0, 1.0]
}

/// SKMatrix.CreateScale(x, y, pivotX, pivotY).
fn scale_matrix(x: f32, y: f32, px: f32, py: f32) -> [f32; 9] {
    if x == 1.0 && y == 1.0 {
        return IDENTITY;
    }
    [x, 0.0, px - x * px, 0.0, y, py - y * py, 0.0, 0.0, 1.0]
}

/// SKMatrix.CreateTranslation(x, y).
fn translation(x: f32, y: f32) -> [f32; 9] {
    if x == 0.0 && y == 0.0 {
        return IDENTITY;
    }
    [1.0, 0.0, x, 0.0, 1.0, y, 0.0, 0.0, 1.0]
}

/// SkiaSharpDrawingContext.BuildTransform: translate, then rotate, scale and skew about the transform origin (the
/// origin is measured only when one of these needs it: measuring has no effect of its own).
fn build_transform(sc: &mut Scene, g: GeomId) -> [f32; 9] {
    let mut m = IDENTITY;
    let gm = &mut sc.geoms[g];
    let t = gm.translate.get(gm.now, &gm.transitions, &mut gm.valid);
    if t.x != 0.0 || t.y != 0.0 {
        m = concat(&m, &translation(t.x, t.y));
    }
    let r = gm.rotate.get(gm.now, &gm.transitions, &mut gm.valid);
    let scale = gm.scale.get(gm.now, &gm.transitions, &mut gm.valid);
    let sk = gm.skew.get(gm.now, &gm.transitions, &mut gm.valid);
    let has_rotation = r.abs() > 0.0;
    let has_scale = scale.x != 1.0 || scale.y != 1.0;
    let has_skew = sk.x != 1.0 || sk.y != 1.0;
    if !(has_rotation || has_scale || has_skew) {
        return m;
    }
    let (mw, mh) = sc.measure(g);
    let gm = &mut sc.geoms[g];
    let o = gm.origin.get(gm.now, &gm.transitions, &mut gm.valid);
    let origin = (sc.x(g) + mw * o.x, sc.y(g) + mh * o.y);
    if has_rotation {
        m = concat(&m, &rotation_degrees(r, origin.0, origin.1));
    }
    if has_scale {
        m = concat(&m, &scale_matrix(scale.x, scale.y, origin.0, origin.1));
    }
    if has_skew {
        let skew = [
            1.0,
            (sk.x as f64 * std::f64::consts::PI / 180.0).tan() as f32,
            0.0,
            (sk.y as f64 * std::f64::consts::PI / 180.0).tan() as f32,
            1.0,
            0.0,
            0.0,
            0.0,
            1.0,
        ];
        m = concat(&m, &translation(origin.0, origin.1));
        m = concat(&m, &skew);
        m = concat(&m, &translation(-origin.0, -origin.1));
    }
    m
}

// ------------------------------------------------------------------------------------------------ SVG shapes

/// The recorder's per-frame path keys (CommandBuffer.Path caches an SKPath per frame by its identity): the static
/// shapes by their kind, a VariableSVGPathGeometry's own SKPath by its slot, a program's path command by the
/// program's text and the command's place.
const SVG_PATH_KEY: u64 = 2 << 32;
const PROGRAM_PATH_KEY: u64 = 1 << 63;

/// SVGPoints.Star (StarGeometry).
pub const STAR_SVG: &str = "M11.0137 2.76683C11.379 1.89022 12.6208 1.89022 12.9861 2.76683L14.9102 7.38462C15.0654 \
7.75726 15.4295 8 15.8332 8H20.893C21.8234 8 22.2893 9.12483 21.6314 9.78268L17.5391 13.875C17.2823 \
14.1318 17.185 14.5076 17.2847 14.8568L18.9076 20.5369C19.1816 21.496 18.1122 22.2767 17.2822 \
21.7234L12.5546 18.5716C12.2187 18.3477 11.7811 18.3477 11.4452 18.5717L6.72544 21.7182C5.89284 \
22.2732 4.81988 21.49 5.09479 20.5279L6.71509 14.8568C6.81486 14.5076 6.71747 14.1318 6.46068 \
13.875L2.38859 9.8029C1.72328 9.13758 2.19448 8 3.13538 8H8.16658C8.57028 8 8.93438 7.75726 9.08965 \
7.38462L11.0137 2.76683Z";

/// SVGPoints.Diamond (DiamondGeometry).
pub const DIAMOND_SVG: &str =
    "M7.92950166,15.644 L3.34050166,8.796 C2.88750166,8.342 2.88650166,7.608 3.33750166,7.155 \
L7.90350166,0.323 C8.35450166,-0.13 9.08950166,-0.128 9.54550166,0.325 L14.0865017,7.175 \
C14.5405017,7.628 14.5415017,8.363 14.0895017,8.816 L9.57150166,15.646 C9.57150166,15.646 \
8.38450166,16.097 7.92950166,15.644 Z";

/// SVGPoints.Heart (HeartGeometry).
pub const HEART_SVG: &str = "M5.36129 3.46995C6.03579 3.16081 6.76287 3 7.50002 3C8.23718 3 8.96425 3.16081 9.63875 \
3.46995C10.3129 3.77893 10.9185 4.22861 11.4239 4.78788C11.7322 5.12902 12.2678 5.12902 12.5761 4.78788C13.5979 \
3.65726 15.0068 3.00001 16.5 3.00001C17.9932 3.00001 19.4021 3.65726 20.4239 4.78788C21.4427 5.91515 22 7.42425 \
22 8.9792C22 10.5342 21.4427 12.0433 20.4239 13.1705L14.2257 20.0287C13.0346 21.3467 10.9654 21.3467 9.77429 \
20.0287L3.57613 13.1705C3.07086 12.6115 2.67474 11.9531 2.40602 11.2353C2.13731 10.5175 2 9.75113 2 8.9792C2 \
8.20728 2.13731 7.44094 2.40602 6.72315C2.67474 6.00531 3.07086 5.34694 3.57613 4.78788C4.08157 4.22861 \
4.68716 3.77893 5.36129 3.46995Z";

static SHAPES: [std::sync::OnceLock<SvgPath>; 3] =
    [std::sync::OnceLock::new(), std::sync::OnceLock::new(), std::sync::OnceLock::new()];

/// A static shape's path (the geometry class's static SKPath), parsed once: immutable process-wide data.
fn shape(kind: Kind) -> &'static SvgPath {
    let (i, text) = match kind {
        Kind::Star => (0, STAR_SVG),
        Kind::Diamond => (1, DIAMOND_SVG),
        _ => (2, HEART_SVG),
    };
    SHAPES[i].get_or_init(|| SvgPath::parse(text).expect("an SVGPoints path"))
}

impl crate::scene::Timed for Geom {
    #[inline]
    fn set_now(&mut self, now: i64) {
        self.now = now;
    }
}

impl crate::scene::Timed for Segment {
    #[inline]
    fn set_now(&mut self, now: i64) {
        self.now = now;
    }
}

impl crate::scene::Timed for Paint {
    #[inline]
    fn set_now(&mut self, now: i64) {
        self.now = now;
    }
}
