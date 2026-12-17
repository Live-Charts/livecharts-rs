//! The polar chart: PolarChartEngine's own state, PolarScaler, CorePolarAxis (angle and radius axes) and
//! CorePolarLineSeries.

use crate::axis::{measure_label, stroke_paint, text_paint, Labeler};
use crate::chart::{Bounds, ChartState};
use crate::drawing::{Align, Kind, Segment, VectorManager, ZONE_DRAW_MARGIN};
use crate::motion::{Anim, Color, Padding};
use crate::netset::NetMap;
use crate::pie::PolarPosition;
use crate::scene::{GeomId, Marker, PaintId, Scene};
use crate::series::{Cleanup, PointId, Series, SeriesBounds};
use crate::template::Template;

/// LiveCharts.TangentAngle and CotangentAngle: flags packed into a rotation.
pub const TANGENT_ANGLE: i32 = 1 << 25;
pub const COTANGENT_ANGLE: i32 = 1 << 26;

/// The tangent / cotangent flags of a rotation: (the rotation without them, tangent, cotangent).
pub fn decode_rotation(rotation: f64) -> (f32, bool, bool) {
    let mut r = rotation as f32;
    let (mut tangent, mut cotangent) = (false, false);
    if (r as i32) & TANGENT_ANGLE != 0 {
        r -= TANGENT_ANGLE as f32;
        tangent = true;
    }
    if (r as i32) & COTANGENT_ANGLE != 0 {
        r -= COTANGENT_ANGLE as f32;
        cotangent = true;
    }
    (r, tangent, cotangent)
}

/// PolarAxisOrientation.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum PolarOrientation {
    Angle,
    Radius,
}

/// An element of the chart's visuals collector (Chart._everMeasuredElements): a polar axis by its uid, a series
/// by its uid (not its id: a new series collection restarts the ids).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Element {
    Axis(u32),
    Series(u32),
}

/// PolarChartEngine's own state: its axes, the view's polar properties and the visuals collector.
pub struct PolarView {
    pub angle_axes: Vec<PolarAxis>,
    pub radius_axes: Vec<PolarAxis>,
    /// The view had no angle (radius) axes: PolarChartEngine.Measure creates a default axis on every measure
    /// (LiveCharts' provider GetDefaultPolarAxis), the previous one leaves the UI when the visuals are collected.
    pub default_angle: bool,
    pub default_radius: bool,
    pub fit_to_bounds: bool,
    pub total_angle: f64,
    pub inner_radius: f64,
    pub initial_rotation: f64,
    /// Chart._everMeasuredElements (the polar engine collects its axes too).
    pub ever_measured: NetMap<Element, ()>,
    /// The next axis' uid.
    pub next_axis_uid: u32,
    /// The next series' uid (from 1; a series' 0 is unassigned).
    pub next_series_uid: u32,
}

impl Default for PolarView {
    fn default() -> Self {
        // LiveChartsSettings: PolarInitialRotation -90, PolarTotalAngle 360, PolarInnerRadius 0
        PolarView {
            angle_axes: Vec::new(),
            radius_axes: Vec::new(),
            default_angle: false,
            default_radius: false,
            fit_to_bounds: false,
            total_angle: 360.0,
            inner_radius: 0.0,
            initial_rotation: -90.0,
            ever_measured: NetMap::new(),
            next_axis_uid: 0,
            next_series_uid: 1,
        }
    }
}

impl PolarView {
    /// A new axis of the view (its uid assigned).
    pub fn new_axis(&mut self) -> PolarAxis {
        let mut a = PolarAxis::new();
        a.uid = self.next_axis_uid;
        self.next_axis_uid += 1;
        a
    }

    pub fn trace(&self, m: &mut Marker) {
        for a in self.angle_axes.iter().chain(self.radius_axes.iter()) {
            a.trace(m);
        }
    }

    /// The angle axis of a series (GetAngleAxis: an index out of range is the first axis).
    pub fn angle_axis_index(&self, i: usize) -> usize {
        if i > self.angle_axes.len() - 1 {
            0
        } else {
            i
        }
    }

    pub fn radius_axis_index(&self, i: usize) -> usize {
        if i > self.radius_axes.len() - 1 {
            0
        } else {
            i
        }
    }
}

/// What the measure of a polar element reads from the chart: TotalAnge, InnerRadius, InitialRotation (floats).
#[derive(Clone, Copy)]
pub struct PolarCtx {
    pub total_angle: f32,
    pub inner_radius: f32,
    pub initial_rotation: f32,
}

/// What the step of a radius axis reads besides the control size (Extensions.GetTick): the chart's draw margin,
/// the size of the axis' largest label (PossibleMaxLabelSize) and the angle its labels are drawn along, in degrees.
#[derive(Clone, Copy)]
pub struct RadiusTick {
    pub draw_margin_size: (f32, f32),
    pub label_size: (f32, f32),
    pub labels_angle: f64,
}

/// Measure/PolarScaler.
#[derive(Clone, Copy, Debug)]
pub struct PolarScaler {
    pub center_x: f32,
    pub center_y: f32,
    pub min_radius: f64,
    pub max_radius: f64,
    pub min_angle: f64,
    pub max_angle: f64,
    delta_radius: f64,
    inner_radius_offset: f64,
    scalable_radius: f64,
    initial_rotation: f64,
    delta_angle: f64,
    circumference: f64,
}

const TO_RADIANS: f64 = std::f64::consts::PI / 180.0;

impl PolarScaler {
    pub fn new(
        location: (f32, f32),
        size: (f32, f32),
        angle_axis: &PolarAxis,
        radius_axis: &PolarAxis,
        ctx: PolarCtx,
    ) -> PolarScaler {
        let rb = &radius_axis.visible_data_bounds;
        let (min_radius, max_radius) = if radius_axis.is_inverted {
            (radius_axis.max_limit.unwrap_or(rb.max), radius_axis.min_limit.unwrap_or(rb.min))
        } else {
            (radius_axis.min_limit.unwrap_or(rb.min), radius_axis.max_limit.unwrap_or(rb.max))
        };
        // the angle reads the data bounds, not the visible ones
        let ab = &angle_axis.data_bounds;
        let (min_angle, max_angle) = if angle_axis.is_inverted {
            (angle_axis.max_limit.unwrap_or(ab.max), angle_axis.min_limit.unwrap_or(ab.min))
        } else {
            (angle_axis.min_limit.unwrap_or(ab.min), angle_axis.max_limit.unwrap_or(ab.max))
        };
        let min_dimension = if size.0 < size.1 { size.0 } else { size.1 };
        let inner = ctx.inner_radius as f64;
        PolarScaler {
            center_x: location.0 + size.0 * 0.5,
            center_y: location.1 + size.1 * 0.5,
            min_radius,
            max_radius,
            min_angle,
            max_angle,
            delta_radius: max_radius - min_radius,
            inner_radius_offset: inner,
            scalable_radius: min_dimension as f64 * 0.5 - inner - 0.0,
            initial_rotation: ctx.initial_rotation as f64,
            delta_angle: max_angle - min_angle,
            circumference: ctx.total_angle as f64,
        }
    }

