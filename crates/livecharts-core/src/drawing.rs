//! The drawn side: geometries (LiveChartsCore/Drawing + SkiaSharpView/Drawing/Geometries), segments, paints
//! (Paint + SkiaPaint + SolidColorPaint + DrawnTask), the motion canvas and its frame (CoreMotionCanvas.DrawFrame,
//! CanvasZone) and the drawing context (SkiaSharpDrawingContext), recording into buffer v2.

use crate::motion::{Anim, Color, Motion, Padding, Pt};
use crate::netset::NetMap;
use crate::recorder::{verb, PaintState, Recorder};
use crate::text::{self, BlobArray};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

thread_local! {
    static NEXT_ID: Cell<u32> = const { Cell::new(1) };
}

pub fn next_id() -> u32 {
    NEXT_ID.with(|c| {
        let v = c.get();
        c.set(v + 1);
        v
    })
}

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
    Star,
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
    /// PopUpGeometry (the default tooltip's shape).
    PopUp,
}

/// ContainerOrientation.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Orientation {
    Horizontal,
    Vertical,
}

/// CoreStackLayout's state.
pub struct StackState {
    pub children: Vec<Rc<Geom>>,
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
    pub drawable: Rc<Geom>,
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
    pub fn add_child(&mut self, child: Rc<Geom>, row: i32, column: i32, h: Option<Align>, v: Option<Align>) {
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
    pub content: Option<Rc<Geom>>,
    pub shape: Rc<Geom>,
}

/// The drawn layouts (Layout subclasses).
pub enum LayoutState {
    Stack(StackState),
    Table(TableState),
    Container(ContainerState),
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
    pub paint: Option<Rc<Paint>>,
    pub max_width: f32,
    blobs: Option<Rc<BlobArray>>,
    key: Option<(String, u32, [u32; 4], u32)>,
    prev_paint: u32,
}

/// One geometry. The motion properties of every kind live here; a kind only reads its own.
pub struct Geom {
    pub id: u32,
    pub kind: Kind,
    pub valid: Cell<bool>,
    pub remove_on_completed: Cell<bool>,
    pub has_transform: Cell<bool>,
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
    drop_shadow: RefCell<Option<Box<Motion<Option<Shadow>>>>>,
    drop_shadow_anim: Cell<Option<Anim>>,
    pub label: RefCell<Option<LabelState>>,
    pub commands: RefCell<Vec<Rc<Segment>>>,
    /// IBandVectorGeometry.LowCommands.
    pub low_commands: RefCell<Vec<Rc<Segment>>>,
    pub closing: Cell<Closing>,
    /// IDrawnElement.Parent: X and Y are relative to it (the layouts set it when they draw).
    parent: RefCell<Option<std::rc::Weak<Geom>>>,
    has_parent: Cell<bool>,
    /// DrawnGeometry.Fill / Stroke: the element's own paints (a label's Fill is its Paint, in `label`).
    pub fill: RefCell<Option<Rc<Paint>>>,
    pub stroke: RefCell<Option<Rc<Paint>>>,
    /// The layouts' state (Stack, Table, Container kinds).
    pub layout: RefCell<Option<Box<LayoutState>>>,
    /// PopUpGeometry's settings (PopUp kind).
    pub popup: Cell<PopUpState>,
    /// BaseLineGeometry.IsRelativeToLocation: X1 and Y1 are relative to X and Y.
    pub relative: Cell<bool>,
    /// Animatable._statesTracker: the visual states active on the element.
    pub states: RefCell<Option<Box<crate::states::StatesTracker>>>,
}

impl Geom {
    pub fn new(kind: Kind) -> Rc<Geom> {
        let label = kind == Kind::Label;
        Rc::new(Geom {
            id: next_id(),
            kind,
            valid: Cell::new(true),
            remove_on_completed: Cell::new(false),
            has_transform: Cell::new(false),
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
            // DrawnGeometry / BaseVectorGeometry: (0.5, 0.5); BaseLabelGeometry: not set, (0, 0)
            origin: Motion::new(if label { Pt::new(0.0, 0.0) } else { Pt::new(0.5, 0.5) }),
            translate: Motion::new(Pt::new(0.0, 0.0)),
            scale: Motion::new(Pt::new(1.0, 1.0)),
            skew: Motion::new(Pt::new(1.0, 1.0)),
            border_radius: Motion::new(Pt::new(8.0, 8.0)),
            padding: Motion::new(Padding::all(0.0)),
            drop_shadow: RefCell::new(None),
            drop_shadow_anim: Cell::new(None),
            label: RefCell::new(if label {
                Some(LabelState {
                    text: String::new(),
                    h_align: Align::Middle,
                    v_align: Align::Middle,
                    lines_alignment: Align::Start,
                    paint: None,
                    max_width: f32::MAX,
                    blobs: None,
                    key: None,
                    prev_paint: 0,
                })
            } else {
                None
            }),
            commands: RefCell::new(Vec::new()),
            low_commands: RefCell::new(Vec::new()),
            closing: Cell::new(Closing::NotClosed),
            parent: RefCell::new(None),
            has_parent: Cell::new(false),
            fill: RefCell::new(None),
            stroke: RefCell::new(None),
            layout: RefCell::new(None),
            popup: Cell::new(PopUpState {
                wedge: 15.0,
                wedge_thickness: 2.0,
                border_radius: 10.0,
                placement: Placement::Bottom,
            }),
            relative: Cell::new(false),
            states: RefCell::new(None),
        })
    }

