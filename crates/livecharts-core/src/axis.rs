//! CoreAxis (cartesian, the built-in renderer): limits, ticks (Extensions.GetTick / EnsureMinSeparators),
//! the possible label sizes, the scaler (Measure/Scaler) and the separators, ticks and labels it draws.

use crate::chart::{Bounds, ChartState};
use crate::drawing::{Align, Geom, Kind, Paint, ZONE_DRAW_MARGIN, ZONE_NO_CLIP, ZONE_X_CROSSHAIR, ZONE_Y_CROSSHAIR};
use crate::format;
use crate::motion::{Motion, Padding};
use crate::netset::NetMap;
use crate::text;
use std::cell::Cell;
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
    pub separator: Option<Rc<Geom>>,
    pub tick: Option<Rc<Geom>>,
    pub label: Option<Rc<Geom>>,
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
    pub labels: Option<Vec<String>>,
    pub min_step: f64,
    pub force_step_to_min: bool,
    pub min_separators: i32,
    pub min_limit: Option<f64>,
    pub max_limit: Option<f64>,
    pub unit_width: f64,
    pub position_start: bool,
    pub labels_rotation: f64,
    pub text_size: f64,
    pub separators_at_center: bool,
    pub ticks_at_center: bool,
    pub show_separator_lines: bool,
    pub is_inverted: bool,
    pub padding: Padding,
    pub labels_density: f32,
    pub name_paint: Option<Rc<Paint>>,
    pub labels_paint: Option<Rc<Paint>>,
    pub separators_paint: Option<Rc<Paint>>,
    pub ticks_paint: Option<Rc<Paint>>,
    pub user_set: Vec<&'static str>,
    pub themed: bool,
    // engine state
    pub orientation: Orientation,
    pub xo: f32,
    pub yo: f32,
    pub size: (f32, f32),
    pub labels_desired_size: Rect,
    pub name_desired_size: Rect,
    pub data_bounds: Bounds,
    pub visible_data_bounds: Bounds,
    possible_max_labels_size: Option<(f32, f32)>,
    animatable_min: Option<Motion<f64>>,
    animatable_max: Option<Motion<f64>>,
    empty_animatable: Cell<bool>,
    separators: NetMap<String, Separator>,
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