    /// ToPixels(angle, radius) (the angle is not offset by MinAngle: LiveCharts' own formula, kept).
    pub fn to_pixels(&self, angle: f64, radius: f64) -> (f32, f32) {
        let p = (radius - self.min_radius) / self.delta_radius;
        let r = self.inner_radius_offset + self.scalable_radius * p;
        let mut a = self.circumference * angle / self.delta_angle;
        a += self.initial_rotation;
        a *= TO_RADIANS;
        (self.center_x + (a.cos() * r) as f32, self.center_y + (a.sin() * r) as f32)
    }

    /// ToPixelsWithAngleInDegrees.
    pub fn to_pixels_in_degrees(&self, angle: f64, radius: f64) -> (f32, f32) {
        let p = (radius - self.min_radius) / self.delta_radius;
        let r = self.inner_radius_offset + self.scalable_radius * p;
        let a = angle * TO_RADIANS;
        (self.center_x + (a.cos() * r) as f32, self.center_y + (a.sin() * r) as f32)
    }

    pub fn get_angle(&self, angle: f64) -> f32 {
        (self.initial_rotation + self.circumference * angle / self.delta_angle) as f32
    }
}

/// A polar axis separator (AxisVisualSeprator for an angle, RadialAxisVisualSeparator for a radius): its label and
/// its line (angle) or circle (radius).
struct PolarSeparator {
    value: f64,
    label: Option<GeomId>,
    geometry: Option<GeomId>,
}

/// CorePolarAxis (PolarAxis): an angle or a radius axis.
pub struct PolarAxis {
    /// The axis' identity in the chart's visuals collector.
    pub uid: u32,
    pub spec_id: Option<String>,
    pub name: Option<String>,
    pub name_text_size: f64,
    pub labels_angle: f64,
    pub labeler: Labeler,
    /// Labels, as the named labeler built from them (Labelers.BuildNamedLabeler).
    pub labels: Option<Labeler>,
    pub min_step: f64,
    pub force_step_to_min: bool,
    pub min_separators: i32,
    pub min_limit: Option<f64>,
    pub max_limit: Option<f64>,
    pub unit_width: f64,
    pub labels_rotation: f64,
    pub text_size: f64,
    pub labels_padding: Padding,
    pub labels_v_align: Align,
    pub labels_h_align: Align,
    pub labels_background: Color,
    pub show_separator_lines: bool,
    pub is_inverted: bool,
    /// AnimationsSpeed (ms; None = the chart's).
    pub animations_speed: Option<i64>,
    pub is_visible: bool,
    pub name_paint: Option<PaintId>,
    pub labels_paint: Option<PaintId>,
    /// PossibleMaxLabelSize, measured once per measure (Initialize clears it).
    possible_max_label_size: Option<(f32, f32)>,
    pub separators_paint: Option<PaintId>,
    pub user_set: Vec<&'static str>,
    pub themed: bool,
    /// The paints replaced since the last measure (ChartElement._deletingTasks, RemoveOldPaints).
    pub deleting: Vec<PaintId>,
    // engine state
    pub orientation: PolarOrientation,
    pub data_bounds: Bounds,
    pub visible_data_bounds: Bounds,
    /// IPolarAxis.Ro.
    pub ro: f32,
    /// activeSeparators[chart], by value (a Dictionary<double, IVisualSeparator>: its order).
    separators: NetMap<u64, PolarSeparator>,
}

/// A separator's dictionary key: the value's bits (0 and -0 are the same key, as double equality says).
/// GetDrawnSeparators: the separators the axis draws, from min to max. On a full circle a value one whole range
/// after the first separator lands on the same angle as the first one (a closed polar line ends its angle axis
/// there), so it is skipped: its label would cover the first label.
struct DrawnSeparators {
    is_full_circle: bool,
    min: f64,
    range: f64,
    first: Option<f64>,
}

impl DrawnSeparators {
    fn new(orientation: PolarOrientation, ctx: PolarCtx, min: f64, max: f64) -> DrawnSeparators {
        DrawnSeparators {
            is_full_circle: orientation == PolarOrientation::Angle && ctx.total_angle as f64 >= 360.0,
            min,
            range: max - min,
            first: None,
        }
    }

    fn keep(&mut self, i: f64) -> bool {
        if i < self.min {
            return false;
        }
        if self.is_full_circle {
            if let Some(first) = self.first {
                if (i - first - self.range).abs() <= self.range * 1e-9 {
                    return false;
                }
            }
        }
        if self.first.is_none() {
            self.first = Some(i);
        }
        true
    }
}

fn value_key(v: f64) -> u64 {
    if v == 0.0 {
        0
    } else {
        v.to_bits()
    }
}

impl Default for PolarAxis {
    fn default() -> Self {
        PolarAxis::new()
    }
}

impl PolarAxis {
    pub fn new() -> PolarAxis {
        PolarAxis {
            uid: 0,
            spec_id: None,
            name: None,
            name_text_size: 20.0,
            // NaN: halfway between the first two spokes of the angle axis (radius_labels_angle)
            labels_angle: f64::NAN,
            labeler: Labeler::Default,
            labels: None,
            min_step: 0.0,
            force_step_to_min: false,
            min_separators: 3,
            min_limit: None,
            max_limit: None,
            unit_width: 1.0,
            labels_rotation: 0.0,
            text_size: 16.0,
            labels_padding: Padding::all(3.0),
            labels_v_align: Align::Middle,
            labels_h_align: Align::Middle,
            labels_background: Color::rgb(255, 255, 255),
            show_separator_lines: true,
            is_inverted: false,
            animations_speed: None,
            is_visible: true,
            name_paint: None,
            labels_paint: None,
            possible_max_label_size: None,
            separators_paint: None,
            user_set: Vec::new(),
            themed: false,
            deleting: Vec::new(),
            orientation: PolarOrientation::Angle,
            data_bounds: Bounds::new(),
            visible_data_bounds: Bounds::new(),
            ro: 0.0,
            separators: NetMap::new(),
        }
    }

    fn can_set(&self, prop: &str) -> bool {
        !self.user_set.contains(&prop)
    }