    /// A layout element: a StackLayout (vertical/horizontal, middle aligned, no max size).
    pub fn stack(orientation: Orientation) -> Rc<Geom> {
        let g = Geom::new(Kind::Stack);
        *g.layout.borrow_mut() = Some(Box::new(LayoutState::Stack(StackState {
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
    pub fn table() -> Rc<Geom> {
        let g = Geom::new(Kind::Table);
        *g.layout.borrow_mut() = Some(Box::new(LayoutState::Table(TableState {
            rows: Vec::new(),
            h_align: Align::Middle,
            v_align: Align::Middle,
            max_row: 0,
            max_column: 0,
            sizes: Vec::new(),
        })));
        g
    }

    /// A Container with a shape (Kind::Rect for Container, Kind::PopUp for the default tooltip).
    pub fn container(shape: Kind) -> Rc<Geom> {
        let g = Geom::new(Kind::Container);
        *g.layout.borrow_mut() =
            Some(Box::new(LayoutState::Container(ContainerState { content: None, shape: Geom::new(shape) })));
        g
    }

    pub fn is_layout(&self) -> bool {
        matches!(self.kind, Kind::Stack | Kind::Table | Kind::Container)
    }

    /// The stack layout's state (panics for other kinds).
    pub fn with_stack<R>(&self, f: impl FnOnce(&mut StackState) -> R) -> R {
        match self.layout.borrow_mut().as_deref_mut() {
            Some(LayoutState::Stack(s)) => f(s),
            _ => panic!("not a stack layout"),
        }
    }

    pub fn with_table<R>(&self, f: impl FnOnce(&mut TableState) -> R) -> R {
        match self.layout.borrow_mut().as_deref_mut() {
            Some(LayoutState::Table(s)) => f(s),
            _ => panic!("not a table layout"),
        }
    }

    /// The container's shape.
    pub fn shape(&self) -> Rc<Geom> {
        match self.layout.borrow().as_deref() {
            Some(LayoutState::Container(c)) => c.shape.clone(),
            _ => panic!("not a container"),
        }
    }

    pub fn set_content(&self, content: Option<Rc<Geom>>) {
        match self.layout.borrow_mut().as_deref_mut() {
            Some(LayoutState::Container(c)) => c.content = content,
            _ => panic!("not a container"),
        }
    }

    /// IDrawnElement.Parent = parent.
    pub fn set_parent(&self, parent: &Rc<Geom>) {
        *self.parent.borrow_mut() = Some(Rc::downgrade(parent));
        self.has_parent.set(true);
    }

    fn parent_geom(&self) -> Option<Rc<Geom>> {
        if !self.has_parent.get() {
            return None;
        }
        self.parent.borrow().as_ref().and_then(|w| w.upgrade())
    }

    /// DrawnGeometry.Stroke = paint (the setter sets the paint's style).
    pub fn set_stroke(&self, p: Option<Rc<Paint>>) {
        if let Some(p) = &p {
            p.style.set(STYLE_STROKE);
        }
        *self.stroke.borrow_mut() = p;
    }

    /// DrawnGeometry.Fill = paint (the setter sets the paint's style); a label's Fill is its Paint.
    pub fn set_fill(&self, p: Option<Rc<Paint>>) {
        if self.kind == Kind::Label {
            // BaseLabelGeometry's Fill is its Paint (whose setter leaves the style)
            self.with_label(|l| l.paint = p);
            return;
        }
        if let Some(p) = &p {
            p.style.set(STYLE_FILL);
        }
        *self.fill.borrow_mut() = p;
    }

    pub fn is_vector(&self) -> bool {
        matches!(self.kind, Kind::Vector | Kind::StepVector | Kind::Band)
    }

    // ---- motion accessors (getter/setter pairs of the generated properties)
    /// X, plus the parent's X when the element has a parent.
    pub fn x(&self) -> f32 {
        let v = self.x.get(&self.valid);
        match self.parent_geom() {
            None => v,
            Some(p) => v + p.x(),
        }
    }
    pub fn set_x(&self, v: f32) {
        self.x.set(v, &self.valid)
    }
    pub fn y(&self) -> f32 {
        let v = self.y.get(&self.valid);
        match self.parent_geom() {
            None => v,
            Some(p) => v + p.y(),
        }
    }
    pub fn set_y(&self, v: f32) {
        self.y.set(v, &self.valid)
    }
    pub fn x1(&self) -> f32 {
        if self.relative.get() {
            self.x1.get(&self.valid) + self.x()
        } else {
            self.x1.get(&self.valid)
        }
    }
    pub fn set_x1(&self, v: f32) {
        self.x1.set(v, &self.valid)
    }
    pub fn y1(&self) -> f32 {
        if self.relative.get() {
            self.y1.get(&self.valid) + self.y()
        } else {
            self.y1.get(&self.valid)
        }
    }
    pub fn set_y1(&self, v: f32) {
        self.y1.set(v, &self.valid)
    }
    pub fn opacity(&self) -> f32 {
        self.opacity.get(&self.valid)
    }
    pub fn set_opacity(&self, v: f32) {
        self.opacity.set(v, &self.valid)
    }
    pub fn width(&self) -> f32 {
        self.width.get(&self.valid)
    }
    pub fn set_width(&self, v: f32) {
        self.width.set(v, &self.valid)
    }
    pub fn height(&self) -> f32 {
        self.height.get(&self.valid)
    }
    pub fn set_height(&self, v: f32) {
        self.height.set(v, &self.valid)
    }
    pub fn set_pivot(&self, v: f32) {
        self.pivot.set(v, &self.valid)
    }
    pub fn set_text_size(&self, v: f32) {
        self.text_size.set(v, &self.valid)
    }
    pub fn set_padding(&self, v: Padding) {
        self.padding.set(v, &self.valid)
    }
    pub fn set_border_radius(&self, v: Pt) {
        self.border_radius.set(v, &self.valid)
    }
    pub fn set_translate(&self, v: Pt) {
        self.translate.set(v, &self.valid);
        if !self.is_layout() {
            self.has_transform.set(true);
        }
    }
    pub fn set_stroke_thickness(&self, v: f32) {
        self.stroke_thickness.set(v, &self.valid)
    }
    /// ScaleTransform (a geometry's OnScaleTransformChanged marks the transform; a layout's HasTransform stays false).
    pub fn set_scale(&self, v: Pt) {
        self.scale.set(v, &self.valid);
        if !self.is_layout() {
            self.has_transform.set(true);
        }
    }
    pub fn set_skew(&self, v: Pt) {
        self.skew.set(v, &self.valid);
        if !self.is_layout() {
            self.has_transform.set(true);
        }
    }
    pub fn rotate(&self) -> f32 {
        self.rotate.get(&self.valid)
    }
    /// RotateTransform (OnRotateTransformChanged: any set marks the transform).
    pub fn set_rotate(&self, v: f32) {
        self.rotate.set(v, &self.valid);
        if !self.is_layout() {
            self.has_transform.set(true);
        }
    }

    fn all_motions_f32(&self) -> [&Motion<f32>; 11] {
        [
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
        ]
    }

    /// Animatable.SetTransition(animation) for every property (null property list).
    pub fn set_transition_all(&self, a: Option<Anim>) {
        for m in self.all_motions_f32() {
            m.set_anim(a);
        }
        for m in [&self.origin, &self.translate, &self.scale, &self.skew, &self.border_radius] {
            m.set_anim(a);
        }
        self.padding.set_anim(a);
        self.drop_shadow_anim.set(a);
        if let Some(m) = self.drop_shadow.borrow().as_ref() {
            m.set_anim(a);
        }
    }

    /// CompleteTransition(null) (a vector geometry completes its segments too).
    pub fn complete_transition_all(&self) {
        if self.is_vector() {
            for s in self.commands.borrow().iter() {
                s.complete_transition_all();
            }
        }
        for m in self.all_motions_f32() {
            m.finish();
        }
        for m in [&self.origin, &self.translate, &self.scale, &self.skew, &self.border_radius] {
            m.finish();
        }
        self.padding.finish();
        if let Some(m) = self.drop_shadow.borrow().as_ref() {
            m.finish();
        }
    }

    /// Animatable.Animate(animation) = SetTransition + CompleteTransition, every property.
    pub fn animate_all(&self, a: Anim) {
        self.set_transition_all(Some(a));
        self.complete_transition_all();
    }

    /// Animate(animation, X, Y): the section labels.
    pub fn animate_xy(&self, a: Anim) {
        for m in [&self.x, &self.y] {
            m.set_anim(Some(a));
            m.finish();
        }
    }

    /// Animate(animation, X, Y, Opacity): the axis labels.
    pub fn animate_xy_opacity(&self, a: Anim) {
        for m in [&self.x, &self.y, &self.opacity] {
            m.set_anim(Some(a));
            m.finish();
        }
    }

    /// DropShadow's getter.
    pub fn drop_shadow(&self) -> Option<Shadow> {
        self.drop_shadow.borrow().as_ref().and_then(|m| m.get(&self.valid))
    }

    /// DropShadow's motion target (ToValue).
    pub fn drop_shadow_target(&self) -> Option<Shadow> {
        self.drop_shadow.borrow().as_ref().and_then(|m| m.to_value())
    }

    /// DropShadow's setter (the motion starts from null, with the element's transition).
    pub fn set_drop_shadow(&self, v: Option<Shadow>) {
        let mut m = self.drop_shadow.borrow_mut();
        let m = m.get_or_insert_with(|| {
            let m = Motion::new(None);
            m.set_anim(self.drop_shadow_anim.get());
            Box::new(m)
        });
        m.set(v, &self.valid);
    }

    /// IDrawnElement.StrokeThickness: a motion property of geometries, a constant 1 for labels.
    fn element_stroke_thickness(&self) -> f32 {
        if self.kind == Kind::Label {
            1.0
        } else {
            self.stroke_thickness.get(&self.valid)
        }
    }

    // ---- labels

    pub fn with_label<R>(&self, f: impl FnOnce(&mut LabelState) -> R) -> R {
        f(self.label.borrow_mut().as_mut().unwrap())
    }

    /// LabelGeometry.BlobArray: rebuilt when the (text, size, padding, max width) key or the paint changed, and
    /// never for an empty text (the previous blobs stay).
    pub fn blob_array(&self) -> Rc<BlobArray> {
        let text_size = self.text_size.get(&self.valid);
        let padding = self.padding.get(&self.valid);
        let mut ls = self.label.borrow_mut();
        let ls = ls.as_mut().unwrap();
        let paint_id = ls.paint.as_ref().map(|p| p.id).unwrap_or(0);
        let key = (
            ls.text.clone(),
            text_size.to_bits(),
            [padding.l.to_bits(), padding.t.to_bits(), padding.r.to_bits(), padding.b.to_bits()],
            ls.max_width.to_bits(),
        );
        let changed = ls.blobs.is_none() || ls.key.as_ref() != Some(&key) || ls.prev_paint != paint_id;
        if !changed || ls.text.is_empty() {
            return ls.blobs.clone().unwrap_or_else(|| Rc::new(BlobArray::default()));
        }
        let tf = ls.paint.as_ref().map(|p| p.typeface()).unwrap_or_else(text::default_typeface);
        let b = Rc::new(text::blob_array(&ls.text, &tf, text_size, padding, ls.max_width));
        ls.blobs = Some(b.clone());
        ls.key = Some(key);
        ls.prev_paint = paint_id;
        b
    }

    /// IDrawnElement.Measure().
    pub fn measure(&self) -> (f32, f32) {
        match self.kind {
            Kind::Label => {
                let b = self.blob_array();
                rotated_size(b.width, b.height, self.rotate())
            }
            Kind::Line => ((self.x1() - self.x()).abs(), (self.y1() - self.y()).abs()),
            Kind::Vector | Kind::StepVector | Kind::Band => (0.0, 0.0),
            Kind::Stack => self.measure_stack(),
            Kind::Table => self.measure_table(),
            Kind::Container => {
                let content = match self.layout.borrow().as_deref() {
                    Some(LayoutState::Container(c)) => c.content.clone(),
                    _ => None,
                };
                content.expect("Content not found").measure()
            }
            _ => (self.width(), self.height()),
        }
    }

    /// CoreStackLayout.Measure: places the children (X along the line, Y aligned in the line, or the transpose).
    fn measure_stack(&self) -> (f32, f32) {
        let padding = self.padding.get(&self.valid);
        let (children, orientation, v_align, h_align, max_width, max_height) = match self.layout.borrow().as_deref() {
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
        let mut line: Vec<(Rc<Geom>, (f32, f32))> = Vec::new();
        let align_current_line =
            |line: &mut Vec<(Rc<Geom>, (f32, f32))>, xl: f32, yl: f32, row_height: f32, column_width: f32| {
                let mut mx = -1f32;
                let mut my = -1f32;
                for (child, size) in line.iter() {
                    if orientation == Orientation::Horizontal {
                        child.set_y(match v_align {
                            Align::Start => yl,
                            Align::Middle => yl + (row_height - size.1) / 2.0,
                            Align::End => yl + row_height - size.1,
                        });
                    } else {
                        child.set_x(match h_align {
                            Align::Start => xl,
                            Align::Middle => xl + (column_width - size.0) / 2.0,
                            Align::End => xl + column_width - size.0,
                        });
                    }
                    let cs = child.measure();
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
        for child in children.iter() {
            let cs = child.measure();
            if orientation == Orientation::Horizontal {
                if ((xl + cs.0) as f64) > max_width {
                    let ls = align_current_line(&mut line, xl, yl, row_height, column_width);
                    xl = padding.l;
                    yl += ls.1;
                    row_height = -1.0;
                }
                if row_height < cs.1 {
                    row_height = cs.1;
                }
                child.set_x(xl);
                xl += cs.0;
            } else {
                if ((yl + cs.1) as f64) > max_height {
                    let ls = align_current_line(&mut line, xl, yl, row_height, column_width);
                    yl = padding.t;
                    xl += ls.0;
                    column_width = -1.0;
                }
                if column_width < cs.0 {
                    column_width = cs.0;
                }
                child.set_y(yl);
                yl += cs.1;
            }
            if xl > mx {
                mx = xl;
            }
            if yl > my {
                my = yl;
            }
            line.push((child.clone(), cs));
        }
        if !line.is_empty() {
            let ls = align_current_line(&mut line, xl, yl, row_height, column_width);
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
    fn measure_table(&self) -> (f32, f32) {
        let padding = self.padding.get(&self.valid);
        let mut layout = self.layout.borrow_mut();
        let t = match layout.as_deref_mut() {
            Some(LayoutState::Table(t)) => t,
            _ => unreachable!(),
        };
        let (max_row, max_column) = (t.max_row, t.max_column);
        let cols = (max_column + 2) as usize;
        let mut sizes = vec![(0f32, 0f32); ((max_row + 2) as usize) * cols];
        let mut max_h = padding.t;
        let mr = (max_row + 1) as usize;
        let mc = (max_column + 1) as usize;
        for r in 0..=max_row {
            let Some((_, row)) = t.rows.iter().find(|(k, _)| *k == r) else { continue };
            let ru = r as usize;
            for c in 0..=max_column {
                let cu = c as usize;
                let cell_size = sizes[ru * cols + cu];
                let row_size = sizes[ru * cols + mc];
                let column_size = sizes[mr * cols + cu];
                let Some(cell) = row.iter().find(|x| x.column == c) else { continue };
                let child = cell.drawable.measure();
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
        t.sizes = sizes;
        (max_w + padding.r, max_h + padding.b)
    }
}

/// Segment / CubicBezierSegment.
pub struct Segment {
    pub id: Cell<i32>,
    pub valid: Cell<bool>,
    pub remove_on_completed: Cell<bool>,
    pub xi: Motion<f32>,
    pub yi: Motion<f32>,
    pub xm: Motion<f32>,
    pub ym: Motion<f32>,
    pub xj: Motion<f32>,
    pub yj: Motion<f32>,
}

impl Segment {
    pub fn new() -> Rc<Segment> {
        Rc::new(Segment {
            id: Cell::new(0),
            valid: Cell::new(true),
            remove_on_completed: Cell::new(false),
            xi: Motion::new(0.0),
            yi: Motion::new(0.0),
            xm: Motion::new(0.0),
            ym: Motion::new(0.0),
            xj: Motion::new(0.0),
            yj: Motion::new(0.0),
        })
    }
    fn all(&self) -> [&Motion<f32>; 6] {
        [&self.xi, &self.yi, &self.xm, &self.ym, &self.xj, &self.yj]
    }
    pub fn animate_all(&self, a: Anim) {
        for m in self.all() {
            m.set_anim(Some(a));
        }
        self.complete_transition_all();
    }
    pub fn complete_transition_all(&self) {
        for m in self.all() {
            m.finish();
        }
    }
    pub fn set(&self, m: &Motion<f32>, v: f32) {
        m.set(v, &self.valid)
    }
    pub fn get(&self, m: &Motion<f32>) -> f32 {
        m.get(&self.valid)
    }
    /// CubicBezierSegment.Follows(segment).
    pub fn follows(&self, s: &Segment) {
        self.valid.set(s.valid.get());
        self.remove_on_completed.set(s.remove_on_completed.get());
        self.xi.copy_from(&s.xj);
        self.xj.copy_from(&s.xj);
        self.yi.copy_from(&s.yj);
        self.yj.copy_from(&s.yj);
        self.xm.copy_from(&s.xj);
        self.ym.copy_from(&s.yj);
    }
    /// CubicBezierSegment.Copy(segment).
    pub fn copy(&self, s: &Segment) {
        self.valid.set(s.valid.get());
        self.remove_on_completed.set(s.remove_on_completed.get());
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
    pub geom: Rc<Geom>,
    last: Option<usize>,
    /// Over the band's LowCommands instead of its Commands.
    low: bool,
}

impl VectorManager {
    pub fn new(geom: Rc<Geom>) -> VectorManager {
        VectorManager { geom, last: None, low: false }
    }

    /// new VectorManager(band.LowCommands).
    pub fn new_low(geom: Rc<Geom>) -> VectorManager {
        VectorManager { geom, last: None, low: true }
    }

    fn list(&self) -> std::cell::RefMut<'_, Vec<Rc<Segment>>> {
        if self.low {
            self.geom.low_commands.borrow_mut()
        } else {
            self.geom.commands.borrow_mut()
        }
    }

    pub fn add_consecutive_segment(&mut self, segment: &Rc<Segment>, is_new: bool) {
        let geom = self.geom.clone();
        let mut list = if self.low { geom.low_commands.borrow_mut() } else { geom.commands.borrow_mut() };
        let cur = match self.last {
            None => 0,
            Some(i) => i + 1,
        };
        while cur < list.len() {
            if Rc::ptr_eq(&list[cur], segment) {
                self.last = Some(cur);
                return;
            }
            if list[cur].id.get() >= segment.id.get() {
                break;
            }
            list.remove(cur);
        }
        let mut did_copy = false;
        if cur < list.len() && list[cur].id.get() == segment.id.get() {
            if is_new {
                segment.copy(&list[cur]);
                did_copy = true;
            }
            list.remove(cur);
        }
        if cur >= list.len() {
            if is_new && !did_copy {
                if let Some(last) = list.last() {
                    segment.follows(last);
                }
            }
            list.push(segment.clone());
            self.last = Some(list.len() - 1);
        } else {
            if is_new && !did_copy && cur > 0 {
                let prev = list[cur - 1].clone();
                segment.follows(&prev);
            }
            list.insert(cur, segment.clone());
            self.last = Some(cur);
        }
    }

    pub fn trim_tail(&mut self) {
        if let Some(i) = self.last {
            self.list().truncate(i + 1);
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

thread_local! {
    /// The gradient paints alive on this thread: while there are none, no paint reads the canvas' local clip bounds,
    /// and the recorder skips tracking the canvas matrix and clip (a frame's cost, mostly the per-geometry transforms).
    static LIVE_GRADIENTS: Cell<usize> = const { Cell::new(0) };
}

/// Whether a paint may read the canvas' local clip bounds (a gradient paint is alive).
pub fn gradients_alive() -> bool {
    LIVE_GRADIENTS.with(|c| c.get() > 0)
}

impl Drop for Paint {
    fn drop(&mut self) {
        if self.gradient.is_some() {
            LIVE_GRADIENTS.with(|c| c.set(c.get() - 1));
        }
    }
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

/// LinearGradientPaint's stops and points (relative to the clip bounds).
pub struct Gradient {
    pub stops: Vec<Color>,
    pub start: (f32, f32),
    pub end: (f32, f32),
    /// SKShaderTileMode.
    pub tile: u8,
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
    pub id: u32,
    pub drawn_task: bool,
    pub valid: Cell<bool>,
    pub style: Cell<u8>,
    pub zindex: Cell<f64>,
    pub color: Motion<Color>,
    pub stroke_thickness: Motion<f32>,
    pub stroke_miter: Motion<f32>,
    /// SKStrokeCap: 0 butt, 1 round, 2 square.
    pub stroke_cap: Cell<u8>,
    /// SkiaPaint.PathEffect (dashes only); the native effect is keyed by the paint.
    pub path_effect: RefCell<Option<Rc<DashEffect>>>,
    /// SkiaPaint.SKTypeface (null = the fallback, the default typeface).
    pub typeface: RefCell<Option<Rc<text::Typeface>>>,
    pub geometries: RefCell<NetMap<u32, Rc<Geom>>>,
    skia: Cell<Option<SkiaState>>,
    /// A LinearGradientPaint.
    pub gradient: Option<Gradient>,
    /// The cached shader: (shader object, the clip it was built for).
    shader: Cell<Option<(u32, [f32; 4], (f32, f32), (f32, f32))>>,
    /// LinearGradientPaint._opacityFilter: (alpha, filter object).
    opacity_filter: Cell<Option<(u8, u32)>>,
    /// SkiaPaint.ImageFilter (a DropShadow; its native filter is built once).
    pub image_filter: Cell<Option<(Shadow, u32)>>,
}

impl Paint {
    pub fn solid(color: Color, stroke_thickness: f32) -> Rc<Paint> {
        Rc::new(Paint {
            id: next_id(),
            drawn_task: false,
            valid: Cell::new(true),
            style: Cell::new(0),
            zindex: Cell::new(0.0),
            color: Motion::new(color),
            stroke_thickness: Motion::new(stroke_thickness),
            stroke_miter: Motion::new(0.0),
            stroke_cap: Cell::new(0),
            path_effect: RefCell::new(None),
            typeface: RefCell::new(None),
            geometries: RefCell::new(NetMap::new()),
            skia: Cell::new(None),
            gradient: None,
            shader: Cell::new(None),
            opacity_filter: Cell::new(None),
            image_filter: Cell::new(None),
        })
    }

    /// LinearGradientPaint(stops, start, end): the SKPaint's color is the default black.
    pub fn linear_gradient(stops: Vec<Color>, start: (f32, f32), end: (f32, f32), tile: u8) -> Rc<Paint> {
        LIVE_GRADIENTS.with(|c| c.set(c.get() + 1));
        Rc::new(Paint {
            id: next_id(),
            drawn_task: false,
            valid: Cell::new(true),
            style: Cell::new(0),
            zindex: Cell::new(0.0),
            color: Motion::new(Color::rgba(0, 0, 0, 255)),
            stroke_thickness: Motion::new(1.0),
            stroke_miter: Motion::new(0.0),
            stroke_cap: Cell::new(0),
            path_effect: RefCell::new(None),
            typeface: RefCell::new(None),
            geometries: RefCell::new(NetMap::new()),
            skia: Cell::new(None),
            gradient: Some(Gradient { stops, start, end, tile }),
            shader: Cell::new(None),
            opacity_filter: Cell::new(None),
            image_filter: Cell::new(None),
        })
    }

    /// SkiaPaint.ImageFilter = a DropShadow.
    pub fn set_drop_shadow(&self, s: Option<Shadow>) {
        self.image_filter.set(s.map(|s| (s, next_id())));
    }

    pub fn drawn_task(g: &Rc<Geom>) -> Rc<Paint> {
        let p = Rc::new(Paint {
            id: next_id(),
            drawn_task: true,
            valid: Cell::new(true),
            style: Cell::new(0),
            zindex: Cell::new(0.0),
            color: Motion::new(Color::default()),
            stroke_thickness: Motion::new(1.0),
            stroke_miter: Motion::new(0.0),
            stroke_cap: Cell::new(0),
            path_effect: RefCell::new(None),
            typeface: RefCell::new(None),
            geometries: RefCell::new(NetMap::new()),
            skia: Cell::new(None),
            gradient: None,
            shader: Cell::new(None),
            opacity_filter: Cell::new(None),
            image_filter: Cell::new(None),
        });
        p.add_geometry(g);
        p
    }

    /// SkiaPaint.GetSKTypeface(): the paint's typeface, or the fallback (the default typeface).
    pub fn typeface(&self) -> Rc<text::Typeface> {
        self.typeface.borrow().clone().unwrap_or_else(text::default_typeface)
    }

    pub fn add_geometry(&self, g: &Rc<Geom>) {
        self.geometries.borrow_mut().add(g.id, g.clone());
        self.valid.set(false);
    }

    pub fn remove_geometry(&self, g: &Geom) {
        self.geometries.borrow_mut().remove(&g.id);
        self.valid.set(false);
    }

    /// Paint.ReleaseCanvas: the paint forgets its geometry set for the canvas.
    pub fn release_canvas(&self) {
        *self.geometries.borrow_mut() = NetMap::new();
    }

    pub fn clear_geometries(&self) {
        let mut gs = self.geometries.borrow_mut();
        if gs.is_empty() {
            return;
        }
        gs.clear();
        self.valid.set(false);
    }

    fn color_now(&self) -> Color {
        self.color.get(&self.valid)
    }

    /// SkiaPaint.UpdateSkiaPaint(context, drawnElement).
    fn update_skia(&self, element: Option<&Geom>) -> SkiaState {
        let mut s = self.skia.get().unwrap_or(SkiaState {
            style: if self.style.get() & STYLE_STROKE != 0 { 1 } else { 0 },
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
        s.cap = self.stroke_cap.get();
        s.miter = self.stroke_miter.get(&self.valid);
        s.stroke_width = self.stroke_thickness.get(&self.valid);
        s.image_filter = self.image_filter.get().map(|(f, key)| (key, f));
        if let Some(e) = element {
            s.stroke_width = e.element_stroke_thickness();
        }
        self.skia.set(Some(s));
        s
    }

    /// SolidColorPaint.OnPaintStarted (UpdateSkiaPaint, then the color), LinearGradientPaint.OnPaintStarted
    /// (UpdateSkiaPaint, then the shader for the canvas' local clip bounds).
    fn on_paint_started(&self, element: Option<&Geom>, rec: &Recorder) {
        let mut s = self.update_skia(element);
        match &self.gradient {
            None => {
                let c = self.color_now();
                if s.color != c {
                    s.color = c;
                }
            }
            Some(g) => {
                let clip = rec.local_clip_bounds();
                let shader = match self.shader.get() {
                    Some((key, built, start, end)) if built == clip => (key, start, end),
                    _ => {
                        let (xf, yf) = (clip[0], clip[1]);
                        let xt = xf + (clip[2] - clip[0]);
                        let yt = yf + (clip[3] - clip[1]);
                        let start = (xf + (xt - xf) * g.start.0, yf + (yt - yf) * g.start.1);
                        let end = (xf + (xt - xf) * g.end.0, yf + (yt - yf) * g.end.1);
                        let key = next_id();
                        self.shader.set(Some((key, clip, start, end)));
                        (key, start, end)
                    }
                };
                s.shader = Some(shader);
            }
        }
        self.skia.set(Some(s));
    }

    /// ApplyOpacityMask: a solid paint's color takes the opacity; a gradient takes a DstIn color filter (cached
    /// by its alpha).
    fn apply_opacity_mask(&self, opacity: f32) {
        let Some(mut s) = self.skia.get() else { return };
        if self.gradient.is_some() {
            if opacity > 0.99 {
                return;
            }
            let a = (255.0 * opacity) as u8;
            let key = match self.opacity_filter.get() {
                Some((alpha, key)) if alpha == a => key,
                _ => {
                    let key = next_id();
                    self.opacity_filter.set(Some((a, key)));
                    key
                }
            };
            s.color_filter = Some((key, Color::rgba(255, 255, 255, a)));
        } else {
            let base = self.color_now();
            s.color = Color::rgba(base.r, base.g, base.b, (base.a as f32 * opacity) as u8);
        }
        self.skia.set(Some(s));
    }

    /// DrawElement's per-element shadow: a new SKImageFilter on the native paint (floored by the paint's own drop
    /// shadow: its radius grows from the base's, the offset and color are the base's). Returns the filter it
    /// replaced.
    fn element_shadow(&self, shadow: Shadow) -> Option<(u32, Shadow)> {
        let mut s = self.skia.get()?;
        let original = s.image_filter;
        let mut f = shadow;
        if let Some((base, _)) = self.image_filter.get() {
            // Math.Max(float, float): NaN wins
            let max = |a: f32, b: f32| if a.is_nan() || b.is_nan() { f32::NAN } else { a.max(b) };
            f.sigma_x = max(f.sigma_x, base.sigma_x);
            f.sigma_y = max(f.sigma_y, base.sigma_y);
            f.dx = base.dx;
            f.dy = base.dy;
            f.color = base.color;
        }
        s.image_filter = Some((next_id(), f));
        self.skia.set(Some(s));
        original
    }

    fn restore_image_filter(&self, original: Option<(u32, Shadow)>) {
        let Some(mut s) = self.skia.get() else { return };
        s.image_filter = original;
        self.skia.set(Some(s));
    }

    fn restore_opacity_mask(&self) {
        let Some(mut s) = self.skia.get() else { return };
        if self.gradient.is_some() {
            s.color_filter = None;
        } else {
            s.color = self.color_now();
        }
        self.skia.set(Some(s));
    }

    /// The SKPaint as CommandBuffer.UsePaint reads it (its path effect defined in the frame on first use).
    fn state(&self, rec: &mut Recorder) -> PaintState {
        let s = self.skia.get().unwrap();
        // CommandBuffer.UsePaint: the shader, the color filter, the image filter, the path effect
        let shader = match (s.shader, &self.gradient) {
            (Some((key, start, end)), Some(g)) => rec.linear_gradient(key, start, end, &g.stops, g.tile),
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
        let path_effect = match &*self.path_effect.borrow() {
            Some(e) if e.is_valid() => rec.dash_effect(self.id, &e.intervals, e.phase),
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

    pub fn complete_transition_all(&self) {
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
    pub tasks: NetMap<u32, Rc<Paint>>,
}

/// CoreMotionCanvas.
#[derive(Default)]
pub struct MotionCanvas {
    pub zones: [Zone; 6],
    pub valid: bool,
    pub disable_animations: bool,
}

impl MotionCanvas {
    pub fn add_task(&mut self, task: &Rc<Paint>, zone: usize) {
        self.zones[zone].tasks.add(task.id, task.clone());
    }

    pub fn remove_task(&mut self, task: &Paint) {
        for z in self.zones.iter_mut() {
            if z.tasks.remove(&task.id).is_some() {
                break;
            }
        }
    }

    pub fn invalidate(&mut self) {
        self.valid = false;
    }

    /// CoreMotionCanvas.DrawFrame with a SkiaSharpDrawingContext (background cleared first).
    pub fn draw_frame(&mut self, rec: &mut Recorder, background: Color) {
        rec.clear(background); // OnBeginDraw: an opaque background is Clear(color)
        let mut ctx = Ctx { rec, active_paint: None, active_skia: None, active_opacity: 1.0 };
        let mut is_valid = true;
        let mut to_remove: Vec<(Rc<Paint>, Rc<Geom>)> = Vec::new();
        for &zi in DRAW_ORDER.iter() {
            let zone = &self.zones[zi];
            let mut state_id = 0;
            if let Some((x, y, w, h)) = zone.clip {
                state_id = ctx.rec.save();
                ctx.rec.clip_rect(x, y, x + w, y + h);
            }
            // EnumerateTasks: the zone's paints ordered by ZIndex (a stable sort of the set's order)
            let mut tasks: Vec<Rc<Paint>> = zone.tasks.values().cloned().collect();
            tasks.sort_by(|a, b| a.zindex.get().partial_cmp(&b.zindex.get()).unwrap_or(std::cmp::Ordering::Equal));
            for task in tasks.iter() {
                if self.disable_animations {
                    task.complete_transition_all();
                }
                task.valid.set(true);
                ctx.select_paint(task);
                let geoms: Vec<Rc<Geom>> = task.geometries.borrow().values().cloned().collect();
                for g in geoms.iter() {
                    if self.disable_animations {
                        g.complete_transition_all();
                    }
                    g.valid.set(true);
                    ctx.active_opacity = g.opacity();
                    ctx.draw(g);
                    is_valid = is_valid && g.valid.get();
                    if g.valid.get() && g.remove_on_completed.get() {
                        to_remove.push((task.clone(), g.clone()));
                    }
                }
                is_valid = is_valid && task.valid.get();
                ctx.active_paint = None;
                ctx.active_skia = None;
            }
            if zone.clip.is_some() {
                ctx.rec.restore_to_count(state_id);
            }
        }
        for (task, g) in to_remove {
            task.remove_geometry(&g);
            is_valid = false;
        }
        self.valid = is_valid;
    }
}

/// SkiaSharpDrawingContext's drawing state.
struct Ctx<'a> {
    rec: &'a mut Recorder,
    active_paint: Option<Rc<Paint>>,
    active_skia: Option<Rc<Paint>>,
    active_opacity: f32,
}

impl Ctx<'_> {
    fn select_paint(&mut self, paint: &Rc<Paint>) {
        self.active_paint = Some(paint.clone());
        self.on_paint_started(paint, None);
    }

    fn on_paint_started(&mut self, paint: &Rc<Paint>, element: Option<&Geom>) {
        if paint.drawn_task {
            self.active_paint = None; // DrawnTask: the elements draw with their own paints
            return;
        }
        paint.on_paint_started(element, self.rec);
        self.active_skia = Some(paint.clone());
    }

    fn skia_state(&mut self) -> PaintState {
        self.active_skia.as_ref().unwrap().state(self.rec)
    }

    fn draw(&mut self, g: &Rc<Geom>) {
        let opacity = self.active_opacity;
        let mut canvas_state = 0;
        let has_transform = g.has_transform.get();
        if has_transform {
            canvas_state = self.rec.save();
            let m = build_transform(g);
            self.rec.concat(&m);
        }
        if g.is_layout() {
            // a layout's Stroke is MeasureTask.Instance (its Fill and Paint are null): DrawByPaint(MeasureTask) draws
            // the element without starting a paint (the layouts are drawn by drawn tasks, no active paint)
            self.draw_element(g, opacity);
        } else {
            // element.Fill (a label's Paint), element.Stroke, element.Paint (a label's is its Fill: drawn once)
            let fill = if g.kind == Kind::Label { g.with_label(|l| l.paint.clone()) } else { g.fill.borrow().clone() };
            let stroke = g.stroke.borrow().clone();
            match self.active_paint.as_ref().map(|p| p.style.get()) {
                None => {
                    if let Some(fill) = fill {
                        self.draw_by_paint(&fill, g, opacity);
                    }
                    if let Some(stroke) = stroke {
                        self.draw_by_paint(&stroke, g, opacity);
                    }
                }
                Some(style) => {
                    if style & STYLE_FILL != 0 {
                        match &fill {
                            None => self.draw_element(g, opacity),
                            Some(fill) => self.draw_by_paint(fill, g, opacity),
                        }
                    }
                    if style & STYLE_STROKE != 0 {
                        match &stroke {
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

    fn draw_by_paint(&mut self, paint: &Rc<Paint>, g: &Rc<Geom>, opacity: f32) {
        let original_skia = self.active_skia.clone();
        let original_task = self.active_paint.clone();
        self.active_paint = Some(paint.clone());
        paint.valid.set(true);
        self.on_paint_started(paint, Some(g));
        self.draw_element(g, opacity);
        g.valid.set(g.valid.get() && paint.valid.get());
        self.active_skia = original_skia;
        self.active_paint = original_task;
    }

    fn draw_element(&mut self, g: &Rc<Geom>, opacity: f32) {
        let has_geometry_opacity = self.active_paint.is_some() && opacity < 1.0;
        // `DropShadow != LvcDropShadow.Empty` compares references: any shadow
        let shadow = if self.active_paint.is_some() { g.drop_shadow() } else { None };
        if has_geometry_opacity {
            self.active_paint.as_ref().unwrap().apply_opacity_mask(opacity);
        }
        let mut original_filter = None;
        if let Some(shadow) = shadow {
            let paint = self.active_paint.as_ref().unwrap();
            original_filter = Some(paint.element_shadow(shadow));
        }
        self.draw_geometry(g);
        if let Some(original) = original_filter {
            self.active_paint.as_ref().unwrap().restore_image_filter(original);
        }
        if has_geometry_opacity {
            self.active_paint.as_ref().unwrap().restore_opacity_mask();
        }
    }

    /// The geometries' Draw(context).
    fn draw_geometry(&mut self, g: &Rc<Geom>) {
        match g.kind {
            Kind::Line => {
                let (x, y, x1, y1) = (g.x(), g.y(), g.x1(), g.y1());
                let p = self.skia_state();
                self.rec.draw_line(&p, x, y, x1, y1);
            }
            Kind::Circle => {
                let rx = g.width() / 2.0;
                let (x, y) = (g.x(), g.y());
                let p = self.skia_state();
                self.rec.draw_circle(&p, x + rx, y + rx, rx);
            }
            Kind::RoundRect => {
                let br = g.border_radius.get(&g.valid);
                let (x, y, w, h) = (g.x(), g.y(), g.width(), g.height());
                let p = self.skia_state();
                self.rec.draw_round_rect(&p, x, y, x + w, y + h, br.x, br.y);
            }
            Kind::Rect => {
                // RectangleGeometry: new SKRect { Top = Y, Left = X, Size = (Width, Height) }
                let (x, y, w, h) = (g.x(), g.y(), g.width(), g.height());
                let p = self.skia_state();
                self.rec.draw_rect(&p, x, y, x + w, y + h);
            }
            Kind::Star => self.draw_svg(g),
            Kind::Vector => self.draw_vector(g),
            Kind::StepVector => self.draw_step_vector(g),
            Kind::Band => self.draw_band(g),
            Kind::Label => self.draw_label(g),
            Kind::Stack => self.draw_stack(g),
            Kind::Table => self.draw_table(g),
            Kind::Container => self.draw_container(g),
            Kind::PopUp => self.draw_popup(g),
        }
    }

    /// CoreStackLayout.Draw.
    fn draw_stack(&mut self, g: &Rc<Geom>) {
        let _ = g.measure();
        let active_opacity = self.active_opacity;
        let children = g.with_stack(|s| s.children.clone());
        for child in children.iter() {
            child.set_parent(g);
            self.active_opacity = active_opacity * child.opacity();
            self.draw(child);
        }
    }

    /// CoreTableLayout.Draw: places every cell, then draws the children in the dictionaries' order.
    fn draw_table(&mut self, g: &Rc<Geom>) {
        let _ = g.measure();
        let padding = g.padding.get(&g.valid);
        let children: Vec<Rc<Geom>> = g.with_table(|t| {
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
                    cell.drawable.set_x(match cell.h_align.unwrap_or(t.h_align) {
                        Align::Start => w,
                        Align::Middle => w + (column_width - size.0) * 0.5,
                        Align::End => w + column_width - size.0,
                    });
                    cell.drawable.set_y(match cell.v_align.unwrap_or(t.v_align) {
                        Align::Start => h,
                        Align::Middle => h + (row_height - size.1) * 0.5,
                        Align::End => h + row_height - size.1,
                    });
                    cell.drawable.set_parent(g);
                    w += column_width;
                }
                h += row_height;
            }
            t.rows.iter().flat_map(|(_, cells)| cells.iter().map(|c| c.drawable.clone())).collect()
        });
        let active_opacity = self.active_opacity;
        for child in children.iter() {
            child.set_parent(g);
            self.active_opacity = active_opacity * child.opacity();
            self.draw(child);
        }
    }

    /// BaseContainer.Draw: the shape at the content's size, then the content.
    fn draw_container(&mut self, g: &Rc<Geom>) {
        let (content, shape) = match g.layout.borrow().as_deref() {
            Some(LayoutState::Container(c)) => (c.content.clone().expect("Content not found"), c.shape.clone()),
            _ => unreachable!(),
        };
        let size = content.measure();
        shape.set_parent(g);
        shape.set_width(size.0);
        shape.set_height(size.1);
        self.draw(&shape);
        content.set_parent(g);
        self.draw(&content);
    }

    /// PopUpGeometry.Draw: a rounded rectangle with a wedge on the side of its placement.
    fn draw_popup(&mut self, g: &Rc<Geom>) {
        let st = g.popup.get();
        let wedge = st.wedge as f32;
        let br = st.border_radius as f32;
        let wf = st.wedge_thickness as f32;
        let pl = st.placement;
        let one = |b: bool| if b { 1.0f32 } else { 0.0 };
        let x = g.x() + one(pl == Placement::Right) * wedge;
        let y = g.y() + one(pl == Placement::Bottom) * wedge;
        let w = g.width() - one(matches!(pl, Placement::Right | Placement::Left)) * wedge;
        let h = g.height() - one(matches!(pl, Placement::Bottom | Placement::Top)) * wedge;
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
    fn draw_svg(&mut self, g: &Rc<Geom>) {
        let (x, y, w, h) = (g.x(), g.y(), g.width(), g.height());
        let stroke_width = self.skia_state().stroke_width;
        self.rec.save();
        let b = star_bounds();
        let bw = b.2 - b.0;
        let bh = b.3 - b.1;
        let max_b = if bw < bh { bh } else { bw };
        self.rec.translate(x + w / 2.0, y + h / 2.0);
        self.rec.scale(w / (max_b + stroke_width), h / (max_b + stroke_width));
        let mid_x = b.0 + bw / 2.0;
        let mid_y = b.1 + bh / 2.0;
        self.rec.translate(-mid_x, -mid_y);
        let id = self.rec.static_path(1, &star_commands());
        let p = self.skia_state();
        self.rec.draw_path(&p, id);
        self.rec.restore();
    }

    /// VectorGeometry.Draw with CubicBezierAreaGeometry's open / segment / close.
    fn draw_vector(&mut self, g: &Rc<Geom>) {
        let segments: Vec<Rc<Segment>> = g.commands.borrow().clone();
        if segments.is_empty() {
            return;
        }
        let mut cmds: Vec<f32> = Vec::with_capacity(segments.len() * 7 + 8);
        let mut is_valid = true;
        let mut to_remove: Vec<Rc<Segment>> = Vec::new();
        let closing = g.closing.get();
        for (i, s) in segments.iter().enumerate() {
            s.valid.set(true);
            if i == 0 {
                match closing {
                    Closing::NotClosed => {
                        let (xi, yi) = (s.get(&s.xi), s.get(&s.yi));
                        cmds.extend_from_slice(&[verb::MOVE, xi, yi]);
                    }
                    Closing::CloseToPivot => {
                        let xi = s.get(&s.xi);
                        let pivot = g.pivot.get(&g.valid);
                        cmds.extend_from_slice(&[verb::MOVE, xi, pivot]);
                        let (xi, yi) = (s.get(&s.xi), s.get(&s.yi));
                        cmds.extend_from_slice(&[verb::LINE, xi, yi]);
                    }
                }
            }
            let (xi, yi, xm, ym, xj, yj) =
                (s.get(&s.xi), s.get(&s.yi), s.get(&s.xm), s.get(&s.ym), s.get(&s.xj), s.get(&s.yj));
            cmds.extend_from_slice(&[verb::CUBIC, xi, yi, xm, ym, xj, yj]);
            is_valid = is_valid && s.valid.get();
            if s.valid.get() && s.remove_on_completed.get() {
                to_remove.push(s.clone());
            }
        }
        if !to_remove.is_empty() {
            let mut list = g.commands.borrow_mut();
            for s in to_remove {
                if let Some(i) = list.iter().position(|x| Rc::ptr_eq(x, &s)) {
                    list.remove(i);
                }
                is_valid = false;
            }
        }
        let last = segments.last().unwrap();
        if closing == Closing::CloseToPivot {
            let xj = last.get(&last.xj);
            let pivot = g.pivot.get(&g.valid);
            cmds.extend_from_slice(&[verb::LINE, xj, pivot, verb::CLOSE]);
        }
        let id = self.rec.path(&cmds);
        let p = self.skia_state();
        self.rec.draw_path(&p, id);
        if !is_valid {
            g.valid.set(false);
        }
    }

    /// CubicBezierBandGeometry.Draw: the high curve, a line to the low curve's end, the low curve backwards, closed.
    fn draw_band(&mut self, g: &Rc<Geom>) {
        let high: Vec<Rc<Segment>> = g.commands.borrow().clone();
        let low: Vec<Rc<Segment>> = g.low_commands.borrow().clone();
        if high.is_empty() || low.is_empty() {
            return;
        }
        let mut cmds: Vec<f32> = Vec::with_capacity((high.len() + low.len()) * 7 + 8);
        let mut is_valid = true;
        let mut to_remove: Vec<Rc<Segment>> = Vec::new();
        for (i, s) in high.iter().enumerate() {
            s.valid.set(true);
            let (xi, yi, xm, ym, xj, yj) =
                (s.get(&s.xi), s.get(&s.yi), s.get(&s.xm), s.get(&s.ym), s.get(&s.xj), s.get(&s.yj));
            if i == 0 {
                cmds.extend_from_slice(&[verb::MOVE, xi, yi]);
            }
            cmds.extend_from_slice(&[verb::CUBIC, xi, yi, xm, ym, xj, yj]);
            is_valid = is_valid && s.valid.get();
            if s.valid.get() && s.remove_on_completed.get() {
                to_remove.push(s.clone());
            }
        }
        let last_low = low.last().unwrap();
        let (lx, ly) = (last_low.get(&last_low.xj), last_low.get(&last_low.yj));
        cmds.extend_from_slice(&[verb::LINE, lx, ly]);
        for k in (0..low.len()).rev() {
            let s = &low[k];
            s.valid.set(true);
            let (end_x, end_y) = match k {
                0 => (s.get(&s.xi), s.get(&s.yi)),
                _ => {
                    let prev = &low[k - 1];
                    (prev.get(&prev.xj), prev.get(&prev.yj))
                }
            };
            let (xm, ym, xi, yi) = (s.get(&s.xm), s.get(&s.ym), s.get(&s.xi), s.get(&s.yi));
            cmds.extend_from_slice(&[verb::CUBIC, xm, ym, xi, yi, end_x, end_y]);
            is_valid = is_valid && s.valid.get();
            if s.valid.get() && s.remove_on_completed.get() {
                to_remove.push(s.clone());
            }
        }
        cmds.push(verb::CLOSE);
        for s in to_remove {
            for list in [&g.commands, &g.low_commands] {
                let mut list = list.borrow_mut();
                if let Some(i) = list.iter().position(|x| Rc::ptr_eq(x, &s)) {
                    list.remove(i);
                }
            }
            is_valid = false;
        }
        let id = self.rec.path(&cmds);
        let p = self.skia_state();
        self.rec.draw_path(&p, id);
        if !is_valid {
            g.valid.set(false);
        }
    }

    /// VectorGeometry.Draw with StepLineAreaGeometry's open / segment / close: the first segment only opens the
    /// path (at its end point), the next ones draw a horizontal then a vertical line to their end.
    fn draw_step_vector(&mut self, g: &Rc<Geom>) {
        let segments: Vec<Rc<Segment>> = g.commands.borrow().clone();
        if segments.is_empty() {
            return;
        }
        let mut cmds: Vec<f32> = Vec::with_capacity(segments.len() * 6 + 8);
        let mut is_valid = true;
        let mut to_remove: Vec<Rc<Segment>> = Vec::new();
        let closing = g.closing.get();
        for (i, s) in segments.iter().enumerate() {
            s.valid.set(true);
            if i == 0 {
                match closing {
                    Closing::NotClosed => {
                        let (xj, yj) = (s.get(&s.xj), s.get(&s.yj));
                        cmds.extend_from_slice(&[verb::MOVE, xj, yj]);
                    }
                    Closing::CloseToPivot => {
                        let xj = s.get(&s.xj);
                        let pivot = g.pivot.get(&g.valid);
                        cmds.extend_from_slice(&[verb::MOVE, xj, pivot]);
                        let (xj, yj) = (s.get(&s.xj), s.get(&s.yj));
                        cmds.extend_from_slice(&[verb::LINE, xj, yj]);
                    }
                }
            } else {
                let (xj, yi) = (s.get(&s.xj), s.get(&s.yi));
                cmds.extend_from_slice(&[verb::LINE, xj, yi]);
                let (xj, yj) = (s.get(&s.xj), s.get(&s.yj));
                cmds.extend_from_slice(&[verb::LINE, xj, yj]);
            }
            is_valid = is_valid && s.valid.get();
            if s.valid.get() && s.remove_on_completed.get() {
                to_remove.push(s.clone());
            }
        }
        if !to_remove.is_empty() {
            let mut list = g.commands.borrow_mut();
            for s in to_remove {
                if let Some(i) = list.iter().position(|x| Rc::ptr_eq(x, &s)) {
                    list.remove(i);
                }
                is_valid = false;
            }
        }
        let last = segments.last().unwrap();
        if closing == Closing::CloseToPivot {
            let xj = last.get(&last.xj);
            let pivot = g.pivot.get(&g.valid);
            cmds.extend_from_slice(&[verb::LINE, xj, pivot, verb::CLOSE]);
        }
        let id = self.rec.path(&cmds);
        let p = self.skia_state();
        self.rec.draw_path(&p, id);
        if !is_valid {
            g.valid.set(false);
        }
    }

    /// DrawingTextExtensions.DrawLabel (no background, LTR).
    fn draw_label(&mut self, g: &Rc<Geom>) {
        let paint = g.with_label(|l| l.paint.clone()).expect("a paint is required to draw a label");
        // PeekPaintInfo: UpdateSkiaPaint(null, null) + the font builder (the font only)
        let mut s = paint.update_skia(None);
        if let Some(cur) = paint.skia.get() {
            s.color = cur.color;
        }
        paint.skia.set(Some(s));
        let blobs = g.blob_array();
        let (w, h) = (blobs.width, blobs.height);
        let (x, y) = (g.x(), g.y());
        let (h_align, v_align, lines_alignment) = g.with_label(|l| (l.h_align, l.v_align, l.lines_alignment));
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
        let pad = g.padding.get(&g.valid);
        let content_width = w - pad.l - pad.r;
        let state = paint.state(self.rec);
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
fn build_transform(g: &Geom) -> [f32; 9] {
    let mut m = IDENTITY;
    let t = g.translate.get(&g.valid);
    if t.x != 0.0 || t.y != 0.0 {
        m = concat(&m, &translation(t.x, t.y));
    }
    let r = g.rotate.get(&g.valid);
    let sc = g.scale.get(&g.valid);
    let sk = g.skew.get(&g.valid);
    let has_rotation = r.abs() > 0.0;
    let has_scale = sc.x != 1.0 || sc.y != 1.0;
    let has_skew = sk.x != 1.0 || sk.y != 1.0;
    if !(has_rotation || has_scale || has_skew) {
        return m;
    }
    let (mw, mh) = g.measure();
    let o = g.origin.get(&g.valid);
    let origin = (g.x() + mw * o.x, g.y() + mh * o.y);
    if has_rotation {
        m = concat(&m, &rotation_degrees(r, origin.0, origin.1));
    }
    if has_scale {
        m = concat(&m, &scale_matrix(sc.x, sc.y, origin.0, origin.1));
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

// ------------------------------------------------------------------------------------------------ star

pub const STAR_SVG: &str = "M11.0137 2.76683C11.379 1.89022 12.6208 1.89022 12.9861 2.76683L14.9102 7.38462C15.0654 \
7.75726 15.4295 8 15.8332 8H20.893C21.8234 8 22.2893 9.12483 21.6314 9.78268L17.5391 13.875C17.2823 \
14.1318 17.185 14.5076 17.2847 14.8568L18.9076 20.5369C19.1816 21.496 18.1122 22.2767 17.2822 \
21.7234L12.5546 18.5716C12.2187 18.3477 11.7811 18.3477 11.4452 18.5717L6.72544 21.7182C5.89284 \
22.2732 4.81988 21.49 5.09479 20.5279L6.71509 14.8568C6.81486 14.5076 6.71747 14.1318 6.46068 \
13.875L2.38859 9.8029C1.72328 9.13758 2.19448 8 3.13538 8H8.16658C8.57028 8 8.93438 7.75726 9.08965 \
7.38462L11.0137 2.76683Z";

fn star_commands() -> Vec<f32> {
    let mut c = vec![verb::SVG, STAR_SVG.len() as f32];
    c.extend(STAR_SVG.encode_utf16().map(|u| u as f32));
    c
}

thread_local! {
    static STAR_BOUNDS: Cell<Option<(f32, f32, f32, f32)>> = const { Cell::new(None) };
}

/// SKPath.GetTightBounds of the star (SkPathOps' TightBounds): the path is not "well behaved" (control points
/// outside the end points), so each segment's bounds count: a line by its end points, a cubic by its end points
/// and its extrema (derivative roots in double), each segment's bounds cast to float; joined with the move point.
fn star_bounds() -> (f32, f32, f32, f32) {
    if let Some(b) = STAR_BOUNDS.with(|c| c.get()) {
        return b;
    }
    let b = compute_svg_tight_bounds(STAR_SVG);
    STAR_BOUNDS.with(|c| c.set(Some(b)));
    b
}

pub fn compute_svg_tight_bounds(svg: &str) -> (f32, f32, f32, f32) {
    // tokens: commands and numbers (absolute M, L, H, V, C, Z: what the star uses)
    let mut toks: Vec<String> = Vec::new();
    let mut cur = String::new();
    for ch in svg.chars() {
        if ch.is_ascii_alphabetic() {
            if !cur.is_empty() {
                toks.push(std::mem::take(&mut cur));
            }
            toks.push(ch.to_string());
        } else if ch == ' ' || ch == ',' {
            if !cur.is_empty() {
                toks.push(std::mem::take(&mut cur));
            }
        } else if ch == '-' && !cur.is_empty() {
            toks.push(std::mem::take(&mut cur));
            cur.push(ch);
        } else {
            cur.push(ch);
        }
    }
    if !cur.is_empty() {
        toks.push(cur);
    }
    let (mut l, mut t, mut r, mut b) = (f32::MAX, f32::MAX, -f32::MAX, -f32::MAX);
    let mut upd = |x: f32, y: f32| {
        l = l.min(x);
        t = t.min(y);
        r = r.max(x);
        b = b.max(y);
    };
    let mut i = 0;
    let mut cmd = 'M';
    let mut p = (0f32, 0f32);
    let mut start = p;
    let num = |i: &mut usize, toks: &Vec<String>| -> f32 {
        let v: f32 = toks[*i].parse().unwrap();
        *i += 1;
        v
    };
    while i < toks.len() {
        if toks[i].chars().next().unwrap().is_ascii_alphabetic() {
            cmd = toks[i].chars().next().unwrap();
            i += 1;
        }
        match cmd {
            'M' => {
                p = (num(&mut i, &toks), num(&mut i, &toks));
                start = p;
                upd(p.0, p.1);
            }
            'L' | 'H' | 'V' | 'Z' => {
                let q = match cmd {
                    'L' => (num(&mut i, &toks), num(&mut i, &toks)),
                    'H' => (num(&mut i, &toks), p.1),
                    'V' => (p.0, num(&mut i, &toks)),
                    _ => start,
                };
                upd(p.0, p.1);
                upd(q.0, q.1);
                p = q;
            }
            'C' => {
                let c1 = (num(&mut i, &toks), num(&mut i, &toks));
                let c2 = (num(&mut i, &toks), num(&mut i, &toks));
                let e = (num(&mut i, &toks), num(&mut i, &toks));
                let pts = [
                    (p.0 as f64, p.1 as f64),
                    (c1.0 as f64, c1.1 as f64),
                    (c2.0 as f64, c2.1 as f64),
                    (e.0 as f64, e.1 as f64),
                ];
                let mut lo = [pts[0].0.min(pts[3].0), pts[0].1.min(pts[3].1)];
                let mut hi = [pts[0].0.max(pts[3].0), pts[0].1.max(pts[3].1)];
                for k in 0..2 {
                    let c = |j: usize| if k == 0 { pts[j].0 } else { pts[j].1 };
                    let a = -c(0) + 3.0 * c(1) - 3.0 * c(2) + c(3);
                    let bb = 2.0 * (c(0) - 2.0 * c(1) + c(2));
                    let cc = -c(0) + c(1);
                    let mut roots = Vec::new();
                    if a.abs() < 1e-15 {
                        if bb != 0.0 {
                            roots.push(-cc / bb);
                        }
                    } else {
                        let d = bb * bb - 4.0 * a * cc;
                        if d >= 0.0 {
                            roots.push((-bb + d.sqrt()) / (2.0 * a));
                            roots.push((-bb - d.sqrt()) / (2.0 * a));
                        }
                    }
                    for tt in roots {
                        if tt > 0.0 && tt < 1.0 {
                            let mt = 1.0 - tt;
                            let v = mt * mt * mt * c(0)
                                + 3.0 * mt * mt * tt * c(1)
                                + 3.0 * mt * tt * tt * c(2)
                                + tt * tt * tt * c(3);
                            lo[k] = lo[k].min(v);
                            hi[k] = hi[k].max(v);
                        }
                    }
                }
                upd(lo[0] as f32, lo[1] as f32);
                upd(hi[0] as f32, hi[1] as f32);
                p = e;
            }
            _ => break,
        }
        if cmd == 'Z' {
            cmd = 'M';
            if i < toks.len() && !toks[i].chars().next().unwrap().is_ascii_alphabetic() {
                break;
            }
        }
    }
    (l, t, r, b)
}
