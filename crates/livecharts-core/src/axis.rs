//! CoreAxis (cartesian, the built-in renderer): limits, ticks (Extensions.GetTick / EnsureMinSeparators),
//! the possible label sizes, the scaler (Measure/Scaler) and what it draws: the name, the separators and
//! sub-separators, the ticks and sub-ticks, the ticks path, the zero line and the (rotated) labels; custom
//! separators, the labelers (named labels, templates, the logarithmic, date-time and time-span axes) and the
//! axis positions.

use crate::chart::{Bounds, ChartState};
use crate::drawing::{Align, Kind, Paint, ZONE_DRAW_MARGIN, ZONE_NO_CLIP, ZONE_X_CROSSHAIR, ZONE_Y_CROSSHAIR};
use crate::expr::Val;
use crate::format;
use crate::motion::{Motion, Padding};
use crate::netset::NetMap;
use crate::scene::{GeomId, Marker, PaintId, Scene};
use crate::template::Template;
use crate::text;
use std::rc::Rc;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Orientation {
    Unknown,
    X,
    Y,
}

/// AxisVisualSeprator.
pub struct Separator {
    pub id: u32,
    pub value: f64,
    pub separator: Option<GeomId>,
    pub subseparators: Option<Vec<GeomId>>,
    pub tick: Option<GeomId>,
    pub subticks: Option<Vec<GeomId>>,
    pub label: Option<GeomId>,
}

#[derive(Clone, Copy, Default, Debug)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

pub struct Axis {
    pub spec_id: Option<String>,
    // properties (spec / theme)
    pub name: Option<String>,
    pub name_text_size: f64,
    pub name_padding: Padding,
    /// Labels: `Rc` because the named labeler built from them shares them (immutable, no cycle).
    pub labels: Option<Rc<Vec<String>>>,
    pub labeler: Labeler,
    pub custom_separators: Option<Vec<f64>>,
    pub log_base: Option<f64>,
    pub min_step: f64,
    pub force_step_to_min: bool,
    pub min_separators: i32,
    pub min_limit: Option<f64>,
    pub max_limit: Option<f64>,
    /// The limits the user set (MinLimit / MaxLimit set by the spec or an update, not by zooming or panning:
    /// _userSetMinLimit, _userSetMaxLimit), the outer rail of a zoom out (#2159).
    pub user_min_limit: Option<f64>,
    pub user_max_limit: Option<f64>,
    /// MinZoomDelta (None: three times the data's smallest step).
    pub min_zoom_delta: Option<f64>,
    /// BouncingDistance: how far past the data a pan or a zoom out goes, as a share of the draw margin.
    pub bouncing_distance: f64,
    /// The axis is shared (SharedAxes.Set): its group (an engine-wide id, [`crate::zoom::SharedGroup`]) and its
    /// place in the group.
    pub shared: Option<(u32, u16)>,
    pub unit_width: f64,
    /// AnimationsSpeed (ms; None = the chart's).
    pub animations_speed: Option<i64>,
    pub position_start: bool,
    pub labels_rotation: f64,
    pub text_size: f64,
    pub separators_at_center: bool,
    pub ticks_at_center: bool,
    pub show_separator_lines: bool,
    pub is_inverted: bool,
    pub padding: Padding,
    pub labels_density: f32,
    pub name_paint: Option<PaintId>,
    pub labels_paint: Option<PaintId>,
    /// The crosshair (InvalidateCrosshair: drawn on a pointer move, and by a measure, when the pointer is in the draw
    /// margin).
    pub crosshair_paint: Option<PaintId>,
    pub crosshair_labels_paint: Option<PaintId>,
    pub crosshair_labels_background: Option<crate::motion::Color>,
    pub crosshair_snap_enabled: bool,
    pub separators_paint: Option<PaintId>,
    pub subseparators_paint: Option<PaintId>,
    pub subseparators_count: i32,
    pub ticks_paint: Option<PaintId>,
    pub subticks_paint: Option<PaintId>,
    pub zero_paint: Option<PaintId>,
    pub draw_ticks_path: bool,
    pub user_set: Vec<&'static str>,
    pub themed: bool,
    /// The paints replaced since the last measure (ChartElement._deletingTasks, RemoveOldPaints).
    pub deleting: Vec<PaintId>,
    // engine state
    pub orientation: Orientation,
    pub xo: f32,
    pub yo: f32,
    pub size: (f32, f32),
    pub labels_desired_size: Rect,
    pub name_desired_size: Rect,
    pub data_bounds: Bounds,
    pub visible_data_bounds: Bounds,
    /// IInternalCartesianAxis.OwnDataBounds and OwnVisibleDataBounds: the bounds of the axis' own chart in its last
    /// measure, without the data of the axes it is shared with. None until the axis is measured with shared axes.
    pub own_data_bounds: Option<Bounds>,
    pub own_visible_data_bounds: Option<Bounds>,
    possible_max_labels_size: Option<(f32, f32)>,
    /// The range PossibleMaxLabelSize was measured over.
    possible_max_labels_range: (f64, f64),
    animatable_min: Option<Motion<f64>>,
    animatable_max: Option<Motion<f64>>,
    /// The animated limits' transition.
    limits_transitions: crate::motion::Transitions,
    /// The next separator's id (AxisVisualSeprator identity, for the measured list).
    next_separator_id: u32,
    separators: NetMap<String, Separator>,
    name_geometry: Option<GeomId>,
    zero_line: Option<GeomId>,
    ticks_path: Option<GeomId>,
    /// _crosshairLine and _crosshairLabel, created when the crosshair is first drawn.
    crosshair_line: Option<GeomId>,
    crosshair_label: Option<GeomId>,
    pub is_visible: bool,
}

/// Measure/Scaler.
#[derive(Clone, Copy, Debug)]
pub struct Scaler {
    pub orientation: Orientation,
    min_px: f64,
    min_val: f64,
    m: f64,
    m_inv: f64,
}

impl Scaler {
    pub fn to_pixels(&self, v: f64) -> f32 {
        (self.min_px + (v - self.min_val) * self.m) as f32
    }
    pub fn to_chart_values(&self, px: f64) -> f64 {
        self.min_val + (px - self.min_px) * self.m_inv
    }
    pub fn measure_in_pixels(&self, v: f64) -> f32 {
        let a = self.min_px + (v - self.min_val) * self.m;
        let b = self.min_px + (0.0 - self.min_val) * self.m;
        if self.orientation == Orientation::X {
            ((a - b) as f32).abs()
        } else {
            ((b - a) as f32).abs()
        }
    }
    /// new Scaler() (the fallback when an axis is missing).
    pub fn default_scaler() -> Scaler {
        let delta_px = 100.0;
        let delta_val = 0.0 - 100.0;
        let m = delta_px / delta_val;
        Scaler { orientation: Orientation::Unknown, min_px: 0.0, min_val: 100.0, m, m_inv: 1.0 / m }
    }
}

/// AxisLimit.ValidateLimits(ref min, ref max, step).
pub fn validate_limits(min: &mut f64, max: &mut f64, step: f64) {
    let is_min_defined = !(*min == f64::MAX || *min == f64::MIN);
    let is_max_defined = !(*max == f64::MAX || *max == f64::MIN);
    if is_min_defined && is_max_defined {
        return;
    }
    let scale = if step == 0.0 { 1.0 } else { step };
    if is_min_defined && !is_max_defined {
        *max = *min + scale * 10.0;
        return;
    }
    if !is_min_defined && is_max_defined {
        *min = *max - scale * 10.0;
        return;
    }
    *min = scale * 0.0;
    *max = scale * 10.0;
}

pub(crate) fn ensure_min_separators(
    min_separators: i32,
    force_step_to_min: bool,
    range: f64,
    tick: &mut f64,
    magnitude: &mut f64,
) {
    if force_step_to_min || min_separators <= 0 || *tick <= 0.0 || *magnitude <= 0.0 || range <= 0.0 {
        return;
    }
    let mut safety = 0;
    // each iteration at least doubles the separator count, so 32 covers any int MinSeparators with headroom
    while range / *tick < min_separators as f64 && {
        let ok = safety < 32;
        safety += 1;
        ok
    } {
        step_down(tick, magnitude);
        // also breaks on NaN since any comparison with NaN is false
        if !(*magnitude > 0.0) {
            break;
        }
    }
}

