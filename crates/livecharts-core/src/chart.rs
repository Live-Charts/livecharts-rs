//! CartesianChartEngine.Measure (+ the Chart base: theme, visuals collector, title) and the chart host the
//! page talks to (SourceGenDrawnView: size, frames, measure counters).

use crate::axis::{Axis, Orientation};
use crate::drawing::Placement;
use crate::drawing::{
    Align, Kind, MotionCanvas, Paint, ZONE_DRAW_MARGIN, ZONE_NO_CLIP, ZONE_X_CROSSHAIR, ZONE_Y_CROSSHAIR,
};
use crate::hover::{FindingStrategy, TooltipPosition};
use crate::legend::LegendPosition;
use crate::motion::{Anim, Color, Easing, Padding};
use crate::recorder::Recorder;
use crate::scene::{GeomId, Marker, PaintId, Scene};
use crate::series::{Point, PointId, Series, SeriesContext, SeriesKind};
use crate::tooltip::{TooltipRow, IGNORE_TOOLTIP_LABEL};
use crate::zoom::{self, AxisRef, Gesture, LimitChange, Sibling, ZoomDirection};

/// An event as a chart raises it: its name and payload, without the JSON around them, so an event nobody handles
/// (UpdateStarted on every measure) costs no allocation until the host reads it.
pub struct Event {
    pub name: &'static str,
    pub payload: Vec<(String, crate::json::Json)>,
}

/// The hovered points between the two steps of the hover pipeline ([`Chart::hover_enter`], [`Chart::hover_show`]).
pub struct Hover {
    hovered: Vec<(usize, PointId)>,
    changed: bool,
}

/// What a pointer handler asked its throttlers for: the hover (the tooltip throttler) and a pan step (the panning
/// throttler). The engine runs them after the handler, the pan first.
#[derive(Clone, Copy, Default, Debug)]
pub struct Pipelines {
    pub hover: bool,
    pub pan: bool,
}

/// ZoomAndPanMode flags.
pub const ZOOM_PAN_X: u8 = 1;
pub const ZOOM_X: u8 = 2;
pub const ZOOM_PAN_Y: u8 = 4;
pub const ZOOM_Y: u8 = 8;
pub const ZOOM_NO_FIT: u8 = 16;
pub const ZOOM_NO_ZOOM_BY_SECTION: u8 = 32;
pub const ZOOM_INVERT_PANNING_TRIGGER: u8 = 64;

/// ZoomAndPanMode by its spec name (camelCase, case-insensitive).
pub fn zoom_mode(name: &str) -> Option<u8> {
    Some(match name.to_ascii_lowercase().as_str() {
        "none" => 0,
        "panx" => ZOOM_PAN_X,
        "zoomx" => ZOOM_X,
        "x" => ZOOM_PAN_X | ZOOM_X,
        "pany" => ZOOM_PAN_Y,
        "zoomy" => ZOOM_Y,
        "y" => ZOOM_PAN_Y | ZOOM_Y,
        "both" => ZOOM_PAN_X | ZOOM_X | ZOOM_PAN_Y | ZOOM_Y,
        "nofit" => ZOOM_NO_FIT,
        "nozoombysection" => ZOOM_NO_ZOOM_BY_SECTION,
        "invertpanningpointertrigger" => ZOOM_INVERT_PANNING_TRIGGER,
        _ => return None,
    })
}

/// Kernel.Bounds.
#[derive(Clone, Copy, Debug)]
pub struct Bounds {
    pub is_empty: bool,
    pub max: f64,
    pub min: f64,
    pub padding_max: f64,
    pub padding_min: f64,
    pub requested_geometry_size: f64,
    pub min_delta: f64,
    /// HoldsSlots: the positions are slots, one item per unit width (columns, rows, boxes or candles use the axis
    /// for their positions, or heat cells a whole unit apart). A slot axis never steps by less than one slot.
    pub holds_slots: bool,
}

impl Bounds {
    pub fn new() -> Bounds {
        Bounds {
            is_empty: true,
            max: f64::MIN,
            min: f64::MAX,
            padding_max: 0.0,
            padding_min: 0.0,
            requested_geometry_size: 0.0,
            min_delta: f64::MAX,
            holds_slots: false,
        }
    }
    pub fn append_value(&mut self, v: f64) {
        if self.max <= v {
            self.max = v;
        }
        if self.min >= v {
            self.min = v;
        }
        self.is_empty = false;
    }
    pub fn append_bounds(&mut self, b: &Bounds) {
        if self.max < b.max {
            self.max = b.max;
        }
        if self.min > b.min {
            self.min = b.min;
        }
        if b.min_delta < self.min_delta {
            self.min_delta = b.min_delta;
        }
        if self.requested_geometry_size < b.requested_geometry_size {
            self.requested_geometry_size = b.requested_geometry_size;
        }
        if self.padding_min < b.padding_min {
            self.padding_min = b.padding_min;
        }
        if self.padding_max < b.padding_max {
            self.padding_max = b.padding_max;
        }
        if b.holds_slots {
            self.holds_slots = true;
        }
        self.is_empty = false;
    }
    /// Delta.
    pub fn delta(&self) -> f64 {
        self.max - self.min
    }
}

impl Default for Bounds {
    fn default() -> Self {
        Bounds::new()
    }
}

/// What the measure of every element shares: the canvas, the chart animation and the layout.
pub struct ChartState {
    /// The chart's geometries, paints and segments (everything drawn).
    pub scene: Scene,
    pub canvas: MotionCanvas,
    pub animation: Anim,
    pub control_size: (f32, f32),
    pub draw_margin_location: (f32, f32),
    pub draw_margin_size: (f32, f32),
    /// Chart.FindingStrategy (the view's; Automatic resolves when the pointer moves).
    pub finding_strategy: crate::hover::FindingStrategy,
}

/// A DrawnLabelVisual title.
pub struct Title {
    pub label: GeomId,
    pub paint_user_set: bool,
    themed: bool,
    task: Option<PaintId>,
}

impl Title {
    pub fn new(sc: &mut Scene) -> Title {
        let label = sc.geom(Kind::Label);
        let l = sc.geoms[label].label_mut();
        l.h_align = Align::Start;
        l.v_align = Align::Start;
        Title { label, paint_user_set: false, themed: false, task: None }
    }
    pub fn set_paint(&mut self, sc: &mut Scene, p: Option<PaintId>) {
        if let Some(p) = p {
            sc.paints[p].style = crate::drawing::STYLE_TEXT;
        }
        sc.geoms[self.label].label_mut().paint = p;
    }
    pub(crate) fn apply_theme(&mut self, sc: &mut Scene) {
        if self.themed {
            return;
        }
        self.themed = true;
        if !self.paint_user_set {
            let p = crate::axis::text_paint(sc, Color::rgb(30, 30, 30));
            self.set_paint(sc, Some(p));
        }
    }
    pub(crate) fn hit_box_size(&self, sc: &mut Scene) -> (f32, f32) {
        sc.measure(self.label)
    }
    fn trace(&self, m: &mut Marker) {
        m.geom(self.label);
        m.paint_opt(self.task);
    }
}

/// CoreDrawMarginFrame<RectangleGeometry>: a fill and a stroke rectangle over the draw margin.
#[derive(Default)]
pub struct DrawMarginFrame {
    pub fill: Option<PaintId>,
    pub stroke: Option<PaintId>,
    fill_geometry: Option<GeomId>,
    stroke_geometry: Option<GeomId>,
    initialized: bool,
}

impl DrawMarginFrame {
    fn trace(&self, m: &mut Marker) {
        m.paint_opt(self.fill);
        m.paint_opt(self.stroke);
        m.geom_opt(self.fill_geometry);
        m.geom_opt(self.stroke_geometry);
    }

    /// CoreDrawMarginFrame.Invalidate.
    fn invalidate(&mut self, st: &mut ChartState) {
        let (x, y) = st.draw_margin_location;
        let (w, h) = st.draw_margin_size;
        let sc = &mut st.scene;
        for (paint, geometry, zindex, zone) in [
            (self.fill, &mut self.fill_geometry, -3.0, ZONE_DRAW_MARGIN), // PaintConstants.DrawMarginFrameFillZIndex
            (self.stroke, &mut self.stroke_geometry, -0.9, ZONE_NO_CLIP), // PaintConstants.DrawMarginFrameStrokeZIndex
        ] {
            let Some(paint) = paint else { continue };
            if sc.paints[paint].zindex == 0.0 {
                sc.paints[paint].zindex = zindex;
            }
            let g = *geometry.get_or_insert_with(|| sc.geom(Kind::Rect));
            let gm = &mut sc.geoms[g];
            gm.set_x(x);
            gm.set_y(y);
            gm.set_width(w);
            gm.set_height(h);
            sc.paints[paint].add_geometry(g);
            st.canvas.add_task(paint, zone);
        }
        if !self.initialized {
            if let Some(g) = self.fill_geometry {
                sc.animate_all(g, st.animation);
            }
            if let Some(g) = self.stroke_geometry {
                sc.animate_all(g, st.animation);
            }
            self.initialized = true;
        }
    }
}

/// CartesianChartEngine's own state: its axes, its sections and the draw margin frame.
#[derive(Default)]
pub struct CartesianView {
    pub x_axes: Vec<Axis>,
    pub y_axes: Vec<Axis>,
    /// The axes are the chart's virtual ones (_virtualX, _virtualY: no axes in the spec), created by the first
    /// measure after a load (or a reattach).
    pub virtual_x: bool,
    pub virtual_y: bool,
    pub sections: Vec<crate::section::Section>,
    pub draw_margin_frame: Option<DrawMarginFrame>,
}

/// The state only one kind of chart has (the chart engine's subclass: CartesianChartEngine, PieChartEngine).
pub enum ChartKind {
    Cartesian(CartesianView),
    Pie(crate::pie::PieView),
    Polar(crate::polar::PolarView),
    /// TreemapChartEngine (no state of its own: the series keep their parts of the draw margin).
    Treemap,
    /// SankeyChartEngine.
    Sankey,
    /// GeoMapChart (boxed: the map's state is large and few charts are maps).
    Map(Box<crate::map::MapView>),
}

impl Default for ChartKind {
    /// An empty cartesian chart (no allocation: a measure takes the kind out while it runs).
    fn default() -> Self {
        ChartKind::Cartesian(CartesianView::default())
    }
}

pub struct Chart {
    pub spec_id: String,
    pub st: ChartState,
    /// The chart kind's own state.
    pub kind: ChartKind,
    pub series: Vec<Series>,
    pub removed_series: Vec<Series>,
    /// VisualElements (cartesian and pie charts; a map keeps its own).
    pub visuals: Vec<crate::visual::Visual>,
    /// Visual elements that left the chart since the last measure (CollectVisuals removes them from the canvas).
    pub removed_visuals: Vec<crate::visual::Visual>,
    pub title: Option<Title>,
    pub background: Option<Color>,
    pub legend: crate::legend::Legend,
    pub legend_position: LegendPosition,
    pub legend_text_paint: Option<PaintId>,
    /// LegendTextSize: the theme's when negative.
    pub legend_text_size: f64,
    pub legend_background_paint: Option<PaintId>,
    /// The theme's paints (one instance each, created when the theme initializes).
    pub theme: crate::elements::ThemePaints,
    pub tooltip: crate::tooltip::Tooltip,
    pub tooltip_position: TooltipPosition,
    pub tooltip_text_paint: Option<PaintId>,
    /// TooltipTextSize: the theme's (16) when negative.
    pub tooltip_text_size: f64,
    pub tooltip_background_paint: Option<PaintId>,
    pub(crate) pointer_position: (f32, f32),
    pub(crate) is_pointer_in: bool,
    pub(crate) is_tooltip_open: bool,
    /// _activePoints: (series index, point), in the set's order.
    active_points: Vec<(usize, PointId)>,
    /// AutoToolTipsInfo.ToolTipPlacement.
    auto_placement: Placement,
    /// ZoomMode (ZoomAndPanMode flags, [`ZOOM_PAN_X`]...).
    pub zoom_mode: u8,
    /// DrawMargin (left, top, right, bottom; NaN = Margin.Auto, the measured margin).
    pub draw_margin: [f32; 4],
    /// MatchAxesScreenDataRatio (SharedAxes.MatchAxesScreenDataRatio on DrawMarginDefined).
    pub match_axes_screen_data_ratio: bool,
    /// ZoomingSpeed, and the value the last measure read (_zoomingSpeed, what zooming uses).
    pub zooming_speed: f64,
    zooming_speed_measured: f64,
    /// The host's button state (pressed from a down until its up, whatever the button): the spec's pointer events
    /// carry it.
    pub(crate) pressed: bool,
    /// _isPointerDown, _isPanning, _pointerPreviousPanningPosition and _pointerPanningPosition.
    pub(crate) pointer_down: bool,
    pub(crate) panning: bool,
    pan_previous: (f32, f32),
    pan_position: (f32, f32),
    /// _isTooltipCanceled: a pan closed the tooltip, the pointer-driven hover is off until the pointer up.
    tooltip_canceled: bool,
    /// _sectionZoomingStart and the zooming section (_zoomingSection: its rectangle and paint, created by the
    /// first section, dropped by an unload).
    section_start: Option<(f32, f32)>,
    zooming_section: Option<(GeomId, PaintId)>,
    /// The zoom's debounced fit (_zoommingDebouncer: FitAllOnZoom with the last zoom's flags), waiting for the
    /// host's timer ([`crate::engine::Engine::zoom_fit`]).
    pub fit_pending: Option<u8>,
    /// _sharedEvents: the shared-axes group whose charts share this chart's crosshairs and pointer leave (the
    /// last group whose axis this chart measured), until an unload.
    pub shared_events: Option<u32>,
    /// How many updates were requested (the update throttler's calls): a driver that mirrors LiveCharts' throttle
    /// tells the requests a call made from an update already pending.
    pub update_requests: u64,
    /// The last measure changed the own range of a shared axis: the charts that share the chart's events update.
    pub shared_range_changed: bool,
    /// _crosshair: the axes with a crosshair paint, filled by a measure (empty after a load or an unload).
    crosshair_ready: bool,
    /// The events the chart raised since the engine last took them (Chart's DataPointerDown, HoveredPointsChanged
    /// and UpdateStarted, and the spec's pointer events; spec/SPEC.md 5b): the engine moves them to the document's
    /// outbox and runs the spec's behaviors after the call that raised them.
    pub events: Vec<Event>,
    pub(crate) title_height: f32,
    legend_size: (f32, f32),
    /// The spec's "defaults" (per type, and "series" for every series), for the series added later.
    pub defaults: Vec<(String, crate::json::Json)>,
    pub width: f32,
    pub height: f32,
    next_series_id: i32,
    drawn_series: Vec<i32>,
    pub loaded: bool,
    // host counters (SourceGenDrawnView)
    pub measure_ms: f64,
    pub measure_count: i32,
    pub measures: i32,
    pub pending: bool,
    /// The pending update is a forced one (Update with Throttling = false: a map's RotateTo, and a validated frame
    /// while its globe still rotates): a host measures it at once, not after the throttle.
    pub forced: bool,
}