    /// ThemesExtensions.AddDefaultTheme, HasRuleForAxes (light theme) for a polar axis, skipping what the spec set.
    pub fn apply_theme(&mut self, sc: &mut Scene) {
        if self.can_set("textSize") {
            self.text_size = 16.0;
        }
        if self.can_set("showSeparatorLines") {
            self.show_separator_lines = true;
        }
        if self.can_set("namePaint") {
            self.name_paint = Some(text_paint(sc, Color::rgb(35, 35, 35)));
        }
        if self.can_set("labelsPaint") {
            self.labels_paint = Some(text_paint(sc, Color::rgb(70, 70, 70)));
        }
        if self.can_set("labelsBackground") {
            self.labels_background = Color::rgb(255, 255, 255);
        }
        if self.can_set("separatorsPaint") {
            self.separators_paint = Some(stroke_paint(sc, Color::rgb(235, 235, 235), 1.0));
        }
    }

    /// IPolarAxis.Initialize: the orientation, and new bounds.
    pub fn initialize(&mut self, orientation: PolarOrientation) {
        self.orientation = orientation;
        self.data_bounds = Bounds::new();
        self.visible_data_bounds = Bounds::new();
        self.possible_max_label_size = None;
    }

    /// GetActualLabeler: the named labeler of the labels (the step is at least 1 then).
    fn actual_labeler(&mut self) -> Labeler {
        match &self.labels {
            Some(l) => {
                self.min_step = 1.0;
                l.clone()
            }
            None => self.labeler.clone(),
        }
    }

    /// Extensions.GetTick(IPolarAxis). An angle axis: a 30 px arc per step. A radius axis: as many steps as its
    /// largest label fits along the radius (`radius`, what the radius step reads besides the control size).
    pub fn get_tick(
        &self,
        control_size: (f32, f32),
        ctx: PolarCtx,
        bounds: Option<&Bounds>,
        radius: Option<RadiusTick>,
    ) -> f64 {
        let b = bounds.unwrap_or(&self.visible_data_bounds);
        let max = self.max_limit.unwrap_or(b.max);
        let min = self.min_limit.unwrap_or(b.min);
        let min_d = if control_size.0 < control_size.1 { control_size.0 } else { control_size.1 };
        let c = min_d * ctx.total_angle / 360.0;
        let range = max - min;
        let (separations, max_separations) = if self.orientation == PolarOrientation::Angle {
            (((c / 30.0) as f64).round_ties_even(), f64::INFINITY)
        } else {
            // the labels of a radius axis are drawn along one line from the center, the step leaves room for the
            // largest one: what it takes along that line, its width when the line is horizontal, its height when
            // it is vertical
            const MIN_LABEL_SIZE: f32 = 10.0;
            let rt = radius.unwrap_or(RadiusTick {
                draw_margin_size: (0.0, 0.0),
                label_size: (0.0, 0.0),
                labels_angle: f64::NAN,
            });
            // the draw margin once the chart measured it, the angle labels are outside of it
            let dm = rt.draw_margin_size;
            let area = if dm.0 > 0.0 && dm.1 > 0.0 { dm } else { control_size };
            let d = if area.0 < area.1 { area.0 } else { area.1 };
            let (lw, lh) = rt.label_size;
            let mut label = MIN_LABEL_SIZE as f64;
            // nothing to measure while the series are still adding their bounds
            if lw > 0.0 && lh > 0.0 {
                let angle = rt.labels_angle * std::f64::consts::PI / 180.0;
                // the angle axis has no limits yet either, the label could point anywhere: the larger side
                let along = if angle.is_nan() || angle.is_infinite() {
                    (if lw > lh { lw } else { lh }) as f64
                } else {
                    (lw as f64 * angle.cos()).abs() + (lh as f64 * angle.sin()).abs()
                };
                if along > label {
                    label = along;
                }
            }
            let r = d as f64 * 0.5 - ctx.inner_radius as f64;
            let radius = if label > r { label } else { r };
            let separations = (radius / label).round_ties_even();
            let separations = if separations > 1.0 { separations } else { 1.0 };
            (separations, separations)
        };
        let (mut tick, mut magnitude) = self.nice_tick(range, separations);
        // MinSeparators asks for more labels, but never more than fit along the radius
        if !self.force_step_to_min {
            while range / tick > max_separations && tick > 0.0 {
                let mul = tick / magnitude;
                if mul < 1.5 {
                    tick = 2.0 * magnitude;
                } else if mul < 3.5 {
                    tick = 5.0 * magnitude;
                } else {
                    magnitude *= 10.0;
                    tick = magnitude;
                }
            }
        }
        tick
    }

    /// Extensions.GetPaddingTick: the step a polar line pads its radius bounds with, 90 px per step on the
    /// shorter side of the control. The padding sets the scale of the chart, it does not follow the labels.
    pub fn get_padding_tick(&self, control_size: (f32, f32), ctx: PolarCtx, bounds: &Bounds) -> f64 {
        let max = self.max_limit.unwrap_or(bounds.max);
        let min = self.min_limit.unwrap_or(bounds.min);
        let min_d = if control_size.0 < control_size.1 { control_size.0 } else { control_size.1 };
        let radius = min_d - ctx.inner_radius;
        let separations = ((radius / 90.0) as f64).round_ties_even();
        self.nice_tick(max - min, separations).0
    }

    /// The round tick for `separations` over `range`, then EnsureMinSeparators: (tick, magnitude).
    fn nice_tick(&self, range: f64, separations: f64) -> (f64, f64) {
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
        crate::axis::ensure_min_separators(
            self.min_separators,
            self.force_step_to_min,
            range,
            &mut tick,
            &mut magnitude,
        );
        (tick, magnitude)
    }

    /// PossibleMaxLabelSize: the size of the largest label the axis could draw with its current limits, kept for
    /// the rest of the measure once there is something to measure.
    pub fn possible_max_label_size(&mut self, sc: &mut Scene) -> (f32, f32) {
        if let Some(size) = self.possible_max_label_size {
            return size;
        }
        let size = self.measure_possible_max_label_size(sc);
        // while the series are still adding their bounds there is nothing to measure yet, it is not kept
        if size.0 > 0.0 || size.1 > 0.0 {
            self.possible_max_label_size = Some(size);
        }
        size
    }