/// StepDown: the next nice step down, 10 → 5 → 2 → 1 → 0.5 → … The thresholds sit between the steps (7.5, 3.5,
/// 1.5) so a noisy 9.9999 still drops one step instead of two.
pub(crate) fn step_down(tick: &mut f64, magnitude: &mut f64) {
    let mut mul = *tick / *magnitude;
    if mul > 7.5 {
        mul = 5.0;
    } else if mul > 3.5 {
        mul = 2.0;
    } else if mul > 1.5 {
        mul = 1.0;
    } else {
        mul = 5.0;
        *magnitude /= 10.0;
    }
    *tick = mul * *magnitude;
}

#[derive(Clone, Copy, PartialEq)]
enum UpdateMode {
    Update,
    UpdateAndComplete,
    UpdateAndRemove,
}

impl Axis {
    pub fn new() -> Axis {
        Axis {
            spec_id: None,
            name: None,
            name_text_size: 20.0,
            name_padding: Padding::all(5.0),
            labels: None,
            labeler: Labeler::Default,
            custom_separators: None,
            log_base: None,
            min_step: 0.0,
            force_step_to_min: false,
            min_separators: 3,
            min_limit: None,
            max_limit: None,
            user_min_limit: None,
            user_max_limit: None,
            min_zoom_delta: None,
            bouncing_distance: 0.25,
            shared: None,
            unit_width: 1.0,
            animations_speed: None,
            position_start: true,
            labels_rotation: 0.0,
            text_size: 16.0,
            separators_at_center: true,
            ticks_at_center: true,
            show_separator_lines: true,
            is_inverted: false,
            padding: Padding::all(0.0),
            labels_density: 0.85,
            name_paint: None,
            labels_paint: None,
            crosshair_paint: None,
            crosshair_labels_paint: None,
            crosshair_labels_background: None,
            crosshair_snap_enabled: false,
            separators_paint: None,
            subseparators_paint: None,
            subseparators_count: 3,
            ticks_paint: None,
            subticks_paint: None,
            zero_paint: None,
            draw_ticks_path: false,
            user_set: Vec::new(),
            themed: false,
            deleting: Vec::new(),
            orientation: Orientation::Unknown,
            xo: 0.0,
            yo: 0.0,
            size: (0.0, 0.0),
            labels_desired_size: Rect::default(),
            name_desired_size: Rect::default(),
            data_bounds: Bounds::new(),
            visible_data_bounds: Bounds::new(),
            own_data_bounds: None,
            own_visible_data_bounds: None,
            possible_max_labels_size: None,
            possible_max_labels_range: (0.0, 0.0),
            animatable_min: None,
            animatable_max: None,
            limits_transitions: Default::default(),
            next_separator_id: 0,
            separators: NetMap::new(),
            name_geometry: None,
            zero_line: None,
            ticks_path: None,
            crosshair_line: None,
            crosshair_label: None,
            is_visible: true,
        }
    }

    /// ICartesianAxis.SetLogBase (the LogarithmicAxis constructor): MinStep 1, the labeler base^value as "N2".
    pub fn set_log_base(&mut self, base: f64) {
        self.min_step = 1.0;
        self.labeler = Labeler::Log(base);
        self.log_base = Some(base);
    }

    /// SetPaintProperty: the replaced paint is removed from the canvas after the next measure (RemoveOldPaints).
    pub fn replace_paint(slot: &mut Option<PaintId>, new: Option<PaintId>, deleting: &mut Vec<PaintId>) {
        if *slot == new {
            return;
        }
        if let Some(old) = slot.take() {
            deleting.push(old);
        }
        *slot = new;
    }

    /// ChartElement.RemoveOldPaints.
    pub fn remove_old_paints(&mut self, st: &mut ChartState) {
        for p in self.deleting.drain(..) {
            st.canvas.remove_task(p);
        }
    }

    /// The axis' paints and visuals (the collector's roots).
    pub fn trace(&self, m: &mut Marker) {
        for p in [
            self.name_paint,
            self.labels_paint,
            self.crosshair_paint,
            self.crosshair_labels_paint,
            self.separators_paint,
            self.subseparators_paint,
            self.ticks_paint,
            self.subticks_paint,
            self.zero_paint,
        ] {
            m.paint_opt(p);
        }
        for &p in self.deleting.iter() {
            m.paint(p);
        }
        for g in [self.name_geometry, self.zero_line, self.ticks_path, self.crosshair_line, self.crosshair_label] {
            m.geom_opt(g);
        }
        for (_, sep) in self.separators.iter() {
            m.geom_opt(sep.separator);
            m.geom_opt(sep.tick);
            m.geom_opt(sep.label);
            for subs in [&sep.subseparators, &sep.subticks].into_iter().flatten() {
                for &g in subs.iter() {
                    m.geom(g);
                }
            }
        }
    }

    /// CoreAxis.InvalidateCrosshair from where the crosshair goes (the chart finds the snapped point,
    /// [`crate::chart::Chart`]): the line in the draw margin zone, the label in the axis' crosshair zone. `at` is
    /// the pointer position or the snapped point (pixels) and `value` the label's value; the caller checked that the
    /// pointer is in the draw margin and that the axis has a crosshair paint.
    pub fn draw_crosshair(&mut self, st: &mut ChartState, at: f32, value: f64) {
        let Some(paint) = self.crosshair_paint else { return };
        let (loc, dms, control) = (st.draw_margin_location, st.draw_margin_size, st.control_size);
        let (lyi, lyj, lxi, lxj) = (loc.1, loc.1 + dms.1, loc.0, loc.0 + dms.0);
        let (x, y) = if self.orientation == Orientation::X {
            (at, if self.position_start { control.1 - self.yo } else { self.yo })
        } else {
            (if self.position_start { self.xo } else { control.0 - self.xo }, at)
        };
        let sc = &mut st.scene;
        if sc.paints[paint].zindex == 0.0 {
            sc.paints[paint].zindex = 1050.0; // PaintConstants.CrosshairPaintZIndex
        }
        st.canvas.add_task(paint, ZONE_DRAW_MARGIN);
        let line = match self.crosshair_line {
            Some(g) => g,
            None => {
                let g = sc.geom(Kind::Line);
                self.crosshair_line = Some(g);
                self.crosshair_separator(sc, g, x, y, (lxi, lxj, lyi, lyj), UpdateMode::UpdateAndComplete);
                g
            }
        };
        sc.paints[paint].add_geometry(line);
        if let Some(labels) = self.crosshair_labels_paint {
            if sc.paints[labels].zindex == 0.0 {
                sc.paints[labels].zindex = 1050.0; // PaintConstants.CrosshairLabelsPaintZIndex
            }
            let zone = if self.orientation == Orientation::X { ZONE_X_CROSSHAIR } else { ZONE_Y_CROSSHAIR };
            st.canvas.add_task(labels, zone);
            let label = *self.crosshair_label.get_or_insert_with(|| sc.geom(Kind::Label));
            let text = self.actual_labeler().try_label(value, sc.time.now_ticks());
            let gm = &mut sc.geoms[label];
            gm.label_mut().text = text;
            gm.set_text_size(self.text_size as f32);
            gm.set_background_opt(self.crosshair_labels_background);
            gm.set_padding(self.padding); // CrosshairPadding ?? Padding (no spec sets CrosshairPadding)
            gm.set_x(x);
            gm.set_y(y);
            gm.label_mut().paint = Some(labels);
            let r = self.labels_rotation as f32;
            if r.abs() > 0.01 {
                gm.set_rotate(r);
            }
            sc.paints[labels].add_geometry(label);
        }
        self.crosshair_separator(sc, line, x, y, (lxi, lxj, lyi, lyj), UpdateMode::Update);
        st.canvas.invalidate();
    }