impl Chart {
    /// A chart whose text the `host` measures (the engine's host, shared by its charts).
    pub fn new(spec_id: String, animations: bool, host: std::rc::Rc<dyn crate::host::Host>) -> Chart {
        let mut canvas = MotionCanvas::default();
        canvas.disable_animations = !animations;
        let mut scene = Scene::default();
        scene.text = crate::text::Text::new(host);
        let legend = crate::legend::Legend::new(&mut scene);
        let tooltip = crate::tooltip::Tooltip::new(&mut scene);
        let theme = crate::elements::ThemePaints {
            tooltip_text_paint: scene.add_paint(Paint::solid(Color::rgb(30, 30, 30), 1.0)),
            legend_text_paint: scene.add_paint(Paint::solid(Color::rgb(30, 30, 30), 1.0)),
            tooltip_background_paint: {
                let mut p = Paint::solid(Color::rgba(235, 235, 235, 230), 1.0);
                p.set_drop_shadow(
                    Some(crate::drawing::Shadow {
                        dx: 2.0,
                        dy: 2.0,
                        sigma_x: 6.0,
                        sigma_y: 6.0,
                        color: Color::rgba(0, 0, 0, 100),
                    }),
                    &mut scene.keys,
                );
                scene.add_paint(p)
            },
        };
        Chart {
            spec_id,
            st: ChartState {
                scene,
                canvas,
                animation: Anim::new(0, Easing::QuadraticOut),
                control_size: (900.0, 600.0),
                draw_margin_location: (0.0, 0.0),
                draw_margin_size: (0.0, 0.0),
                finding_strategy: crate::hover::FindingStrategy::Automatic,
            },
            kind: ChartKind::default(),
            series: Vec::new(),
            removed_series: Vec::new(),
            visuals: Vec::new(),
            removed_visuals: Vec::new(),
            title: None,
            background: None,
            legend,
            legend_position: LegendPosition::Hidden,
            legend_text_paint: None,
            legend_text_size: -1.0,
            legend_background_paint: None,
            theme,
            tooltip,
            tooltip_position: TooltipPosition::Auto,
            tooltip_text_paint: None,
            tooltip_text_size: -1.0,
            tooltip_background_paint: None,
            pointer_position: (-10.0, -10.0),
            is_pointer_in: false,
            is_tooltip_open: false,
            active_points: Vec::new(),
            auto_placement: Placement::Top,
            zoom_mode: 0,
            draw_margin: [f32::NAN; 4],
            match_axes_screen_data_ratio: false,
            zooming_speed: 0.2,
            zooming_speed_measured: 0.0,
            pressed: false,
            pointer_down: false,
            panning: false,
            pan_previous: (0.0, 0.0),
            pan_position: (0.0, 0.0),
            tooltip_canceled: false,
            section_start: None,
            zooming_section: None,
            fit_pending: None,
            shared_events: None,
            shared_range_changed: false,
            update_requests: 0,
            crosshair_ready: false,
            events: Vec::new(),
            title_height: 0.0,
            legend_size: (0.0, 0.0),
            defaults: Vec::new(),
            width: 900.0,
            height: 600.0,
            next_series_id: 0,
            drawn_series: Vec::new(),
            loaded: false,
            measure_ms: 0.0,
            measure_count: 0,
            measures: 0,
            pending: false,
            forced: false,
        }
    }

    pub(crate) fn set_draw_margin(&mut self, m: Padding) {
        let (w, h) = self.st.control_size;
        self.st.draw_margin_size = (w - m.l - m.r, h - m.t - m.b);
        self.st.draw_margin_location = (m.l, m.t);
    }

    /// A cartesian chart's state (panics for the other kinds).
    pub fn cartesian(&self) -> &CartesianView {
        match &self.kind {
            ChartKind::Cartesian(v) => v,
            _ => panic!("a cartesian chart"),
        }
    }

    pub fn cartesian_mut(&mut self) -> &mut CartesianView {
        match &mut self.kind {
            ChartKind::Cartesian(v) => v,
            _ => panic!("a cartesian chart"),
        }
    }

    pub fn is_pie(&self) -> bool {
        matches!(self.kind, ChartKind::Pie(_))
    }

    pub fn is_polar(&self) -> bool {
        matches!(self.kind, ChartKind::Polar(_))
    }

    /// A polar chart's state (panics for the other kinds).
    pub fn polar(&self) -> &crate::polar::PolarView {
        match &self.kind {
            ChartKind::Polar(v) => v,
            _ => panic!("a polar chart"),
        }
    }

    /// The Measure of the chart's engine (CartesianChartEngine, PieChartEngine). The kind's state leaves the chart
    /// while its measure runs, so the measure borrows it next to the rest of the chart; it is back before the
    /// tooltip is drawn.
    ///
    /// The measure's end raises events whose handlers run in the middle of it in LiveCharts (an open tooltip is
    /// drawn again, which can raise HoveredPointsChanged; then UpdateStarted), so it is in steps the engine runs
    /// with the behaviors between them: this layout (true when something was drawn), then, when it drew,
    /// [`Chart::tooltip_open`] → [`Chart::hover_enter`] / [`Chart::hover_show`], then [`Chart::measured`].
    ///
    /// `siblings`: the other charts' axes that share an axis with this chart ([`crate::zoom`]): its series' bounds
    /// are appended to them too, and the screen data ratio sets their limits.
    pub fn measure(&mut self, siblings: &mut [Sibling]) -> bool {
        if !self.loaded {
            return false;
        }
        let mut kind = std::mem::take(&mut self.kind);
        let drawn = match &mut kind {
            ChartKind::Cartesian(v) => self.measure_cartesian(v, siblings),
            ChartKind::Pie(v) => self.measure_pie(v),
            ChartKind::Polar(v) => self.measure_polar(v),
            ChartKind::Treemap => self.measure_hierarchy(true),
            ChartKind::Sankey => self.measure_hierarchy(false),
            ChartKind::Map(v) => self.measure_map(v),
        };
        self.kind = kind;
        drawn
    }

    /// A removed series' id leaves _drawnSeries (C# keeps it forever, but ids are not reused, so only the memory
    /// differs), unless a series in the chart has it: a new series collection restarts the ids.
    fn forget_drawn(&mut self, id: i32) {
        if !self.series.iter().any(|s| s.series_id == id) {
            self.drawn_series.retain(|&d| d != id);
        }
    }

    /// Chart.ResetNextSeriesId (the view's Series property changed): the ids restart and no series is drawn.
    pub fn reset_next_series_id(&mut self) {
        self.next_series_id = 0;
        self.drawn_series.clear();
    }

    /// _isToolTipOpen.
    pub fn tooltip_open(&self) -> bool {
        // a map shows its hovered land again in its own measure
        self.is_tooltip_open && !self.is_map()
    }

    /// Runs `f` with a map's state out of the chart (nothing for the other kinds).
    pub(crate) fn with_map(&mut self, f: impl FnOnce(&mut Chart, &mut crate::map::MapView)) {
        if !self.is_map() {
            return;
        }
        let mut kind = std::mem::take(&mut self.kind);
        if let ChartKind::Map(v) = &mut kind {
            f(self, v);
        }
        self.kind = kind;
    }

    pub fn is_map(&self) -> bool {
        matches!(self.kind, ChartKind::Map(_))
    }

    /// A map's state (None for the other kinds).
    pub fn map_view(&mut self) -> Option<&mut crate::map::MapView> {
        match &mut self.kind {
            ChartKind::Map(v) => Some(v),
            _ => None,
        }
    }

    /// The end of a measure: UpdateStarted (when it drew) and the canvas invalidation.
    pub fn measured(&mut self, drawn: bool) {
        // GeoMapChart.Measure raises no UpdateStarted
        if drawn && !self.is_map() {
            self.raise("updateStarted", Vec::new()); // InvokeOnUpdateStarted
        }
        self.st.canvas.invalidate();
    }

