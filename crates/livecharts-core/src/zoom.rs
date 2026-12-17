//! Zooming and panning (CartesianChartEngine.Zoom, Pan, the zooming section, FitAllOnZoom, the pan bounce) and the
//! axes charts share (SharedAxes: CoreAxis.SharedWith's AppendLimits, GetLimits and SetLimits across charts).
//!
//! Single ownership: an axis lives in its chart. Two charts that share axes do not hold the same axis object, as
//! the C# charts do; the document owns the groups ([`SharedGroup`]), each shared axis carries its group and its place
//! in it ([`crate::axis::Axis::shared`]), and the engine lends a chart the other charts' members of its groups for one
//! call ([`Sibling`], borrowed from the chart table). ARCHITECTURE.md, "Shared axes", has the measure order.

use crate::axis::{validate_limits, Axis, Orientation, Scaler};
use crate::chart::{Bounds, CartesianView, ChartState};

/// A shared axis of another chart, lent to a chart for one engine call (ARCHITECTURE.md, "Shared axes").
pub struct Sibling<'a> {
    /// The group ([`SharedGroup::id`]) and the axis' place in it (SharedAxes.Set's order).
    pub group: u32,
    pub member: u16,
    /// The handle of the chart that owns the axis.
    pub chart: usize,
    pub axis: &'a mut Axis,
    /// The call changed the axis' limits through its properties (SetLimits with notify: its chart updates).
    pub changed: bool,
}

/// A group of shared axes (one SharedAxes.Set call), owned by the document.
#[derive(Default)]
pub struct SharedGroup {
    /// The group's id (engine-wide: an axis names its group by it).
    pub id: u32,
    /// The charts subscribed to the group's shared events (SubscribeSharedEvents' HashSet: the charts whose measure
    /// started with an axis of the group, in the order they first did). A chart's crosshairs and pointer leave are
    /// propagated to the others.
    pub charts: Vec<usize>,
}

/// An axis of a chart: X or Y, and its index.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct AxisRef {
    pub x: bool,
    pub i: usize,
}

impl AxisRef {
    pub fn get(self, v: &CartesianView) -> &Axis {
        if self.x {
            &v.x_axes[self.i]
        } else {
            &v.y_axes[self.i]
        }
    }
    pub fn get_mut(self, v: &mut CartesianView) -> &mut Axis {
        if self.x {
            &mut v.x_axes[self.i]
        } else {
            &mut v.y_axes[self.i]
        }
    }
}

/// Kernel.AxisLimit.
#[derive(Clone, Copy, Debug)]
pub struct AxisLimit {
    pub min: f64,
    pub max: f64,
    pub min_delta: f64,
    pub data_min: f64,
    pub data_max: f64,
    pub user_min: Option<f64>,
    pub user_max: Option<f64>,
}

