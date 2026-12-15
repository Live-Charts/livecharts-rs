//! Pies and gauges: CorePieSeries (PieSeries, the solid gauges' rings and backgrounds), DataFactory.GetPieBounds,
//! SeriesContext.GetPieOuterLabelsSpace and the pie chart view (IPieChartView: rotation, angle, min and max).

use crate::chart::{Bounds, ChartState};
use crate::drawing::{Align, DProp, Kind, ZONE_NO_CLIP};
use crate::hover::{Area, SemicircleArea};
use crate::motion::Color;
use crate::scene::Scene;
use crate::series::{Cleanup, EntityId, PointId, Series, SeriesContext};
use crate::template::Template;

/// PolarLabelsPosition (the pie series' DataLabelsPosition).
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum PolarPosition {
    Middle,
    ChartCenter,
    End,
    Start,
    Outer,
}

impl PolarPosition {
    /// Enum.Parse, case-insensitive.
    pub fn parse(s: &str) -> Option<PolarPosition> {
        Some(match s.to_ascii_lowercase().as_str() {
            "middle" => PolarPosition::Middle,
            "chartcenter" => PolarPosition::ChartCenter,
            "end" => PolarPosition::End,
            "start" => PolarPosition::Start,
            "outer" => PolarPosition::Outer,
            _ => return None,
        })
    }
}

/// RadialAlignment.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum RadialAlign {
    Outer,
    Center,
    Inner,
}

impl RadialAlign {
    pub fn parse(s: &str) -> Option<RadialAlign> {
        Some(match s.to_ascii_lowercase().as_str() {
            "outer" => RadialAlign::Outer,
            "center" => RadialAlign::Center,
            "inner" => RadialAlign::Inner,
            _ => return None,
        })
    }
}

/// CorePieSeries' properties (and the gauge flags of its SeriesProperties).
pub struct PieProps {
    /// SeriesProperties.Gauge.
    pub gauge: bool,
    /// SeriesProperties.GaugeFill.
    pub gauge_fill: bool,
    pub pushout: f64,
    pub inner_radius: f64,
    pub outer_radius_offset: f64,
    pub hover_pushout: f64,
    pub relative_inner_radius: f64,
    pub relative_outer_radius: f64,
    pub max_radial_column_width: f64,
    pub radial_align: RadialAlign,
    pub corner_radius: f64,
    pub inverted_corner_radius: bool,
    pub is_fill_series: bool,
    pub is_relative_to_min_value: bool,
    /// DataLabelsPosition (PolarLabelsPosition).
    pub labels_position: PolarPosition,
    /// ToolTipLabelFormatter (the spec's template).
    pub tooltip_formatter: Option<Template>,
    /// A gauge ring's ObservableValue (the oracle's "gaugeValue"): the series' values hold it at the ring's slot
    /// (an angular gauge's section: its only value).
    pub ring: Option<EntityId>,
    /// An angular gauge section (its value is not slotted among the rings).
    pub angular: bool,
    /// Series.AnimationsSpeed (milliseconds; None: the chart's animation, GetAnimation).
    pub animations_speed: Option<i64>,
}

impl Default for PieProps {
    fn default() -> Self {
        PieProps {
            gauge: false,
            gauge_fill: false,
            pushout: 0.0,
            inner_radius: 0.0,
            outer_radius_offset: 0.0,
            hover_pushout: 20.0,
            relative_inner_radius: 0.0,
            relative_outer_radius: 0.0,
            max_radial_column_width: f64::MAX,
            radial_align: RadialAlign::Outer,
            corner_radius: 0.0,
            inverted_corner_radius: false,
            is_fill_series: false,
            is_relative_to_min_value: false,
            labels_position: PolarPosition::Middle,
            tooltip_formatter: None,
            ring: None,
            angular: false,
            animations_speed: None,
        }
    }
}