    /// GetPossibleMaxLabelSize: measures the labels of about 25 values between the limits and keeps the largest
    /// size; the values are multiples of a round step, like the ones the axis draws.
    fn measure_possible_max_label_size(&mut self, sc: &mut Scene) -> (f32, f32) {
        let Some(paint) = self.labels_paint else { return (0.0, 0.0) };
        if self.visible_data_bounds.is_empty {
            return (0.0, 0.0);
        }
        let labeler = self.actual_labeler();
        let max = self.max_limit.unwrap_or(self.visible_data_bounds.max);
        let min = self.min_limit.unwrap_or(self.visible_data_bounds.min);
        if max - min <= 0.0 {
            return (0.0, 0.0);
        }
        const TEST_SEPARATORS: f64 = 25.0;
        let raw = (max - min) / TEST_SEPARATORS;
        let magnitude = 10f64.powf(raw.log10().floor());
        let residual = raw / magnitude;
        let mut s = if residual > 5.0 {
            10.0 * magnitude
        } else if residual > 2.0 {
            5.0 * magnitude
        } else if residual > 1.0 {
            2.0 * magnitude
        } else {
            magnitude
        };
        if s < self.min_step {
            s = self.min_step;
        }
        if self.force_step_to_min {
            s = self.min_step;
        }
        let ts = self.text_size as f32;
        let r = self.labels_rotation as f32;
        let now = sc.time.now_ticks();
        let (mut width, mut height) = (0f32, 0f32);
        let mut i = (min / s).ceil() * s;
        while i <= max {
            let text = labeler.label(i, now);
            let (paints, backend) = (&sc.paints, &mut sc.text);
            let m = measure_label(backend, &text, ts, self.labels_padding, r, &paints[paint]);
            if m.0 > width {
                width = m.0;
            }
            if m.1 > height {
                height = m.1;
            }
            i += s;
        }
        (width, height)
    }

    /// The axis' step: the tick, at least MinStep (MinStep when ForceStepToMin).
    fn step(&self, control_size: (f32, f32), ctx: PolarCtx, radius: Option<RadiusTick>) -> f64 {
        let mut s = self.get_tick(control_size, ctx, None, radius);
        if s < self.min_step {
            s = self.min_step;
        }
        if self.force_step_to_min {
            s = self.min_step;
        }
        s
    }

    /// GetPossibleSize: the radius of the largest label (as its height).
    pub fn get_possible_size(
        &mut self,
        sc: &mut Scene,
        control_size: (f32, f32),
        ctx: PolarCtx,
        scaler: &PolarScaler,
    ) -> f32 {
        let Some(paint) = self.labels_paint else { return 0.0 };
        let ts = self.text_size as f32;
        let labeler = self.actual_labeler();
        let s = self.step(control_size, ctx, None);
        let max = self.max_limit.unwrap_or(self.visible_data_bounds.max);
        let min = self.min_limit.unwrap_or(self.visible_data_bounds.min);
        let start = (min / s).trunc() * s;
        let mut total_h = 0f32;
        // the raw rotation: the tangent flags are not taken out here
        let r = self.labels_rotation as f32;
        let now = sc.time.now_ticks();
        let mut drawn = DrawnSeparators::new(self.orientation, ctx, min, max);
        let mut i = start;
        while i <= max {
            if !drawn.keep(i) {
                i += s;
                continue;
            }
            let text = labeler.label(i, now);
            let rotation =
                r + if self.orientation == PolarOrientation::Angle { scaler.get_angle(i) - 90.0 } else { 0.0 };
            let (paints, backend) = (&sc.paints, &mut sc.text);
            let m = measure_label(backend, &text, ts, self.labels_padding, rotation, &paints[paint]);
            let h = ((m.0 as f64 * 0.5).powi(2) + (m.1 as f64 * 0.5).powi(2)).sqrt() as f32;
            if h > total_h {
                total_h = h;
            }
            i += s;
        }
        total_h
    }

    /// GetAnimation: the chart's, or the axis' own speed with the chart's easing.
    fn animation(&self, st: &ChartState) -> Anim {
        match self.animations_speed {
            None => st.animation,
            Some(ms) => Anim { duration: ms, easing: st.animation.easing },
        }
    }

    /// CorePolarAxis.Invalidate: the separators (lines from the center for an angle, circles for a radius) and
    /// their labels, on a white background.
    /// GetRadiusLabelsAngle: the angle in degrees of the line the radius labels are drawn along. LabelsAngle when it
    /// is set, otherwise halfway between the first two spokes of the angle axis: a spoke is where the points of the
    /// series and the angle labels are, the labels there would sit under the points and the last one on top of an
    /// angle label. (Polar axes take no custom separators in the spec, so only the step's spokes are read.)
    pub fn radius_labels_angle(
        &self,
        angle_axis: &PolarAxis,
        control_size: (f32, f32),
        ctx: PolarCtx,
        scaler: &PolarScaler,
    ) -> f64 {
        if !self.labels_angle.is_nan() {
            return self.labels_angle;
        }
        let min = angle_axis.min_limit.unwrap_or(angle_axis.visible_data_bounds.min);
        let mut step = angle_axis.get_tick(control_size, ctx, None, None);
        if step < angle_axis.min_step {
            step = angle_axis.min_step;
        }
        if angle_axis.force_step_to_min {
            step = angle_axis.min_step;
        }
        if step <= 0.0 {
            return scaler.get_angle(min) as f64;
        }
        let mut first = (min / step).trunc() * step;
        if first < min {
            first += step;
        }
        let second = first + step;
        scaler.get_angle((first + second) * 0.5) as f64
    }