    /// CartesianChartEngine.Measure; false when the draw margin is empty (nothing is drawn).
    fn measure_cartesian(&mut self, v: &mut CartesianView, siblings: &mut [Sibling]) -> bool {
        self.measures += 1; // Measuring
        self.st.control_size = (self.width, self.height);
        self.zooming_speed_measured = self.zooming_speed;
        if v.x_axes.is_empty() {
            v.x_axes.push(Axis::new()); // the virtual axis (kept between measures, until an unload)
            v.virtual_x = true;
        }
        if v.y_axes.is_empty() {
            v.y_axes.push(Axis::new());
            v.virtual_y = true;
        }
        // UpdateAnimation: the view's AnimationsSpeed (800 ms) and EasingFunction (ExponentialOut)
        self.st.animation = Anim::new(800, Easing::ExponentialOut);

        for a in v.x_axes.iter_mut() {
            a.on_measure_started(Orientation::X);
            if !a.themed {
                a.apply_theme(&mut self.st.scene);
                a.themed = true;
            }
        }
        for a in v.y_axes.iter_mut() {
            a.on_measure_started(Orientation::Y);
            if !a.themed {
                a.apply_theme(&mut self.st.scene);
                a.themed = true;
            }
        }
        // _crosshair.Add(axis) for the axes with a crosshair paint
        self.crosshair_ready = true;
        // the axes bars use for their positions hold slots; they are marked before any series asks an axis for its
        // step, so the step does not depend on the order of the series
        for s in self.series.iter() {
            if !s.is_visible {
                continue;
            }
            // columns, boxes and candles stand on the X axis, rows on the Y axis; heat cells mark their bounds
            // when they are a whole unit apart, only their data tells
            if !matches!(s.kind, SeriesKind::Column | SeriesKind::BoxPlot | SeriesKind::Financial) {
                continue;
            }
            let r = if s.kind == SeriesKind::Column && s.horizontal {
                AxisRef { x: false, i: if s.scales_y_at > v.y_axes.len() - 1 { 0 } else { s.scales_y_at } }
            } else {
                AxisRef { x: true, i: if s.scales_x_at > v.x_axes.len() - 1 { 0 } else { s.scales_x_at } }
            };
            zoom::mark_slots(v, r);
        }
        self.set_draw_margin(Padding::all(0.0));
        let mut ctx = SeriesContext::new(&self.series);
        let mut are_all_columns = true;
        for (i, s) in self.series.iter_mut().enumerate() {
            if s.series_id == -1 {
                s.series_id = self.next_series_id;
                self.next_series_id += 1;
            }
            // #1923: the stacked series register their stack positions first
            if s.stacked {
                ctx.stack_position(i, s);
            }
            if !s.themed {
                s.apply_theme(&mut self.st.scene);
                s.themed = true;
            }
            if !s.is_visible {
                continue;
            }
            // GetXAxis / GetYAxis: an index out of range is the first axis
            let xi = if s.scales_x_at > v.x_axes.len() - 1 { 0 } else { s.scales_x_at };
            let yi = if s.scales_y_at > v.y_axes.len() - 1 { 0 } else { s.scales_y_at };
            let b = if matches!(s.kind, SeriesKind::Financial | SeriesKind::BoxPlot) {
                s.get_financial_bounds(&mut self.st, &mut v.x_axes[xi], &mut v.y_axes[yi])
            } else {
                s.get_bounds(&mut self.st, &mut ctx, i, &mut v.x_axes[xi], &mut v.y_axes[yi])
            };
            if b.is_empty {
                continue;
            }
            // AppendLimits (and the axes they share them with)
            zoom::append_limits(v, AxisRef { x: true, i: xi }, &b.secondary, &b.visible_secondary);
            zoom::append_limits(v, AxisRef { x: false, i: yi }, &b.primary, &b.visible_primary);
            are_all_columns &= s.kind == SeriesKind::Column && !s.horizontal;
        }
        // shared axes: each axis keeps the range of its own chart's data and draws the union with the last range of
        // the axes it is shared with; the charts that share it update when this chart's range changes
        let mut shared_range_changed = false;
        for (x, n) in [(true, v.x_axes.len()), (false, v.y_axes.len())] {
            for i in 0..n {
                shared_range_changed |= zoom::union_shared_bounds(v, siblings, AxisRef { x, i });
            }
        }
        self.shared_range_changed |= shared_range_changed;
        for a in v.x_axes.iter_mut().chain(v.y_axes.iter_mut()) {
            if !a.data_bounds.is_empty {
                continue;
            }
            let max = 10.0 * a.unit_width;
            a.data_bounds.append_value(max);
            a.data_bounds.append_value(0.0);
            a.visible_data_bounds.append_value(max);
            a.visible_data_bounds.append_value(0.0);
            if a.data_bounds.min_delta < max {
                a.data_bounds.min_delta = max;
            }
        }

        // InitializeVisualsCollector: what is not added again this measure is collected (removed series)
        let mut m = Padding::all(0.0);
        let mut ts = 0f32;
        let mut bs = 0f32;
        let mut ls = 0f32;
        let mut rs = 0f32;
        if let Some(t) = self.title.as_mut() {
            t.apply_theme(&mut self.st.scene);
            let size = t.hit_box_size(&mut self.st.scene);
            m.t = size.1;
            ts = size.1;
            self.title_height = size.1;
        }
        self.draw_legend(&mut ts, &mut bs, &mut ls, &mut rs, None);
        m.t = ts;
        m.b = bs;
        m.l = ls;
        m.r = rs;
        self.set_draw_margin(m);

        let (cw, ch) = self.st.control_size;
        let dms = self.st.draw_margin_size;
        for a in v.x_axes.iter_mut() {
            if !a.is_visible {
                continue;
            }
            if a.data_bounds.max == a.data_bounds.min {
                let c = a.unit_width * 0.5;
                a.data_bounds.min -= c;
                a.data_bounds.max += c;
                a.visible_data_bounds.min -= c;
                a.visible_data_bounds.max += c;
            }
            let ns = a.get_name_label_size(&mut self.st.scene);
            let s = a.get_possible_size(&mut self.st.scene, dms);
            a.size = s;
            // InLineNamePlacement is not ported (false)
            if a.position_start {
                // X Bottom
                a.name_desired_size = crate::axis::Rect { x: 0.0, y: ch - bs - ns.1, w: cw, h: ns.1 };
                a.labels_desired_size = crate::axis::Rect { x: 0.0, y: a.name_desired_size.y - s.1, w: cw, h: s.1 };
                a.yo = m.b + s.1 * 0.5 + ns.1;
                bs += s.1 + ns.1;
                m.b = bs;
                if s.0 * 0.5 > m.l {
                    m.l = s.0 * 0.5;
                }
                if s.0 * 0.5 > m.r {
                    m.r = s.0 * 0.5;
                }
            } else {
                // X Top
                a.name_desired_size = crate::axis::Rect { x: 0.0, y: ts, w: cw, h: ns.1 };
                a.labels_desired_size = crate::axis::Rect { x: 0.0, y: ts + ns.1, w: cw, h: s.1 };
                a.yo = ts + s.1 * 0.5 + ns.1;
                ts += s.1 + ns.1;
                m.t = ts;
                if ls + s.0 * 0.5 > m.l {
                    m.l = ls + s.0 * 0.5;
                }
                if rs + s.0 * 0.5 > m.r {
                    m.r = rs + s.0 * 0.5;
                }
            }
        }
        for a in v.y_axes.iter_mut() {
            if !a.is_visible {
                continue;
            }
            if a.data_bounds.max == a.data_bounds.min {
                let c = a.unit_width * 0.5;
                a.data_bounds.min -= c;
                a.data_bounds.max += c;
                a.visible_data_bounds.min -= c;
                a.visible_data_bounds.max += c;
            }
            let ns = a.get_name_label_size(&mut self.st.scene);
            let s = a.get_possible_size(&mut self.st.scene, dms);
            a.size = s;
            let w = s.0;
            if a.position_start {
                // Y Left
                a.name_desired_size = crate::axis::Rect { x: ls, y: 0.0, w: ns.0, h: ch };
                a.labels_desired_size = crate::axis::Rect { x: ls + ns.0, y: 0.0, w: s.0, h: ch };
                a.xo = ls + w * 0.5 + ns.0;
                ls += w + ns.0;
                m.l = ls;
            } else {
                // Y Right
                a.name_desired_size = crate::axis::Rect { x: cw - rs - ns.0, y: 0.0, w: ns.0, h: ch };
                a.labels_desired_size = crate::axis::Rect { x: a.name_desired_size.x - s.0, y: 0.0, w: s.0, h: ch };
                a.xo = rs + w * 0.5 + ns.0;
                rs += w + ns.0;
                m.r = rs;
            }
            if s.1 * 0.5 > m.t {
                m.t = s.1 * 0.5;
            }
            if s.1 * 0.5 > m.b {
                m.b = s.1 * 0.5;
            }
        }
        // the view's DrawMargin: a side that is not Auto (NaN) replaces the measured one
        let dm = self.draw_margin;
        let side = |set: f32, measured: f32| if set.is_nan() { measured } else { set };
        let actual = Padding { l: side(dm[0], m.l), t: side(dm[1], m.t), r: side(dm[2], m.r), b: side(dm[3], m.b) };
        self.set_draw_margin(actual);
        if self.st.draw_margin_size.0 <= 0.0 || self.st.draw_margin_size.1 <= 0.0 {
            return false; // HidePlotZones (not ported: the slice never gets here at 900x600)
        }
        // DrawMarginDefined
        if self.match_axes_screen_data_ratio {
            // one X and one Y axis (the load checks it); the limits are set without notifying
            let _ = zoom::match_screen_data_ratio(&self.st, v, siblings, &mut Vec::new());
        }

        self.add_title_to_chart();

        let n_x = v.x_axes.len();
        for i in 0..(n_x + v.y_axes.len()) {
            let a = if i < n_x { &mut v.x_axes[i] } else { &mut v.y_axes[i - n_x] };
            if a.data_bounds.max == a.data_bounds.min {
                let c = a.data_bounds.min * 0.3;
                a.data_bounds.min -= c;
                a.data_bounds.max += c;
            }
            if a.min_limit.is_none() {
                let s = a.next_scaler(&self.st);
                let mut p = (s.to_chart_values(a.data_bounds.requested_geometry_size) - s.to_chart_values(0.0)).abs();
                if a.data_bounds.padding_min > p && !a.data_bounds.holds_slots {
                    p = a.data_bounds.padding_min;
                }
                a.data_bounds.min -= p;
                a.visible_data_bounds.min -= p;
                if are_all_columns
                    && a.orientation == Orientation::Y
                    && a.data_bounds.min + p >= 0.0
                    && a.data_bounds.max + p >= 0.0
                    && a.visible_data_bounds.min < 0.0
                {
                    a.visible_data_bounds.min = 0.0;
                }
            }
            if a.max_limit.is_none() {
                let s = a.next_scaler(&self.st);
                let mut p = (s.to_chart_values(a.data_bounds.requested_geometry_size) - s.to_chart_values(0.0)).abs();
                if a.data_bounds.padding_max > p && !a.data_bounds.holds_slots {
                    p = a.data_bounds.padding_max;
                }
                a.data_bounds.max += p;
                a.visible_data_bounds.max += p;
                if are_all_columns
                    && a.orientation == Orientation::Y
                    && a.data_bounds.min - p <= 0.0
                    && a.data_bounds.max - p <= 0.0
                    && a.visible_data_bounds.min > 0.0
                {
                    a.visible_data_bounds.min = 0.0;
                }
            }
            if a.is_visible {
                a.invalidate(&mut self.st);
                // the crosshair follows the pointer: with no pointer over the chart (it left, or the chart was
                // unloaded) the last pointer position is stale and the crosshair is not drawn
                if self.is_pointer_in {
                    let pointer = self.pointer_position;
                    let (orientation, index) = if i < n_x { (Orientation::X, i) } else { (Orientation::Y, i - n_x) };
                    Self::invalidate_crosshair(&mut self.st, &mut self.series, v, orientation, index, pointer);
                }
            }
            let a = if i < n_x { &mut v.x_axes[i] } else { &mut v.y_axes[i - n_x] };
            a.remove_old_paints(&mut self.st);
        }

        // RegisterClipZones
        let (x, y) = self.st.draw_margin_location;
        let (w, h) = self.st.draw_margin_size;
        self.st.canvas.zones[ZONE_NO_CLIP].clip = None;
        self.st.canvas.zones[ZONE_DRAW_MARGIN].clip = Some((x, y, w, h));
        self.st.canvas.zones[ZONE_X_CROSSHAIR].clip = Some((x, 0.0, w, ch));
        self.st.canvas.zones[ZONE_Y_CROSSHAIR].clip = Some((0.0, y, cw, h));

        // sections (AddVisual when visible)
        for sec in v.sections.iter_mut() {
            if sec.is_visible {
                sec.invalidate(&mut self.st, &v.x_axes[0], &v.y_axes[0]);
                sec.remove_old_paints(&mut self.st);
            }
        }

        // visual elements (AddVisual)
        for vis in self.visuals.iter_mut() {
            vis.invalidate(&mut self.st, crate::visual::Host::Cartesian(v));
        }

        // series: AddVisual (Invalidate) and mark drawn
        for i in 0..self.series.len() {
            let id = self.series[i].series_id;
            let first = !self.drawn_series.contains(&id);
            let s = &mut self.series[i];
            let xi = if s.scales_x_at > v.x_axes.len() - 1 { 0 } else { s.scales_x_at };
            let yi = if s.scales_y_at > v.y_axes.len() - 1 { 0 } else { s.scales_y_at };
            let (xa, ya) = (&v.x_axes[xi], &v.y_axes[yi]);
            match s.kind {
                SeriesKind::Line if s.range => s.invalidate_range_line(&mut self.st, xa, ya, first),
                SeriesKind::Line => s.invalidate_line(&mut self.st, &ctx, i, xa, ya, first),
                SeriesKind::StepLine => s.invalidate_step_line(&mut self.st, &ctx, i, xa, ya, first),
                SeriesKind::Column => s.invalidate_bar(&mut self.st, &ctx, i, xa, ya, first),
                SeriesKind::Scatter => s.invalidate_scatter(&mut self.st, &ctx, xa, ya),
                SeriesKind::Financial => s.invalidate_financial(&mut self.st, xa, ya, first, self.tooltip_position),
                SeriesKind::BoxPlot => s.invalidate_box(&mut self.st, &ctx, i, xa, ya, first, self.tooltip_position),
                SeriesKind::Heat => s.invalidate_heat(&mut self.st, xa, ya, first),
                SeriesKind::Pie | SeriesKind::PolarLine | SeriesKind::Treemap | SeriesKind::Sankey => {
                    unreachable!("a pie, polar, treemap or sankey series in a cartesian chart")
                }
            }
            s.remove_old_paints(&mut self.st);
            if !self.drawn_series.contains(&id) {
                self.drawn_series.push(id);
            }
        }

        // the draw margin frame (AddVisual when visible)
        if let Some(f) = v.draw_margin_frame.as_mut() {
            f.invalidate(&mut self.st);
        }

        // CollectVisuals: series no longer in the chart
        let removed = std::mem::take(&mut self.removed_series);
        for mut s in removed {
            let (xa, ya) = (v.x_axes.get(s.scales_x_at), v.y_axes.get(s.scales_y_at));
            s.soft_delete_or_dispose(&mut self.st, xa, ya);
            self.forget_drawn(s.series_id);
        }
        self.collect_visuals();

        true
    }

