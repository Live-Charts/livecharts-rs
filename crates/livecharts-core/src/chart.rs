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
        self.is_empty = false;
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
    fn apply_theme(&mut self, sc: &mut Scene) {
        if self.themed {
            return;
        }
        self.themed = true;
        if !self.paint_user_set {
            let p = crate::axis::text_paint(sc, Color::rgb(30, 30, 30));
            self.set_paint(sc, Some(p));
        }
    }
    fn hit_box_size(&self, sc: &mut Scene) -> (f32, f32) {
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
    pub sections: Vec<crate::section::Section>,
    pub draw_margin_frame: Option<DrawMarginFrame>,
}

/// The state only one kind of chart has (the chart engine's subclass: CartesianChartEngine, PieChartEngine).
pub enum ChartKind {
    Cartesian(CartesianView),
    Pie(crate::pie::PieView),
    Polar(crate::polar::PolarView),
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
    pointer_position: (f32, f32),
    is_pointer_in: bool,
    is_tooltip_open: bool,
    /// _activePoints: (series index, point), in the set's order.
    active_points: Vec<(usize, PointId)>,
    /// AutoToolTipsInfo.ToolTipPlacement.
    auto_placement: Placement,
    /// A measure had to draw a crosshair (a measure after the pointer moved into the chart), not ported yet.
    pub crosshair_not_ported: bool,
    title_height: f32,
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
            crosshair_not_ported: false,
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
        }
    }

    fn set_draw_margin(&mut self, m: Padding) {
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
    pub fn measure(&mut self) {
        if !self.loaded {
            return;
        }
        let mut kind = std::mem::take(&mut self.kind);
        let drawn = match &mut kind {
            ChartKind::Cartesian(v) => self.measure_cartesian(v),
            ChartKind::Pie(v) => self.measure_pie(v),
            ChartKind::Polar(v) => self.measure_polar(v),
        };
        self.kind = kind;
        if drawn && self.is_tooltip_open {
            let _ = self.draw_tooltip();
        }
        self.st.canvas.invalidate();
    }

    /// CartesianChartEngine.Measure; false when the draw margin is empty (nothing is drawn).
    fn measure_cartesian(&mut self, v: &mut CartesianView) -> bool {
        self.measures += 1; // Measuring
        self.st.control_size = (self.width, self.height);
        if v.x_axes.is_empty() {
            v.x_axes.push(Axis::new()); // the virtual axis (kept between measures)
        }
        if v.y_axes.is_empty() {
            v.y_axes.push(Axis::new());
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
            // AppendLimits
            let x = &mut v.x_axes[xi];
            x.data_bounds.append_bounds(&b.secondary);
            x.visible_data_bounds.append_bounds(&b.visible_secondary);
            let y = &mut v.y_axes[yi];
            y.data_bounds.append_bounds(&b.primary);
            y.visible_data_bounds.append_bounds(&b.visible_primary);
            are_all_columns &= s.kind == SeriesKind::Column && !s.horizontal;
        }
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
        self.draw_legend(&mut ts, &mut bs, &mut ls, &mut rs);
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
        self.set_draw_margin(m);
        if self.st.draw_margin_size.0 <= 0.0 || self.st.draw_margin_size.1 <= 0.0 {
            return false; // HidePlotZones (not ported: the slice never gets here at 900x600)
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
                if a.data_bounds.padding_min > p {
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
                if a.data_bounds.padding_max > p {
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
                // InvalidateCrosshair: drawn when the last pointer position is in the draw margin
                let (px, py) = self.pointer_position;
                let (lx, ly) = self.st.draw_margin_location;
                let (w, h) = self.st.draw_margin_size;
                if a.crosshair_paint.is_some() && px >= lx && px <= lx + w && py >= ly && py <= ly + h {
                    self.crosshair_not_ported = true;
                }
            }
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
                SeriesKind::Pie | SeriesKind::PolarLine => unreachable!("a pie or polar series in a cartesian chart"),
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
            // _everMeasuredElements.Remove(visual)
            self.drawn_series.retain(|&id| id != s.series_id);
        }

        true
    }

    /// Chart.AddTitleToChart: the title centered at the top, its drawn task added once.
    fn add_title_to_chart(&mut self) {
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
        self.draw_legend(&mut ts, &mut bs, &mut ls, &mut rs);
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
            self.drawn_series.retain(|&id| id != s.series_id);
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
            self.draw_legend(&mut ts, &mut bs, &mut ls, &mut rs);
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

        // the radius axes, then the angle axes: the padding, then AddVisual (an axis' scaler reads the other
        // axes as they are when it is measured)
        let n_radius = v.radius_axes.len();
        for k in 0..(n_radius + v.angle_axes.len()) {
            let (is_radius, i) = if k < n_radius { (true, k) } else { (false, k - n_radius) };
            let a = if is_radius { &mut v.radius_axes[i] } else { &mut v.angle_axes[i] };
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
            if a.is_visible {
                let scaler = if is_radius {
                    PolarScaler::new(
                        self.st.draw_margin_location,
                        self.st.draw_margin_size,
                        &v.angle_axes[0],
                        &v.radius_axes[i],
                        ctx,
                    )
                } else {
                    PolarScaler::new(
                        self.st.draw_margin_location,
                        self.st.draw_margin_size,
                        &v.angle_axes[i],
                        &v.radius_axes[0],
                        ctx,
                    )
                };
                let a = if is_radius { &mut v.radius_axes[i] } else { &mut v.angle_axes[i] };
                a.invalidate(&mut self.st, ctx, &scaler);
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
            let e = Element::Series(id);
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
                Element::Series(id) => {
                    if let Some(k) = removed.iter().position(|s| s.series_id == id) {
                        let mut s = removed.remove(k);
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
                    }
                    self.drawn_series.retain(|&d| d != id);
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

    /// Internals.MovePointer (the oracle's hook): the pointer moves into the chart, then the hover pipeline the
    /// tooltip throttler runs (TooltipThrottlerUnlocked).
    pub fn move_pointer(&mut self, x: f32, y: f32) {
        self.pointer_position = (x, y);
        self.is_pointer_in = true;
        if self.draw_tooltip() {
            self.st.canvas.invalidate();
        }
    }

    /// Chart.DrawToolTip: the hovered points enter (their hover state), the ones left leave, and the tooltip shows
    /// them (when they changed) or hides.
    fn draw_tooltip(&mut self) -> bool {
        let (x, y) = self.pointer_position;
        let (lx, ly) = self.st.draw_margin_location;
        let (w, h) = self.st.draw_margin_size;
        if !self.is_pointer_in || x < lx || x > lx + w || y < ly || y > ly + h {
            return false;
        }
        let hovered = self.find_hovered_points();
        let mut added = 0;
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
            added += 1;
            self.st.scene.points[p].hover_key = key;
        }
        let removed = self.clean_hovered_points(&hovered);
        let changed = added > 0 || removed > 0;
        if hovered.is_empty() || self.tooltip_position == TooltipPosition::Hidden {
            self.is_tooltip_open = false;
            self.tooltip.hide(&mut self.st);
            return false;
        }
        if changed {
            let rows = self.tooltip_rows(&hovered);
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
            };
            self.tooltip.show(&input, &mut self.st, &mut self.auto_placement);
            self.is_tooltip_open = true;
        }
        true
    }

    /// CleanHoveredPoints: the active points no longer hovered leave.
    fn clean_hovered_points(&mut self, hovered: &[(usize, PointId)]) -> usize {
        let active = std::mem::take(&mut self.active_points);
        let mut removed = 0;
        for (si, p) in active {
            if hovered.iter().any(|&(_, q)| q == p) {
                self.active_points.push((si, p));
                continue;
            }
            if let Some(s) = self.series.get(si) {
                s.on_pointer_left(&mut self.st.scene, p);
            }
            removed += 1;
        }
        removed
    }

    /// CartesianChartEngine.FindHoveredPointsBy: every visible, hoverable series' points under the pointer.
    fn find_hovered_points(&mut self) -> Vec<(usize, PointId)> {
        if self.is_polar() {
            // PolarChartEngine.FindHoveredPointsBy: the visible, hoverable series, CompareAll
            let pointer = self.pointer_position;
            let now = self.st.scene.time.now_ticks();
            let mut out = Vec::new();
            for (i, s) in self.series.iter_mut().enumerate() {
                if !s.is_visible || !s.is_hoverable {
                    continue;
                }
                for p in s.find_points_in_position(&mut self.st.scene.points, pointer, FindingStrategy::CompareAll, now)
                {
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
                for p in s.find_points_in_position(&mut self.st.scene.points, pointer, FindingStrategy::CompareAll, now)
                {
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
        let mut out = Vec::new();
        for (i, s) in self.series.iter_mut().enumerate() {
            if !s.is_visible || !s.is_hoverable {
                continue;
            }
            for p in
                s.find_points_in_position(&mut self.st.scene.points, pointer, strategy, self.st.scene.time.now_ticks())
            {
                out.push((i, p));
            }
        }
        out
    }

    /// The tooltip's rows: each point's texts, series name and miniature.
    fn tooltip_rows(&mut self, hovered: &[(usize, PointId)]) -> Vec<TooltipRow> {
        let mut rows = Vec::with_capacity(hovered.len());
        let mut titled = false;
        for &(si, pid) in hovered.iter() {
            let s = &self.series[si];
            let p = &self.st.scene.points[pid];
            // the title is read until a row shows
            let secondary = if titled { None } else { Some(self.secondary_tooltip_text(s, p)) };
            let primary = self.primary_tooltip_text(s, p);
            if primary != IGNORE_TOOLTIP_LABEL {
                titled = true;
            }
            let hover_area = p.hover_area;
            let miniature = s.miniature(&mut self.st.scene, Some(pid));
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
    fn primary_tooltip_text(&self, s: &Series, p: &Point) -> String {
        let now = self.st.scene.time.now_ticks();
        if s.kind == SeriesKind::Pie {
            return s.pie_tooltip_text(p, now);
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
        if s.kind == SeriesKind::Pie {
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
    fn draw_legend(&mut self, ts: &mut f32, bs: &mut f32, ls: &mut f32, rs: &mut f32) {
        if self.legend_position == LegendPosition::Hidden {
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
        let bg = self.background.unwrap_or(Color::rgb(255, 255, 255));
        self.st.canvas.draw_frame(&mut self.st.scene, rec, bg);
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
            }
            ChartKind::Pie(_) => {}
            ChartKind::Polar(v) => v.trace(m),
        }
        for s in self.series.iter().chain(self.removed_series.iter()) {
            s.trace(m);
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