fn ensure_min_separators(
    min_separators: i32,
    force_step_to_min: bool,
    range: f64,
    tick: &mut f64,
    magnitude: &mut f64,
) {
    if force_step_to_min || min_separators <= 0 || *tick <= 0.0 || *magnitude <= 0.0 || range <= 0.0 {
        return;
    }
    let mut mul = *tick / *magnitude;
    let mut safety = 0;
    while range / (mul * *magnitude) < min_separators as f64 && {
        let ok = safety < 32;
        safety += 1;
        ok
    } {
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
        if !(*magnitude > 0.0) {
            break;
        }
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
            labels: None,
            min_step: 0.0,
            force_step_to_min: false,
            min_separators: 3,
            min_limit: None,
            max_limit: None,
            unit_width: 1.0,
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
            separators_paint: None,
            ticks_paint: None,
            user_set: Vec::new(),
            themed: false,
            orientation: Orientation::Unknown,
            xo: 0.0,
            yo: 0.0,
            size: (0.0, 0.0),
            labels_desired_size: Rect::default(),
            name_desired_size: Rect::default(),
            data_bounds: Bounds::new(),
            visible_data_bounds: Bounds::new(),
            possible_max_labels_size: Some((0.0, 0.0)),
            animatable_min: None,
            animatable_max: None,
            empty_animatable: Cell::new(true),
            separators: NetMap::new(),
            is_visible: true,
        }
    }

    fn can_set(&self, prop: &str) -> bool {
        !self.user_set.contains(&prop)
    }

    /// ThemesExtensions.AddDefaultTheme, HasRuleForAxes (light theme), skipping what the spec set.
    pub fn apply_theme(&mut self) {
        if self.can_set("textSize") {
            self.text_size = 16.0;
        }
        if self.can_set("showSeparatorLines") {
            self.show_separator_lines = true;
        }
        if self.can_set("namePaint") {
            self.name_paint = Some(text_paint(crate::motion::Color::rgb(35, 35, 35)));
        }
        if self.can_set("labelsPaint") {
            self.labels_paint = Some(text_paint(crate::motion::Color::rgb(70, 70, 70)));
        }
        if self.can_set("separatorsPaint") {
            self.separators_paint = if self.orientation == Orientation::X {
                None
            } else {
                Some(stroke_paint(crate::motion::Color::rgb(235, 235, 235), 1.0))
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

    /// GetActualLabeler: named labels set MinStep to 1.
    fn actual_labeler(&mut self) -> Labeler {
        if let Some(l) = &self.labels {
            self.min_step = 1.0;
            return Labeler::Named(l.clone());
        }
        Labeler::Default
    }

    pub fn possible_max_label_size(&mut self) -> (f32, f32) {
        if let Some(s) = self.possible_max_labels_size {
            return s;
        }
        let s = self.compute_possible_max_label_size();
        self.possible_max_labels_size = Some(s);
        s
    }

    fn compute_possible_max_label_size(&mut self) -> (f32, f32) {
        let Some(paint) = self.labels_paint.clone() else { return (0.0, 0.0) };
        let labeler = self.actual_labeler();
        let mut max = self.max_limit.unwrap_or(self.visible_data_bounds.max);
        let mut min = self.min_limit.unwrap_or(self.visible_data_bounds.min);
        validate_limits(&mut min, &mut max, self.min_step);
        let mut s = (max - min) / 25.0;
        if s == 0.0 {
            s = 1.0;
        }
        if s < self.min_step {
            s = self.min_step;
        }
        if self.force_step_to_min {
            s = self.min_step;
        }
        let mut size = (0f32, 0f32);
        if max - min == 0.0 {
            return size;
        }
        for i in enumerate_separators(min, max, s) {
            let m = measure_label(&labeler.label(i), self.text_size as f32, self.padding, &paint);
            size = (if size.0 > m.0 { size.0 } else { m.0 }, if size.1 > m.1 { size.1 } else { m.1 });
        }
        size
    }

    /// Extensions.GetTick(axis, controlSize, bounds).
    pub fn get_tick(&mut self, control_size: (f32, f32), bounds: Option<&Bounds>) -> (f64, f64) {
        let (bmin, bmax) = match bounds {
            Some(b) => (b.min, b.max),
            None => (self.visible_data_bounds.min, self.visible_data_bounds.max),
        };
        let (mut w, mut h) = self.possible_max_label_size();
        let r = (self.labels_rotation % 90.0).abs();
        if (20.0..=70.0).contains(&r) {
            let d = 0.35f32 * ((w * w + h * h) as f64).sqrt() as f32;
            w = d;
            h = d;
        } else {
            let density = 1.0 + self.labels_density;
            if self.orientation == Orientation::X {
                w *= density / 2.0;
            }
            if self.orientation == Orientation::Y {
                h *= density / 2.0;
            }
        }
        if w < 10.0 {
            w = 10.0;
        }
        if h < 10.0 {
            h = 10.0;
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
        ensure_min_separators(self.min_separators, self.force_step_to_min, range, &mut tick, &mut magnitude);
        ensure_min_separators(self.min_separators, self.force_step_to_min, range, &mut tick, &mut magnitude);
        (tick * unit, magnitude * unit)
    }

    /// GetNameLabelSize: no name in this slice's axes unless the spec gives one (not ported: name labels).
    pub fn get_name_label_size(&self) -> (f32, f32) {
        (0.0, 0.0)
    }

    /// GetPossibleSize.
    pub fn get_possible_size(&mut self, draw_margin_size: (f32, f32)) -> (f32, f32) {
        let Some(paint) = self.labels_paint.clone() else { return (0.0, 0.0) };
        let ts = self.text_size as f32;
        let labeler = self.actual_labeler();
        let (mut s, _) = self.get_tick(draw_margin_size, None);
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
        for i in enumerate_separators(start, max, s) {
            let m = measure_label(&labeler.label(i), ts, self.padding, &paint);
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
    pub fn actual_scaler(&self, st: &ChartState) -> Scaler {
        let min = self.animatable_min.as_ref().map(|m| m.get(&self.empty_animatable)).unwrap_or(0.0);
        let max = self.animatable_max.as_ref().map(|m| m.get(&self.empty_animatable)).unwrap_or(0.0);
        self.scaler(st.draw_margin_location, st.draw_margin_size, Some((min, max)))
    }

    /// CoreAxis.Invalidate (the built-in renderer).
    pub fn invalidate(&mut self, st: &mut ChartState) {
        // ---- BeginMeasure
        let animation = st.animation;
        let control = st.control_size;
        let loc = st.draw_margin_location;
        let dms = st.draw_margin_size;
        let mut max = self.max_limit.unwrap_or(self.visible_data_bounds.max);
        let mut min = self.min_limit.unwrap_or(self.visible_data_bounds.min);
        validate_limits(&mut min, &mut max, self.min_step);
        if self.animatable_min.is_none() || self.animatable_max.is_none() {
            let a = Motion::new(min);
            a.set_anim(Some(animation));
            let b = Motion::new(max);
            b.set_anim(Some(animation));
            self.animatable_min = Some(a);
            self.animatable_max = Some(b);
        }
        self.animatable_min.as_ref().unwrap().set(min, &self.empty_animatable);
        self.animatable_max.as_ref().unwrap().set(max, &self.empty_animatable);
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
        let has_active_paint = self.name_paint.is_some()
            || self.separators_paint.is_some()
            || self.labels_paint.is_some()
            || self.ticks_paint.is_some();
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
        let (mut s, _) = self.get_tick(dms, None);
        if s < self.min_step {
            s = self.min_step;
        }
        if self.force_step_to_min {
            s = self.min_step;
        }
        let start = (min / s).trunc() * s;

        // ---- InitializePaints
        if let Some(p) = &self.name_paint {
            if p.zindex.get() == 0.0 {
                p.zindex.set(-1.0);
            }
            st.canvas.add_task(p, ZONE_NO_CLIP);
        }
        if let Some(p) = &self.labels_paint {
            if p.zindex.get() == 0.0 {
                p.zindex.set(-0.9);
            }
            st.canvas.add_task(p, ZONE_NO_CLIP);
        }
        if let Some(p) = &self.separators_paint {
            if p.zindex.get() == 0.0 {
                p.zindex.set(-1.0);
            }
            st.canvas.add_task(p, ZONE_DRAW_MARGIN);
        }
        let axis_zone = if self.orientation == Orientation::X { ZONE_X_CROSSHAIR } else { ZONE_Y_CROSSHAIR };
        if let Some(p) = &self.ticks_paint {
            if p.zindex.get() == 0.0 {
                p.zindex.set(-0.8);
            }
            st.canvas.add_task(p, axis_zone);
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
            has_active_paint,
            txco,
            tyco,
            sxco,
            syco,
        };

        let mut measured: Vec<u32> = Vec::new();
        for i in enumerate_separators(start, max, s) {
            self.measure_separator_at_value(i, &labeler, &mut measured, &ctx, animation);
        }
        self.collect_orphan_separators(&measured, &ctx, &labeler);
    }

    fn measure_separator_at_value(
        &mut self,
        i: f64,
        labeler: &Labeler,
        measured: &mut Vec<u32>,
        ctx: &MeasureCtx,
        animation: crate::motion::Anim,
    ) {
        let is_outside = i < ctx.min || i > ctx.max;
        let key = format::default_label(i - 1.0 + 1.0);
        let label_content = if is_outside { String::new() } else { labeler.label(i - 1.0 + 1.0) };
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
            self.separators.add(
                key.clone(),
                Separator { id: crate::drawing::next_id(), value: i, separator: None, tick: None, label: None },
            );
        }
        let (sxco, syco, txco, tyco) = (ctx.sxco, ctx.syco, ctx.txco, ctx.tyco);

        // new visuals: created at the actual (animated) scale and completed there, transparent
        let has_sep = self.separators.get(&key).unwrap().separator.is_some();
        if self.separators_paint.is_some() && self.show_separator_lines && !has_sep {
            let g = Geom::new(Kind::Line);
            g.animate_all(animation);
            self.update_separator(&g, xc + sxco, yc + syco, ctx, UpdateMode::UpdateAndComplete);
            self.sep_mut(&key).separator = Some(g);
        }
        let has_tick = self.separators.get(&key).unwrap().tick.is_some();
        if self.ticks_paint.is_some() && !has_tick {
            let g = Geom::new(Kind::Line);
            g.animate_all(animation);
            self.update_tick(&g, 6.0, xc + txco, yc + tyco, UpdateMode::UpdateAndComplete);
            self.sep_mut(&key).tick = Some(g);
        }
        let has_label = self.separators.get(&key).unwrap().label.is_some();
        if self.labels_paint.is_some() && !has_label {
            let g = Geom::new(Kind::Label);
            g.set_text_size(ctx.label_text_size);
            g.animate_xy_opacity(animation);
            self.update_label(&g, xc, yc, labeler.label(i - 1.0 + 1.0), UpdateMode::UpdateAndComplete);
            self.sep_mut(&key).label = Some(g);
        }

        let sep = self.separators.get(&key).unwrap();
        let (sep_g, tick_g, label_g, sep_id) = (sep.separator.clone(), sep.tick.clone(), sep.label.clone(), sep.id);
        if let (Some(p), Some(g)) = (&self.separators_paint, &sep_g) {
            if self.show_separator_lines {
                p.add_geometry(g);
            } else {
                p.remove_geometry(g);
            }
        }
        if let (Some(p), Some(g)) = (&self.labels_paint, &label_g) {
            p.add_geometry(g);
        }
        if let (Some(p), Some(g)) = (&self.ticks_paint, &tick_g) {
            p.add_geometry(g);
        }
        if let Some(g) = &sep_g {
            self.update_separator(g, x + sxco, y + syco, ctx, UpdateMode::Update);
        }
        if let Some(g) = &tick_g {
            self.update_tick(g, 6.0, x + txco, y + tyco, UpdateMode::Update);
        }
        if let Some(g) = &label_g {
            self.update_label(g, x, y + tyco, label_content, UpdateMode::Update);
            g.set_opacity(if is_outside { 0.0 } else { 1.0 });
        }
        if ctx.has_active_paint && !measured.contains(&sep_id) {
            measured.push(sep_id);
        }
    }

    fn sep_mut(&mut self, key: &String) -> &mut Separator {
        // NetMap has no get_mut: remove + re-add would move the entry, so mutate in place
        self.separators.get_mut(key).unwrap()
    }

    fn collect_orphan_separators(&mut self, measured: &[u32], ctx: &MeasureCtx, labeler: &Labeler) {
        let keys: Vec<String> = self.separators.iter().map(|(k, _)| k.clone()).collect();
        for k in keys {
            let sep = self.separators.get(&k).unwrap();
            if measured.contains(&sep.id) {
                continue;
            }
            let value = sep.value;
            let (sg, tg, lg) = (sep.separator.clone(), sep.tick.clone(), sep.label.clone());
            let (x, y) = if self.orientation == Orientation::X {
                (ctx.scale.to_pixels(value), ctx.yoo)
            } else {
                (ctx.xoo, ctx.scale.to_pixels(value))
            };
            if let Some(g) = &sg {
                self.update_separator(g, x + ctx.sxco, y + ctx.syco, ctx, UpdateMode::UpdateAndRemove);
            }
            if let Some(g) = &tg {
                self.update_tick(g, 6.0, x + ctx.txco, y + ctx.tyco, UpdateMode::UpdateAndRemove);
            }
            if let Some(g) = &lg {
                self.update_label(g, x, y + ctx.tyco, labeler.label(value - 1.0 + 1.0), UpdateMode::UpdateAndRemove);
            }
            self.separators.remove(&k);
        }
    }

    fn update_separator(&self, line: &Geom, x: f32, y: f32, ctx: &MeasureCtx, mode: UpdateMode) {
        if self.orientation == Orientation::X {
            line.set_x(x);
            line.set_x1(x);
            line.set_y(ctx.lyi);
            line.set_y1(ctx.lyj);
        } else {
            line.set_x(ctx.lxi);
            line.set_x1(ctx.lxj);
            line.set_y(y);
            line.set_y1(y);
        }
        set_update_mode(line, mode);
    }

    fn update_tick(&self, tick: &Geom, length: f32, x: f32, y: f32, mode: UpdateMode) {
        if self.orientation == Orientation::X {
            let lyi = y + self.size.1 * 0.5;
            let lyj = y - self.size.1 * 0.5;
            tick.set_x(x);
            tick.set_x1(x);
            tick.set_y(if self.position_start { lyj } else { lyi - length });
            tick.set_y1(if self.position_start { lyj + length } else { lyi });
        } else {
            let lxi = x + self.size.0 * 0.5;
            let lxj = x - self.size.0 * 0.5;
            tick.set_x(if self.position_start { lxi } else { lxj + length });
            tick.set_x1(if self.position_start { lxi - length } else { lxj });
            tick.set_y(y);
            tick.set_y1(y);
        }
        set_update_mode(tick, mode);
    }

    fn update_label(&self, label: &Geom, mut x: f32, y: f32, text: String, mode: UpdateMode) {
        // no rotation in this slice (LabelsRotation 0)
        label.with_label(|l| l.lines_alignment = Align::Start);
        if self.orientation == Orientation::Y {
            let end = self.position_start; // LabelsAlignment null: Start position -> Align.End
            if !end {
                x -= self.labels_desired_size.w * 0.5;
                label.with_label(|l| l.h_align = Align::Start);
            } else {
                x += self.labels_desired_size.w * 0.5;
                label.with_label(|l| l.h_align = Align::End);
            }
        }
        if self.orientation == Orientation::X {
            label.with_label(|l| l.h_align = Align::Middle);
        }
        let paint = self.labels_paint.clone();
        label.with_label(|l| {
            l.text = text;
            l.paint = paint;
        });
        label.set_text_size(self.text_size as f32);
        label.set_padding(self.padding);
        label.set_x(x);
        label.set_y(y);
        set_update_mode(label, mode);
    }
}

fn set_update_mode(g: &Geom, mode: UpdateMode) {
    match mode {
        UpdateMode::UpdateAndComplete => {
            g.set_opacity(0.0);
            g.complete_transition_all();
        }
        UpdateMode::UpdateAndRemove => {
            g.set_opacity(0.0);
            g.remove_on_completed.set(true);
        }
        UpdateMode::Update => g.set_opacity(1.0),
    }
}

struct MeasureCtx {
    scale: Scaler,
    actual_scale: Scaler,
    min: f64,
    max: f64,
    #[allow(dead_code)]
    step: f64,
    lxi: f32,
    lxj: f32,
    lyi: f32,
    lyj: f32,
    xoo: f32,
    yoo: f32,
    label_text_size: f32,
    has_active_paint: bool,
    txco: f32,
    tyco: f32,
    sxco: f32,
    syco: f32,
}

/// CoreAxis.EnumerateSeparators (no custom separators in this slice).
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

pub enum Labeler {
    Default,
    Named(Vec<String>),
}

impl Labeler {
    pub fn label(&self, v: f64) -> String {
        match self {
            Labeler::Default => format::default_label(v),
            Labeler::Named(labels) => {
                let index = v as i32; // (int)value truncates toward zero
                if index < 0 || index > labels.len() as i32 - 1 {
                    String::new()
                } else {
                    labels[index as usize].clone()
                }
            }
        }
    }
}

/// new TTextGeometry { Text, TextSize, Padding, Paint }.Measure(): an empty text measures (0, 0).
pub fn measure_label(text_: &str, size: f32, padding: Padding, _paint: &Rc<Paint>) -> (f32, f32) {
    if text_.is_empty() {
        return (0.0, 0.0);
    }
    let tf = text::default_typeface();
    let b = text::blob_array(text_, &tf, size, padding, f32::MAX);
    (b.width, b.height)
}

pub fn text_paint(c: crate::motion::Color) -> Rc<Paint> {
    let p = Paint::solid(c, 1.0);
    p.style.set(crate::drawing::STYLE_TEXT);
    p
}

pub fn stroke_paint(c: crate::motion::Color, w: f32) -> Rc<Paint> {
    let p = Paint::solid(c, w);
    p.style.set(crate::drawing::STYLE_STROKE);
    p
}

pub fn fill_paint(c: crate::motion::Color) -> Rc<Paint> {
    let p = Paint::solid(c, 1.0);
    p.style.set(crate::drawing::STYLE_FILL);
    p
}