impl PieProps {
    /// The gauge bits of the series' properties (part of its stacker's key).
    pub fn flags(&self) -> u8 {
        self.gauge as u8 | (self.gauge_fill as u8) << 1
    }
}

/// IPieChartView's properties and PieChartEngine's bounds.
pub struct PieView {
    pub initial_rotation: f64,
    pub max_angle: f64,
    pub min_value: f64,
    /// NaN: the total of the stacked values.
    pub max_value: f64,
    pub is_clockwise: bool,
    pub value_bounds: Bounds,
    pub index_bounds: Bounds,
    pub pushout_bounds: Bounds,
}

impl Default for PieView {
    fn default() -> Self {
        PieView {
            initial_rotation: 0.0,
            max_angle: 360.0,
            min_value: 0.0,
            max_value: f64::NAN,
            is_clockwise: true,
            value_bounds: Bounds::new(),
            index_bounds: Bounds::new(),
            pushout_bounds: Bounds::new(),
        }
    }
}

/// Math.Min(double, double): NaN wins.
fn min(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else if a < b {
        a
    } else {
        b
    }
}

/// PieMeasureContext.
struct Ctx {
    cx: f32,
    cy: f32,
    min_dimension: f32,
    inner_radius: f32,
    pushout: f32,
    relative_inner_radius: f32,
    relative_outer_radius: f32,
    corner_radius: f32,
    initial_rotation: f32,
    complete_angle: f32,
    start_value: f64,
    chart_total: Option<f64>,
    is_clockwise: bool,
    slice_count: i32,
    is_first_draw: bool,
    draw_location: (f32, f32),
    draw_margin_size: (f32, f32),
    data_labels_size: f32,
    animation: crate::motion::Anim,
}

/// PieLayout.
struct Layout {
    x: f32,
    y: f32,
    width: f32,
    start_angle: f32,
    sweep_angle: f32,
    outer_radius: f32,
}

impl Series {
    /// The pie series constructors: PieSeries, the oracle's "gauge" (a gauge PieSeries) and "gaugeBackground"
    /// (a gauge-fill PieSeries: zIndex -1, a fill series, not in the legend).
    pub(crate) fn pie_init(&mut self, type_name: &str) {
        match type_name {
            "gauge" => self.pie_mut().gauge = true,
            "angularGauge" => {
                // Ext.Gauges: new GaugeSeries(isGauge: true) { HoverPushout = 0, IsHoverable = false,
                // DataLabelsPaint = null, AnimationsSpeed = TimeSpan.Zero, IsRelativeToMinValue = true }
                let p = self.pie_mut();
                p.gauge = true;
                p.angular = true;
                p.hover_pushout = 0.0;
                p.animations_speed = Some(0);
                p.is_relative_to_min_value = true;
                self.is_hoverable = false;
                self.data_labels_paint = None;
                self.show_data_labels = false;
                self.user_set.extend([
                    "hoverPushout",
                    "isHoverable",
                    "dataLabelsPaint",
                    "animationsSpeed",
                    "isRelativeToMinValue",
                ]);
            }
            "gaugeBackground" => {
                self.pie_mut().gauge = true;
                self.pie_mut().gauge_fill = true;
                self.zindex = -1.0;
                self.pie_mut().is_fill_series = true;
                self.is_visible_at_legend = false;
                self.user_set.extend(["zIndex", "isFillSeries", "isVisibleAtLegend"]);
            }
            _ => {}
        }
    }

