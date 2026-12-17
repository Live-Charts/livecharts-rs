//! The financial and box series: CoreFinancialSeries (candlesticks and OHLC, with CandlestickGeometry and
//! OhlcGeometry), CoreBoxSeries (BoxGeometry, BoxMeasureHelper) and DataFactory.GetFinancialBounds, which both use.

use crate::axis::{Axis, Scaler};
use crate::chart::{Bounds, ChartState};
use crate::drawing::{Kind, CLOSE, FIRST, LOW, MEDIAN, MIN, OPEN, THIRD, ZONE_DRAW_MARGIN};
use crate::hover::{HoverArea, TooltipPosition};
use crate::scene::{GeomId, PaintId, Scene};
use crate::series::{label_position, Cleanup, KindProps, PointId, Series, SeriesBounds, SeriesContext};

/// IFinancialSeries' own properties (the other series do not carry them).
#[derive(Default)]
pub struct FinancialProps {
    /// OhlcSeries (OhlcGeometry) instead of CandlesticksSeries (CandlestickGeometry).
    pub ohlc: bool,
    pub up_fill: Option<PaintId>,
    pub up_stroke: Option<PaintId>,
    pub down_fill: Option<PaintId>,
    pub down_stroke: Option<PaintId>,
}

/// A candle's or a box's final layout (FinancialLayout, BoxLayout): its rectangle, its values in pixels and the
/// category strip it is hovered in.
struct CandleLayout {
    x: f32,
    y: f32,
    width: f32,
    /// open, close, low (financial); third, first, min, median (box).
    values: [f32; 4],
    hover_x: f32,
    hover_width: f32,
}

impl CandleLayout {
    /// FinancialLayout.Height (Low - Y) and BoxLayout.Height (Min - Y): the same slot.
    fn height(&self) -> f32 {
        self.values[2] - self.y
    }
}

/// ConfigureHoverAnchor: where the tooltip of a candle or a box points to.
fn configure_hover_anchor(ha: &mut HoverArea, tp: TooltipPosition) {
    match tp {
        TooltipPosition::Hidden => {}
        TooltipPosition::Auto | TooltipPosition::Top => {
            ha.center_x_tooltip().start_y_tooltip();
        }
        TooltipPosition::Bottom => {
            ha.center_x_tooltip().end_y_tooltip();
        }
        TooltipPosition::Left => {
            ha.start_x_tooltip().center_y_tooltip();
        }
        TooltipPosition::Right => {
            ha.end_x_tooltip().center_y_tooltip();
        }
        TooltipPosition::Center => {
            ha.center_x_tooltip().center_y_tooltip();
        }
    }
}

impl Series {
    /// A financial series' properties (panics for the other kinds).
    pub fn financial(&self) -> &FinancialProps {
        match &self.props {
            KindProps::Financial(p) => p,
            _ => panic!("a financial series"),
        }
    }

    /// A financial series' properties, to change (panics for the other kinds).
    pub fn financial_mut(&mut self) -> &mut FinancialProps {
        match &mut self.props {
            KindProps::Financial(p) => p,
            _ => panic!("a financial series"),
        }
    }