    /// CoreAxis.ClearCrosshair: the line and the label leave their paints.
    pub fn clear_crosshair(&mut self, sc: &mut Scene) {
        if let (Some(g), Some(p)) = (self.crosshair_line, self.crosshair_paint) {
            sc.paints[p].remove_geometry(g);
        }
        if let (Some(g), Some(p)) = (self.crosshair_label, self.crosshair_labels_paint) {
            sc.paints[p].remove_geometry(g);
        }
    }

    /// UpdateSeparator with the draw margin's edges (lxi, lxj, lyi, lyj).
    fn crosshair_separator(
        &self,
        sc: &mut Scene,
        line: GeomId,
        x: f32,
        y: f32,
        (lxi, lxj, lyi, lyj): (f32, f32, f32, f32),
        mode: UpdateMode,
    ) {
        let l = &mut sc.geoms[line];
        if self.orientation == Orientation::X {
            l.set_x(x);
            l.set_x1(x);
            l.set_y(lyi);
            l.set_y1(lyj);
        } else {
            l.set_x(lxi);
            l.set_x1(lxj);
            l.set_y(y);
            l.set_y1(y);
        }
        set_update_mode(sc, line, mode);
    }

    fn can_set(&self, prop: &str) -> bool {
        !self.user_set.contains(&prop)
    }

    /// ThemesExtensions.AddDefaultTheme, HasRuleForAxes (light theme), skipping what the spec set.
    pub fn apply_theme(&mut self, sc: &mut Scene) {
        if self.can_set("textSize") {
            self.text_size = 16.0;
        }
        if self.can_set("showSeparatorLines") {
            self.show_separator_lines = true;
        }
        if self.can_set("namePaint") {
            self.name_paint = Some(text_paint(sc, crate::motion::Color::rgb(35, 35, 35)));
        }
        if self.can_set("labelsPaint") {
            self.labels_paint = Some(text_paint(sc, crate::motion::Color::rgb(70, 70, 70)));
        }
        if self.can_set("separatorsPaint") {
            self.separators_paint = if self.orientation == Orientation::X {
                None
            } else {
                Some(stroke_paint(sc, crate::motion::Color::rgb(235, 235, 235), 1.0))
            };
        }
        if self.can_set("padding") {
            self.padding = Padding::all(12.0);
        }
    }

    /// ICartesianAxis.OnMeasureStarted.
    pub fn on_measure_started(&mut self, orientation: Orientation) {
        self.orientation = orientation;
        self.data_bounds = Bounds::new();
        self.visible_data_bounds = Bounds::new();
        self.possible_max_labels_size = None;
    }

    /// GetActualLabeler: names make a slot axis, GetTick steps it by whole slots; MinStep stays what the user set.
    fn actual_labeler(&mut self) -> Labeler {
        if let Some(l) = &self.labels {
            return Labeler::Named(l.clone());
        }
        self.labeler.clone()
    }

    /// IsSlotAxis: the positions of the axis are slots, one item per unit width: it has names, or columns, rows,
    /// boxes, candles or heat cells a whole unit apart use it for their positions.
    pub fn is_slot_axis(&self) -> bool {
        self.labels.is_some() || self.data_bounds.holds_slots
    }

    /// PossibleMaxLabelSize: the series ask for a step while they add their bounds, before the axis knows its whole
    /// range, so the size is measured again whenever the range it was measured over moves.
    pub fn possible_max_label_size(&mut self, sc: &mut Scene) -> (f32, f32) {
        let range = self.labels_range();
        if let Some(s) = self.possible_max_labels_size {
            if range == self.possible_max_labels_range {
                return s;
            }
        }
        let s = self.compute_possible_max_label_size(sc, range.0, range.1);
        self.possible_max_labels_size = Some(s);
        self.possible_max_labels_range = range;
        s
    }

    /// GetLabelsRange: the limits, or the visible data bounds, validated.
    fn labels_range(&self) -> (f64, f64) {
        let mut max = self.max_limit.unwrap_or(self.visible_data_bounds.max);
        let mut min = self.min_limit.unwrap_or(self.visible_data_bounds.min);
        validate_limits(&mut min, &mut max, self.min_step);
        (min, max)
    }

    fn compute_possible_max_label_size(&mut self, sc: &mut Scene, min: f64, max: f64) -> (f32, f32) {
        let Some(paint) = self.labels_paint else { return (0.0, 0.0) };
        let labeler = self.actual_labeler();
        let mut s = (max - min) / 25.0;
        if s == 0.0 {
            s = 1.0;
        }
        // the labels are sampled where a step of 1, 2 or 5 can draw them
        let magnitude = 10f64.powf(s.log10().floor());
        let residual = s / magnitude;
        s = (if residual > 5.0 {
            10.0
        } else if residual > 2.0 {
            5.0
        } else if residual > 1.0 {
            2.0
        } else {
            1.0
        }) * magnitude;
        // a slot axis labels whole slots only: each one while there are a few hundred, so the longest name is not
        // missed, whole slots between samples beyond that
        const MAX_SLOTS: f64 = 250.0;
        let is_slot_axis = self.is_slot_axis();
        let uw = self.unit_width;
        if is_slot_axis {
            s = if (max - min) / uw <= MAX_SLOTS { uw } else { (s / uw).ceil() * uw };
        }
        if s < self.min_step {
            s = self.min_step;
        }
        if self.force_step_to_min {
            s = self.min_step;
        }
        // the samples start one step before start, so start is one step past the first value on the grid inside
        // the range, a labeler is never asked for a value before it
        let grid = if is_slot_axis { uw } else { s };
        let start = (min / grid).ceil() * grid + s;
        let mut size = (0f32, 0f32);
        if max - min == 0.0 {
            return size;
        }
        let r = self.labels_rotation as f32;
        for i in self.enumerate_separators(start, max, s) {
            // labeler(i): unlike the other calls, not guarded (a labeler that throws fails the measure in C#)
            let m = measure_label(
                &mut sc.text,
                &labeler.label(i, sc.time.now_ticks()),
                self.text_size as f32,
                self.padding,
                r,
                &sc.paints[paint],
            );
            size = (if size.0 > m.0 { size.0 } else { m.0 }, if size.1 > m.1 { size.1 } else { m.1 });
        }
        size
    }