    /// The theme's pie rule, or its gauge or gauge fill rule.
    pub(crate) fn apply_pie_theme(&mut self, sc: &mut Scene, palette: Color) {
        use crate::states::{Prop, State, Value};
        if self.pie().gauge_fill {
            if self.can_set("fill") {
                self.fill = Some(crate::axis::fill_paint(sc, Color::rgba(30, 30, 30, 10)));
            }
            return;
        }
        if self.can_set("stroke") {
            self.stroke = None;
        }
        if self.can_set("fill") {
            self.fill = Some(crate::axis::fill_paint(sc, palette));
        }
        if self.pie().gauge {
            if self.can_set("dataLabelsPosition") {
                self.pie_mut().labels_position = PolarPosition::ChartCenter;
            }
            if self.can_set("dataLabelsPaint") {
                // the setter: a paint shows the labels
                self.data_labels_paint = Some(crate::axis::text_paint(sc, Color::rgb(70, 70, 70)));
                self.show_data_labels = true;
            }
            if self.can_set("cornerRadius") {
                self.pie_mut().corner_radius = 8.0;
            }
            return;
        }
        if self.show_data_labels && self.can_set("dataLabelsPaint") {
            let c = if self.pie().labels_position == PolarPosition::Outer {
                Color::rgb(45, 45, 45)
            } else {
                Color::rgb(245, 245, 245)
            };
            self.data_labels_paint = Some(crate::axis::text_paint(sc, c));
        }
        self.visual_states.has_state(State {
            name: "Hover".into(),
            setters: vec![
                (Prop::PushOut, Value::F32(self.pie().hover_pushout as f32)),
                (Prop::Opacity, Value::F32(0.8)),
            ],
            internal: true,
        });
    }

    /// DataFactory.GetPieBounds: (primary, secondary, tertiary); every value is stacked, the tertiary bounds are
    /// the pushout to reserve (none for a gauge).
    pub(crate) fn get_pie_bounds(
        &mut self,
        st: &mut ChartState,
        ctx: &mut SeriesContext,
        index: usize,
    ) -> (Bounds, Bounds, Bounds) {
        let pos = ctx.stack_position(index, self);
        let key = self.stack_key();
        let reservation = if self.pie().gauge {
            0.0
        } else if self.pie().pushout > self.pie().hover_pushout {
            self.pie().pushout
        } else {
            self.pie().hover_pushout
        };
        let (mut pri, mut sec, mut ter) = (Bounds::new(), Bounds::new(), Bounds::new());
        let mut has_data = false;
        let mut fetched = std::mem::take(&mut self.scratch.fetched);
        self.fetch_into(&mut st.scene.points, st.scene.time.now_ticks(), &mut fetched);
        for &p in fetched.iter() {
            let p = &st.scene.points[p];
            if p.empty {
                continue;
            }
            ctx.stacker_mut(key).stack_point(p, pos);
            pri.append_value(p.y);
            sec.append_value(p.x);
            ter.append_value(reservation);
            has_data = true;
        }
        self.scratch.fetched = fetched;
        if !has_data {
            pri.append_value(0.0);
            sec.append_value(0.0);
            ter.append_value(0.0);
        }
        (pri, sec, ter)
    }

    /// One series' part of SeriesContext.GetPieOuterLabelsSpace: the largest diagonal of its outer labels, times
    /// 1.5 (the stacked values read by the labels are built on the way).
    pub(crate) fn pie_outer_label_space(
        &mut self,
        st: &mut ChartState,
        ctx: &SeriesContext,
        index: usize,
        mut space: f32,
    ) -> f32 {
        let Some(paint) = self.data_labels_paint else { return space };
        if self.pie().labels_position != PolarPosition::Outer {
            return space;
        }
        let Some((stacker, pos)) = ctx.stacker_at(index, self) else { return space };
        let r = self.data_labels_rotation as f32;
        let sc = &mut st.scene;
        let label = sc.geom(Kind::Label);
        sc.geoms[label].set_rotate(r);
        let mut fetched = std::mem::take(&mut self.scratch.fetched);
        self.fetch_into(&mut sc.points, sc.time.now_ticks(), &mut fetched);
        for &pid in fetched.iter() {
            stacker.get_stack(&mut sc.points[pid], pos);
            let text = self.data_label_text(&sc.points[pid], sc.time.now_ticks());
            let lm = &mut sc.geoms[label];
            lm.label_mut().text = text;
            lm.set_text_size(self.data_labels_size as f32);
            lm.set_padding(self.data_labels_padding);
            lm.set_rotate(r);
            sc.set_fill(label, Some(paint));
            let (w, h) = sc.measure(label);
            let d = 1.5f32 * ((w as f64).powf(2.0) + (h as f64).powf(2.0)).sqrt() as f32;
            if d > space {
                space = d;
            }
        }
        self.scratch.fetched = fetched;
        space
    }