    /// Chart.AddTitleToChart: the title centered at the top, its drawn task added once.
    pub(crate) fn add_title_to_chart(&mut self) {
        let cw = self.st.control_size.0;
        if let Some(t) = self.title.as_mut() {
            let sc = &mut self.st.scene;
            t.apply_theme(sc);
            let size = t.hit_box_size(sc);
            let l = sc.geoms[t.label].label_ref();
            let (h_align, v_align) = (l.h_align, l.v_align);
            let f = |a: Align| match a {
                Align::Start => 0.0,
                Align::Middle => 0.5,
                Align::End => 1.0,
            };
            let label = &mut sc.geoms[t.label];
            label.set_x(cw * 0.5 - size.0 * 0.5 + size.0 * f(h_align));
            label.set_y(size.1 * f(v_align));
            // Visual.Invalidate: a new drawn task is animated with the chart animation and added to NoClip
            let empty = t.task.map(|p| sc.paints[p].geometries.is_empty()).unwrap_or(true);
            if empty {
                sc.animate_all(t.label, self.st.animation);
                let task = sc.add_paint(Paint::drawn_task(t.label));
                self.st.canvas.add_task(task, ZONE_NO_CLIP);
                t.task = Some(task);
            }
            sc.paints[t.task.unwrap()].zindex = 0.0;
        }
    }

    /// PieChartEngine.Measure; false when the draw margin is empty (nothing is drawn).
    fn measure_pie(&mut self, view: &mut crate::pie::PieView) -> bool {
        self.measures += 1; // Measuring
        self.st.control_size = (self.width, self.height);
        // UpdateAnimation: the view's AnimationsSpeed (800 ms) and EasingFunction (ExponentialOut)
        self.st.animation = Anim::new(800, Easing::ExponentialOut);
        let mut ctx = SeriesContext::new(&self.series);
        view.value_bounds = Bounds::new();
        view.index_bounds = Bounds::new();
        view.pushout_bounds = Bounds::new();
        // every series takes the theme (the legend shows the invisible ones too)
        for (i, s) in self.series.iter_mut().enumerate() {
            if s.series_id == -1 {
                s.series_id = self.next_series_id;
                self.next_series_id += 1;
            }
            if !s.themed {
                s.apply_theme(&mut self.st.scene);
                s.themed = true;
            }
            if !s.is_visible {
                continue;
            }
            let (p, sec, ter) = s.get_pie_bounds(&mut self.st, &mut ctx, i);
            view.value_bounds.append_value(p.max);
            view.value_bounds.append_value(p.min);
            view.index_bounds.append_value(sec.max);
            view.index_bounds.append_value(sec.min);
            view.pushout_bounds.append_value(ter.max);
            view.pushout_bounds.append_value(ter.min);
        }

        let mut m = Padding::all(0.0);
        let (mut ts, mut bs, mut ls, mut rs) = (0f32, 0f32, 0f32, 0f32);
        if let Some(t) = self.title.as_mut() {
            t.apply_theme(&mut self.st.scene);
            let size = t.hit_box_size(&mut self.st.scene);
            m.t = size.1;
            ts = size.1;
            self.title_height = size.1;
        }
        self.draw_legend(&mut ts, &mut bs, &mut ls, &mut rs, None);
        m.t = ts;
        m.b = bs;
        m.l = ls;
        m.r = rs;
        self.set_draw_margin(m);
        if self.st.draw_margin_size.0 <= 0.0 || self.st.draw_margin_size.1 <= 0.0 {
            return false; // HidePlotZones (not ported: the slice never gets here at 900x600)
        }
        // ResetPlotZoneClips: a pie does not clip
        for z in [ZONE_DRAW_MARGIN, ZONE_X_CROSSHAIR, ZONE_Y_CROSSHAIR] {
            self.st.canvas.zones[z].clip = None;
        }
        self.add_title_to_chart();

        // SeriesContext.GetPieOuterLabelsSpace: measured by the first series' Invalidate, over the visible ones
        let mut outer_labels_space = 0f32;
        if !self.series.is_empty() {
            for (i, s) in self.series.iter_mut().enumerate() {
                if s.is_visible {
                    outer_labels_space = s.pie_outer_label_space(&mut self.st, &ctx, i, outer_labels_space);
                }
            }
        }
        // visual elements (AddVisual)
        for vis in self.visuals.iter_mut() {
            vis.invalidate(&mut self.st, crate::visual::Host::Pie(view));
        }
        // series: AddVisual (Invalidate) and mark drawn, the invisible ones too (they animate when hidden)
        for i in 0..self.series.len() {
            let id = self.series[i].series_id;
            let first = !self.drawn_series.contains(&id);
            let s = &mut self.series[i];
            s.invalidate_pie(&mut self.st, &ctx, i, view, outer_labels_space, first);
            s.remove_old_paints(&mut self.st);
            if !self.drawn_series.contains(&id) {
                self.drawn_series.push(id);
            }
        }

        // CollectVisuals: series no longer in the chart
        let removed = std::mem::take(&mut self.removed_series);
        for mut s in removed {
            s.soft_delete_or_dispose(&mut self.st, None, None);
            self.forget_drawn(s.series_id);
        }
        self.collect_visuals();
        true
    }

    /// CollectVisuals: the visual elements that left the chart leave the canvas.
    fn collect_visuals(&mut self) {
        for vis in std::mem::take(&mut self.removed_visuals) {
            vis.remove_from_ui(&mut self.st);
        }
    }

    /// TreemapChartEngine.Measure and SankeyChartEngine.Measure; false when the draw margin is empty (nothing is
    /// drawn). A treemap first shares the draw margin among its visible series by their totals.
    fn measure_hierarchy(&mut self, treemap: bool) -> bool {
        self.measures += 1; // Measuring
        self.st.control_size = (self.width, self.height);
        // UpdateAnimation: the view's AnimationsSpeed (800 ms) and EasingFunction (ExponentialOut)
        self.st.animation = Anim::new(800, Easing::ExponentialOut);
        for s in self.series.iter_mut() {
            if s.series_id == -1 {
                s.series_id = self.next_series_id;
                self.next_series_id += 1;
            }
            if !s.themed {
                s.apply_theme(&mut self.st.scene);
                s.themed = true;
            }
        }
        let mut m = Padding::all(0.0);
        let (mut ts, mut bs, mut ls, mut rs) = (0f32, 0f32, 0f32, 0f32);
        if let Some(t) = self.title.as_mut() {
            t.apply_theme(&mut self.st.scene);
            let size = t.hit_box_size(&mut self.st.scene);
            m.t = size.1;
            ts = size.1;
            self.title_height = size.1;
        }
        self.draw_legend(&mut ts, &mut bs, &mut ls, &mut rs, None);
        m.t = ts;
        m.b = bs;
        m.l = ls;
        m.r = rs;
        self.set_draw_margin(m);
        if self.st.draw_margin_size.0 <= 0.0 || self.st.draw_margin_size.1 <= 0.0 {
            return false; // HidePlotZones (not ported: the slice never gets here at 900x600)
        }
        // ResetPlotZoneClips: a treemap or a sankey does not clip
        for z in [ZONE_DRAW_MARGIN, ZONE_X_CROSSHAIR, ZONE_Y_CROSSHAIR] {
            self.st.canvas.zones[z].clip = None;
        }
        self.add_title_to_chart();
        if treemap {
            let (l, s) = (self.st.draw_margin_location, self.st.draw_margin_size);
            crate::treemap::partition(&mut self.series, crate::treemap::Rect { x: l.0, y: l.1, w: s.0, h: s.1 });
        }
        // series: AddVisual (Invalidate) and mark drawn, the invisible ones too
        for i in 0..self.series.len() {
            let id = self.series[i].series_id;
            let s = &mut self.series[i];
            if treemap {
                s.invalidate_treemap(&mut self.st);
            } else {
                s.invalidate_sankey(&mut self.st);
            }
            s.remove_old_paints(&mut self.st);
            if !self.drawn_series.contains(&id) {
                self.drawn_series.push(id);
            }
        }
        // CollectVisuals: series no longer in the chart
        let removed = std::mem::take(&mut self.removed_series);
        for mut s in removed {
            s.soft_delete_or_dispose(&mut self.st, None, None);
            self.forget_drawn(s.series_id);
        }
        true
    }