    /// CoreFinancialSeries.GetBounds and CoreBoxSeries.GetBounds: DataFactory.GetFinancialBounds (the high and the
    /// low of every point are primary values), plus the paddings and the secondary offset.
    pub(crate) fn get_financial_bounds(&mut self, st: &mut ChartState, x: &mut Axis, y: &mut Axis) -> SeriesBounds {
        let (x_min, x_max) = (x.min_limit.unwrap_or(f64::MIN), x.max_limit.unwrap_or(f64::MAX));
        let (y_min, y_max) = (y.min_limit.unwrap_or(f64::MIN), y.max_limit.unwrap_or(f64::MAX));
        let mut sec = Bounds::new();
        let mut pri = Bounds::new();
        let mut vsec = Bounds::new();
        let mut vpri = Bounds::new();
        let mut previous: Option<(f64, f64)> = None;
        let sc = &mut st.scene;
        let mut fetched = std::mem::take(&mut self.scratch.fetched);
        self.fetch_into(&mut sc.points, sc.time.now_ticks(), &mut fetched);
        for &p in fetched.iter() {
            let p = &sc.points[p];
            if p.empty {
                continue;
            }
            let (primary_max, primary_min, secondary) = (p.y, p.quinary(), p.x);
            pri.append_value(primary_max);
            pri.append_value(primary_min);
            sec.append_value(secondary);
            if primary_max >= y_min && primary_min <= y_max && secondary >= x_min && secondary <= x_max {
                vpri.append_value(primary_max);
                vpri.append_value(primary_min);
                vsec.append_value(secondary);
            }
            if let Some((prev_x, prev_y)) = previous {
                let dx = (prev_x - secondary).abs();
                let dy = (prev_y - primary_max).abs();
                if dx < sec.min_delta {
                    sec.min_delta = dx;
                }
                if dy < pri.min_delta {
                    pri.min_delta = dy;
                }
            }
            previous = Some((secondary, primary_max));
        }
        self.scratch.fetched = fetched;
        let is_empty = pri.is_empty;
        let (tick_primary, _) = y.get_tick(&mut st.scene, st.control_size, Some(&vpri));
        let (tick_secondary, _) = x.get_tick(&mut st.scene, st.control_size, Some(&vsec));
        let ts = tick_secondary * self.data_padding.0 as f64;
        let tp = tick_primary * self.data_padding.1 as f64;
        // GetRequestedSecondaryOffset: 0.5f; the primary offset is 0 (LiveCharts scales it by the X axis' unit width)
        let rso = 0.5f32 as f64;
        let uw = x.unit_width;
        let mut s = Bounds::new();
        s.max = sec.max + rso * uw;
        s.min = sec.min - rso * uw;
        s.min_delta = sec.min_delta;
        s.padding_max = ts;
        s.padding_min = ts;
        let mut vs = Bounds::new();
        vs.max = vsec.max + rso * uw;
        vs.min = vsec.min - rso * uw;
        let mut pr = Bounds::new();
        pr.max = pri.max;
        pr.min = pri.min;
        pr.min_delta = pri.min_delta;
        pr.padding_max = tp;
        pr.padding_min = tp;
        let mut vp = Bounds::new();
        vp.max = vpri.max;
        vp.min = vpri.min;
        SeriesBounds { secondary: s, primary: pr, visible_secondary: vs, visible_primary: vp, is_empty }
    }