    /// CorePieSeries.Invalidate (BeginMeasure, the slices, their labels, the collection of the points left).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn invalidate_pie(
        &mut self,
        st: &mut ChartState,
        ctx: &SeriesContext,
        index: usize,
        view: &PieView,
        outer_labels_space: f32,
        is_first_draw: bool,
    ) {
        // Series.GetAnimation: the chart's, or the series' speed with the chart's easing
        let animation = match self.pie().animations_speed {
            None => st.animation,
            Some(ms) => crate::motion::Anim { duration: ms, easing: st.animation.easing },
        };
        let mut fetched = std::mem::take(&mut self.scratch.fetched);
        self.fetch_into(&mut st.scene.points, st.scene.time.now_ticks(), &mut fetched);
        let slice_count = fetched.len() as i32;

        // BeginMeasure
        let (dl, dms) = (st.draw_margin_location, st.draw_margin_size);
        let mut min_dimension = if dms.0 < dms.1 { dms.0 } else { dms.1 };
        let max_pushout = view.pushout_bounds.max as f32;
        let inner_radius = self.pie().inner_radius as f32;
        let stroke_thickness = self.stroke.map(|p| st.scene.paints[p].stroke_thickness.to_value()).unwrap_or(0.0);
        min_dimension = min_dimension - stroke_thickness * 2.0 - max_pushout * 2.0;
        min_dimension -= outer_labels_space;
        min_dimension -= self.pie().outer_radius_offset as f32;
        let stacked_inner_radius0 = inner_radius;
        let mut relative_inner_radius = self.pie().relative_inner_radius as f32;
        let mut relative_outer_radius = self.pie().relative_outer_radius as f32;
        let max_radial_width = self.pie().max_radial_column_width as f32;
        let mdc = min_dimension;
        let wc = mdc
            - (mdc - 2.0 * inner_radius) * (slice_count - 1) as f32 / slice_count as f32
            - relative_outer_radius * 2.0;
        if wc * 0.5 - stacked_inner_radius0 > max_radial_width {
            let dw = wc * 0.5 - stacked_inner_radius0 - max_radial_width;
            match self.pie().radial_align {
                RadialAlign::Outer => {
                    relative_outer_radius = 0.0;
                    relative_inner_radius = dw;
                }
                RadialAlign::Center => {
                    relative_outer_radius = dw * 0.5;
                    relative_inner_radius = dw * 0.5;
                }
                RadialAlign::Inner => {
                    relative_outer_radius = dw;
                    relative_inner_radius = 0.0;
                }
            }
        }
        let (stacker, pos) = ctx.stacker_at(index, self).expect("Unexpected null stacker");
        let c = Ctx {
            cx: dl.0 + dms.0 * 0.5,
            cy: dl.1 + dms.1 * 0.5,
            min_dimension,
            inner_radius,
            pushout: self.pie().pushout as f32,
            relative_inner_radius,
            relative_outer_radius,
            corner_radius: self.pie().corner_radius as f32,
            initial_rotation: view.initial_rotation.trunc() as f32,
            complete_angle: view.max_angle as f32,
            start_value: view.min_value,
            chart_total: if view.max_value.is_nan() { None } else { Some(view.max_value) },
            is_clockwise: view.is_clockwise,
            slice_count,
            is_first_draw,
            draw_location: dl,
            draw_margin_size: dms,
            data_labels_size: self.data_labels_size as f32,
            animation,
        };
        let mut cleanup = Cleanup::for_points(&self.ever_fetched, &mut st.scene.points);

        // InitializePaints
        let actual_zindex = if self.zindex == 0.0 { self.series_id as f64 } else { self.zindex };
        self.initialize_fill_and_stroke(st, actual_zindex);
        let labels_paint = if self.show_data_labels { self.data_labels_paint } else { None };
        if let Some(p) = labels_paint {
            // PieSeriesDataLabelsBaseZIndex + actual + SeriesGeometryFillZIndexOffset, in the default zone
            st.scene.paints[p].zindex = 1000.0 + actual_zindex + 0.3;
            st.canvas.add_task(p, ZONE_NO_CLIP);
        }

        // the tangent / cotangent flags of DataLabelsRotation
        let mut r = self.data_labels_rotation as f32;
        let (mut is_tangent, mut is_cotangent) = (false, false);
        const TANGENT: i32 = 1 << 25;
        const COTANGENT: i32 = 1 << 26;
        if (r as i32) & TANGENT != 0 {
            r -= TANGENT as f32;
            is_tangent = true;
        }
        if (r as i32) & COTANGENT != 0 {
            r -= COTANGENT as f32;
            is_cotangent = true;
        }

        let sc = &mut st.scene;
        let mut stacked_inner_radius = c.inner_radius;
        let mut i = 1i32;
        let n = fetched.len() as i32;
        for &pid in fetched.iter() {
            let point = &mut sc.points[pid];
            if point.empty || !self.is_visible {
                // CollapseEmptyVisual
                if let Some(v) = point.visual.take() {
                    let vm = &mut sc.geoms[v];
                    vm.dset(DProp::CenterX, c.cx);
                    vm.dset(DProp::CenterY, c.cy);
                    vm.set_x(c.cx);
                    vm.set_y(c.cy);
                    vm.set_width(0.0);
                    vm.set_height(0.0);
                    vm.dset(DProp::SweepAngle, 0.0);
                    vm.dset(DProp::StartAngle, c.initial_rotation);
                    vm.dset(DProp::PushOut, 0.0);
                    vm.dset(DProp::InnerRadius, 0.0);
                    vm.dset(DProp::CornerRadius, 0.0);
                    vm.remove_on_completed = true;
                }
                if let Some(l) = point.label.take() {
                    let lm = &mut sc.geoms[l];
                    lm.set_x(c.cx);
                    lm.set_y(c.cy);
                    lm.set_opacity(0.0);
                    lm.remove_on_completed = true;
                }
                cleanup.clean(point);
                // the next visible slice does not pile up on an invisible one
                let md2 = c.min_dimension;
                let w2 = md2 - (md2 - 2.0 * c.inner_radius) * (n - i) as f32 / n as f32 - c.relative_outer_radius * 2.0;
                stacked_inner_radius = (w2 + c.relative_outer_radius * 2.0) * 0.5;
                i += 1;
                continue;
            }
            // the slice's start before the layout (the animation's source of a slice added later)
            let sv = stacker.get_stack(point, pos);
            let (stacked_value, value) = (sv.start, point.y);
            let total = c.chart_total.unwrap_or(sv.total);
            let ca = c.complete_angle as f64;
            let raw_start = if total == 0.0 {
                0.0
            } else if self.pie().is_relative_to_min_value {
                let h = total - c.start_value;
                let mut rs = min(stacked_value, h) / h * ca;
                if !c.is_clockwise {
                    rs = ca - rs - (min(stacked_value + value, h) / h * ca - rs);
                }
                rs
            } else {
                let mut rs = min(stacked_value, total) / total * ca;
                if !c.is_clockwise {
                    let h = total - c.start_value;
                    let h1 = min(stacked_value + value, total) - c.start_value;
                    rs = ca - rs - (h1 / h * ca - rs);
                }
                rs
            };

            // EnsureVisualForPoint
            let visual = match point.visual {
                Some(v) => v,
                None => {
                    let v = sc.geom(Kind::Doughnut);
                    let vm = &mut sc.geoms[v];
                    vm.dset(DProp::CenterX, c.cx);
                    vm.dset(DProp::CenterY, c.cy);
                    vm.set_x(c.cx);
                    vm.set_y(c.cy);
                    vm.set_width(0.0);
                    vm.set_height(0.0);
                    let start =
                        if c.is_first_draw { c.initial_rotation as f64 } else { raw_start + c.initial_rotation as f64 };
                    vm.dset(DProp::StartAngle, start as f32);
                    vm.dset(DProp::SweepAngle, 0.0);
                    vm.dset(DProp::PushOut, 0.0);
                    vm.dset(DProp::InnerRadius, 0.0);
                    vm.dset(DProp::CornerRadius, 0.0);
                    sc.points[pid].visual = Some(v);
                    // OnPointCreated: SetDefaultPointTransitions (none for a fill series; a gauge animates its
                    // angles only)
                    if !self.pie().is_fill_series {
                        if self.pie().gauge {
                            sc.geoms[v].animate_angles(animation);
                        } else {
                            sc.animate_all(v, animation);
                        }
                    }
                    let id = sc.points[pid].id;
                    self.ever_fetched.add(id, pid);
                    v
                }
            };
            if let Some(f) = self.fill {
                sc.paints[f].add_geometry(visual);
            }
            if let Some(s) = self.stroke {
                sc.paints[s].add_geometry(visual);
            }
            stacked_inner_radius += c.relative_inner_radius;

            // MeasurePieLayout
            let sv = stacker.get_stack(&mut sc.points[pid], pos);
            let stacked_value = sv.start;
            let total = c.chart_total.unwrap_or(sv.total);
            let (mut start, mut sweep);
            if total == 0.0 {
                start = 0.0;
                sweep = 0.0;
            } else if self.pie().is_relative_to_min_value {
                let h = total - c.start_value;
                let clamped_stacked = min(stacked_value, h);
                let clamped_top = min(stacked_value + value, h);
                start = clamped_stacked / h * ca;
                sweep = clamped_top / h * ca - start;
                if !c.is_clockwise {
                    start = ca - start - sweep;
                }
            } else {
                let clamped_stacked = min(stacked_value, total);
                let clamped_top = min(stacked_value + value, total);
                let h = total - c.start_value;
                let h1 = clamped_top - c.start_value;
                start = clamped_stacked / total * ca;
                sweep = h1 / h * ca - start;
                if !c.is_clockwise {
                    start = ca - start - sweep;
                }
            }
            if self.pie().is_fill_series {
                start = 0.0;
                sweep = (c.complete_angle - 0.1) as f64;
            }
            let md = c.min_dimension;
            let outer = md
                - (md - 2.0 * c.inner_radius) * (c.slice_count - i) as f32 / c.slice_count as f32
                - c.relative_outer_radius * 2.0;
            let mut sweep_f = sweep as f32;
            // #2131: a full circle stays just under 360
            if start as f32 + c.initial_rotation == c.initial_rotation && sweep == 360.0 {
                sweep_f = 359.99;
            }
            let layout = Layout {
                x: c.draw_location.0 + (c.draw_margin_size.0 - outer) * 0.5,
                y: c.draw_location.1 + (c.draw_margin_size.1 - outer) * 0.5,
                width: outer,
                start_angle: (start + c.initial_rotation as f64) as f32,
                sweep_angle: sweep_f,
                outer_radius: outer,
            };

            let vm = &mut sc.geoms[visual];
            vm.dset(DProp::CenterX, c.cx);
            vm.dset(DProp::CenterY, c.cy);
            vm.set_x(layout.x);
            vm.set_y(layout.y);
            vm.set_width(layout.width);
            vm.set_height(layout.width);
            vm.dset(DProp::InnerRadius, stacked_inner_radius);
            vm.dset(DProp::PushOut, c.pushout);
            vm.dset(DProp::StartAngle, layout.start_angle);
            vm.dset(DProp::SweepAngle, layout.sweep_angle);
            vm.dset(DProp::CornerRadius, c.corner_radius);
            vm.doughnut_mut().unwrap().inverted_corner_radius = self.pie().inverted_corner_radius;
            vm.remove_on_completed = false;

            let point = &mut sc.points[pid];
            point.hover_area = Some(Area::Semicircle(SemicircleArea {
                center_x: c.cx,
                center_y: c.cy,
                start_angle: layout.start_angle,
                end_angle: layout.start_angle + layout.sweep_angle,
                inner_radius: stacked_inner_radius,
                radius: layout.outer_radius,
            }));
            cleanup.clean(point);

            if let Some(paint) = labels_paint.filter(|_| !self.pie().is_fill_series) {
                self.measure_pie_label(
                    sc,
                    pid,
                    paint,
                    &layout,
                    stacked_inner_radius,
                    (r, is_tangent, is_cotangent),
                    &c,
                );
            }
            self.on_point_measured(sc, pid);

            stacked_inner_radius = (layout.outer_radius + c.relative_outer_radius * 2.0) * 0.5;
            i += 1;
        }
        self.scratch.fetched = fetched;

        // ChartPointCleanupContext.CollectPoints
        if cleanup.to_delete != 0 {
            let doomed: Vec<PointId> =
                self.ever_fetched.values().filter(|&&p| sc.points[p].remove_on_completed).copied().collect();
            for p in doomed {
                self.soft_delete_pie_point(sc, p);
                self.ever_fetched.remove(&sc.points[p].id);
            }
        }
    }

    /// CorePieSeries.MeasureDataLabel.
    #[allow(clippy::too_many_arguments)]
    fn measure_pie_label(
        &self,
        sc: &mut Scene,
        pid: PointId,
        paint: crate::scene::PaintId,
        layout: &Layout,
        stacked_inner_radius: f32,
        (base_rotation, is_tangent, is_cotangent): (f32, bool, bool),
        c: &Ctx,
    ) {
        let middle_angle = layout.start_angle + layout.sweep_angle * 0.5;
        let mut actual_rotation = base_rotation
            + if is_tangent { middle_angle - 90.0 } else { 0.0 }
            + if is_cotangent { middle_angle } else { 0.0 };
        if (is_tangent || is_cotangent) && ((actual_rotation + 90.0) % 360.0) > 180.0 {
            actual_rotation += 180.0;
        }
        let label = match sc.points[pid].label {
            Some(l) => l,
            None => {
                let l = sc.geom(Kind::Label);
                let lm = &mut sc.geoms[l];
                lm.set_x(c.cx);
                lm.set_y(c.cy);
                lm.set_rotate(actual_rotation);
                lm.label_mut().max_width = self.data_labels_max_width as f32;
                lm.animate_xy(c.animation);
                sc.points[pid].label = Some(l);
                l
            }
        };
        sc.paints[paint].add_geometry(label);
        let text = self.data_label_text(&sc.points[pid], sc.time.now_ticks());
        let lm = &mut sc.geoms[label];
        lm.label_mut().text = text;
        lm.set_text_size(c.data_labels_size);
        lm.set_padding(self.data_labels_padding);
        lm.set_rotate(actual_rotation);
        sc.set_fill(label, Some(paint));

        // AlignLabel
        let start = (layout.start_angle - c.initial_rotation) as f64;
        let (ir, sweep) = (c.initial_rotation as f64, layout.sweep_angle as f64);
        let lm = &mut sc.geoms[label];
        match self.pie().labels_position {
            PolarPosition::Middle | PolarPosition::ChartCenter | PolarPosition::Outer => {
                let l = lm.label_mut();
                l.h_align = Align::Middle;
                l.v_align = Align::Middle;
            }
            PolarPosition::End => {
                let mut a = (start + ir + sweep) % 360.0;
                if a < 0.0 {
                    a += 360.0;
                }
                let cc = if a > 180.0 { -90.0 } else { 90.0 };
                lm.label_mut().h_align = if a > 180.0 { Align::Start } else { Align::End };
                lm.set_rotate((a - cc) as f32);
            }
            PolarPosition::Start => {
                let mut a = (start + ir) % 360.0;
                if a < 0.0 {
                    a += 360.0;
                }
                let cc = if a > 180.0 { -90.0 } else { 90.0 };
                lm.label_mut().h_align = if a > 180.0 { Align::End } else { Align::Start };
                lm.set_rotate((a - cc) as f32);
            }
        }
        if c.is_first_draw {
            lm.text_size.finish();
            lm.x.finish();
            lm.y.finish();
            lm.rotate.finish();
        }
        let size = sc.measure(label);
        let (x, y) = self.label_polar_position(
            c,
            stacked_inner_radius,
            (layout.outer_radius + c.relative_outer_radius * 2.0) * 0.5,
            layout.start_angle,
            layout.sweep_angle,
            size,
        );
        let lm = &mut sc.geoms[label];
        lm.set_x(x);
        lm.set_y(y);
    }

    /// CorePieSeries.GetLabelPolarPosition.
    fn label_polar_position(
        &self,
        c: &Ctx,
        inner: f32,
        outer: f32,
        start_angle: f32,
        sweep_angle: f32,
        size: (f32, f32),
    ) -> (f32, f32) {
        let (angle, radius) = match self.pie().labels_position {
            PolarPosition::End => (start_angle + sweep_angle, inner + (outer - inner) * 0.5),
            PolarPosition::Start => (start_angle, inner + (outer - inner) * 0.5),
            PolarPosition::Outer => (
                start_angle + sweep_angle * 0.5,
                outer + 0.45f32 * ((size.0 as f64).powf(2.0) + (size.1 as f64).powf(2.0)).sqrt() as f32,
            ),
            PolarPosition::Middle => {
                let f = if self.pie().gauge { 0.5f32 } else { 0.65 };
                (start_angle + sweep_angle * 0.5, inner + (outer - inner) * f)
            }
            PolarPosition::ChartCenter => return (c.cx, c.cy),
        };
        const TO_RADIANS: f32 = (std::f64::consts::PI / 180.0) as f32;
        let angle = (angle * TO_RADIANS) as f64;
        ((c.cx as f64 + angle.cos() * radius as f64) as f32, (c.cy as f64 + angle.sin() * radius as f64) as f32)
    }

    /// CorePieSeries.SoftDeleteOrDisposePoint: the slice closes at its end, the label shrinks.
    pub(crate) fn soft_delete_pie_point(&mut self, sc: &mut Scene, pid: PointId) {
        let Some(v) = sc.points[pid].visual else { return };
        let vm = &mut sc.geoms[v];
        let end = vm.dget(DProp::StartAngle) + vm.dget(DProp::SweepAngle);
        vm.dset(DProp::StartAngle, end);
        vm.dset(DProp::SweepAngle, 0.0);
        vm.dset(DProp::CornerRadius, 0.0);
        vm.remove_on_completed = true;
        let point = &sc.points[pid];
        self.dispose_point(point);
        let Some(label) = point.label else { return };
        let lm = &mut sc.geoms[label];
        lm.set_text_size(1.0);
        lm.remove_on_completed = true;
    }

    /// GetPrimaryToolTipText: the ToolTipLabelFormatter, or the value.
    pub(crate) fn pie_tooltip_text(&self, point: &crate::series::Point, now: i64) -> String {
        match &self.pie().tooltip_formatter {
            Some(t) => t.eval(&|h, m| self.point_name(point, h, m), now).unwrap_or_default(),
            None => crate::expr::Val::Num(point.y).text().unwrap_or_default(),
        }
    }
}