    /// Invalidate. `labels_angle`: the radius labels' angle (radius_labels_angle), unused by an angle axis.
    pub fn invalidate(&mut self, st: &mut ChartState, ctx: PolarCtx, scaler: &PolarScaler, labels_angle: f64) {
        let animation = self.animation(st);
        // GetTick, then the labeler (labels make the step at least 1), then MinStep and ForceStepToMin
        let labeler = self.actual_labeler();
        let radius = if self.orientation == PolarOrientation::Radius {
            let label_size = self.possible_max_label_size(&mut st.scene);
            Some(RadiusTick { draw_margin_size: st.draw_margin_size, label_size, labels_angle })
        } else {
            None
        };
        let s = self.step(st.control_size, ctx, radius);

        for (paint, zindex) in [
            (self.name_paint, -1.0),       // PaintConstants.AxisNamePaintZIndex
            (self.labels_paint, -0.9),     // AxisLabelsPaintZIndex
            (self.separators_paint, -1.0), // AxisSeparatorsPaintZIndex
        ] {
            let Some(p) = paint else { continue };
            let pm = &mut st.scene.paints[p];
            if pm.zindex == 0.0 {
                pm.zindex = zindex;
            }
            st.canvas.add_task(p, ZONE_DRAW_MARGIN);
        }

        let size = self.text_size as f32;
        let (r, is_tangent, is_cotangent) = decode_rotation(self.labels_rotation);
        let has_rotation = r.abs() > 0.01;
        let max = self.max_limit.unwrap_or(self.visible_data_bounds.max);
        let min = self.min_limit.unwrap_or(self.visible_data_bounds.min);
        let start = (min / s).trunc() * s;
        let angle = self.orientation == PolarOrientation::Angle;
        let show_separators = self.separators_paint.is_some() && self.show_separator_lines;
        let (cx, cy) = (scaler.center_x, scaler.center_y);
        let at = |v: f64| {
            if angle {
                scaler.to_pixels(v, scaler.max_radius)
            } else {
                scaler.to_pixels_in_degrees(labels_angle, v)
            }
        };
        let circle_radius = |l: (f32, f32)| (((l.0 - cx) as f64).powi(2) + ((l.1 - cy) as f64).powi(2)).sqrt() as f32;

        let sc = &mut st.scene;
        let now = sc.time.now_ticks();
        let mut measured: Vec<u64> = Vec::new();
        let mut drawn = DrawnSeparators::new(self.orientation, ctx, min, max);
        let mut i = start;
        while i <= max {
            if !drawn.keep(i) {
                i += s;
                continue;
            }
            let label = labeler.label(i - 1.0 + 1.0, now);
            let key = value_key(i);
            if !self.separators.contains(&key) {
                let l = at(i);
                let mut sep = PolarSeparator { value: i, label: None, geometry: None };
                if let Some(p) = self.labels_paint {
                    let g = sc.geom(Kind::Label);
                    let gm = &mut sc.geoms[g];
                    gm.set_text_size(size);
                    if has_rotation {
                        gm.set_rotate(r);
                    }
                    sc.animate_all(g, animation);
                    let gm = &mut sc.geoms[g];
                    gm.set_x(l.0);
                    gm.set_y(l.1);
                    gm.set_opacity(0.0);
                    gm.label_mut().paint = Some(p);
                    sc.complete_transition_all(g);
                    sep.label = Some(g);
                }
                if show_separators {
                    let g = sc.geom(if angle { Kind::Line } else { Kind::Circle });
                    sc.animate_all(g, animation);
                    let gm = &mut sc.geoms[g];
                    if !angle {
                        let radius = circle_radius(l);
                        gm.set_x(cx - radius);
                        gm.set_y(cy - radius);
                        gm.set_width(radius * 2.0);
                        gm.set_height(radius * 2.0);
                    }
                    gm.set_opacity(0.0);
                    sc.complete_transition_all(g);
                    sep.geometry = Some(g);
                }
                self.separators.add(key, sep);
            }
            let sep = self.separators.get(&key).unwrap();
            let (value, label_g, geometry) = (sep.value, sep.label, sep.geometry);
            if let (true, Some(g)) = (show_separators, geometry) {
                sc.paints[self.separators_paint.unwrap()].add_geometry(g);
            }
            if let (Some(p), Some(g)) = (self.labels_paint, label_g) {
                sc.paints[p].add_geometry(g);
            }
            let location = at(value);
            if let Some(g) = label_g {
                let mut actual = r
                    + if is_tangent { scaler.get_angle(i) - 90.0 } else { 0.0 }
                    + if is_cotangent { scaler.get_angle(i) } else { 0.0 };
                let gm = &mut sc.geoms[g];
                let l = gm.label_mut();
                l.text = label.clone();
                l.h_align = self.labels_h_align;
                l.v_align = self.labels_v_align;
                gm.set_padding(self.labels_padding);
                gm.set_x(location.0);
                gm.set_y(location.1);
                gm.set_background(self.labels_background);
                if actual < 0.0 {
                    actual = 360.0 + actual % 360.0;
                }
                if angle && ((actual + 90.0) % 360.0) > 180.0 {
                    actual += 180.0;
                }
                gm.set_rotate(actual);
                // a workaround in LiveCharts: the last label would overlap the first one
                gm.set_opacity(if label.trim().is_empty() { 0.0 } else { 1.0 });
                gm.set_x(location.0);
                gm.set_y(location.1);
                sc.complete_transition_all(g);
            }
            if let Some(g) = geometry {
                if angle {
                    let inner = scaler.to_pixels(value, scaler.min_radius);
                    let gm = &mut sc.geoms[g];
                    gm.set_x(inner.0);
                    gm.set_x1(location.0);
                    gm.set_y(inner.1);
                    gm.set_y1(location.1);
                } else {
                    let radius = circle_radius(location);
                    let gm = &mut sc.geoms[g];
                    gm.set_x(cx - radius);
                    gm.set_y(cy - radius);
                    gm.set_width(radius * 2.0);
                    gm.set_height(radius * 2.0);
                }
                sc.complete_transition_all(g);
                sc.geoms[g].set_opacity(1.0);
            }
            if label_g.is_some() || geometry.is_some() {
                measured.push(key);
            }
            i += s;
        }

        // the separators not measured again leave (SoftDeleteSeparator)
        let keys: Vec<u64> = self.separators.iter().map(|(k, _)| *k).collect();
        for k in keys {
            if measured.contains(&k) {
                continue;
            }
            let sep = self.separators.get(&k).unwrap();
            let (value, label_g, geometry) = (sep.value, sep.label, sep.geometry);
            if let Some(g) = geometry {
                let location =
                    if angle { scaler.to_pixels(value, scaler.max_radius) } else { scaler.to_pixels(0.0, value) };
                let gm = &mut sc.geoms[g];
                if angle {
                    gm.set_x(cx);
                    gm.set_y(cy);
                    gm.set_x1(location.0);
                    gm.set_y1(location.1);
                } else {
                    gm.set_x(cx);
                    gm.set_y(cy);
                    gm.set_width(0.0);
                    gm.set_height(0.0);
                }
                gm.set_opacity(0.0);
                gm.remove_on_completed = true;
                if let Some(l) = label_g {
                    let lm = &mut sc.geoms[l];
                    lm.set_opacity(0.0);
                    lm.remove_on_completed = true;
                }
            }
            // without a geometry the label stays where it is (LiveCharts returns before it)
            self.separators.remove(&k);
        }
    }

    /// ChartElement.RemoveFromUI (+ the axis' separators of the chart are forgotten).
    pub fn remove_from_ui(&mut self, st: &mut ChartState) {
        for p in [self.separators_paint, self.labels_paint, self.name_paint].into_iter().flatten() {
            st.canvas.remove_task(p);
            st.scene.paints[p].clear_geometries();
        }
        self.separators.clear();
    }

    /// Replaces a paint (SetPaintProperty): the old one leaves the canvas after the next measure.
    pub fn replace_paint(slot: &mut Option<PaintId>, new: Option<PaintId>, deleting: &mut Vec<PaintId>) {
        crate::axis::Axis::replace_paint(slot, new, deleting);
    }