    /// CoreFinancialSeries.Invalidate.
    pub fn invalidate_financial(
        &mut self,
        st: &mut ChartState,
        x: &Axis,
        y: &Axis,
        is_first_draw: bool,
        tooltip_position: TooltipPosition,
    ) {
        let animation = st.animation;
        // BeginMeasure
        let secondary_scale = x.next_scaler(st);
        let primary_scale = y.next_scaler(st);
        let previous_secondary = x.actual_scaler(st);
        let category_width = secondary_scale.measure_in_pixels(x.unit_width);
        let mut uw = category_width;
        let mut puw = previous_secondary.measure_in_pixels(x.unit_width);
        let mut uwm = 0.5 * uw;
        if (uw as f64) > self.max_bar_width {
            uw = self.max_bar_width as f32;
            uwm = uw * 0.5;
            puw = uw;
        }
        let mut cleanup = Cleanup::for_points(&self.ever_fetched, &mut st.scene.points);

        // InitializePaints
        let actual_zindex = if self.zindex == 0.0 { self.series_id as f64 } else { self.zindex };
        let f = self.financial();
        let (up_fill, down_fill, up_stroke, down_stroke) = (f.up_fill, f.down_fill, f.up_stroke, f.down_stroke);
        let kind = if f.ohlc { Kind::Ohlc } else { Kind::Candlestick };
        for (p, offset) in [(up_fill, 0.1), (down_fill, 0.1), (up_stroke, 0.2), (down_stroke, 0.2)] {
            if let Some(p) = p {
                st.scene.paints[p].zindex = actual_zindex + offset;
                st.canvas.add_task(p, ZONE_DRAW_MARGIN);
            }
        }
        let labels_paint = self.add_labels_paint(st, actual_zindex);

        let sc = &mut st.scene;
        let mut fetched = std::mem::take(&mut self.scratch.fetched);
        self.fetch_into(&mut sc.points, sc.time.now_ticks(), &mut fetched);
        for &pid in fetched.iter() {
            let point = &mut sc.points[pid];
            let (px, pw, point_id) = (point.x, point.w, point.id);
            if point.empty || !self.is_visible {
                // CollapseEmptyVisual: the candle collapses to its open
                let secondary = secondary_scale.to_pixels(px);
                let middle = primary_scale.to_pixels(pw);
                if let Some(v) = point.visual.take() {
                    let vm = &mut sc.geoms[v];
                    vm.set_x(secondary - uwm);
                    vm.set_width(uw);
                    vm.set_y(middle);
                    vm.vset(OPEN, middle);
                    vm.vset(CLOSE, middle);
                    vm.vset(LOW, middle);
                    vm.remove_on_completed = true;
                }
                if let Some(l) = point.label.take() {
                    let lm = &mut sc.geoms[l];
                    lm.set_x(secondary - uwm);
                    lm.set_y(middle);
                    lm.set_opacity(0.0);
                    lm.remove_on_completed = true;
                }
                cleanup.clean(point);
                continue;
            }
            // EnsureVisualForPoint: a new candle grows from a line at its open, where the previous scale had it
            let visual = match point.visual {
                Some(v) => v,
                None => {
                    let open = primary_scale.to_pixels(pw);
                    // the previous scales are never null (GetActualScaler)
                    let xi = previous_secondary.to_pixels(px) - uwm;
                    let r = sc.geom(kind);
                    let rm = &mut sc.geoms[r];
                    rm.set_x(xi);
                    rm.set_width(puw);
                    rm.set_y(open);
                    rm.vset(OPEN, open);
                    rm.vset(CLOSE, open);
                    rm.vset(LOW, open);
                    sc.points[pid].visual = Some(r);
                    sc.animate_all(r, animation); // OnPointCreated
                    self.ever_fetched.add(point_id, pid);
                    r
                }
            };
            // MeasureFinancialLayout
            let point = &sc.points[pid];
            let secondary = secondary_scale.to_pixels(point.x);
            let high = primary_scale.to_pixels(point.y);
            let open = primary_scale.to_pixels(point.w);
            let close = primary_scale.to_pixels(point.quaternary());
            let low = primary_scale.to_pixels(point.quinary());
            // compare values, not pixels: an inverted axis flips the pixels but not the trend
            let is_bullish = point.quaternary() > point.w;
            let layout = CandleLayout {
                x: secondary - uwm,
                y: high,
                width: uw,
                values: [open, close, low, 0.0],
                hover_x: secondary - category_width * 0.5,
                hover_width: category_width,
            };
            // AttachVisualToPaints: a bullish candle (close value > open value) takes the up paints
            let (add, remove) = if is_bullish {
                ([up_fill, up_stroke], [down_fill, down_stroke])
            } else {
                ([down_fill, down_stroke], [up_fill, up_stroke])
            };
            for p in add.into_iter().flatten() {
                sc.paints[p].add_geometry(visual);
            }
            for p in remove.into_iter().flatten() {
                sc.paints[p].remove_geometry(visual);
            }
            let vm = &mut sc.geoms[visual];
            vm.set_x(layout.x);
            vm.set_width(layout.width);
            vm.set_y(layout.y);
            vm.vset(OPEN, open);
            vm.vset(CLOSE, close);
            vm.vset(LOW, low);
            vm.remove_on_completed = false;
            let point = &mut sc.points[pid];
            let mut ha = crate::hover::Area::rect(point.hover_area);
            ha.set_dimensions(layout.hover_x, layout.y, layout.hover_width, layout.height());
            configure_hover_anchor(&mut ha, tooltip_position);
            point.hover_area = Some(crate::hover::Area::Rect(ha));
            cleanup.clean(point);
            if let Some(paint) = labels_paint {
                self.measure_candle_label(sc, pid, paint, &layout, is_first_draw, animation);
            }
            self.on_point_measured(sc, pid);
        }
        self.scratch.fetched = fetched;
        self.collect_points(sc, cleanup, &primary_scale, &secondary_scale);
    }