    /// PolarChartEngine.Measure; false when the draw margin is empty (nothing is drawn).
    fn measure_polar(&mut self, v: &mut crate::polar::PolarView) -> bool {
        use crate::polar::{Element, PolarCtx, PolarOrientation, PolarScaler};
        self.measures += 1; // Measuring
        self.st.control_size = (self.width, self.height);
        // a view without angle (radius) axes gets a new default axis on every measure; the previous one is
        // collected with the visuals
        let mut retired = Vec::new();
        if v.default_angle {
            let a = v.new_axis();
            retired.extend(std::mem::replace(&mut v.angle_axes, vec![a]));
        }
        if v.default_radius {
            let a = v.new_axis();
            retired.extend(std::mem::replace(&mut v.radius_axes, vec![a]));
        }
        // UpdateAnimation: the view's AnimationsSpeed (800 ms) and EasingFunction (ExponentialOut)
        self.st.animation = Anim::new(800, Easing::ExponentialOut);
        let ctx = PolarCtx {
            total_angle: v.total_angle as f32,
            inner_radius: v.inner_radius as f32,
            initial_rotation: v.initial_rotation as f32,
        };
        for (axes, orientation) in
            [(&mut v.angle_axes, PolarOrientation::Angle), (&mut v.radius_axes, PolarOrientation::Radius)]
        {
            for a in axes.iter_mut() {
                a.initialize(orientation);
                if !a.themed {
                    a.apply_theme(&mut self.st.scene);
                    a.themed = true;
                }
            }
        }
        self.set_draw_margin(Padding::all(0.0));
        // every series takes the theme (the legend shows the invisible ones too)
        for s in self.series.iter_mut() {
            if s.series_id == -1 {
                s.series_id = self.next_series_id;
                self.next_series_id += 1;
            }
            if !s.themed {
                s.apply_theme(&mut self.st.scene);
                s.themed = true;
            }
            if !s.is_visible {
                continue;
            }
            let ai = v.angle_axis_index(s.polar().scales_angle_at);
            let ri = v.radius_axis_index(s.polar().scales_radius_at);
            let b = s.get_polar_bounds(&mut self.st, &v.angle_axes[ai], &v.radius_axes[ri], ctx);
            if b.is_empty {
                continue;
            }
            // the visible bounds take the data bounds (LiveCharts' own choice, kept)
            let a = &mut v.angle_axes[ai];
            a.data_bounds.append_bounds(&b.secondary);
            a.visible_data_bounds.append_bounds(&b.secondary);
            let r = &mut v.radius_axes[ri];
            r.data_bounds.append_bounds(&b.primary);
            r.visible_data_bounds.append_bounds(&b.primary);
        }
        for a in v.angle_axes.iter_mut().chain(v.radius_axes.iter_mut()) {
            if !a.data_bounds.is_empty {
                continue;
            }
            let max = 10.0 * a.unit_width;
            a.data_bounds.append_value(max);
            a.data_bounds.append_value(0.0);
            a.visible_data_bounds.append_value(max);
            a.visible_data_bounds.append_value(0.0);
            if a.data_bounds.min_delta < max {
                a.data_bounds.min_delta = max;
            }
        }

        // InitializeVisualsCollector
        let mut to_delete: Vec<Element> = v.ever_measured.iter().map(|(&e, _)| e).collect();

        if v.fit_to_bounds {
            let (mut mt, mut mb, mut ml, mut mr) = (0f32, 0f32, 0f32, 0f32);
            let now = self.st.scene.time.now_ticks();
            for s in self.series.iter_mut().filter(|s| s.is_visible) {
                let (ai, ri) = (s.polar().scales_angle_at, s.polar().scales_radius_at);
                let scaler = PolarScaler::new(
                    self.st.draw_margin_location,
                    self.st.draw_margin_size,
                    &v.angle_axes[ai],
                    &v.radius_axes[ri],
                    ctx,
                );
                for p in s.fetch(&mut self.st.scene.points, now) {
                    let p = &self.st.scene.points[p];
                    let (px, py) = scaler.to_pixels(p.x, p.y);
                    let mut dx = px - scaler.center_x;
                    let mut dy = py - scaler.center_y;
                    if dx > 0.0 {
                        if dx > mr {
                            mr = dx;
                        }
                    } else {
                        dx *= -1.0;
                        if dx > ml {
                            ml = dx;
                        }
                    }
                    if dy > 0.0 {
                        if dy > mb {
                            mb = dy;
                        }
                    } else {
                        dy *= -1.0;
                        if dy > mt {
                            mt = dy;
                        }
                    }
                }
            }
            let (cw, ch) = self.st.control_size;
            let (cx, cy) = (cw * 0.5, ch * 0.5);
            // a negative margin: the scaler fits the plot to the data
            self.set_draw_margin(Padding { l: -(cx - ml), t: -(cy - mt), r: -(cx - mr), b: -(cy - mb) });
        } else {
            let mut m = Padding::all(0.0);
            let (mut ts, mut bs, mut ls, mut rs) = (0f32, 0f32, 0f32, 0f32);
            if let Some(t) = self.title.as_mut() {
                t.apply_theme(&mut self.st.scene);
                let size = t.hit_box_size(&mut self.st.scene);
                m.t = size.1;
                ts = size.1;
                self.title_height = size.1;
            }
            self.draw_legend(&mut ts, &mut bs, &mut ls, &mut rs, None);
            m.t = ts;
            m.b = bs;
            m.l = ls;
            m.r = rs;
            for i in 0..v.angle_axes.len() {
                if !v.angle_axes[i].is_visible {
                    continue;
                }
                let a = &mut v.angle_axes[i];
                if a.data_bounds.max == a.data_bounds.min {
                    let c = a.unit_width * 0.5;
                    a.data_bounds.min -= c;
                    a.data_bounds.max += c;
                    a.visible_data_bounds.min -= c;
                    a.visible_data_bounds.max += c;
                }
                // GetNameLabelSize is not used by a polar chart
                let scaler = PolarScaler::new(
                    self.st.draw_margin_location,
                    self.st.draw_margin_size,
                    &v.angle_axes[i],
                    &v.radius_axes[0],
                    ctx,
                );
                let control_size = self.st.control_size;
                let radius = v.angle_axes[i].get_possible_size(&mut self.st.scene, control_size, ctx, &scaler);
                v.angle_axes[i].ro = m.t + radius;
                m.t += radius;
                m.b += radius;
                m.l += radius;
                m.r += radius;
            }
            for a in v.radius_axes.iter_mut() {
                if !a.is_visible {
                    continue;
                }
                if a.data_bounds.max == a.data_bounds.min {
                    let c = a.unit_width * 0.5;
                    a.data_bounds.min -= c;
                    a.data_bounds.max += c;
                    a.visible_data_bounds.min -= c;
                    a.visible_data_bounds.max += c;
                }
            }
            // DrawMargin: auto
            self.set_draw_margin(m);
        }
        if self.st.draw_margin_size.0 <= 0.0 || self.st.draw_margin_size.1 <= 0.0 {
            return false; // HidePlotZones (not ported: the slice never gets here at 900x600)
        }
        // ResetPlotZoneClips: a polar chart does not clip
        for z in [ZONE_DRAW_MARGIN, ZONE_X_CROSSHAIR, ZONE_Y_CROSSHAIR] {
            self.st.canvas.zones[z].clip = None;
        }
        self.add_title_to_chart();

        // the radius axes, then the angle axes. Every axis is padded before any is drawn: an axis reads the bounds
        // of the other one (its scaler, and the radius labels go between two spokes of the angle axis)
        let n_radius = v.radius_axes.len();
        let n_axes = n_radius + v.angle_axes.len();
        for k in 0..n_axes {
            let a = if k < n_radius { &mut v.radius_axes[k] } else { &mut v.angle_axes[k - n_radius] };
            if a.data_bounds.max == a.data_bounds.min {
                let c = a.data_bounds.min * 0.3;
                a.data_bounds.min -= c;
                a.data_bounds.max += c;
            }
            if a.min_limit.is_none() {
                let mut p = 0.0;
                if a.data_bounds.padding_min > p {
                    p = a.data_bounds.padding_min;
                }
                a.data_bounds.min -= p;
                a.visible_data_bounds.min -= p;
            }
            if a.max_limit.is_none() {
                let mut p = 0.0;
                if a.data_bounds.padding_max > p {
                    p = a.data_bounds.padding_max;
                }
                a.data_bounds.max += p;
                a.visible_data_bounds.max += p;
            }
        }
        // AddVisual
        for k in 0..n_axes {
            let (is_radius, i) = if k < n_radius { (true, k) } else { (false, k - n_radius) };
            let is_visible = if is_radius { v.radius_axes[i].is_visible } else { v.angle_axes[i].is_visible };
            if is_visible {
                let (scaler, labels_angle) = if is_radius {
                    let scaler = PolarScaler::new(
                        self.st.draw_margin_location,
                        self.st.draw_margin_size,
                        &v.angle_axes[0],
                        &v.radius_axes[i],
                        ctx,
                    );
                    let angle =
                        v.radius_axes[i].radius_labels_angle(&v.angle_axes[0], self.st.control_size, ctx, &scaler);
                    (scaler, angle)
                } else {
                    let scaler = PolarScaler::new(
                        self.st.draw_margin_location,
                        self.st.draw_margin_size,
                        &v.angle_axes[i],
                        &v.radius_axes[0],
                        ctx,
                    );
                    (scaler, 0.0)
                };
                let a = if is_radius { &mut v.radius_axes[i] } else { &mut v.angle_axes[i] };
                a.invalidate(&mut self.st, ctx, &scaler, labels_angle);
                // AddVisual: RemoveOldPaints, then the element is measured
                a.remove_old_paints(&mut self.st);
                let e = Element::Axis(a.uid);
                v.ever_measured.add(e, ());
                to_delete.retain(|&d| d != e);
            }
            let a = if is_radius { &mut v.radius_axes[i] } else { &mut v.angle_axes[i] };
            a.remove_old_paints(&mut self.st);
        }

        // series: AddVisual (Invalidate) and mark drawn, the invisible ones too (they animate when hidden)
        for i in 0..self.series.len() {
            let id = self.series[i].series_id;
            let first = !self.drawn_series.contains(&id);
            let s = &mut self.series[i];
            if s.uid == 0 {
                s.uid = v.next_series_uid;
                v.next_series_uid += 1;
            }
            let uid = s.uid;
            let ai = v.angle_axis_index(s.polar().scales_angle_at);
            let ri = v.radius_axis_index(s.polar().scales_radius_at);
            let scaler = PolarScaler::new(
                self.st.draw_margin_location,
                self.st.draw_margin_size,
                &v.angle_axes[ai],
                &v.radius_axes[ri],
                ctx,
            );
            s.invalidate_polar_line(&mut self.st, &scaler, first);
            s.remove_old_paints(&mut self.st);
            let e = Element::Series(uid);
            v.ever_measured.add(e, ());
            to_delete.retain(|&d| d != e);
            if !self.drawn_series.contains(&id) {
                self.drawn_series.push(id);
            }
        }

        // CollectVisuals: the elements not measured again leave, in the collector's order
        let mut removed = std::mem::take(&mut self.removed_series);
        for e in to_delete {
            match e {
                Element::Series(uid) => {
                    if let Some(k) = removed.iter().position(|s| s.uid == uid) {
                        let mut s = removed.remove(k);
                        let id = s.series_id;
                        let (ai, ri) = (s.polar().scales_angle_at, s.polar().scales_radius_at);
                        let (ai, ri) = (v.angle_axis_index(ai), v.radius_axis_index(ri));
                        let scaler = PolarScaler::new(
                            self.st.draw_margin_location,
                            self.st.draw_margin_size,
                            &v.angle_axes[ai],
                            &v.radius_axes[ri],
                            ctx,
                        );
                        s.polar_soft_delete_or_dispose(&mut self.st, &scaler);
                        self.forget_drawn(id);
                    }
                }
                Element::Axis(uid) => {
                    if let Some(k) = retired.iter().position(|a| a.uid == uid) {
                        retired[k].remove_from_ui(&mut self.st);
                    }
                }
            }
            v.ever_measured.remove(&e);
        }
        true
    }

    /// Internals.MovePointer (the oracle's hook for the hover suites): the pointer moves into the chart, without
    /// the chart's pointer-move handler (no crosshair); the engine then runs the hover pipeline the tooltip throttler
    /// runs (TooltipThrottlerUnlocked). A host's pointer input is [`Chart::pointer_move`].
    pub fn move_pointer(&mut self, x: f32, y: f32) {
        self.pointer_position = (x, y);
        self.is_pointer_in = true;
    }

    /// The host's button state: pressed from a down until its up (the spec's pointer events carry it).
    pub fn is_pressed(&self) -> bool {
        self.pressed
    }

    /// IsPanEnabled: a cartesian chart whose ZoomMode pans.
    fn pan_enabled(&self) -> bool {
        matches!(self.kind, ChartKind::Cartesian(_)) && self.zoom_mode & (ZOOM_PAN_X | ZOOM_PAN_Y) != 0
    }

    /// CartesianChartEngine.InvalidateCrosshairs for this chart's axes (_crosshair: after a measure).
    pub fn invalidate_crosshairs(&mut self, x: f32, y: f32) {
        if let ChartKind::Cartesian(v) = &mut self.kind {
            if self.crosshair_ready {
                let (nx, ny) = (v.x_axes.len(), v.y_axes.len());
                for i in 0..(nx + ny) {
                    let (o, k) = if i < nx { (Orientation::X, i) } else { (Orientation::Y, i - nx) };
                    Self::invalidate_crosshair(&mut self.st, &mut self.series, v, o, k, (x, y));
                }
            }
        }
    }

    /// InvokePointerMove: the crosshairs (CartesianChartEngine's, the shared charts' are the engine's), then a
    /// zooming section grows, or the base handler: a press that moved more than 5 px on a chart that pans starts
    /// panning (the tooltip closes and the hover stops until the pointer up). Returns the pipelines the handler
    /// asked its throttlers for.
    pub fn pointer_move(&mut self, x: f32, y: f32) -> Pipelines {
        self.invalidate_crosshairs(x, y);
        if self.section_start.is_some() && matches!(self.kind, ChartKind::Cartesian(_)) {
            self.grow_zooming_section(x, y);
            return Pipelines::default();
        }
        self.pointer_position = (x, y);
        self.is_pointer_in = true;
        self.with_map(|c, v| c.map_pointer_move(v, (x, y)));
        if self.pointer_down && !self.panning && self.pan_enabled() {
            let (dx, dy) = (x - self.pan_previous.0, y - self.pan_previous.1);
            if dx * dx + dy * dy > 25.0 {
                self.panning = true;
                self.tooltip_canceled = true;
                self.close_tooltip();
            }
        }
        if !self.panning {
            // a map's tooltip throttler runs on a move without the button down
            let hover = !self.is_map() || !self.pointer_down;
            return Pipelines { hover, pan: false };
        }
        self.pan_position = (x, y);
        Pipelines { hover: false, pan: true }
    }

    /// InvokePointerDown: on a cartesian chart the secondary button (the primary one with
    /// InvertPanningPointerTrigger) starts a zooming section; otherwise DataPointerDown with the points under the
    /// pointer, and the hover (a press shows the tooltip).
    pub fn pointer_down(&mut self, x: f32, y: f32, secondary: bool) -> Pipelines {
        if matches!(self.kind, ChartKind::Cartesian(_)) {
            let secondary = secondary ^ (self.zoom_mode & ZOOM_INVERT_PANNING_TRIGGER != 0);
            if secondary {
                self.start_zooming_section(x, y);
                return Pipelines::default();
            }
        }
        self.with_map(|c, v| c.map_pointer_down(v, (x, y)));
        self.pointer_down = true;
        self.pan_previous = (x, y);
        self.pointer_position = (x, y);
        self.is_pointer_in = true;
        let strategy = match self.st.finding_strategy {
            FindingStrategy::Automatic => Self::strategy_of(self.series.iter().filter(|s| s.is_visible)),
            s => s,
        };
        // the series' own ChartPointPointerDown events have no spec form; the chart's event:
        let mut points = Vec::new();
        let now = self.st.scene.time.now_ticks();
        for (i, s) in self.series.iter_mut().enumerate() {
            if !s.is_visible {
                continue;
            }
            for p in s.find_points_in_position(&mut self.st.scene, (x, y), strategy, now) {
                points.push((i, p));
            }
        }
        let points = self.points_json(&points);
        self.raise("dataPointerDown", vec![("points".into(), points)]);
        Pipelines { hover: !self.is_map(), pan: false }
    }

    /// InvokePointerUp: a zooming section ends (its zoom applies), or the panned axes bounce back into the data
    /// (unless NoFit) and a pan ends (its last step).
    pub fn pointer_up(
        &mut self,
        x: f32,
        y: f32,
        siblings: &mut [Sibling],
        changes: &mut Vec<LimitChange>,
    ) -> Pipelines {
        if matches!(self.kind, ChartKind::Cartesian(_)) {
            if self.section_start.is_some() {
                self.end_zooming_section(x, y, siblings, changes);
                return Pipelines::default();
            }
            // apply the pending pan step (up to the release point) before the bounce, so the throttled step does
            // not run after it and move the view past the data again
            if self.panning {
                self.pan_position = (x, y);
                self.run_panning(siblings, changes);
            }
            // bounce back on pointer up
            let flags = self.zoom_mode;
            if flags & ZOOM_NO_FIT == 0 {
                self.gesture(siblings, changes, |g| {
                    for r in zoom::axes(g.v).collect::<Vec<_>>() {
                        if flags & (if r.x { ZOOM_PAN_X } else { ZOOM_PAN_Y }) != 0 {
                            g.pan_axis(r, flags, 0.0, false);
                        }
                    }
                });
            }
        }
        self.pointer_down = false;
        // desktop: the hover is back after a pan
        self.tooltip_canceled = false;
        self.with_map(|c, v| c.map_pointer_up(v, (x, y)));
        if !self.panning {
            return Pipelines::default();
        }
        self.panning = false;
        self.pan_position = (x, y);
        Pipelines { hover: false, pan: true }
    }