    /// Extensions.GetTick(axis, controlSize, bounds).
    pub fn get_tick(&mut self, sc: &mut Scene, control_size: (f32, f32), bounds: Option<&Bounds>) -> (f64, f64) {
        let (bmin, bmax) = match bounds {
            Some(b) => (b.min, b.max),
            None => (self.visible_data_bounds.min, self.visible_data_bounds.max),
        };
        let (mut w, mut h) = self.possible_max_label_size(sc);
        let r = (self.labels_rotation % 90.0).abs();
        // the text of a label along the axis, without the space around it
        let text: f32;
        if (20.0..=70.0).contains(&r) {
            // if the labels are rotated, we assume that they can overlap
            let d = 0.35f32 * ((w * w + h * h) as f64).sqrt() as f32;
            w = d;
            h = d;
            text = d;
        } else {
            // the space a label asks for along the axis includes the axis padding on both sides, that keeps the
            // labels of a value axis comfortably apart; the text alone is what must not touch
            let p = self.padding;
            let swapped = ((self.labels_rotation / 90.0).round_ties_even() as i32) % 2 != 0;
            let (lr, tb) = ((p.l as f64 + p.r as f64) as f32, (p.t as f64 + p.b as f64) as f32);
            let (across_x, across_y) = if swapped { (tb, lr) } else { (lr, tb) };
            text = if self.orientation == Orientation::X { w - across_x } else { h - across_y };
            // LabelsDensity scales that space, below 0 the labels overlap
            let density = 1.0 + self.labels_density;
            if self.orientation == Orientation::X {
                w *= density / 2.0;
            }
            if self.orientation == Orientation::Y {
                h *= density / 2.0;
            }
        }
        const MIN_LABEL_SIZE: f32 = 10.0;
        if w < MIN_LABEL_SIZE {
            w = MIN_LABEL_SIZE;
        }
        if h < MIN_LABEL_SIZE {
            h = MIN_LABEL_SIZE;
        }
        let mut max = self.max_limit.unwrap_or(bmax);
        let mut min = self.min_limit.unwrap_or(bmin);
        validate_limits(&mut min, &mut max, self.min_step);
        let unit = self.unit_width;
        max /= unit;
        min /= unit;
        let mut range = max - min;
        if range == 0.0 {
            range = 0.15 * max / unit;
        }
        if self.labels.is_some() {
            return self.names_tick(control_size, range, unit, text);
        }
        let separations = if self.orientation == Orientation::Y {
            ((control_size.1 / h) as f64).round_ties_even()
        } else {
            ((control_size.0 / w) as f64).round_ties_even()
        };
        let minimum = range / separations;
        let mut magnitude = 10f64.powf((minimum.ln() / 10f64.ln()).floor());
        let residual = minimum / magnitude;
        let mut tick = if residual > 5.0 {
            10.0 * magnitude
        } else if residual > 2.0 {
            5.0 * magnitude
        } else if residual > 1.0 {
            2.0 * magnitude
        } else {
            magnitude
        };
        // rounding the step up to 1, 2 or 5 can leave less than half the labels that fit. While there are fewer than
        // 3 separators, smaller steps are taken as long as the texts keep a small gap, half the text size as between
        // names, when they sit side by side (X); stacked labels (Y) are measured by the height of a line, which
        // already has room above and below the text (MinSeparators is ignored)
        let length = if self.orientation == Orientation::Y { control_size.1 } else { control_size.0 };
        let gap = if self.orientation == Orientation::X { 0.5 * self.text_size } else { 0.0 };
        if !self.force_step_to_min && max > min {
            let (mut t, mut m) = (tick, magnitude);
            let mut safety = 0;
            while range / tick < 3.0 && {
                let ok = safety < 32;
                safety += 1;
                ok
            } {
                step_down(&mut t, &mut m);
                if !(t > 0.0) || t / range * (length as f64) < text as f64 + gap {
                    break;
                }
                tick = t;
                magnitude = m;
            }
        }
        // nothing exists between two bars, a slot axis keeps the spacing of numbers but never labels half a slot
        if tick < 1.0 && self.data_bounds.holds_slots {
            tick = 1.0;
            magnitude = 1.0;
        }
        (tick * unit, magnitude * unit)
    }

    /// GetNamesTick: the names of an axis are one per slot, the step is a whole number of slots: as few as the text
    /// of a name and a small gap need, so every name that fits is drawn.
    fn names_tick(&self, control_size: (f32, f32), range: f64, unit: f64, text: f32) -> (f64, f64) {
        const MIN_LABEL_SIZE: f32 = 10.0;
        let length = if self.orientation == Orientation::Y { control_size.1 } else { control_size.0 };
        let pixels_per_slot = length as f64 / range;
        let text = if text < MIN_LABEL_SIZE { MIN_LABEL_SIZE } else { text };
        let mut size = text as f64 + 0.5 * self.text_size;
        // LabelsDensity scales that space, except for rotated labels, as on other axes
        let r = (self.labels_rotation % 90.0).abs();
        if !(20.0..=70.0).contains(&r) {
            size *= ((1.0 + self.labels_density) / 2.0) as f64;
        }
        let mut slots = (size / pixels_per_slot).ceil();
        if !(slots >= 1.0) {
            slots = 1.0; // also when the size per slot is not a number
        }
        // 1, 2, 3 or 5 x a power of ten, so long axes read every 5 or 10 items
        let magnitude = 10f64.powf(slots.log10().floor());
        let residual = slots / magnitude;
        let tick = (if residual <= 1.0 {
            1.0
        } else if residual <= 2.0 {
            2.0
        } else if residual <= 3.0 {
            3.0
        } else if residual <= 5.0 {
            5.0
        } else {
            10.0
        }) * magnitude;
        (tick * unit, magnitude * unit)
    }

    /// GetNameLabelSize: the name measured with its size, padding and rotation (-90 on a Y axis).
    pub fn get_name_label_size(&self, sc: &mut Scene) -> (f32, f32) {
        let Some(paint) = self.name_paint else { return (0.0, 0.0) };
        let Some(name) = self.name.as_deref().filter(|n| !n.trim().is_empty()) else { return (0.0, 0.0) };
        let r = if self.orientation == Orientation::X { 0.0 } else { -90.0 };
        measure_label(&mut sc.text, name, self.name_text_size as f32, self.name_padding, r, &sc.paints[paint])
    }

    /// GetPossibleSize.
    pub fn get_possible_size(&mut self, sc: &mut Scene, draw_margin_size: (f32, f32)) -> (f32, f32) {
        let Some(paint) = self.labels_paint else { return (0.0, 0.0) };
        let ts = self.text_size as f32;
        let labeler = self.actual_labeler();
        let (mut s, _) = self.get_tick(sc, draw_margin_size, None);
        let mut max = self.max_limit.unwrap_or(self.visible_data_bounds.max);
        let mut min = self.min_limit.unwrap_or(self.visible_data_bounds.min);
        validate_limits(&mut min, &mut max, self.min_step);
        if s < self.min_step {
            s = self.min_step;
        }
        if self.force_step_to_min {
            s = self.min_step;
        }
        let start = (min / s).trunc() * s;
        let mut w = 0f32;
        let mut h = 0f32;
        let r = self.labels_rotation as f32;
        for i in self.enumerate_separators(start, max, s) {
            let m = measure_label(
                &mut sc.text,
                &labeler.try_label(i, sc.time.now_ticks()),
                ts,
                self.padding,
                r,
                &sc.paints[paint],
            );
            if m.0 > w {
                w = m.0;
            }
            if m.1 > h {
                h = m.1;
            }
        }
        (w, h)
    }

    /// GetScaler(chart, location, size, bounds).
    pub fn scaler(&self, loc: (f32, f32), size: (f32, f32), bounds: Option<(f64, f64)>) -> Scaler {
        let (mut max, mut min) = match bounds {
            Some((bmin, bmax)) => (bmax, bmin),
            None => (
                self.max_limit.unwrap_or(self.visible_data_bounds.max),
                self.min_limit.unwrap_or(self.visible_data_bounds.min),
            ),
        };
        let (min_px, max_px) = if self.orientation == Orientation::X {
            (loc.0 as f64, (loc.0 + size.0) as f64)
        } else {
            (loc.1 as f64, (loc.1 + size.1) as f64)
        };
        let delta_px = max_px - min_px;
        if self.orientation == Orientation::Y {
            std::mem::swap(&mut max, &mut min);
        }
        // AxisLimit.ValidateLimits(ref max, ref min, MinStep): the arguments in this order
        validate_limits(&mut max, &mut min, self.min_step);
        if self.is_inverted {
            std::mem::swap(&mut max, &mut min);
        }
        let delta_val = max - min;
        let mut m = delta_px / delta_val;
        let mut m_inv = 1.0 / m;
        if m.is_nan() || m.is_infinite() || m_inv.is_nan() || m_inv.is_infinite() {
            m = 0.0;
            m_inv = 0.0;
        }
        Scaler { orientation: self.orientation, min_px, min_val: min, m, m_inv }
    }

    pub fn next_scaler(&self, st: &ChartState) -> Scaler {
        self.scaler(st.draw_margin_location, st.draw_margin_size, None)
    }

    /// GetActualScaler: the scaler of the animated limits (MotionMinLimit / MotionMaxLimit).
    /// The limits are read from copies: a read only marks the motion completed, which nothing reads for an axis.
    pub fn actual_scaler(&self, st: &ChartState) -> Scaler {
        let mut valid = true; // the empty animatable's flag (nothing reads it)
        let now = st.scene.time.elapsed;
        let tr = &self.limits_transitions;
        let min = self.animatable_min.map(|mut m| m.get(now, tr, &mut valid)).unwrap_or(0.0);
        let max = self.animatable_max.map(|mut m| m.get(now, tr, &mut valid)).unwrap_or(0.0);
        self.scaler(st.draw_margin_location, st.draw_margin_size, Some((min, max)))
    }