    /// InitializePaints' data labels paint (SeriesGeometryFillZIndexOffset), when the labels show.
    fn add_labels_paint(&self, st: &mut ChartState, actual_zindex: f64) -> Option<PaintId> {
        let p = if self.show_data_labels { self.data_labels_paint } else { None };
        if let Some(p) = p {
            st.scene.paints[p].zindex = actual_zindex + 0.3;
            st.canvas.add_task(p, ZONE_DRAW_MARGIN);
        }
        p
    }

    /// MeasureDataLabel of a candle or a box (the label starts at the layout's corner).
    fn measure_candle_label(
        &self,
        sc: &mut Scene,
        pid: PointId,
        paint: PaintId,
        layout: &CandleLayout,
        is_first_draw: bool,
        animation: crate::motion::Anim,
    ) {
        let label = match sc.points[pid].label {
            Some(l) => l,
            None => {
                let l = sc.geom(Kind::Label);
                let lm = &mut sc.geoms[l];
                lm.set_x(layout.x);
                lm.set_y(layout.y);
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
        lm.set_text_size(self.data_labels_size as f32);
        lm.set_padding(self.data_labels_padding);
        sc.set_fill(label, Some(paint));
        // the box series does not complete the label's transitions on the first draw
        if is_first_draw && self.kind == crate::series::SeriesKind::Financial {
            let lm = &mut sc.geoms[label];
            lm.text_size.finish();
            lm.x.finish();
            lm.y.finish();
            lm.rotate.finish();
        }
        let m = sc.measure(label);
        let above = sc.points[pid].y > 0.0; // PrimaryValue > Pivot
        let position = label_position(
            layout.x,
            layout.y,
            layout.width,
            layout.height(),
            m,
            self.data_labels_position,
            false,
            above,
        );
        let lm = &mut sc.geoms[label];
        if let Some((tx, ty)) = self.data_labels_translate {
            lm.set_translate(crate::motion::Pt::new(m.0 * tx, m.1 * ty));
        }
        lm.set_x(position.0);
        lm.set_y(position.1);
    }

    /// CoreFinancialSeries.SoftDeleteOrDisposePoint: the candle collapses to the pivot (at its secondary value,
    /// not centered).
    pub(crate) fn soft_delete_financial_point(
        &mut self,
        sc: &mut Scene,
        pid: PointId,
        primary: &Scaler,
        secondary: &Scaler,
    ) {
        let point = &sc.points[pid];
        let Some(v) = point.visual else { return };
        let p = primary.to_pixels(0.0);
        let s = secondary.to_pixels(point.x);
        let vm = &mut sc.geoms[v];
        vm.set_x(s);
        vm.set_y(p);
        let props = if vm.kind == Kind::BoxPlot { &[THIRD, FIRST, MIN, MEDIAN][..] } else { &[OPEN, CLOSE, LOW][..] };
        for &i in props {
            vm.vset(i, p);
        }
        vm.remove_on_completed = true;
        let point = &sc.points[pid];
        self.dispose_point(point);
        let Some(label) = point.label else { return };
        let lm = &mut sc.geoms[label];
        lm.set_text_size(1.0);
        lm.remove_on_completed = true;
    }

    /// CoreBoxSeries.Invalidate.
    pub fn invalidate_box(
        &mut self,
        st: &mut ChartState,
        ctx: &SeriesContext,
        index: usize,
        x: &Axis,
        y: &Axis,
        is_first_draw: bool,
        tooltip_position: TooltipPosition,
    ) {
        let animation = st.animation;
        // BeginMeasure
        let secondary_scale = x.next_scaler(st);
        let primary_scale = y.next_scaler(st);
        let previous_secondary = x.actual_scaler(st);
        // CategoryUnitWidth and HalfCategoryUnitWidth: the unit width clamped by MaxBarWidth (not the helper's)
        let mut category_uw = secondary_scale.measure_in_pixels(x.unit_width);
        let mut half_category_uw = 0.5 * category_uw;
        let (pos, count) = ctx.box_position(index, self);
        let helper = BoxHelper::new(&secondary_scale, x, self, pos, count);
        if (category_uw as f64) > self.max_bar_width {
            category_uw = self.max_bar_width as f32;
            half_category_uw = category_uw * 0.5;
        }
        let exact = st.finding_strategy == crate::hover::FindingStrategy::ExactMatch;
        let mut cleanup = Cleanup::for_points(&self.ever_fetched, &mut st.scene.points);

        // InitializePaints
        let actual_zindex = if self.zindex == 0.0 { self.series_id as f64 } else { self.zindex };
        if let Some(s) = self.stroke {
            st.scene.paints[s].zindex = actual_zindex + 0.2;
            st.canvas.add_task(s, ZONE_DRAW_MARGIN);
        }
        if let Some(f) = self.fill {
            st.scene.paints[f].zindex = actual_zindex + 0.1;
            st.canvas.add_task(f, ZONE_DRAW_MARGIN);
        }
        let labels_paint = self.add_labels_paint(st, actual_zindex);

        let sc = &mut st.scene;
        let mut fetched = std::mem::take(&mut self.scratch.fetched);
        self.fetch_into(&mut sc.points, sc.time.now_ticks(), &mut fetched);
        for &pid in fetched.iter() {
            let point = &mut sc.points[pid];
            let (px, point_id) = (point.x, point.id);
            if point.empty || !self.is_visible {
                // CollapseEmptyVisual: the box collapses to its median
                let secondary = secondary_scale.to_pixels(px);
                let median = primary_scale.to_pixels(point.senary());
                if let Some(v) = point.visual.take() {
                    let vm = &mut sc.geoms[v];
                    vm.set_x(secondary - helper.uwm + helper.cp);
                    vm.set_width(category_uw);
                    vm.set_y(median);
                    for i in [THIRD, FIRST, MIN, MEDIAN] {
                        vm.vset(i, median);
                    }
                    vm.remove_on_completed = true;
                }
                if let Some(l) = point.label.take() {
                    let lm = &mut sc.geoms[l];
                    lm.set_x(secondary - helper.uwm + helper.cp);
                    lm.set_y(median);
                    lm.set_opacity(0.0);
                    lm.remove_on_completed = true;
                }
                cleanup.clean(point);
                continue;
            }
            // EnsureVisualForPoint: a new box grows from a line at its median, where the previous scale had it
            let visual = match point.visual {
                Some(v) => v,
                None => {
                    let median = primary_scale.to_pixels(point.senary());
                    // the previous scales are never null (GetActualScaler); LiveCharts centers the box by the half
                    // category width here, by the helper's in the layout
                    let xi = previous_secondary.to_pixels(px) - half_category_uw;
                    let r = sc.geom(Kind::BoxPlot);
                    let rm = &mut sc.geoms[r];
                    rm.set_x(xi);
                    rm.set_width(helper.uw);
                    rm.set_y(median);
                    for i in [THIRD, FIRST, MIN, MEDIAN] {
                        rm.vset(i, median);
                    }
                    sc.points[pid].visual = Some(r);
                    sc.animate_all(r, animation); // OnPointCreated
                    self.ever_fetched.add(point_id, pid);
                    r
                }
            };
            if let Some(s) = self.stroke {
                sc.paints[s].add_geometry(visual);
            }
            if let Some(f) = self.fill {
                sc.paints[f].add_geometry(visual);
            }
            // MeasureBoxLayout
            let point = &sc.points[pid];
            let secondary = secondary_scale.to_pixels(point.x);
            let high = primary_scale.to_pixels(point.y);
            let third = primary_scale.to_pixels(point.w);
            let first = primary_scale.to_pixels(point.quaternary());
            let min = primary_scale.to_pixels(point.quinary());
            let median = primary_scale.to_pixels(point.senary());
            let layout = CandleLayout {
                x: secondary - helper.uwm + helper.cp,
                y: high,
                width: helper.uw,
                values: [third, first, min, median],
                hover_x: secondary - helper.actual_uw * 0.5,
                hover_width: helper.actual_uw,
            };
            let vm = &mut sc.geoms[visual];
            vm.set_x(layout.x);
            vm.set_width(layout.width);
            vm.set_y(layout.y);
            vm.vset(THIRD, third);
            vm.vset(FIRST, first);
            vm.vset(MIN, min);
            vm.vset(MEDIAN, median);
            vm.remove_on_completed = false;
            let point = &mut sc.points[pid];
            let mut ha = crate::hover::Area::rect(point.hover_area);
            ha.set_dimensions(layout.hover_x, layout.y, layout.hover_width, layout.height());
            if exact {
                // LiveCharts passes Min (a pixel position) as the height
                ha.set_dimensions(layout.x, layout.y, layout.width, min).center_x_tooltip();
            }
            configure_hover_anchor(&mut ha, tooltip_position);
            point.hover_area = Some(crate::hover::Area::Rect(ha));
            cleanup.clean(point);
            if let Some(paint) = labels_paint {
                self.measure_candle_label(sc, pid, paint, &layout, is_first_draw, animation);
            }
            self.on_point_measured(sc, pid);
        }
        self.scratch.fetched = fetched;
        self.collect_points(sc, cleanup, &primary_scale, &secondary_scale);
    }

    /// The default data label and tooltip texts of a financial point (CoreFinancialSeries' formatters) and of a
    /// box (CoreBoxSeries').
    pub(crate) fn candle_text(&self, point: &crate::series::Point, tooltip: bool) -> String {
        use crate::format::{currency, double_default};
        let (y, w, q, qq) = (point.y, point.w, point.quaternary(), point.quinary());
        if self.kind == crate::series::SeriesKind::BoxPlot {
            // Environment.NewLine on the oracle's platforms
            return format!(
                "Max {}, Min {}\n1stQ {}, 2dnQ {}\nMed {}",
                double_default(y),
                double_default(qq),
                double_default(w),
                double_default(q),
                double_default(point.senary())
            );
        }
        if tooltip {
            format!("H {}\nO {}\nC {}\nL {}", currency(y, 2), currency(w, 2), currency(q, 2), currency(qq, 2))
        } else {
            format!("{} - {}", currency(y, 2), currency(qq, 2))
        }
    }

    /// The financial series' paints in GetPaintTasks' order.
    pub(crate) fn financial_paints(&self) -> [Option<PaintId>; 5] {
        let f = self.financial();
        [f.up_fill, f.up_stroke, f.down_fill, f.down_stroke, self.data_labels_paint]
    }

    /// The miniature of a financial series (a CircleGeometry of size 0, no paints) or of a box series (a circle
    /// with the point's or the series' paints).
    pub(crate) fn candle_miniature(&self, sc: &mut Scene, v: Option<GeomId>) -> GeomId {
        let g = sc.geom(Kind::Circle);
        if self.kind == crate::series::SeriesKind::Financial {
            return g;
        }
        let fill = v.and_then(|v| sc.geoms[v].fill).or(self.fill);
        let stroke = v.and_then(|v| sc.geoms[v].stroke).or(self.stroke);
        sc.set_fill(g, fill);
        sc.set_stroke(g, stroke);
        let gm = &mut sc.geoms[g];
        gm.set_stroke_thickness(self.miniature_stroke_thickness as f32);
        gm.set_width(self.miniature_shape_size as f32);
        gm.set_height(self.miniature_shape_size as f32);
        g
    }
}

/// BoxMeasureHelper.
struct BoxHelper {
    uw: f32,
    uwm: f32,
    cp: f32,
    actual_uw: f32,
}

impl BoxHelper {
    fn new(scaler: &Scaler, axis: &Axis, s: &Series, pos: usize, count: usize) -> BoxHelper {
        let mut uw = scaler.measure_in_pixels(axis.unit_width);
        let actual_uw = uw;
        let mut gp = s.padding as f32;
        if uw - gp < 1.0 {
            gp -= uw - gp;
        }
        uw -= gp;
        let padding = s.padding as f32;
        uw /= count as f32;
        let mw = s.max_bar_width as f32;
        if uw > mw {
            uw = mw;
        }
        let mut uwm = 0.5 * uw;
        let mut cp = (pos as f32 - count as f32 / 2.0) * uw + uwm;
        // the padding
        uw -= padding;
        cp += padding * 0.5;
        if uw < 1.0 {
            uw = 1.0;
            uwm = 0.5;
        }
        BoxHelper { uw, uwm, cp, actual_uw }
    }
}