    /// ChartElement.RemoveOldPaints.
    pub fn remove_old_paints(&mut self, st: &mut ChartState) {
        for p in self.deleting.drain(..) {
            st.canvas.remove_task(p);
        }
    }

    /// The axis' paints and visuals (the collector's roots).
    pub fn trace(&self, m: &mut Marker) {
        for p in [self.name_paint, self.labels_paint, self.separators_paint] {
            m.paint_opt(p);
        }
        for &p in self.deleting.iter() {
            m.paint(p);
        }
        for s in self.separators.values() {
            m.geom_opt(s.label);
            m.geom_opt(s.geometry);
        }
    }
}

/// The properties only a polar line series has.
pub struct PolarProps {
    pub is_closed: bool,
    pub scales_angle_at: usize,
    pub scales_radius_at: usize,
    /// DataLabelsPosition (PolarLabelsPosition; ChartCenter, the enum's default).
    pub labels_position: PolarPosition,
    /// AngleToolTipLabelFormatter / RadiusToolTipLabelFormatter (the spec's templates).
    pub angle_tooltip_formatter: Option<Template>,
    pub radius_tooltip_formatter: Option<Template>,
}

impl Default for PolarProps {
    fn default() -> Self {
        PolarProps {
            is_closed: true,
            scales_angle_at: 0,
            scales_radius_at: 0,
            labels_position: PolarPosition::ChartCenter,
            angle_tooltip_formatter: None,
            radius_tooltip_formatter: None,
        }
    }
}

/// A curve segment of GetSpline (BezierData): its start (X0, Y0), its control point (X1, Y1) and its end.
struct PolarBezier {
    target: PointId,
    x0: f64,
    y0: f64,
    x1: f64,
    y1: f64,
    x2: f64,
    y2: f64,
}

/// CorePolarLineSeries.GetSpline, in pixels (an unstacked series: the stack offsets are 0, read as doubles).
fn polar_spline(
    sc: &Scene,
    segment: &[PointId],
    scaler: &PolarScaler,
    smoothness: f32,
    closed: bool,
    out: &mut Vec<PolarBezier>,
) {
    out.clear();
    let n = segment.len();
    let px = |i: usize| {
        let p = &sc.points[segment[i]];
        scaler.to_pixels(p.x, p.y)
    };
    let (pys, cys, nys, nnys) = (0f64, 0f64, 0f64, 0f64);
    for (i, &target) in segment.iter().enumerate() {
        let is_closed = closed && n > 2;
        let a1 = (i + 1).wrapping_sub(n);
        let a2 = (i + 2).wrapping_sub(n);
        let i0 = if i == 0 {
            if is_closed {
                n - 1
            } else {
                0
            }
        } else {
            i - 1
        };
        let i2 = if i + 1 > n - 1 {
            if is_closed {
                a1
            } else {
                n - 1
            }
        } else {
            i + 1
        };
        let i3 = if i + 2 > n - 1 {
            if is_closed {
                a2
            } else {
                n - 1
            }
        } else {
            i + 2
        };
        let previous = px(i0);
        let current = px(i);
        let next = px(i2);
        let next2 = px(i3);

        let xc1 = (previous.0 + current.0) / 2.0f32;
        let yc1 = (previous.1 as f64 + pys + current.1 as f64 + cys) / 2.0;
        let xc2 = (current.0 + next.0) / 2.0f32;
        let yc2 = (current.1 as f64 + cys + next.1 as f64 + nys) / 2.0;
        let xc3 = (next.0 + next2.0) / 2.0f32;
        let yc3 = (next.1 as f64 + nys + next2.1 as f64 + nnys) / 2.0;

        // the `+ pys` (and `+ cys`, `+ nys`) is LiveCharts' own sign, kept
        let dx1 = current.0 - previous.0;
        let dy1 = current.1 as f64 + cys - previous.1 as f64 + pys;
        let len1 = ((dx1 * dx1) as f64 + dy1 * dy1).sqrt() as f32;
        let dx2 = next.0 - current.0;
        let dy2 = next.1 as f64 + nys - current.1 as f64 + cys;
        let len2 = ((dx2 * dx2) as f64 + dy2 * dy2).sqrt() as f32;
        let dx3 = next2.0 - next.0;
        let dy3 = next2.1 as f64 + nnys - next.1 as f64 + nys;
        let len3 = ((dx3 * dx3) as f64 + dy3 * dy3).sqrt() as f32;

        let mut k1 = len1 / (len1 + len2);
        let mut k2 = len2 / (len2 + len3);
        if k1.is_nan() {
            k1 = 0.0;
        }
        if k2.is_nan() {
            k2 = 0.0;
        }

        let xm1 = xc1 + (xc2 - xc1) * k1;
        let ym1 = yc1 + (yc2 - yc1) * k1 as f64;
        let xm2 = xc2 + (xc3 - xc2) * k2;
        let ym2 = yc2 + (yc3 - yc2) * k2 as f64;

        let s = smoothness;
        let c1x = xm1 + (xc2 - xm1) * s + current.0 - xm1;
        let c1y = ym1 + (yc2 - ym1) * s as f64 + current.1 as f64 + cys - ym1;
        let c2x = xm2 + (xc2 - xm2) * s + next.0 - xm2;
        let c2y = ym2 + (yc2 - ym2) * s as f64 + next.1 as f64 + nys - ym2;

        let (x0, y0) = if i == 0 { (current.0 as f64, current.1 as f64 + cys) } else { (c1x as f64, c1y) };
        out.push(PolarBezier { target, x0, y0, x1: c2x as f64, y1: c2y, x2: next.0 as f64, y2: next.1 as f64 });
    }
}

/// GetLabelPolarPosition.
fn label_polar_position(
    center: (f32, f32),
    mut radius: f32,
    angle: f32,
    label_size: (f32, f32),
    geometry_size: f32,
    position: PolarPosition,
) -> (f32, f32) {
    const TO_RADIANS_F: f32 = (std::f64::consts::PI / 180.0) as f32;
    let half = || {
        (((label_size.0 + geometry_size * 0.5) as f64).powi(2) + ((label_size.1 + geometry_size * 0.5) as f64).powi(2))
            .sqrt() as f32
            * 0.5
    };
    match position {
        PolarPosition::End => radius += half(),
        PolarPosition::Start => radius -= half(),
        PolarPosition::Outer => radius *= 2.0,
        PolarPosition::Middle => {}
        PolarPosition::ChartCenter => return center,
    }
    let mut actual = angle % 360.0;
    if actual < 0.0 {
        actual += 360.0;
    }
    actual *= TO_RADIANS_F;
    (
        (center.0 as f64 + (actual as f64).cos() * radius as f64) as f32,
        (center.1 as f64 + (actual as f64).sin() * radius as f64) as f32,
    )
}