/// A limit a call changed through an axis' properties (MinLimit, MaxLimit with notify): the axis' spec id, the
/// property and its new value. The engine raises a watched property's propertyChanged from it.
pub type LimitChange = (String, &'static str, Option<f64>);

/// The other axes of `r`'s group in its own chart, then nothing else (the siblings in other charts are lent).
fn own_members(v: &CartesianView, r: AxisRef) -> Vec<(u16, AxisRef)> {
    let Some((g, _)) = r.get(v).shared else { return Vec::new() };
    let mut out = Vec::new();
    for (x, axes) in [(true, &v.x_axes), (false, &v.y_axes)] {
        for (i, a) in axes.iter().enumerate() {
            let o = AxisRef { x, i };
            if o != r {
                if let Some((ag, m)) = a.shared {
                    if ag == g {
                        out.push((m, o));
                    }
                }
            }
        }
    }
    out
}

/// One axis of `r`'s group (CoreAxis.SharedWith, in SharedAxes.Set's order): one of the chart's own, or a lent one.
enum Member {
    Own(AxisRef),
    Lent(usize),
}

/// SharedWith of `r`: the other axes of its group, in the group's order.
fn shared_with(v: &CartesianView, siblings: &[Sibling], r: AxisRef) -> Vec<Member> {
    let Some((g, _)) = r.get(v).shared else { return Vec::new() };
    let mut all: Vec<(u16, Member)> = own_members(v, r).into_iter().map(|(m, o)| (m, Member::Own(o))).collect();
    for (k, s) in siblings.iter().enumerate() {
        if s.group == g {
            all.push((s.member, Member::Lent(k)));
        }
    }
    all.sort_by_key(|(m, _)| *m);
    all.into_iter().map(|(_, m)| m).collect()
}

/// CartesianChartEngine.AppendLimits for one axis. A chart writes only its own axes; the shared axes read each
/// other's last own range in [`union_shared_bounds`].
pub fn append_limits(v: &mut CartesianView, r: AxisRef, data: &Bounds, visible: &Bounds) {
    let a = r.get_mut(v);
    a.data_bounds.append_bounds(data);
    a.visible_data_bounds.append_bounds(visible);
}

/// CartesianChartEngine.MarkSlots: the axis holds slots.
pub fn mark_slots(v: &mut CartesianView, r: AxisRef) {
    r.get_mut(v).data_bounds.holds_slots = true;
}

/// CartesianChartEngine.UnionSharedBounds: keeps the bounds of this chart's data on a shared axis and appends the
/// last own bounds of the axes it is shared with. Returns whether this chart's own bounds changed since its last
/// measure.
pub fn union_shared_bounds(v: &mut CartesianView, siblings: &[Sibling], r: AxisRef) -> bool {
    let a = r.get_mut(v);
    if a.shared.is_none() {
        return false;
    }
    let own = a.data_bounds;
    let own_visible = a.visible_data_bounds;
    let changed = !same_bounds(a.own_data_bounds.as_ref(), &own)
        || !same_bounds(a.own_visible_data_bounds.as_ref(), &own_visible);
    a.own_data_bounds = Some(own);
    a.own_visible_data_bounds = Some(own_visible);
    for m in shared_with(v, siblings, r) {
        let s = match m {
            Member::Own(o) => o.get(v),
            Member::Lent(k) => &*siblings[k].axis,
        };
        let (shared, shared_visible) = (s.own_data_bounds, s.own_visible_data_bounds);
        let a = r.get_mut(v);
        if let Some(b) = shared.filter(|b| !b.is_empty) {
            a.data_bounds.append_bounds(&b);
        }
        if let Some(b) = shared_visible.filter(|b| !b.is_empty) {
            a.visible_data_bounds.append_bounds(&b);
        }
    }
    changed
}

/// CartesianChartEngine.AreSameBounds.
fn same_bounds(a: Option<&Bounds>, b: &Bounds) -> bool {
    a.is_some_and(|a| {
        a.is_empty == b.is_empty
            && a.min == b.min
            && a.max == b.max
            && a.min_delta == b.min_delta
            && a.padding_min == b.padding_min
            && a.padding_max == b.padding_max
            && a.requested_geometry_size == b.requested_geometry_size
            && a.holds_slots == b.holds_slots
    })
}

/// CoreAxis.GetLimits: the axis' limits (MinLimit ?? DataBounds.Min...), widened by the axes it shares them with.
pub fn get_limits(v: &CartesianView, siblings: &[Sibling], r: AxisRef) -> AxisLimit {
    let a = r.get(v);
    let mut max = a.max_limit.unwrap_or(a.data_bounds.max);
    let mut min = a.min_limit.unwrap_or(a.data_bounds.min);
    validate_limits(&mut min, &mut max, a.min_step);
    let mut maxd = a.data_bounds.max;
    let mut mind = a.data_bounds.min;
    let mut min_zoom_delta = a.min_zoom_delta.unwrap_or(a.data_bounds.min_delta * 3.0);
    let mut user_min = a.user_min_limit;
    let mut user_max = a.user_max_limit;
    for m in shared_with(v, siblings, r) {
        let o = match m {
            Member::Own(o) => o.get(v),
            Member::Lent(k) => &*siblings[k].axis,
        };
        let max_i = o.max_limit.unwrap_or(o.data_bounds.max);
        let min_i = o.min_limit.unwrap_or(o.data_bounds.min);
        if max_i > max {
            max = max_i;
        }
        if min_i < min {
            min = min_i;
        }
        if o.data_bounds.max > maxd {
            maxd = o.data_bounds.max;
        }
        if o.data_bounds.min < mind {
            mind = o.data_bounds.min;
        }
        // the widest pin wins: the smallest user MinLimit, the largest user MaxLimit
        if let Some(u) = o.user_min_limit {
            if user_min.is_none_or(|x| u < x) {
                user_min = Some(u);
            }
        }
        if let Some(u) = o.user_max_limit {
            if user_max.is_none_or(|x| u > x) {
                user_max = Some(u);
            }
        }
    }
    if min_zoom_delta.is_infinite() {
        // the chart's data is empty: the limits are the known bounds
        min_zoom_delta = max - min;
        mind = min;
        maxd = max;
    }
    AxisLimit { min, max, min_delta: min_zoom_delta, data_min: mind, data_max: maxd, user_min, user_max }
}

/// CoreAxis.SetLimits for one axis, without the shared ones: with `notify`, through the MinLimit and MaxLimit
/// properties (NaN is null, an equal value changes nothing; the engine is setting them, so the user's pins stay);
/// otherwise the fields themselves. Returns whether a property changed (the axis' chart then updates).
fn set_axis_limits(a: &mut Axis, min: f64, max: f64, notify: bool, changes: &mut Vec<LimitChange>) -> bool {
    if !notify {
        a.min_limit = Some(min);
        a.max_limit = Some(max);
        return false;
    }
    let mut changed = false;
    let filter = |x: f64| if x.is_nan() { None } else { Some(x) };
    for (slot, value, name) in
        [(&mut a.min_limit, filter(min), "minLimit"), (&mut a.max_limit, filter(max), "maxLimit")]
    {
        if *slot != value {
            *slot = value;
            changed = true;
            if let Some(id) = &a.spec_id {
                changes.push((id.clone(), name, value));
            }
        }
    }
    changed
}

/// CoreAxis.SetLimits (step -1, the engine's calls): the axes it shares them with first (SharedWith's order),
/// then the axis. Returns whether one of the chart's own axes changed (the chart updates); a lent axis that
/// changed is flagged ([`Sibling::changed`]).
pub fn set_limits(
    v: &mut CartesianView,
    siblings: &mut [Sibling],
    r: AxisRef,
    min: f64,
    max: f64,
    notify: bool,
    changes: &mut Vec<LimitChange>,
) -> bool {
    let mut own = false;
    if r.get(v).shared.is_some() {
        for m in shared_with(v, siblings, r) {
            match m {
                Member::Own(o) => own |= set_axis_limits(o.get_mut(v), min, max, notify, changes),
                Member::Lent(k) => {
                    let s = &mut siblings[k];
                    s.changed |= set_axis_limits(s.axis, min, max, notify, changes);
                }
            }
        }
    }
    own | set_axis_limits(r.get_mut(v), min, max, notify, changes)
}

/// The axes of a cartesian chart, X first.
pub fn axes(v: &CartesianView) -> impl Iterator<Item = AxisRef> {
    let (nx, ny) = (v.x_axes.len(), v.y_axes.len());
    (0..nx).map(|i| AxisRef { x: true, i }).chain((0..ny).map(|i| AxisRef { x: false, i }))
}

/// GetThreshold: the bouncing distance (a share of the draw margin) in chart values.
fn threshold(st: &ChartState, a: &Axis, scale: &Scaler) -> f64 {
    let px = if a.orientation == Orientation::X {
        st.draw_margin_size.0 as f64 * a.bouncing_distance
    } else {
        st.draw_margin_size.1 as f64 * a.bouncing_distance
    };
    (scale.to_chart_values(px) - scale.to_chart_values(0.0)).abs()
}

/// GetGeometryOffset: the requested geometry size in chart values.
fn geometry_offset(a: &Axis, scale: &Scaler) -> f64 {
    (scale.to_chart_values(a.data_bounds.requested_geometry_size) - scale.to_chart_values(0.0)).abs()
}

/// ZoomDirection.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum ZoomDirection {
    ZoomIn,
    ZoomOut,
    DefinedByScaleFactor,
}