    /// CoreAxis.Invalidate (the built-in renderer).
    pub fn invalidate(&mut self, st: &mut ChartState) {
        // ---- BeginMeasure
        // GetAnimation: the chart's, or the axis' own speed with the chart's easing
        let animation = match self.animations_speed {
            None => st.animation,
            Some(ms) => crate::motion::Anim { duration: ms, easing: st.animation.easing },
        };
        let control = st.control_size;
        let loc = st.draw_margin_location;
        let dms = st.draw_margin_size;
        let mut max = self.max_limit.unwrap_or(self.visible_data_bounds.max);
        let mut min = self.min_limit.unwrap_or(self.visible_data_bounds.min);
        validate_limits(&mut min, &mut max, self.min_step);
        if self.animatable_min.is_none() || self.animatable_max.is_none() {
            let i = self.limits_transitions.reset(Some(animation));
            let mut a = Motion::new(min);
            a.set_anim(i);
            let mut b = Motion::new(max);
            b.set_anim(i);
            self.animatable_min = Some(a);
            self.animatable_max = Some(b);
        }
        let mut valid = true; // the empty animatable's flag (nothing reads it)
        let now = st.scene.time.elapsed;
        let tr = &self.limits_transitions;
        self.animatable_min.as_mut().unwrap().set(min, now, tr, &mut valid);
        self.animatable_max.as_mut().unwrap().set(max, now, tr, &mut valid);
        let scale = self.next_scaler(st);
        let actual_scale = self.actual_scaler(st);
        let labeler = self.actual_labeler();
        let lyi = loc.1;
        let lyj = loc.1 + dms.1;
        let lxi = loc.0;
        let lxj = loc.0 + dms.0;
        let (mut xoo, mut yoo) = (0f32, 0f32);
        if self.orientation == Orientation::X {
            yoo = if self.position_start { control.1 - self.yo } else { self.yo };
        } else {
            xoo = if self.position_start { self.xo } else { control.0 - self.xo };
        }
        let label_text_size = self.text_size as f32;
        let r = self.labels_rotation as f32;
        let has_rotation = r.abs() > 0.01;
        let has_active_paint = self.name_paint.is_some()
            || self.separators_paint.is_some()
            || self.labels_paint.is_some()
            || self.ticks_paint.is_some()
            || self.subticks_paint.is_some()
            || self.subseparators_paint.is_some();
        let (mut txco, mut tyco, mut sxco, mut syco) = (0f32, 0f32, 0f32, 0f32);
        let uw = scale.measure_in_pixels(self.unit_width);
        if !self.ticks_at_center && self.orientation == Orientation::X {
            txco = uw * 0.5;
        }
        if !self.ticks_at_center && self.orientation == Orientation::Y {
            tyco = uw * 0.5;
        }
        if !self.separators_at_center && self.orientation == Orientation::X {
            sxco = uw * 0.5;
        }
        if !self.separators_at_center && self.orientation == Orientation::Y {
            syco = uw * 0.5;
        }
        let (mut s, _) = self.get_tick(&mut st.scene, dms, None);
        if s < self.min_step {
            s = self.min_step;
        }
        if self.force_step_to_min {
            s = self.min_step;
        }
        let start = (min / s).trunc() * s;

        // ---- InitializePaints
        let axis_zone = if self.orientation == Orientation::X { ZONE_X_CROSSHAIR } else { ZONE_Y_CROSSHAIR };
        for (paint, zindex, zone) in [
            (self.name_paint, -1.0, ZONE_NO_CLIP),   // PaintConstants.AxisNamePaintZIndex
            (self.labels_paint, -0.9, ZONE_NO_CLIP), // AxisLabelsPaintZIndex
            (self.subseparators_paint, -1.0, ZONE_DRAW_MARGIN), // AxisSubseparatorsPaintZIndex
            (self.separators_paint, -1.0, ZONE_DRAW_MARGIN), // AxisSeparatorsPaintZIndex
            (self.ticks_paint, -0.8, axis_zone),     // AxisTicksPaintZIndex
            (self.subticks_paint, -0.85, axis_zone), // AxisSubticksPaintZIndex
        ] {
            let Some(p) = paint else { continue };
            let pm = &mut st.scene.paints[p];
            if pm.zindex == 0.0 {
                pm.zindex = zindex;
            }
            st.canvas.add_task(p, zone);
        }

        let ctx = MeasureCtx {
            scale,
            actual_scale,
            min,
            max,
            step: s,
            lxi,
            lxj,
            lyi,
            lyj,
            xoo,
            yoo,
            label_text_size,
            labels_rotation: r,
            has_rotation,
            has_active_paint,
            txco,
            tyco,
            sxco,
            syco,
        };

        let sc = &mut st.scene;
        if self.name.is_some() && self.name_paint.is_some() {
            self.draw_name(sc, animation, &ctx);
        }
        if let (Some(p), Some(g)) = (self.name_paint, self.name_geometry) {
            sc.paints[p].add_geometry(g);
        }
        self.ensure_zero_line(st, &ctx, animation);
        let sc = &mut st.scene;
        self.ensure_ticks_path(sc, &ctx, animation);

        let mut measured: Vec<u32> = Vec::new();
        for i in self.enumerate_separators(start, max, s) {
            self.measure_separator_at_value(sc, i, &labeler, &mut measured, &ctx, animation);
        }
        self.collect_orphan_separators(sc, &measured, &ctx, &labeler);
    }

    /// DrawName: the name label, centered on the draw margin (rotated -90 on a Y axis).
    fn draw_name(&mut self, sc: &mut Scene, animation: crate::motion::Anim, ctx: &MeasureCtx) {
        let mut is_new = false;
        if self.name_geometry.is_none() {
            let g = sc.geom(Kind::Label);
            let gm = &mut sc.geoms[g];
            gm.set_text_size(self.name_text_size as f32);
            let l = gm.label_mut();
            l.h_align = Align::Middle;
            l.v_align = Align::Middle;
            sc.animate_all(g, animation);
            self.name_geometry = Some(g);
            is_new = true;
        }
        let g = self.name_geometry.unwrap();
        let gm = &mut sc.geoms[g];
        gm.set_padding(self.name_padding);
        let l = gm.label_mut();
        l.text = self.name.clone().unwrap_or_default();
        l.paint = self.name_paint;
        gm.set_text_size(self.name_text_size as f32);
        let nd = self.name_desired_size;
        if self.orientation == Orientation::X {
            gm.set_x((ctx.lxi + ctx.lxj) * 0.5);
            gm.set_y(nd.y + nd.h * 0.5);
        } else {
            gm.set_rotate(-90.0);
            gm.set_x(nd.x + nd.w * 0.5);
            gm.set_y((ctx.lyi + ctx.lyj) * 0.5);
        }
        if is_new {
            sc.complete_transition_all(g);
        }
    }

    /// EnsureZeroLine: a separator at the value 0.
    fn ensure_zero_line(&mut self, st: &mut ChartState, ctx: &MeasureCtx, animation: crate::motion::Anim) {
        let Some(p) = self.zero_paint else { return };
        let (x, y) = if self.orientation == Orientation::X {
            (ctx.scale.to_pixels(0.0), ctx.yoo)
        } else {
            (ctx.xoo, ctx.scale.to_pixels(0.0))
        };
        let sc = &mut st.scene;
        if sc.paints[p].zindex == 0.0 {
            sc.paints[p].zindex = -0.95; // AxisZeroPaintZIndex
        }
        st.canvas.add_task(p, ZONE_DRAW_MARGIN);
        if self.zero_line.is_none() {
            let g = sc.geom(Kind::Line);
            sc.animate_all(g, animation);
            self.update_separator(sc, g, x, y, ctx, UpdateMode::UpdateAndComplete);
            self.zero_line = Some(g);
        }
        let g = self.zero_line.unwrap();
        sc.paints[p].add_geometry(g);
        self.update_separator(sc, g, x, y, ctx, UpdateMode::Update);
    }