impl Series {
    /// A polar series' properties (panics for the other kinds).
    pub fn polar(&self) -> &PolarProps {
        match &self.props {
            crate::series::KindProps::Polar(p) => p,
            _ => panic!("a polar series"),
        }
    }

    pub fn polar_mut(&mut self) -> &mut PolarProps {
        match &mut self.props {
            crate::series::KindProps::Polar(p) => p,
            _ => panic!("a polar series"),
        }
    }

    /// CorePolarLineSeries.GetBounds: the data bounds, the radius padded by its tick (1.5 ticks), the angle by 1.
    pub fn get_polar_bounds(
        &mut self,
        st: &mut ChartState,
        angle_axis: &PolarAxis,
        radius_axis: &PolarAxis,
        ctx: PolarCtx,
    ) -> SeriesBounds {
        let limits = (
            angle_axis.min_limit.unwrap_or(f64::MIN),
            angle_axis.max_limit.unwrap_or(f64::MAX),
            radius_axis.min_limit.unwrap_or(f64::MIN),
            radius_axis.max_limit.unwrap_or(f64::MAX),
        );
        let raw = self.data_bounds(&mut st.scene, None, limits);
        let tick_primary = radius_axis.get_padding_tick(st.control_size, ctx, &raw.visible_primary);
        let mut tp = tick_primary * self.data_padding.1 as f64;
        let vp = &raw.visible_primary;
        if vp.max - vp.min == 0.0 {
            let mp = if vp.min == 0.0 { 1.0 } else { vp.min };
            tp = 0.1 * mp * self.data_padding.1 as f64;
        }
        let rgs = (self.geometry_size * 0.5
            + self.stroke.map(|p| st.scene.paints[p].stroke_thickness.to_value()).unwrap_or(0.0))
            as f64;
        let mut secondary = Bounds::new();
        secondary.max = raw.secondary.max;
        secondary.min = raw.secondary.min;
        secondary.min_delta = raw.secondary.min_delta;
        secondary.padding_max = 1.0;
        secondary.padding_min = 0.0;
        secondary.requested_geometry_size = rgs;
        let mut primary = Bounds::new();
        primary.max = raw.primary.max;
        primary.min = raw.primary.min;
        primary.min_delta = raw.primary.min_delta;
        primary.padding_max = tp;
        primary.padding_min = tp;
        primary.requested_geometry_size = rgs;
        let mut visible_secondary = Bounds::new();
        visible_secondary.max = raw.visible_secondary.max;
        visible_secondary.min = raw.visible_secondary.min;
        let mut visible_primary = Bounds::new();
        visible_primary.max = raw.visible_primary.max;
        visible_primary.min = raw.visible_primary.min;
        // DimensionalBounds() is never empty
        SeriesBounds { secondary, primary, visible_secondary, visible_primary, is_empty: false }
    }