/// What a zooming or panning call touches: the chart's state, its cartesian view, the lent axes, the limits it
/// changed. `updated` is set when one of the chart's own axes changed (its update is requested).
pub struct Gesture<'a, 'b> {
    pub st: &'a ChartState,
    pub v: &'a mut CartesianView,
    pub siblings: &'a mut [Sibling<'b>],
    pub changes: &'a mut Vec<LimitChange>,
    pub updated: bool,
}

impl Gesture<'_, '_> {
    fn set_limits(&mut self, r: AxisRef, min: f64, max: f64) {
        // ICartesianAxis.SetLimits' defaults: propagate to the shared axes, notify
        self.updated |= set_limits(self.v, self.siblings, r, min, max, true, self.changes);
    }

    /// CartesianChartEngine.ZoomAxis. `speed` is the chart's _zoomingSpeed (the view's ZoomingSpeed at the last
    /// measure).
    pub fn zoom_axis(
        &mut self,
        r: AxisRef,
        flags: u8,
        pivot: f32,
        mut direction: ZoomDirection,
        scale_factor: Option<f64>,
        speed: f64,
    ) {
        let fits = flags & crate::chart::ZOOM_NO_FIT == 0;
        // _zoomingSpeed limited to 0.1..0.95 (NaN stays NaN, as the C# conditionals leave it)
        let speed = speed.clamp(0.1, 0.95);
        let speed = 1.0 - speed;
        let mut m = if direction == ZoomDirection::ZoomIn { speed } else { 1.0 / speed };
        let scale = r.get(self.v).next_scaler(self.st);
        let limits = get_limits(self.v, self.siblings, r);
        let (max, min) = (limits.max, limits.min);
        let l = max - min;
        if let Some(f) = scale_factor {
            // a pinch: the factor sets the new length (l * (2 - f)), and the range is scaled around the pivot
            // (the fingers) as the wheel does around the pointer
            let delta = 1.0 - f;
            direction = if delta < 0.0 { ZoomDirection::ZoomIn } else { ZoomDirection::ZoomOut };
            m = 1.0 + delta;
            if m <= 0.0 {
                return;
            }
        }
        // the linear scaler (the only one in the spec): value ratios are pixel ratios
        let pivot_value = scale.to_chart_values(pivot as f64);
        let r_min = (pivot_value - min) / l;
        let target = l * m;
        let mut mint = pivot_value - target * r_min;
        let mut maxt = pivot_value + target * (1.0 - r_min);
        if direction == ZoomDirection::ZoomIn {
            if maxt - mint < limits.min_delta {
                return;
            }
        } else {
            let a = r.get(self.v);
            let threshold = threshold(self.st, a, &scale);
            // the outer rail: the user's pins when they are wider than the data (#2159)
            let outer_min = limits.user_min.map(|u| u.min(limits.data_min)).unwrap_or(limits.data_min);
            let outer_max = limits.user_max.map(|u| u.max(limits.data_max)).unwrap_or(limits.data_max);
            if fits && mint < outer_min - threshold {
                mint = outer_min - threshold;
            }
            if fits && maxt > outer_max + threshold {
                maxt = outer_max + threshold;
            }
        }
        if maxt < mint {
            std::mem::swap(&mut maxt, &mut mint);
        }
        self.set_limits(r, mint, maxt);
    }