    /// Whether the pointer-driven hover runs (TooltipThrottlerUnlocked: not while a pan canceled it).
    pub fn hover_allowed(&self) -> bool {
        !self.tooltip_canceled
    }

    /// PanningThrottlerUnlocked: the chart pans by the pointer's move since the last pan step.
    pub fn run_panning(&mut self, siblings: &mut [Sibling], changes: &mut Vec<LimitChange>) {
        if !matches!(self.kind, ChartKind::Cartesian(_)) {
            return;
        }
        let (dx, dy) = (self.pan_position.0 - self.pan_previous.0, self.pan_position.1 - self.pan_previous.1);
        // the step was already applied (on pointer up, before the bounce-back); panning by zero would still move
        // a view that is past the data
        if dx == 0.0 && dy == 0.0 {
            return;
        }
        self.pan(self.zoom_mode, (dx, dy), siblings, changes);
        self.pan_previous = self.pan_position;
    }

    /// CartesianChartEngine.Pan.
    pub fn pan(&mut self, flags: u8, delta: (f32, f32), siblings: &mut [Sibling], changes: &mut Vec<LimitChange>) {
        self.gesture(siblings, changes, |g| {
            for r in zoom::axes(g.v).collect::<Vec<_>>() {
                if r.x && flags & ZOOM_PAN_X != 0 {
                    g.pan_axis(r, flags, delta.0, true);
                } else if !r.x && flags & ZOOM_PAN_Y != 0 {
                    g.pan_axis(r, flags, delta.1, true);
                }
            }
        });
    }

    /// CartesianChartEngine.Zoom: each axis the flags zoom, around the pivot (or by a pinch's scale factor); then
    /// the fit is debounced ([`Chart::fit_pending`]). Nothing before the first measure (no axes yet).
    pub fn zoom(
        &mut self,
        flags: u8,
        pivot: (f32, f32),
        direction: ZoomDirection,
        scale_factor: Option<f64>,
        siblings: &mut [Sibling],
        changes: &mut Vec<LimitChange>,
    ) {
        if !matches!(self.kind, ChartKind::Cartesian(_)) || self.measures == 0 {
            return;
        }
        let speed = self.zooming_speed_measured;
        self.gesture(siblings, changes, |g| {
            for r in zoom::axes(g.v).collect::<Vec<_>>() {
                if r.x && flags & ZOOM_X != 0 {
                    g.zoom_axis(r, flags, pivot.0, direction, scale_factor, speed);
                } else if !r.x && flags & ZOOM_Y != 0 {
                    g.zoom_axis(r, flags, pivot.1, direction, scale_factor, speed);
                }
            }
        });
        self.fit_pending = Some(flags);
    }

    /// FitAllOnZoom (the zoom's debounced action, with the last zoom's flags): the zoomed axes back into the
    /// data (and the user's limits), unless NoFit.
    pub fn fit_all_on_zoom(&mut self, flags: u8, siblings: &mut [Sibling], changes: &mut Vec<LimitChange>) {
        if flags & ZOOM_NO_FIT != 0 || !matches!(self.kind, ChartKind::Cartesian(_)) {
            return;
        }
        self.gesture(siblings, changes, |g| {
            for r in zoom::axes(g.v).collect::<Vec<_>>() {
                if flags & (if r.x { ZOOM_X } else { ZOOM_Y }) != 0 {
                    g.fit(r);
                }
            }
        });
    }

    /// Runs a zooming or panning step on the cartesian view; a limit it changed requests an update.
    fn gesture(&mut self, siblings: &mut [Sibling], changes: &mut Vec<LimitChange>, f: impl FnOnce(&mut Gesture)) {
        let ChartKind::Cartesian(v) = &mut self.kind else { return };
        let mut g = Gesture { st: &self.st, v, siblings, changes, updated: false };
        f(&mut g);
        if g.updated {
            self.request_update();
        }
    }

    /// The zooming section's rectangle, created once (SkiaSharpProvider.InitializeZoommingSection: a fill at the
    /// top of the canvas).
    fn zooming_section(&mut self) -> GeomId {
        if let Some((g, _)) = self.zooming_section {
            return g;
        }
        let sc = &mut self.st.scene;
        let g = sc.geom(Kind::Rect);
        let mut p = Paint::solid(Color::rgba(33, 150, 243, 50), 1.0);
        p.style = crate::drawing::STYLE_FILL;
        p.zindex = i32::MAX as f64;
        let p = sc.add_paint(p);
        sc.paints[p].add_geometry(g);
        self.st.canvas.add_task(p, ZONE_NO_CLIP);
        self.zooming_section = Some((g, p));
        Self::hide_section(sc, g);
        g
    }

    fn hide_section(sc: &mut Scene, g: GeomId) {
        let gm = &mut sc.geoms[g];
        gm.set_x(-1.0);
        gm.set_y(-1.0);
        gm.set_width(0.0);
        gm.set_height(0.0);
    }

    /// StartZoomingSection.
    fn start_zooming_section(&mut self, x: f32, y: f32) {
        let flags = self.zoom_mode;
        let (xm, ym) = (flags & ZOOM_X != 0, flags & ZOOM_Y != 0);
        if flags & ZOOM_NO_ZOOM_BY_SECTION != 0 || (!xm && !ym) {
            return;
        }
        let g = self.zooming_section();
        self.section_start = Some((x, y));
        let (lx, ly) = self.st.draw_margin_location;
        let (w, h) = self.st.draw_margin_size;
        if x < lx || x > lx + w || y < ly || y > ly + h {
            self.section_start = None;
            return;
        }
        let gm = &mut self.st.scene.geoms[g];
        gm.set_x(x);
        gm.set_y(y);
        if !xm {
            gm.set_x(lx);
            gm.set_width(w);
        }
        if !ym {
            gm.set_y(ly);
            gm.set_height(h);
        }
    }

    /// GrowZoomingSection.
    fn grow_zooming_section(&mut self, x: f32, y: f32) {
        let (Some((g, _)), Some(start)) = (self.zooming_section, self.section_start) else { return };
        let flags = self.zoom_mode;
        let (lx, ly) = self.st.draw_margin_location;
        let (w, h) = self.st.draw_margin_size;
        let x = if x < lx {
            lx
        } else if x > lx + w {
            lx + w
        } else {
            x
        };
        let y = if y < ly {
            ly
        } else if y > ly + h {
            ly + h
        } else {
            y
        };
        let gm = &mut self.st.scene.geoms[g];
        if flags & ZOOM_X != 0 {
            gm.set_width(x - start.0);
        }
        if flags & ZOOM_Y != 0 {
            gm.set_height(y - start.1);
        }
        if self.loaded {
            self.st.canvas.invalidate();
        }
    }

    /// EndZoomingSection: a section shorter than 15 px only hides; otherwise its ends become the zoomed axes'
    /// limits.
    fn end_zooming_section(&mut self, x: f32, y: f32, siblings: &mut [Sibling], changes: &mut Vec<LimitChange>) {
        let (Some((g, _)), Some(start)) = (self.zooming_section, self.section_start) else { return };
        let flags = self.zoom_mode;
        let xy = (((x - start.0) as f64).powf(2.0) + ((y - start.1) as f64).powf(2.0)).sqrt();
        if xy < 15.0 {
            Self::hide_section(&mut self.st.scene, g);
            self.request_update(); // Update()
            self.section_start = None;
            return;
        }
        self.gesture(siblings, changes, |gs| {
            for r in zoom::axes(gs.v).collect::<Vec<_>>() {
                if r.x && flags & ZOOM_X != 0 {
                    gs.zoom_axis_by_section(r, start.0, x);
                } else if !r.x && flags & ZOOM_Y != 0 {
                    gs.zoom_axis_by_section(r, start.1, y);
                }
            }
        });
        Self::hide_section(&mut self.st.scene, g);
        self.section_start = None;
    }

    /// CloseTooltip: the tooltip hides, the hovered points leave (no event) and the crosshairs clear.
    fn close_tooltip(&mut self) {
        self.is_tooltip_open = false;
        self.tooltip.hide(&mut self.st);
        let _ = self.clean_hovered_points(&[]);
        if let ChartKind::Cartesian(v) = &mut self.kind {
            for a in v.x_axes.iter_mut().chain(v.y_axes.iter_mut()) {
                a.clear_crosshair(&mut self.st.scene);
            }
        }
    }

    /// InvokePointerLeft, up to its event (EndHover): the pointer is out and the hovered points leave their hover
    /// state. The engine runs its behaviors, then [`Chart::pointer_left`].
    pub fn pointer_leave(&mut self) {
        self.end_hover();
    }

    /// Chart.EndHover: the pointer is no longer over the chart; the hovered points leave their hover state, and
    /// HoveredPointsChanged is raised with the points that left, only when there were any.
    fn end_hover(&mut self) {
        self.is_pointer_in = false;
        let (count, removed) = self.clean_hovered_points(&[]);
        if count > 0 {
            let previous = self.points_json(&removed);
            self.raise(
                "hoveredPointsChanged",
                vec![("points".into(), crate::json::Json::Arr(Vec::new())), ("previous".into(), previous)],
            );
        }
    }

    /// InvokePointerLeft, after its event: the tooltip closes and the crosshairs clear.
    pub fn pointer_left(&mut self) {
        // GeoMapChart.InvokePointerLeft, after the base's: its own tooltip and hovered land
        self.with_map(|c, v| c.map_pointer_left(v));
        self.close_tooltip();
    }