    /// EnsureTicksPath: the axis line the ticks hang from (DrawTicksPath).
    fn ensure_ticks_path(&mut self, sc: &mut Scene, ctx: &MeasureCtx, animation: crate::motion::Anim) {
        let Some(p) = self.ticks_paint else { return };
        if self.draw_ticks_path {
            if self.ticks_path.is_none() {
                let g = sc.geom(Kind::Line);
                sc.animate_all(g, animation);
                self.ticks_path = Some(g);
            }
            let g = self.ticks_path.unwrap();
            sc.paints[p].add_geometry(g);
            let gm = &mut sc.geoms[g];
            if self.orientation == Orientation::X {
                let yp = ctx.yoo + self.size.1 * 0.5 * if self.position_start { -1.0 } else { 1.0 };
                gm.set_x(ctx.lxi);
                gm.set_x1(ctx.lxj);
                gm.set_y(yp);
                gm.set_y1(yp);
            } else {
                let xp = ctx.xoo + self.size.0 * 0.5 * if self.position_start { 1.0 } else { -1.0 };
                gm.set_x(xp);
                gm.set_x1(xp);
                gm.set_y(ctx.lyi);
                gm.set_y1(ctx.lyj);
            }
            sc.complete_transition_all(g);
        } else if let Some(g) = self.ticks_path {
            sc.paints[p].remove_geometry(g);
        }
    }

    fn measure_separator_at_value(
        &mut self,
        sc: &mut Scene,
        i: f64,
        labeler: &Labeler,
        measured: &mut Vec<u32>,
        ctx: &MeasureCtx,
        animation: crate::motion::Anim,
    ) {
        let is_outside = i < ctx.min || i > ctx.max;
        let key = format::default_label(i - 1.0 + 1.0);
        let label_content =
            if is_outside { String::new() } else { labeler.try_label(i - 1.0 + 1.0, sc.time.now_ticks()) };
        let (x, y, xc, yc);
        if self.orientation == Orientation::X {
            x = ctx.scale.to_pixels(i);
            y = ctx.yoo;
            xc = ctx.actual_scale.to_pixels(i);
            yc = ctx.yoo;
        } else {
            x = ctx.xoo;
            y = ctx.scale.to_pixels(i);
            xc = ctx.xoo;
            yc = ctx.actual_scale.to_pixels(i);
        }
        if !self.separators.contains(&key) {
            let id = self.next_separator_id;
            self.next_separator_id += 1;
            self.separators.add(
                key.clone(),
                Separator {
                    id,
                    value: i,
                    separator: None,
                    subseparators: None,
                    tick: None,
                    subticks: None,
                    label: None,
                },
            );
        }
        let (sxco, syco, txco, tyco) = (ctx.sxco, ctx.syco, ctx.txco, ctx.tyco);
        let count = self.subseparators_count;

        // new visuals: created at the actual (animated) scale and completed there, transparent
        let has_sep = self.separators.get(&key).unwrap().separator.is_some();
        if self.separators_paint.is_some() && self.show_separator_lines && !has_sep {
            let g = sc.geom(Kind::Line);
            sc.animate_all(g, animation);
            self.update_separator(sc, g, xc + sxco, yc + syco, ctx, UpdateMode::UpdateAndComplete);
            self.sep_mut(&key).separator = Some(g);
        }
        let subs_len = self.separators.get(&key).unwrap().subseparators.as_ref().map(|v| v.len() as i32);
        if self.subseparators_paint.is_some() && self.show_separator_lines && subs_len != Some(count) {
            // DetachSubseparators, InitializeSubseparators
            if let (Some(old), Some(p)) = (&self.separators.get(&key).unwrap().subseparators, self.subseparators_paint)
            {
                for &g in old {
                    sc.paints[p].remove_geometry(g);
                }
            }
            let subs = new_lines(sc, count, animation);
            self.update_subseparators(
                sc,
                &subs,
                &ctx.actual_scale,
                ctx.step,
                xc + sxco,
                yc + syco,
                ctx,
                UpdateMode::UpdateAndComplete,
            );
            self.sep_mut(&key).subseparators = Some(subs);
        }
        let has_tick = self.separators.get(&key).unwrap().tick.is_some();
        if self.ticks_paint.is_some() && !has_tick {
            let g = sc.geom(Kind::Line);
            sc.animate_all(g, animation);
            self.update_tick(sc, g, TICK_LENGTH, xc + txco, yc + tyco, UpdateMode::UpdateAndComplete);
            self.sep_mut(&key).tick = Some(g);
        }
        let subticks_len = self.separators.get(&key).unwrap().subticks.as_ref().map(|v| v.len() as i32);
        if self.subticks_paint.is_some() && count > 0 && subticks_len != Some(count) {
            if let (Some(old), Some(p)) = (&self.separators.get(&key).unwrap().subticks, self.subticks_paint) {
                for &g in old {
                    sc.paints[p].remove_geometry(g);
                }
            }
            let subs = new_lines(sc, count, animation);
            self.update_subticks(
                sc,
                &subs,
                &ctx.actual_scale,
                ctx.step,
                xc + txco,
                yc + tyco,
                UpdateMode::UpdateAndComplete,
            );
            self.sep_mut(&key).subticks = Some(subs);
        }
        let has_label = self.separators.get(&key).unwrap().label.is_some();
        if self.labels_paint.is_some() && !has_label {
            // IntializeLabel
            let g = sc.geom(Kind::Label);
            let gm = &mut sc.geoms[g];
            gm.set_text_size(ctx.label_text_size);
            if ctx.has_rotation {
                gm.set_rotate(ctx.labels_rotation);
            }
            gm.animate_xy_opacity(animation);
            let text = labeler.try_label(i - 1.0 + 1.0, sc.time.now_ticks());
            self.update_label(sc, g, xc, yc, text, ctx, UpdateMode::UpdateAndComplete);
            self.sep_mut(&key).label = Some(g);
        }

        let sep = self.separators.get(&key).unwrap();
        let (sep_g, subs_g, tick_g, subticks_g, label_g, sep_id) =
            (sep.separator, sep.subseparators.clone(), sep.tick, sep.subticks.clone(), sep.label, sep.id);
        if let (Some(p), Some(g)) = (self.separators_paint, sep_g) {
            if self.show_separator_lines {
                sc.paints[p].add_geometry(g);
            } else {
                sc.paints[p].remove_geometry(g);
            }
        }
        if let (Some(p), Some(subs)) = (self.subseparators_paint, &subs_g) {
            for &g in subs {
                if self.show_separator_lines {
                    sc.paints[p].add_geometry(g);
                } else {
                    sc.paints[p].remove_geometry(g);
                }
            }
        }
        if let (Some(p), Some(g)) = (self.labels_paint, label_g) {
            sc.paints[p].add_geometry(g);
        }
        if let (Some(p), Some(g)) = (self.ticks_paint, tick_g) {
            sc.paints[p].add_geometry(g);
        }
        if let (Some(p), Some(subs)) = (self.subticks_paint, &subticks_g) {
            for &g in subs {
                sc.paints[p].add_geometry(g);
            }
        }
        if let Some(g) = sep_g {
            self.update_separator(sc, g, x + sxco, y + syco, ctx, UpdateMode::Update);
        }
        if let Some(subs) = &subs_g {
            // y + tyco (not syco), as LiveCharts does
            self.update_subseparators(sc, subs, &ctx.scale, ctx.step, x + sxco, y + tyco, ctx, UpdateMode::Update);
        }
        if let Some(g) = tick_g {
            self.update_tick(sc, g, TICK_LENGTH, x + txco, y + tyco, UpdateMode::Update);
        }
        if let Some(subs) = &subticks_g {
            self.update_subticks(sc, subs, &ctx.scale, ctx.step, x + txco, y + tyco, UpdateMode::Update);
        }
        if let Some(g) = label_g {
            self.update_label(sc, g, x, y + tyco, label_content, ctx, UpdateMode::Update);
            sc.geoms[g].set_opacity(if is_outside { 0.0 } else { 1.0 });
        }
        if ctx.has_active_paint && !measured.contains(&sep_id) {
            measured.push(sep_id);
        }
    }