    /// FitAllOnZoom (the zoom's debounced action), for one axis.
    pub fn fit(&mut self, r: AxisRef) {
        let a = r.get(self.v);
        let scale = a.next_scaler(self.st);
        let offset = geometry_offset(a, &scale);
        let limits = get_limits(self.v, self.siblings, r);
        let a = r.get(self.v);
        let mut min = a.min_limit.unwrap_or(limits.data_min);
        let mut max = a.max_limit.unwrap_or(limits.data_max);
        let outer_min = limits.user_min.map(|u| u.min(limits.data_min)).unwrap_or(limits.data_min);
        let outer_max = limits.user_max.map(|u| u.max(limits.data_max)).unwrap_or(limits.data_max);
        if min < outer_min {
            min = outer_min - offset;
        }
        if max > outer_max {
            max = outer_max + offset;
        }
        self.set_limits(r, min, max);
    }

    /// CartesianChartEngine.PanAxis.
    pub fn pan_axis(&mut self, r: AxisRef, flags: u8, delta: f32, thresholded: bool) {
        let a = r.get(self.v);
        let scale = a.next_scaler(self.st);
        let fits = flags & crate::chart::ZOOM_NO_FIT == 0;
        let delta_value = scale.to_chart_values(0.0) - scale.to_chart_values(delta as f64);
        let limits = get_limits(self.v, self.siblings, r);
        let a = r.get(self.v);
        let length = limits.max - limits.min;
        let mut max = limits.max + delta_value;
        let mut min = limits.min + delta_value;
        let threshold = if thresholded { threshold(self.st, a, &scale) } else { 0.0 };
        if fits && min < limits.data_min {
            let thresholded_min = if min < limits.data_min - threshold { limits.data_min - threshold } else { min };
            let offset = geometry_offset(a, &scale);
            min = thresholded_min - offset;
            max = thresholded_min - offset + length;
        }
        if fits && max > limits.data_max {
            let thresholded_max = if max > limits.data_max + threshold { limits.data_max + threshold } else { max };
            let offset = geometry_offset(a, &scale);
            max = thresholded_max + offset;
            min = thresholded_max + offset - length;
        }
        self.set_limits(r, min, max);
    }