    /// GetFindingStrategy over a set of series.
    fn strategy_of<'a>(series: impl Iterator<Item = &'a Series>) -> FindingStrategy {
        let (mut all_x, mut all_y) = (true, true);
        for s in series {
            let (px, py) = s.prefers_strategy();
            all_x = all_x && px;
            all_y = all_y && py;
        }
        if all_x {
            FindingStrategy::CompareOnlyXTakeClosest
        } else if all_y {
            FindingStrategy::CompareOnlyYTakeClosest
        } else {
            FindingStrategy::CompareAllTakeClosest
        }
    }

    /// IChartView.GetPointsAt (the Automatic strategy): every series' points at a position (not only the visible
    /// series'), as the event payload's "points".
    pub fn points_at(&mut self, x: f32, y: f32) -> crate::json::Json {
        if let ChartKind::Map(v) = &self.kind {
            return self.map_points_at(v, (x, y)); // GeoMap.GetPointsAt: the land there
        }
        let strategy = Self::strategy_of(self.series.iter());
        let now = self.st.scene.time.now_ticks();
        let mut points = Vec::new();
        for (i, s) in self.series.iter_mut().enumerate() {
            for p in s.find_points_in_position(&mut self.st.scene, (x, y), strategy, now) {
                points.push((i, p));
            }
        }
        self.points_json(&points)
    }

    /// ScalePixelsToData (the first axes): None before the first measure, and for the other chart kinds.
    pub fn pixels_to_data(&self, x: f64, y: f64, xi: usize, yi: usize) -> Option<(f64, f64)> {
        let ChartKind::Cartesian(v) = &self.kind else { return None };
        let (xa, ya) = (v.x_axes.get(xi)?, v.y_axes.get(yi)?);
        Some((xa.next_scaler(&self.st).to_chart_values(x), ya.next_scaler(&self.st).to_chart_values(y)))
    }

    /// ScaleDataToPixels (the first axes): None before the first measure, and for the other chart kinds.
    pub fn data_to_pixels(&self, x: f64, y: f64, xi: usize, yi: usize) -> Option<(f64, f64)> {
        let ChartKind::Cartesian(v) = &self.kind else { return None };
        let (xa, ya) = (v.x_axes.get(xi)?, v.y_axes.get(yi)?);
        Some((xa.next_scaler(&self.st).to_pixels(x) as f64, ya.next_scaler(&self.st).to_pixels(y) as f64))
    }

    /// The runtime's point shape (Runtime.Points): {series, seriesName, index, value, secondary, model}.
    fn points_json(&self, points: &[(usize, PointId)]) -> crate::json::Json {
        use crate::json::Json;
        let num = |v: f64| if v.is_finite() { Json::Num(v) } else { Json::Null };
        let mut out = Vec::with_capacity(points.len());
        for &(si, pid) in points {
            let Some(p) = self.st.scene.points.get(pid) else { continue };
            let s = self.series.get(si);
            let text = |t: Option<&String>| t.map(|t| Json::Str(t.clone())).unwrap_or(Json::Null);
            out.push(Json::Obj(vec![
                ("series".into(), text(s.and_then(|s| s.spec_id.as_ref()))),
                ("seriesName".into(), text(s.and_then(|s| s.name.as_ref()))),
                ("index".into(), Json::Num(p.entity_index as f64)),
                ("value".into(), num(p.y)),
                ("secondary".into(), num(p.x)),
                ("model".into(), s.map(|s| s.point_model_json(pid, p.entity_index)).unwrap_or(Json::Null)),
            ]));
        }
        Json::Arr(out)
    }

    /// Raises a chart event (its JSON, {"event", "chart", ...payload}, is built when a behavior or the host reads it).
    pub(crate) fn raise(&mut self, name: &'static str, payload: Vec<(String, crate::json::Json)>) {
        self.events.push(Event { name, payload });
    }

    /// The runtime's pointer event (Runtime.Pointer): {"pointer", "pressed", "data" (a cartesian chart),
    /// "points"}, raised after the chart's handler ran. `kind`: "pointerDown", "pointerMove" or "pointerUp";
    /// `pressed`: the host's button state (true from the down, false from the up).
    pub fn raise_pointer(&mut self, kind: &'static str, x: f32, y: f32, pressed: bool) {
        use crate::json::Json;
        let (xd, yd) = (x as f64, y as f64);
        let mut payload = vec![
            ("pointer".to_string(), Json::Arr(vec![Json::Num(xd), Json::Num(yd)])),
            ("pressed".to_string(), Json::Bool(pressed)),
        ];
        if matches!(self.kind, ChartKind::Cartesian(_)) {
            let (dx, dy) = self.pixels_to_data(xd, yd, 0, 0).unwrap_or((f64::NAN, f64::NAN));
            let num = |v: f64| if v.is_finite() { Json::Num(v) } else { Json::Null };
            payload.push(("data".to_string(), Json::Arr(vec![num(dx), num(dy)])));
        }
        let points = self.points_at(x, y);
        payload.push(("points".to_string(), points));
        self.raise(kind, payload);
    }

    /// CoreAxis.InvalidateCrosshair for one axis of a cartesian chart: nothing without a crosshair paint or with
    /// the pointer out of the draw margin; with snapping, the line goes to the closest point of the axis' visible
    /// series (FindClosestPoint).
    fn invalidate_crosshair(
        st: &mut ChartState,
        series: &mut [Series],
        v: &mut CartesianView,
        orientation: Orientation,
        index: usize,
        pointer: (f32, f32),
    ) {
        let axis = if orientation == Orientation::X { &v.x_axes[index] } else { &v.y_axes[index] };
        if axis.crosshair_paint.is_none() {
            return;
        }
        let (lx, ly) = st.draw_margin_location;
        let (w, h) = st.draw_margin_size;
        if pointer.0 < lx || pointer.0 > lx + w || pointer.1 < ly || pointer.1 > ly + h {
            return;
        }
        let scale = axis.next_scaler(st);
        let px = if orientation == Orientation::X { pointer.0 } else { pointer.1 };
        let (at, value) = if axis.crosshair_snap_enabled {
            // FindClosestPoint over the visible series that scale at this axis
            let on_axis = |s: &Series| {
                s.is_visible
                    && if orientation == Orientation::X { s.scales_x_at == index } else { s.scales_y_at == index }
            };
            let strategy = Self::strategy_of(series.iter().filter(|s| on_axis(s)));
            let now = st.scene.time.now_ticks();
            let mut closest: Option<(PointId, f64)> = None;
            for s in series.iter_mut().filter(|s| on_axis(s)) {
                let Some(&p) = s.find_points_in_position(&mut st.scene, pointer, strategy, now).first() else {
                    continue;
                };
                let d = st.scene.points[p].hover_area.map(|a| a.distance_to(pointer, strategy)).unwrap_or(f64::NAN);
                if closest.is_none_or(|(_, cd)| d < cd) {
                    closest = Some((p, d));
                }
            }
            match closest {
                Some((p, _)) => {
                    let pm = &st.scene.points[p];
                    let c = if orientation == Orientation::X { pm.x } else { pm.y };
                    (scale.to_pixels(c), c)
                }
                None => (scale.to_pixels(px as f64), scale.to_chart_values(px as f64)),
            }
        } else {
            (px, scale.to_chart_values(px as f64))
        };
        let axis = if orientation == Orientation::X { &mut v.x_axes[index] } else { &mut v.y_axes[index] };
        axis.draw_crosshair(st, at, value);
    }

    /// Chart.Unload (a view leaving the visual tree, SourceGenDrawnView's Unloaded): the canvas drops its paint
    /// tasks (CoreMotionCanvas.Dispose: each paint forgets the canvas' geometries), the visuals collector is cleared,
    /// the hover ends as a pointer leave ends it (the tooltip hides), and a cartesian chart drops its virtual axes and
    /// its crosshairs list. Nothing is measured until [`Chart::attach`].
    pub fn detach(&mut self) {
        self.loaded = false;
        // the chart leaves the view: end the hover as a pointer leave does, so it does not come back with the old
        // tooltip at a pointer position that is no longer over it
        self.end_hover();
        if self.is_tooltip_open {
            self.is_tooltip_open = false;
            self.tooltip.hide(&mut self.st);
        }
        // CartesianChartEngine.Unload: _sharedEvents, the zooming section and the debounced fit
        self.shared_events = None;
        self.zooming_section = None;
        self.fit_pending = None;
        // _everMeasuredElements and _toDeleteElements: the series removed before the unload are never collected
        self.removed_series.clear();
        match &mut self.kind {
            ChartKind::Cartesian(v) => {
                if v.virtual_x {
                    v.x_axes.clear();
                    v.virtual_x = false;
                }
                if v.virtual_y {
                    v.y_axes.clear();
                    v.virtual_y = false;
                }
                self.crosshair_ready = false;
            }
            ChartKind::Pie(_) | ChartKind::Treemap | ChartKind::Sankey => {}
            ChartKind::Polar(v) => v.ever_measured.clear(),
            ChartKind::Map(_) => {
                let mut kind = std::mem::take(&mut self.kind);
                if let ChartKind::Map(v) = &mut kind {
                    self.map_unload(v);
                }
                self.kind = kind;
            }
        }
        self.st.canvas.dispose(&mut self.st.scene);
    }

    /// Chart.Update: an update is requested (the host's throttle timer measures it).
    pub fn request_update(&mut self) {
        self.pending = true;
        self.update_requests += 1;
    }

    /// Chart.Load (the view is in the visual tree again): an update is requested.
    pub fn attach(&mut self) {
        self.loaded = true;
        self.request_update();
    }

    /// Chart.DrawToolTip, up to HoveredPointsChanged: the hovered points enter (their hover state) and the ones left
    /// leave; raises the event when they changed. None when the pointer is out of the draw margin (DrawToolTip
    /// returns false).
    pub fn hover_enter(&mut self) -> Option<Hover> {
        let (x, y) = self.pointer_position;
        let (lx, ly) = self.st.draw_margin_location;
        let (w, h) = self.st.draw_margin_size;
        if !self.is_pointer_in || x < lx || x > lx + w || y < ly || y > ly + h {
            return None;
        }
        let hovered = self.find_hovered_points();
        let mut added: Vec<(usize, PointId)> = Vec::new();
        for &(si, p) in hovered.iter() {
            let active = self.active_points.iter().any(|&(_, a)| a == p);
            let pm = &self.st.scene.points[p];
            let key = (pm.y, pm.x);
            if active && pm.hover_key == key {
                continue;
            }
            self.series[si].on_pointer_enter(&mut self.st.scene, p);
            if !active {
                self.active_points.push((si, p));
            }
            if !added.iter().any(|&(_, a)| a == p) {
                added.push((si, p));
            }
            self.st.scene.points[p].hover_key = key;
        }
        let (removed, removed_points) = self.clean_hovered_points(&hovered);
        let changed = !added.is_empty() || removed > 0;
        if changed {
            // View.OnHoveredPointsChanged(added, removed)
            let points = self.points_json(&added);
            let previous = self.points_json(&removed_points);
            self.raise("hoveredPointsChanged", vec![("points".into(), points), ("previous".into(), previous)]);
        }
        Some(Hover { hovered, changed })
    }

    /// Chart.DrawToolTip, after HoveredPointsChanged: the tooltip shows the hovered points (when they changed) or
    /// hides. Returns DrawToolTip's result (the tooltip is open). A point whose series an event handler removed in
    /// between is left out.
    pub fn hover_show(&mut self, h: Hover) -> bool {
        let Hover { mut hovered, changed } = h;
        let n = self.series.len();
        hovered.retain(|&(si, p)| si < n && self.st.scene.points.get(p).is_some());
        if hovered.is_empty() || self.tooltip_position == TooltipPosition::Hidden {
            self.is_tooltip_open = false;
            self.tooltip.hide(&mut self.st);
            return false;
        }
        if changed {
            let template = self.tooltip.template.as_ref().is_some_and(|t| t.item.is_some());
            let rows = self.tooltip_rows(&hovered, !template);
            let layout = if template { Some(self.template_tooltip_layout(&hovered)) } else { None };
            let text_paint = self.tooltip_text_paint.unwrap_or(self.theme.tooltip_text_paint);
            let text_size = if self.tooltip_text_size < 0.0 { 16.0 } else { self.tooltip_text_size as f32 };
            let input = crate::tooltip::TooltipInput {
                rows,
                text_paint,
                text_size,
                view_background: self.tooltip_background_paint,
                theme_background: self.theme.tooltip_background_paint,
                position: self.tooltip_position,
                pie: self.is_pie(),
                layout,
            };
            self.tooltip.show(&input, &mut self.st, &mut self.auto_placement, &self.theme);
            self.is_tooltip_open = true;
        }
        true
    }

    /// CleanHoveredPoints: the active points no longer hovered leave; returns how many, and which.
    fn clean_hovered_points(&mut self, hovered: &[(usize, PointId)]) -> (usize, Vec<(usize, PointId)>) {
        let active = std::mem::take(&mut self.active_points);
        let mut removed = Vec::new();
        for (si, p) in active {
            if hovered.iter().any(|&(_, q)| q == p) {
                self.active_points.push((si, p));
                continue;
            }
            if let Some(s) = self.series.get(si) {
                s.on_pointer_left(&mut self.st.scene, p);
            }
            removed.push((si, p));
        }
        (removed.len(), removed)
    }

    /// CartesianChartEngine.FindHoveredPointsBy: every visible, hoverable series' points under the pointer.
    fn find_hovered_points(&mut self) -> Vec<(usize, PointId)> {
        // PolarChartEngine, TreemapChartEngine and SankeyChartEngine.FindHoveredPointsBy: CompareAll
        if matches!(self.kind, ChartKind::Polar(_) | ChartKind::Treemap | ChartKind::Sankey) {
            // PolarChartEngine.FindHoveredPointsBy: the visible, hoverable series, CompareAll
            let pointer = self.pointer_position;
            let now = self.st.scene.time.now_ticks();
            let mut out = Vec::new();
            for (i, s) in self.series.iter_mut().enumerate() {
                if !s.is_visible || !s.is_hoverable {
                    continue;
                }
                for p in s.find_points_in_position(&mut self.st.scene, pointer, FindingStrategy::CompareAll, now) {
                    out.push((i, p));
                }
            }
            return out;
        }
        if self.is_pie() {
            // PieChartEngine.FindHoveredPointsBy: the visible, hoverable series but the fill ones, CompareAll
            let pointer = self.pointer_position;
            let now = self.st.scene.time.now_ticks();
            let mut out = Vec::new();
            for (i, s) in self.series.iter_mut().enumerate() {
                if !s.is_visible || s.pie().is_fill_series || !s.is_hoverable {
                    continue;
                }
                for p in s.find_points_in_position(&mut self.st.scene, pointer, FindingStrategy::CompareAll, now) {
                    out.push((i, p));
                }
            }
            return out;
        }
        let mut strategy = self.st.finding_strategy;
        if strategy == FindingStrategy::Automatic {
            // GetFindingStrategy over the visible series
            let (mut all_x, mut all_y) = (true, true);
            for s in self.series.iter().filter(|s| s.is_visible) {
                let (px, py) = s.prefers_strategy();
                all_x = all_x && px;
                all_y = all_y && py;
            }
            strategy = if all_x {
                FindingStrategy::CompareOnlyXTakeClosest
            } else if all_y {
                FindingStrategy::CompareOnlyYTakeClosest
            } else {
                FindingStrategy::CompareAllTakeClosest
            };
        }
        let pointer = self.pointer_position;
        let now = self.st.scene.time.now_ticks();
        let mut out = Vec::new();
        for (i, s) in self.series.iter_mut().enumerate() {
            if !s.is_visible || !s.is_hoverable {
                continue;
            }
            for p in s.find_points_in_position(&mut self.st.scene, pointer, strategy, now) {
                out.push((i, p));
            }
        }
        out
    }

    /// SpecTooltip.GetLayout: the template's layout (a vertical, centered stack by default) with an item per found
    /// point.
    fn template_tooltip_layout(&mut self, hovered: &[(usize, PointId)]) -> GeomId {
        use crate::elements::Env;
        let t = self.tooltip.template.as_ref().expect("a template tooltip");
        let sc = &mut self.st.scene;
        let now = sc.time.now_ticks();
        let theme = &self.theme;
        // the templates were checked when parsed: their names are a point's, a layout has none
        let l = match &t.layout {
            Some(l) => {
                l.build(sc, &Env { names: None, series: None, point: None, theme, now }).expect("a tooltip layout")
            }
            None => {
                let s = sc.stack(crate::drawing::Orientation::Vertical);
                let st = sc.geoms[s].stack_mut();
                st.h_align = crate::drawing::Align::Middle;
                st.v_align = crate::drawing::Align::Middle;
                s
            }
        };
        let item = t.item.as_ref().expect("a template tooltip item");
        for &(si, pid) in hovered.iter() {
            let s = &self.series[si];
            let p = sc.points[pid].names_copy();
            let names = |h: &str, m: Option<&str>| s.point_name(&p, h, m);
            let env = Env { names: Some(&names), series: Some(s), point: Some(pid), theme, now };
            // an item that fails to evaluate is left out (as a failing label formatter leaves "")
            if let Ok(child) = item.build(sc, &env) {
                sc.geoms[l].stack_mut().children.push(child);
            }
        }
        l
    }

    /// The tooltip's rows: each point's texts, series name and miniature (none for a template tooltip).
    fn tooltip_rows(&mut self, hovered: &[(usize, PointId)], miniatures: bool) -> Vec<TooltipRow> {
        let mut rows = Vec::with_capacity(hovered.len());
        let mut titled = false;
        for &(si, pid) in hovered.iter() {
            let s = &self.series[si];
            let p = &self.st.scene.points[pid];
            // the title is read until a row shows
            let secondary = if titled { None } else { Some(self.secondary_tooltip_text(s, p)) };
            let primary = self.primary_tooltip_text(s, p, pid);
            if primary != IGNORE_TOOLTIP_LABEL {
                titled = true;
            }
            let hover_area = p.hover_area;
            let miniature = if miniatures { Some(s.miniature(&mut self.st.scene, Some(pid))) } else { None };
            rows.push(TooltipRow { secondary, primary, name: s.name.clone(), miniature, hover_area });
        }
        rows
    }

    fn axis_label(axis: &Axis, v: f64, now: i64) -> String {
        match &axis.labels {
            Some(l) => crate::axis::Labeler::Named(l.clone()).try_label(v, now),
            None => axis.labeler.try_label(v, now),
        }
    }

    fn axis_at(axes: &[Axis], i: usize) -> &Axis {
        axes.get(i).unwrap_or(&axes[0])
    }

    /// GetPrimaryToolTipText: the YToolTipLabelFormatter, or the Y axis' labeler (a range: "{low} → {high}"; a
    /// range row reads its X axis).
    fn primary_tooltip_text(&self, s: &Series, p: &Point, pid: PointId) -> String {
        let now = self.st.scene.time.now_ticks();
        if s.kind == SeriesKind::Pie {
            return s.pie_tooltip_text(p, now);
        }
        if matches!(s.kind, SeriesKind::Treemap | SeriesKind::Sankey) {
            return s.node_tooltip_text(pid, &self.st.scene);
        }
        if s.kind == SeriesKind::PolarLine {
            // CorePolarLineSeries.GetPrimaryToolTipText: the RadiusToolTipLabelFormatter, or the radius axis' labels
            if let Some(t) = &s.polar().radius_tooltip_formatter {
                return t.eval(&|h, m| s.point_name(p, h, m), now).unwrap_or_default();
            }
            let axes = &self.polar().radius_axes;
            let ax = axes.get(s.polar().scales_radius_at).unwrap_or(&axes[0]);
            return ax.labels.as_ref().unwrap_or(&ax.labeler).label(p.y, now);
        }
        if let Some(t) = &s.y_tooltip_formatter {
            return t.eval(&|h, m| s.point_name(p, h, m), now).unwrap_or_default();
        }
        match s.kind {
            // the default YToolTipLabelFormatters of CoreFinancialSeries, CoreBoxSeries and CoreHeatSeries
            SeriesKind::Financial | SeriesKind::BoxPlot => return s.candle_text(p, true),
            SeriesKind::Heat => {
                let y = Self::axis_label(Self::axis_at(&self.cartesian().y_axes, s.scales_y_at), p.y, now);
                return s.heat_tooltip_text(p, y);
            }
            _ => {}
        }
        if s.range {
            let axis = if s.horizontal && s.is_column() {
                Self::axis_at(&self.cartesian().x_axes, s.scales_x_at)
            } else {
                Self::axis_at(&self.cartesian().y_axes, s.scales_y_at)
            };
            let low = Self::axis_label(axis, p.w, now);
            let high = Self::axis_label(axis, p.y, now);
            return format!("{low} → {high}");
        }
        Self::axis_label(Self::axis_at(&self.cartesian().y_axes, s.scales_y_at), p.y, now)
    }

    /// GetSecondaryToolTipText: the XToolTipLabelFormatter, or the X axis' named labels or labeler (nothing for the
    /// default labeler; a range row reads its Y axis' named labels).
    fn secondary_tooltip_text(&self, s: &Series, p: &Point) -> String {
        let now = self.st.scene.time.now_ticks();
        if matches!(s.kind, SeriesKind::Pie | SeriesKind::Treemap | SeriesKind::Sankey) {
            return IGNORE_TOOLTIP_LABEL.to_string();
        }
        if s.kind == SeriesKind::PolarLine {
            // GetSecondaryToolTipText: the AngleToolTipLabelFormatter, or the angle axis' labels (nothing for the
            // default labeler)
            if let Some(t) = &s.polar().angle_tooltip_formatter {
                return t.eval(&|h, m| s.point_name(p, h, m), now).unwrap_or_default();
            }
            let axes = &self.polar().angle_axes;
            let ax = axes.get(s.polar().scales_angle_at).unwrap_or(&axes[0]);
            return match (&ax.labels, &ax.labeler) {
                (Some(l), _) => l.label(p.x, now),
                (None, crate::axis::Labeler::Default) => IGNORE_TOOLTIP_LABEL.to_string(),
                (None, l) => l.label(p.x, now),
            };
        }
        if let Some(t) = &s.x_tooltip_formatter {
            return t.eval(&|h, m| s.point_name(p, h, m), now).unwrap_or_default();
        }
        if s.range && s.horizontal && s.is_column() {
            let axis = Self::axis_at(&self.cartesian().y_axes, s.scales_y_at);
            return match &axis.labels {
                Some(l) => crate::axis::Labeler::Named(l.clone()).try_label(p.x, now),
                None => IGNORE_TOOLTIP_LABEL.to_string(),
            };
        }
        let axis = Self::axis_at(&self.cartesian().x_axes, s.scales_x_at);
        match &axis.labels {
            Some(l) => crate::axis::Labeler::Named(l.clone()).try_label(p.x, now),
            None => match axis.labeler {
                crate::axis::Labeler::Default => IGNORE_TOOLTIP_LABEL.to_string(),
                _ => axis.labeler.try_label(p.x, now),
            },
        }
    }

    /// Chart.DrawLegend: the legend's size goes to the side it is at.
    pub(crate) fn draw_legend(
        &mut self,
        ts: &mut f32,
        bs: &mut f32,
        ls: &mut f32,
        rs: &mut f32,
        map: Option<&crate::map::MapView>,
    ) {
        // a map's Legend is null unless the spec sets one
        let no_legend = map.is_some() && self.legend.heat.is_none() && self.legend.template.is_none();
        if self.legend_position == LegendPosition::Hidden || no_legend {
            self.legend.hide(&mut self.st);
            return;
        }
        let text_paint = self.legend_text_paint.unwrap_or(self.theme.legend_text_paint);
        let input = crate::legend::LegendInput {
            position: self.legend_position,
            control_size: self.st.control_size,
            series: &self.series,
            text_paint,
            text_size: if self.legend_text_size < 0.0 { 16.0 } else { self.legend_text_size as f32 },
            theme: &self.theme,
            draw_margin_size: self.st.draw_margin_size,
            heat_source: match map {
                Some(m) => m.heat_source(),
                None => crate::heat::heat_source(&self.series),
            },
        };
        let (size, hidden) = self.legend.measure(&mut self.st.scene, &input);
        self.legend_size = size;
        if hidden {
            // SKHeatLegend.GetLayout hides the legend without a heat series (Draw adds it again)
            self.legend.hide(&mut self.st);
        }
        match self.legend_position {
            LegendPosition::Top => *ts += self.legend_size.1,
            LegendPosition::Left => *ls += self.legend_size.0,
            LegendPosition::Right => *rs += self.legend_size.0,
            LegendPosition::Bottom => *bs += self.legend_size.1,
            LegendPosition::Hidden => {}
        }
        let location = self.legend_location();
        self.legend.draw(&mut self.st, self.legend_background_paint, location);
    }

    /// Chart.GetLegendPosition.
    fn legend_location(&self) -> (f32, f32) {
        let (w, h) = self.st.control_size;
        let (lw, lh) = self.legend_size;
        match self.legend_position {
            LegendPosition::Top => (w * 0.5 - lw * 0.5, self.title_height),
            LegendPosition::Bottom => (w * 0.5 - lw * 0.5, h - lh),
            LegendPosition::Left => (0.0, h * 0.5 - lh * 0.5),
            LegendPosition::Right => (w - lw, h * 0.5 - lh * 0.5),
            LegendPosition::Hidden => (0.0, 0.0),
        }
    }

    /// SourceGenDrawnView.RenderFrame: a frame when the canvas is not valid.
    pub fn frame(&mut self, rec: &mut Recorder) -> bool {
        if self.st.canvas.valid {
            return false;
        }
        rec.reset(self.width.ceil() as i32, self.height.ceil() as i32, self.st.scene.gradients > 0);
        // a map's background is transparent (its view's default), the other charts' white
        let default = if self.is_map() { Color::rgba(0, 0, 0, 0) } else { Color::rgb(255, 255, 255) };
        let bg = self.background.unwrap_or(default);
        self.st.canvas.draw_frame(&mut self.st.scene, rec, bg);
        // GeoMapChart.OnCanvasFrameDrawnForRotation: every drawn frame (not only the ones that leave the canvas valid:
        // another running animation would hold the rotation until it settles) asks for a forced update while the
        // globe rotates; a pending update already serves the request (one queued measure)
        if self.loaded {
            if let ChartKind::Map(v) = &self.kind {
                if v.rotating() {
                    self.request_update();
                    self.forced = true;
                }
            }
        }
        true
    }

    /// Everything the chart holds in its scene (the collector's roots).
    fn trace(&self, m: &mut Marker) {
        self.st.canvas.trace(m);
        match &self.kind {
            ChartKind::Cartesian(v) => {
                for a in v.x_axes.iter().chain(v.y_axes.iter()) {
                    a.trace(m);
                }
                for s in v.sections.iter() {
                    s.trace(m);
                }
                if let Some(f) = &v.draw_margin_frame {
                    f.trace(m);
                }
                if let Some((g, p)) = self.zooming_section {
                    m.geom(g);
                    m.paint(p);
                }
            }
            ChartKind::Pie(_) | ChartKind::Treemap | ChartKind::Sankey => {}
            ChartKind::Polar(v) => v.trace(m),
            ChartKind::Map(v) => v.trace(m),
        }
        for s in self.series.iter().chain(self.removed_series.iter()) {
            s.trace(m);
        }
        for v in self.visuals.iter().chain(self.removed_visuals.iter()) {
            v.trace(m);
        }
        if let Some(t) = &self.title {
            t.trace(m);
        }
        self.legend.trace(m);
        self.tooltip.trace(m);
        for p in [
            self.legend_text_paint,
            self.legend_background_paint,
            self.tooltip_text_paint,
            self.tooltip_background_paint,
            Some(self.theme.tooltip_text_paint),
            Some(self.theme.legend_text_paint),
            Some(self.theme.tooltip_background_paint),
        ] {
            m.paint_opt(p);
        }
        // the hovered points: a point removed from its series keeps its visual until the pointer leaves it
        for &(_, p) in self.active_points.iter() {
            m.point(p);
        }
    }

    /// Collects what the chart no longer reaches, when enough was allocated since the last collection (or always,
    /// `force`). Runs at the end of an engine call, when nothing is held outside the chart.
    pub fn collect(&mut self, force: bool) {
        if force || self.st.scene.wants_collection() {
            for s in self.series.iter_mut().chain(self.removed_series.iter_mut()) {
                s.collect_entities();
            }
            // the scene leaves the chart while the chart marks its roots
            let mut sc = std::mem::take(&mut self.st.scene);
            sc.collect(|m| self.trace(m));
            self.st.scene = sc;
        }
    }
}