    fn sep_mut(&mut self, key: &String) -> &mut Separator {
        // NetMap has no get_mut: remove + re-add would move the entry, so mutate in place
        self.separators.get_mut(key).unwrap()
    }

    fn collect_orphan_separators(&mut self, sc: &mut Scene, measured: &[u32], ctx: &MeasureCtx, labeler: &Labeler) {
        let keys: Vec<String> = self.separators.iter().map(|(k, _)| k.clone()).collect();
        for k in keys {
            let sep = self.separators.get(&k).unwrap();
            if measured.contains(&sep.id) {
                continue;
            }
            let value = sep.value;
            let (sg, subs, tg, subticks, lg) =
                (sep.separator, sep.subseparators.clone(), sep.tick, sep.subticks.clone(), sep.label);
            let (x, y) = if self.orientation == Orientation::X {
                (ctx.scale.to_pixels(value), ctx.yoo)
            } else {
                (ctx.xoo, ctx.scale.to_pixels(value))
            };
            if let Some(g) = sg {
                self.update_separator(sc, g, x + ctx.sxco, y + ctx.syco, ctx, UpdateMode::UpdateAndRemove);
            }
            if let Some(subs) = &subs {
                self.update_subseparators(
                    sc,
                    subs,
                    &ctx.scale,
                    ctx.step,
                    x + ctx.sxco,
                    y + ctx.syco,
                    ctx,
                    UpdateMode::UpdateAndRemove,
                );
            }
            if let Some(g) = tg {
                self.update_tick(sc, g, TICK_LENGTH, x + ctx.txco, y + ctx.tyco, UpdateMode::UpdateAndRemove);
            }
            if let Some(subs) = &subticks {
                self.update_subticks(
                    sc,
                    subs,
                    &ctx.scale,
                    ctx.step,
                    x + ctx.txco,
                    y + ctx.tyco,
                    UpdateMode::UpdateAndRemove,
                );
            }
            if let Some(g) = lg {
                let text = labeler.try_label(value - 1.0 + 1.0, sc.time.now_ticks());
                self.update_label(sc, g, x, y + ctx.tyco, text, ctx, UpdateMode::UpdateAndRemove);
            }
            self.separators.remove(&k);
        }
    }

    fn update_separator(&self, sc: &mut Scene, line: GeomId, x: f32, y: f32, ctx: &MeasureCtx, mode: UpdateMode) {
        let l = &mut sc.geoms[line];
        if self.orientation == Orientation::X {
            l.set_x(x);
            l.set_x1(x);
            l.set_y(ctx.lyi);
            l.set_y1(ctx.lyj);
        } else {
            l.set_x(ctx.lxi);
            l.set_x1(ctx.lxj);
            l.set_y(y);
            l.set_y1(y);
        }
        set_update_mode(sc, line, mode);
    }

    fn update_tick(&self, sc: &mut Scene, tick: GeomId, length: f32, x: f32, y: f32, mode: UpdateMode) {
        let t = &mut sc.geoms[tick];
        if self.orientation == Orientation::X {
            let lyi = y + self.size.1 * 0.5;
            let lyj = y - self.size.1 * 0.5;
            t.set_x(x);
            t.set_x1(x);
            t.set_y(if self.position_start { lyj } else { lyi - length });
            t.set_y1(if self.position_start { lyj + length } else { lyi });
        } else {
            let lxi = x + self.size.0 * 0.5;
            let lxj = x - self.size.0 * 0.5;
            t.set_x(if self.position_start { lxi } else { lxj + length });
            t.set_x1(if self.position_start { lxi - length } else { lxj });
            t.set_y(y);
            t.set_y1(y);
        }
        set_update_mode(sc, tick, mode);
    }

    /// GetSubdivisionStep: (j + 1) / (count + 1), or on a logarithmic axis max(0, 1 + log_base(that)).
    fn subdivision_step(&self, j: i32) -> f64 {
        let kl = (j + 1) as f64 / (self.subseparators_count + 1) as f64;
        match self.log_base {
            None => kl,
            Some(b) => crate::expr::net_max(0.0, 1.0 + crate::expr::log_base(kl, b)),
        }
    }