    /// CorePolarLineSeries.Invalidate.
    pub fn invalidate_polar_line(&mut self, st: &mut ChartState, scaler: &PolarScaler, is_first_draw: bool) {
        let animation = st.animation;
        let actual_zindex = if self.zindex != 0.0 { self.zindex } else { self.series_id as f64 };
        let gs = self.geometry_size;
        let hgs = gs / 2.0;
        let (base_rotation, is_tangent, is_cotangent) = decode_rotation(self.data_labels_rotation);
        let data_labels_size = self.data_labels_size as f32;
        let labels_paint = if self.show_data_labels { self.data_labels_paint } else { None };
        let is_closed = self.polar().is_closed;
        let labels_position = self.polar().labels_position;

        let mut cleanup = Cleanup::for_points(&self.ever_fetched, &mut st.scene.points);
        let mut fetched = std::mem::take(&mut self.scratch.fetched);
        self.fetch_into(&mut st.scene.points, st.scene.time.now_ticks(), &mut fetched);
        // SplitEachNull: an empty point (or every point of a hidden series) ends a segment
        let mut segments: Vec<Vec<PointId>> = Vec::new();
        let mut current: Vec<PointId> = Vec::new();
        for &p in fetched.iter() {
            if st.scene.points[p].empty || !self.is_visible {
                if !current.is_empty() {
                    segments.push(std::mem::take(&mut current));
                }
                continue;
            }
            current.push(p);
        }
        if !current.is_empty() {
            segments.push(current);
        }

        let mode = self.geometry_visibility;
        self.auto_geometries.begin();
        let mut spline = Vec::new();
        let mut segment_i = 0usize;
        for segment in segments.iter() {
            let mut has_paths = false;
            let mut is_segment_empty = true;
            // a segment of a single point has no line, see AutoGeometryVisibility::keep_visible
            let mut segment_points = 0;
            let mut segment_geometry = None;
            let mut stroke_vector: Option<VectorManager> = None;
            let mut fill_vector: Option<VectorManager> = None;
            polar_spline(&st.scene, segment, scaler, self.line_smoothness, is_closed, &mut spline);
            for data in spline.iter() {
                if !has_paths {
                    has_paths = true;
                    let (fv, sv) =
                        self.attach_segment_paths(segment_i, st, actual_zindex, None, animation, Kind::Vector);
                    fill_vector = Some(fv);
                    stroke_vector = Some(sv);
                }
                is_segment_empty = false;
                let sc = &mut st.scene;
                let pid = data.target;
                let point = &sc.points[pid];
                let cp = scaler.to_pixels(point.x, point.y + 0.0);
                let is_visual_new = point.visual.is_none();
                if is_visual_new {
                    // EnsurePolarVisualForPoint
                    let g = sc.geom(Kind::Circle);
                    let gm = &mut sc.geoms[g];
                    gm.set_x(scaler.center_x);
                    gm.set_y(scaler.center_y);
                    gm.set_width(gs);
                    gm.set_height(gs);
                    let b = (scaler.center_x - hgs, scaler.center_y - hgs);
                    let mut sm = Segment::new();
                    sm.set_xi(b.0);
                    sm.set_yi(b.1);
                    sm.set_xm(b.0);
                    sm.set_ym(b.1);
                    sm.set_xj(b.0);
                    sm.set_yj(b.1);
                    // OnPointCreated -> SetDefaultPointTransitions
                    sc.animate_all(g, animation);
                    sm.animate_all(animation);
                    let s = sc.add_segment(sm);
                    let point = &mut sc.points[pid];
                    point.visual = Some(g);
                    point.segment = Some(s);
                }
                let point = &sc.points[pid];
                let (g, s) = (point.visual.unwrap(), point.segment.unwrap());
                let (point_id, entity_index) = (point.id, point.entity_index);
                self.auto_geometries.apply(sc, Some(g), mode);
                self.ever_fetched.add(point_id, pid);
                if let Some(p) = self.geometry_fill {
                    sc.paints[p].add_geometry(g);
                }
                if let Some(p) = self.geometry_stroke {
                    sc.paints[p].add_geometry(g);
                }
                sc.segments[s].id = entity_index;
                if self.fill.is_some() {
                    fill_vector.as_mut().unwrap().add_consecutive_segment(sc, s, is_visual_new && !is_first_draw);
                }
                if self.stroke.is_some() {
                    stroke_vector.as_mut().unwrap().add_consecutive_segment(sc, s, is_visual_new && !is_first_draw);
                }
                let sm = &mut sc.segments[s];
                sm.set_xi(data.x0 as f32);
                sm.set_yi(data.y0 as f32);
                sm.set_xm(data.x1 as f32);
                sm.set_ym(data.y1 as f32);
                sm.set_xj(data.x2 as f32);
                sm.set_yj(data.y2 as f32);
                let (x, y) = cp;
                self.auto_geometries.add(x, y, true);
                let gm = &mut sc.geoms[g];
                gm.set_x(x - hgs);
                gm.set_y(y - hgs);
                gm.set_width(gs);
                gm.set_height(gs);
                gm.remove_on_completed = false;
                let hags = if gs < 16.0 { 16.0 } else { gs };
                let point = &mut sc.points[pid];
                let mut ha = crate::hover::Area::rect(point.hover_area);
                ha.set_dimensions(x - hags * 0.5, y - hags * 0.5, hags, hags).center_x_tooltip().center_y_tooltip();
                point.hover_area = Some(crate::hover::Area::Rect(ha));
                cleanup.clean(point);
                if let Some(paint) = labels_paint {
                    self.measure_polar_data_label(
                        sc,
                        pid,
                        cp,
                        paint,
                        scaler,
                        (base_rotation, is_tangent, is_cotangent),
                        (hgs, data_labels_size, is_first_draw, animation),
                        labels_position,
                    );
                }
                self.on_point_measured(sc, pid);
                segment_points += 1;
                segment_geometry = Some((g, None));
            }
            if segment_points == 1 {
                self.keep_segment_geometry_visible(&mut st.scene, segment_geometry);
            }
            if let Some(p) = self.geometry_fill {
                st.canvas.add_task(p, ZONE_DRAW_MARGIN);
                st.scene.paints[p].zindex = actual_zindex + 0.3;
            }
            if let Some(p) = self.geometry_stroke {
                st.canvas.add_task(p, ZONE_DRAW_MARGIN);
                st.scene.paints[p].zindex = actual_zindex + 0.4;
            }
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
        self.scratch.fetched = fetched;
        self.cleanup_orphan_segment_paths(&mut st.scene, segment_i);
        if let Some(p) = labels_paint {
            st.canvas.add_task(p, ZONE_DRAW_MARGIN);
            st.scene.paints[p].zindex = actual_zindex + 0.5;
        }
        // the geometries that were measured before the visibility changed take the new opacity
        self.end_auto_geometries(&mut st.scene, true);
        // ChartPointCleanupContext.CollectPoints
        if cleanup.to_delete != 0 {
            let sc = &mut st.scene;
            let doomed: Vec<PointId> =
                self.ever_fetched.values().filter(|&&p| sc.points[p].remove_on_completed).copied().collect();
            for p in doomed {
                self.soft_delete_polar_point(sc, p, scaler);
                self.ever_fetched.remove(&sc.points[p].id);
            }
        }
    }

    /// MeasureDataLabel of a polar line point.
    #[allow(clippy::too_many_arguments)]
    fn measure_polar_data_label(
        &self,
        sc: &mut Scene,
        pid: PointId,
        cp: (f32, f32),
        paint: PaintId,
        scaler: &PolarScaler,
        (base_rotation, is_tangent, is_cotangent): (f32, bool, bool),
        (hgs, data_labels_size, is_first_draw, animation): (f32, f32, bool, Anim),
        position: PolarPosition,
    ) {
        let secondary = sc.points[pid].x;
        let mut actual = base_rotation
            + if is_tangent { scaler.get_angle(secondary) - 90.0 } else { 0.0 }
            + if is_cotangent { scaler.get_angle(secondary) } else { 0.0 };
        if (is_tangent || is_cotangent) && ((actual + 90.0) % 360.0) > 180.0 {
            actual += 180.0;
        }
        let label = match sc.points[pid].label {
            Some(l) => l,
            None => {
                let l = sc.geom(Kind::Label);
                let lm = &mut sc.geoms[l];
                lm.set_x(cp.0 - hgs);
                lm.set_y(scaler.center_y - hgs);
                lm.set_rotate(actual);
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
        lm.set_rotate(actual);
        sc.set_fill(label, Some(paint));
        let rad = (((cp.0 - scaler.center_x) as f64).powi(2) + ((cp.1 - scaler.center_y) as f64).powi(2)).sqrt();
        if is_first_draw {
            let lm = &mut sc.geoms[label];
            lm.text_size.finish();
            lm.x.finish();
            lm.y.finish();
            lm.rotate.finish();
        }
        let size = sc.measure(label);
        let position = label_polar_position(
            (scaler.center_x, scaler.center_y),
            rad as f32,
            scaler.get_angle(secondary),
            size,
            self.geometry_size,
            position,
        );
        let lm = &mut sc.geoms[label];
        lm.set_x(position.0);
        lm.set_y(position.1);
    }

    /// CorePolarLineSeries.SoftDeleteOrDisposePoint.
    fn soft_delete_polar_point(&mut self, sc: &mut Scene, pid: PointId, scaler: &PolarScaler) {
        let point = &sc.points[pid];
        let Some(g) = point.visual else { return };
        let (x, y) = scaler.to_pixels(point.x, point.y);
        let label = point.label;
        let gm = &mut sc.geoms[g];
        gm.set_x(x);
        gm.set_y(y);
        gm.set_height(0.0);
        gm.set_width(0.0);
        gm.remove_on_completed = true;
        self.dispose_point(&sc.points[pid]);
        if let Some(l) = label {
            let lm = &mut sc.geoms[l];
            lm.set_text_size(1.0);
            lm.remove_on_completed = true;
        }
    }

    /// CorePolarLineSeries.SoftDeleteOrDispose: the points go, the paints leave the canvas.
    pub fn polar_soft_delete_or_dispose(&mut self, st: &mut ChartState, scaler: &PolarScaler) {
        let points: Vec<PointId> = self.ever_fetched.values().copied().collect();
        for &p in points.iter() {
            self.soft_delete_polar_point(&mut st.scene, p, scaler);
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