    /// CartesianChartEngine.ZoomAxisBySection: the section's start and end, in pixels, become the limits.
    pub fn zoom_axis_by_section(&mut self, r: AxisRef, start: f32, end: f32) {
        let a = r.get(self.v);
        let scaler = a.next_scaler(self.st);
        let i = scaler.to_chart_values(start as f64);
        let j = scaler.to_chart_values(end as f64);
        let (mut max, mut min) = if i > j { (i, j) } else { (j, i) };
        if max > a.max_limit.unwrap_or(f64::MAX) {
            max = a.max_limit.unwrap_or(f64::MAX);
        }
        if min < a.min_limit.unwrap_or(f64::MIN) {
            min = a.min_limit.unwrap_or(f64::MIN);
        }
        let min_delta = a.min_zoom_delta.unwrap_or(a.data_bounds.min_delta * 3.0);
        if max - min > min_delta {
            self.set_limits(r, min, max);
        } else if let (Some(amax), Some(amin)) = (a.max_limit, a.min_limit) {
            let d = max - min;
            let ad = amax - amin;
            let c = (ad - d) * 0.5;
            self.set_limits(r, min - c, max + c);
        }
    }
}

/// SharedAxes.MatchAxesScreenDataRatio's DrawMarginDefined handler: the axis with the larger data range keeps its
/// limits, the other gets the same pixels per unit of data around its middle (SetLimits without notifying).
pub fn match_screen_data_ratio(
    st: &ChartState,
    v: &mut CartesianView,
    siblings: &mut [Sibling],
    changes: &mut Vec<LimitChange>,
) -> Result<(), String> {
    if v.x_axes.len() > 1 || v.y_axes.len() > 1 {
        return Err("MatchAxesScreenDataRatio only supports one axis for both X and Y.".into());
    }
    let (w, h) = st.draw_margin_size;
    let (xr, yr) = (AxisRef { x: true, i: 0 }, AxisRef { x: false, i: 0 });
    let (x, y) = (xr.get(v), yr.get(v));
    let is_first_scale =
        x.min_limit.is_none() && x.max_limit.is_none() && y.min_limit.is_none() && y.max_limit.is_none();
    let is_x_source = if is_first_scale { w < h } else { x.data_bounds.delta() > y.data_bounds.delta() };
    let (source, target, source_dim, target_dim) = if is_x_source { (xr, yr, w, h) } else { (yr, xr, h, w) };
    let s = source.get(v);
    let mut min = s.min_limit.unwrap_or(s.data_bounds.min);
    let mut max = s.max_limit.unwrap_or(s.data_bounds.max);
    validate_limits(&mut min, &mut max, s.min_step);
    set_limits(v, siblings, source, min, max, false, changes);
    // float / double: the ratio is a double
    let ratio = source_dim as f64 / (max - min);
    let target_delta = target_dim as f64 / ratio;
    let t = target.get(v);
    let mid = (t.min_limit.unwrap_or(t.data_bounds.min) + t.max_limit.unwrap_or(t.data_bounds.max)) * 0.5f32 as f64;
    set_limits(
        v,
        siblings,
        target,
        mid - 0.5f32 as f64 * target_delta,
        mid + 0.5f32 as f64 * target_delta,
        false,
        changes,
    );
    Ok(())
}