    /// GetSubdivisionOffset: a logarithmic subdivision walks down from the upper value when the axis values grow
    /// against the walk (a Y axis unless inverted, an inverted X axis).
    fn subdivision_offset(&self, s: f64, step: f64) -> f64 {
        let walks_down = (self.orientation == Orientation::Y) != self.is_inverted;
        if self.log_base.is_some() && walks_down {
            s - s * step
        } else {
            s * step
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn update_subseparators(
        &self,
        sc: &mut Scene,
        subs: &[GeomId],
        scale: &Scaler,
        s: f64,
        x: f32,
        y: f32,
        ctx: &MeasureCtx,
        mode: UpdateMode,
    ) {
        for (j, &g) in subs.iter().enumerate() {
            let step = self.subdivision_step(j as i32);
            let offset = scale.measure_in_pixels(self.subdivision_offset(s, step));
            let (xs, ys) = if self.orientation == Orientation::X { (offset, 0.0) } else { (0.0, offset) };
            self.update_separator(sc, g, x + xs, y + ys, ctx, mode);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn update_subticks(
        &self,
        sc: &mut Scene,
        subs: &[GeomId],
        scale: &Scaler,
        s: f64,
        x: f32,
        y: f32,
        mode: UpdateMode,
    ) {
        for (j, &g) in subs.iter().enumerate() {
            let mut k = 0.5f32;
            let kl = (j as i32 + 1) as f64 / (self.subseparators_count + 1) as f64;
            if (kl - 0.5f32 as f64).abs() < 0.01 {
                k += 0.25;
            }
            let step = self.subdivision_step(j as i32);
            let offset = scale.measure_in_pixels(self.subdivision_offset(s, step));
            let (xs, ys) = if self.orientation == Orientation::X { (offset, 0.0) } else { (0.0, offset) };
            self.update_tick(sc, g, TICK_LENGTH * k, x + xs, y + ys, mode);
        }
    }

    /// UpdateLabel: the alignment by position (LabelsAlignment is not ported: always the default), and the
    /// offsets of a rotated label.
    #[allow(clippy::too_many_arguments)]
    fn update_label(
        &self,
        sc: &mut Scene,
        id: GeomId,
        mut x: f32,
        mut y: f32,
        text: String,
        ctx: &MeasureCtx,
        mode: UpdateMode,
    ) {
        const TO_RADIANS: f64 = std::f64::consts::PI / 180.0;
        let has_rotation = ctx.has_rotation;
        let mut actual = ctx.labels_rotation;
        // the label's size before the rotation (new TTextGeometry { TextSize, Padding, Text, Paint }.Measure())
        let (paints, backend) = (&sc.paints, &mut sc.text);
        let mut not_rotated_height = |text: &str| -> f64 {
            let paint = &paints[self.labels_paint.unwrap()];
            measure_label(backend, text, self.text_size as f32, self.padding, 0.0, paint).1 as f64
        };
        let label = &mut sc.geoms[id];
        label.label_mut().lines_alignment = Align::Start;
        if self.orientation == Orientation::Y {
            actual %= 180.0;
            if actual < 0.0 {
                actual += 360.0;
            }
            if actual > 90.0 && actual < 180.0 {
                actual += 180.0;
            }
            if actual > 180.0 && actual < 270.0 {
                actual += 180.0;
            }
            // LabelsAlignment null: a Start axis aligns its labels at the End
            let align_start = !self.position_start;
            if align_start {
                if has_rotation && self.labels_paint.is_some() {
                    let rhx = ((90.0 - actual) as f64 * TO_RADIANS).cos() * not_rotated_height(&text);
                    x += (rhx * 0.5f32 as f64).abs() as f32;
                }
                x -= self.labels_desired_size.w * 0.5;
                label.label_mut().h_align = Align::Start;
            } else {
                if has_rotation && self.labels_paint.is_some() {
                    let rhx = ((90.0 - actual) as f64 * TO_RADIANS).cos() * not_rotated_height(&text);
                    x -= (rhx * 0.5f32 as f64).abs() as f32;
                }
                x += self.labels_desired_size.w * 0.5;
                label.label_mut().h_align = Align::End;
            }
        }
        if self.orientation == Orientation::X {
            actual %= 180.0;
            if actual < 0.0 {
                actual += 180.0;
            }
            if actual >= 90.0 {
                actual -= 180.0;
            }
            let align_start = self.position_start;
            if align_start {
                if has_rotation && self.labels_paint.is_some() {
                    let rhx = ((90.0 - actual) as f64 * TO_RADIANS).sin() * not_rotated_height(&text);
                    y += (rhx * 0.5f32 as f64).abs() as f32;
                }
                if has_rotation {
                    y -= self.labels_desired_size.h * 0.5;
                    label.label_mut().h_align = if actual < 0.0 { Align::End } else { Align::Start };
                } else {
                    label.label_mut().h_align = Align::Middle;
                }
            } else {
                if has_rotation && self.labels_paint.is_some() {
                    let rhx = ((90.0 - actual) as f64 * TO_RADIANS).sin() * not_rotated_height(&text);
                    y -= (rhx * 0.5f32 as f64).abs() as f32;
                }
                if has_rotation {
                    y += self.labels_desired_size.h * 0.5;
                    label.label_mut().h_align = if actual < 0.0 { Align::Start } else { Align::End };
                } else {
                    label.label_mut().h_align = Align::Middle;
                }
            }
        }
        let l = label.label_mut();
        l.text = text;
        l.paint = self.labels_paint;
        label.set_text_size(self.text_size as f32);
        label.set_padding(self.padding);
        label.set_x(x);
        label.set_y(y);
        if has_rotation {
            label.set_rotate(actual);
        }
        set_update_mode(sc, id, mode);
    }

    /// CoreAxis.EnumerateSeparators: the custom separators, or from start - step to end + step.
    pub fn enumerate_separators(&self, start: f64, end: f64, step: f64) -> Vec<f64> {
        if let Some(c) = &self.custom_separators {
            return c.clone();
        }
        enumerate_separators(start, end, step)
    }
}

const TICK_LENGTH: f32 = 6.0;

/// SubseparatorsCount new line geometries (InitializeSubseparators / InitializeSubticks: Animate each).
fn new_lines(sc: &mut Scene, count: i32, animation: crate::motion::Anim) -> Vec<GeomId> {
    (0..count.max(0))
        .map(|_| {
            let g = sc.geom(Kind::Line);
            sc.animate_all(g, animation);
            g
        })
        .collect()
}

fn set_update_mode(sc: &mut Scene, g: GeomId, mode: UpdateMode) {
    match mode {
        UpdateMode::UpdateAndComplete => {
            sc.geoms[g].set_opacity(0.0);
            sc.complete_transition_all(g);
        }
        UpdateMode::UpdateAndRemove => {
            let gm = &mut sc.geoms[g];
            gm.set_opacity(0.0);
            gm.remove_on_completed = true;
        }
        UpdateMode::Update => sc.geoms[g].set_opacity(1.0),
    }
}

struct MeasureCtx {
    scale: Scaler,
    actual_scale: Scaler,
    min: f64,
    max: f64,
    step: f64,
    lxi: f32,
    lxj: f32,
    lyi: f32,
    lyj: f32,
    xoo: f32,
    yoo: f32,
    label_text_size: f32,
    labels_rotation: f32,
    has_rotation: bool,
    has_active_paint: bool,
    txco: f32,
    tyco: f32,
    sxco: f32,
    syco: f32,
}

/// CoreAxis.EnumerateSeparators without custom separators.
pub fn enumerate_separators(start: f64, end: f64, step: f64) -> Vec<f64> {
    let relative_end = end - start;
    let mut out = Vec::new();
    if relative_end / step > 10000.0 {
        return out; // the C# throws ("excessive number of separators")
    }
    let mut i = -step;
    while i <= relative_end + step {
        out.push(start + i);
        i += step;
    }
    out
}

/// An axis' Labeler (Func<double, string>). The labels and the parsed templates are `Rc`: immutable once parsed,
/// shared by the axis and every copy of its labeler (no cycle, nothing drawn).
#[derive(Clone)]
pub enum Labeler {
    /// Labelers.Default.
    Default,
    /// Labelers.BuildNamedLabeler(Labels).
    Named(Rc<Vec<String>>),
    /// A template labeler (the spec's "labeler").
    Template(Rc<Template>),
    /// SetLogBase: Math.Pow(base, value).ToString("N2").
    Log(f64),
    /// DateTimeAxis: formatter(value.AsDate()).
    DateTime(Rc<Template>),
    /// TimeSpanAxis: formatter(value.AsTimeSpan()).
    TimeSpan(Rc<Template>),
}

/// DateTime.MaxValue.Ticks.
const MAX_DATE_TICKS: i64 = 3_155_378_975_999_999_999;

impl Labeler {
    /// The labeler's text, or the error the C# delegate would throw (`now`: `now()`'s DateTime ticks).
    pub fn label_or_error(&self, v: f64, now: i64) -> Result<String, String> {
        match self {
            Labeler::Default => Ok(format::default_label(v)),
            Labeler::Named(labels) => {
                let index = v as i32; // (int)value truncates toward zero
                Ok(if index < 0 || index > labels.len() as i32 - 1 {
                    String::new()
                } else {
                    labels[index as usize].clone()
                })
            }
            Labeler::Template(t) => t.eval_value(Val::Num(v), now),
            Labeler::Log(base) => Ok(format::number(base.powf(v), 2)),
            Labeler::DateTime(t) => {
                // LiveCharts.AsDate: new DateTime((long)ticks), 0 when negative
                let ticks = if v < 0.0 { 0 } else { v as i64 };
                if ticks > MAX_DATE_TICKS {
                    return Err("ticks out of the DateTime range".into());
                }
                t.eval_value(Val::Date(ticks), now)
            }
            Labeler::TimeSpan(t) => {
                let ticks = if v < 0.0 { 0 } else { v as i64 };
                t.eval_value(Val::Span(ticks), now)
            }
        }
    }

    /// labeler(value), unguarded (GetPossibleMaxLabelSize): an error is taken as an empty text here.
    pub fn label(&self, v: f64, now: i64) -> String {
        self.label_or_error(v, now).unwrap_or_default()
    }

    /// TryGetLabelOrLogError: an empty text when the labeler throws.
    pub fn try_label(&self, v: f64, now: i64) -> String {
        self.label_or_error(v, now).unwrap_or_default()
    }
}

/// new TTextGeometry { Text, TextSize, RotateTransform, Padding, Paint }.Measure(): the blob size, rotated; an
/// empty text measures (0, 0).
pub fn measure_label(
    backend: &mut text::Text,
    text_: &str,
    size: f32,
    padding: Padding,
    rotation: f32,
    paint: &Paint,
) -> (f32, f32) {
    if text_.is_empty() {
        return (0.0, 0.0);
    }
    let tf = paint.typeface(backend);
    let (w, h) = text::blob_size(backend, text_, &tf, size, padding, f32::MAX);
    crate::drawing::rotated_size(w, h, rotation)
}

pub fn text_paint(sc: &mut Scene, c: crate::motion::Color) -> PaintId {
    let mut p = Paint::solid(c, 1.0);
    p.style = crate::drawing::STYLE_TEXT;
    sc.add_paint(p)
}

pub fn stroke_paint(sc: &mut Scene, c: crate::motion::Color, w: f32) -> PaintId {
    let mut p = Paint::solid(c, w);
    p.style = crate::drawing::STYLE_STROKE;
    sc.add_paint(p)
}

pub fn fill_paint(sc: &mut Scene, c: crate::motion::Color) -> PaintId {
    let mut p = Paint::solid(c, 1.0);
    p.style = crate::drawing::STYLE_FILL;
    sc.add_paint(p)
}
