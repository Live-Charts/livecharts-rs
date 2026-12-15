//! The heat series (CoreHeatSeries with ColoredRectangleGeometry, HeatFunctions) and its legend (SKHeatLegend,
//! with CoreAbsoluteLayout).

use crate::axis::Axis;
use crate::chart::ChartState;
use crate::drawing::{Align, Kind, Orientation, Paint, ZONE_DRAW_MARGIN};
use crate::motion::{Color, Padding};
use crate::scene::{GeomId, PaintId, Scene};
use crate::series::{label_position, Cleanup, KindProps, PointId, Series};

/// IHeatSeries' own properties and CoreHeatSeries' state (the other series do not carry them).
pub struct HeatProps {
    /// HeatMap: the colors from the lowest weight to the highest.
    pub heat_map: Vec<Color>,
    /// ColorStops (null: evenly spaced).
    pub color_stops: Option<Vec<f64>>,
    pub point_padding: Padding,
    pub min_value: Option<f64>,
    pub max_value: Option<f64>,
    /// WeightBounds (min, max), set by GetBounds.
    pub weight_bounds: (f64, f64),
    /// _paintTaks: the paint every cell is drawn with (each cell sets its color).
    pub paint: Option<PaintId>,
    heat_known_length: usize,
    heat_stops: Vec<(f64, Color)>,
    /// _xStep and _yStep: the data's smallest steps (NaN until the first GetBounds).
    x_step: f64,
    y_step: f64,
}

impl Default for HeatProps {
    fn default() -> Self {
        HeatProps {
            heat_map: vec![Color::rgba(87, 103, 222, 255), Color::rgba(95, 207, 249, 255)],
            color_stops: None,
            point_padding: Padding::all(4.0),
            min_value: None,
            max_value: None,
            weight_bounds: (f64::MAX, f64::MIN),
            paint: None,
            heat_known_length: 0,
            heat_stops: Vec::new(),
            x_step: f64::NAN,
            y_step: f64::NAN,
        }
    }
}

/// HeatFunctions.BuildColorStops: (stop, color) pairs, evenly spaced without ColorStops.
pub fn build_color_stops(heat_map: &[Color], color_stops: Option<&[f64]>) -> Result<Vec<(f64, Color)>, String> {
    if heat_map.len() < 2 {
        return Err("At least 2 colors are required in a heat map.".into());
    }
    let even: Vec<f64>;
    let stops = match color_stops {
        Some(s) => s,
        None => {
            let s = 1.0 / (heat_map.len() - 1) as f64;
            let mut x = 0.0;
            even = heat_map
                .iter()
                .map(|_| {
                    let v = x;
                    x += s;
                    v
                })
                .collect();
            &even
        }
    };
    if stops.len() != heat_map.len() {
        return Err("ColorStops and HeatMap must have the same length.".into());
    }
    Ok(stops.iter().copied().zip(heat_map.iter().copied()).collect())
}

/// HeatFunctions.InterpolateColor (the weight is a float; the arithmetic is in double).
pub fn interpolate_color(weight: f32, (min, max): (f64, f64), heat_map: &[Color], stops: &[(f64, Color)]) -> Color {
    let mut range = max - min;
    if range == 0.0 {
        range = f64::from_bits(1); // double.Epsilon
    }
    // `if (p < 0) p = 0; if (p > 1) p = 1;` (a NaN stays NaN either way)
    let p = ((weight as f64 - min) / range).clamp(0.0, 1.0);
    let mut previous = stops[0];
    for &next in stops.iter().skip(1) {
        if next.0 < p {
            previous = next;
            continue;
        }
        let px = (p - previous.0) / (next.0 - previous.0);
        // (byte)(previous + px * (next - previous)), in double
        let c = |a: u8, b: u8| (a as f64 + px * (b as i32 - a as i32) as f64) as u8;
        return Color::rgba(
            c(previous.1.r, next.1.r),
            c(previous.1.g, next.1.g),
            c(previous.1.b, next.1.b),
            c(previous.1.a, next.1.a),
        );
    }
    heat_map[heat_map.len() - 1]
}

/// ComputeCellSteps' MinStep: the smallest positive gap between the distinct values, or the fallback.
fn min_step(values: &mut Vec<f64>, fallback: f64) -> f64 {
    values.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    values.dedup_by(|a, b| a == b);
    if values.len() < 2 {
        return fallback;
    }
    let mut min = f64::INFINITY;
    for w in values.windows(2) {
        let delta = w[1] - w[0];
        if delta > 0.0 && delta < min {
            min = delta;
        }
    }
    if min == f64::INFINITY {
        fallback
    } else {
        min
    }
}

impl Series {
    /// A heat series' properties (panics for the other kinds).
    pub fn heat(&self) -> &HeatProps {
        match &self.props {
            KindProps::Heat(p) => p,
            _ => panic!("a heat series"),
        }
    }

    /// A heat series' properties, to change (panics for the other kinds).
    pub fn heat_mut(&mut self) -> &mut HeatProps {
        match &mut self.props {
            KindProps::Heat(p) => p,
            _ => panic!("a heat series"),
        }
    }

    /// CoreHeatSeries.ComputeCellSteps: the smallest steps between the points' distinct secondary and primary
    /// values (the axes' unit widths without two of them).
    pub(crate) fn compute_cell_steps(&mut self, sc: &mut Scene, x_fallback: f64, y_fallback: f64) {
        let mut fetched = std::mem::take(&mut self.scratch.fetched);
        self.fetch_into(&mut sc.points, sc.time.now_ticks(), &mut fetched);
        let mut xs = Vec::with_capacity(fetched.len());
        let mut ys = Vec::with_capacity(fetched.len());
        for &p in fetched.iter() {
            let p = &sc.points[p];
            if p.empty {
                continue;
            }
            xs.push(p.x);
            ys.push(p.y);
        }
        self.scratch.fetched = fetched;
        let h = self.heat_mut();
        h.x_step = min_step(&mut xs, x_fallback);
        h.y_step = min_step(&mut ys, y_fallback);
    }

    /// The (x, y) steps' delta to the axes' unit widths (GetBounds' padding correction).
    pub(crate) fn heat_steps(&self) -> (f64, f64) {
        let h = self.heat();
        (h.x_step, h.y_step)
    }

    /// CoreHeatSeries.Invalidate.
    pub fn invalidate_heat(&mut self, st: &mut ChartState, x: &Axis, y: &Axis, is_first_draw: bool) {
        let animation = st.animation;
        // BeginMeasure
        let secondary_scale = x.next_scaler(st);
        let primary_scale = y.next_scaler(st);
        let previous_primary = y.actual_scaler(st);
        let previous_secondary = x.actual_scaler(st);
        let h = self.heat();
        let x_step = if h.x_step.is_nan() { x.unit_width } else { h.x_step };
        let y_step = if h.y_step.is_nan() { y.unit_width } else { h.y_step };
        let uws = secondary_scale.measure_in_pixels(x_step);
        let uwp = primary_scale.measure_in_pixels(y_step);
        if h.heat_known_length != h.heat_map.len() {
            // a heat map of fewer than 2 colors, or stops of another length, throws in LiveCharts (the spec
            // loader rejects them)
            let stops = build_color_stops(&h.heat_map, h.color_stops.as_deref()).unwrap_or_default();
            let h = self.heat_mut();
            h.heat_stops = stops;
            h.heat_known_length = h.heat_map.len();
        }
        let mut cleanup = Cleanup::for_points(&self.ever_fetched, &mut st.scene.points);

        // InitializePaints: the cells' paint, created once
        let actual_zindex = if self.zindex == 0.0 { self.series_id as f64 } else { self.zindex };
        let paint = match self.heat().paint {
            Some(p) => p,
            None => {
                let mut p = Paint::solid(Color::default(), 1.0);
                p.style = crate::drawing::STYLE_FILL;
                let p = st.scene.add_paint(p);
                self.heat_mut().paint = Some(p);
                p
            }
        };
        st.scene.paints[paint].zindex = actual_zindex + 0.2;
        st.canvas.add_task(paint, ZONE_DRAW_MARGIN);
        let labels_paint = if self.show_data_labels { self.data_labels_paint } else { None };
        if let Some(p) = labels_paint {
            st.scene.paints[p].zindex = actual_zindex + 0.3;
            st.canvas.add_task(p, ZONE_DRAW_MARGIN);
        }

        let sc = &mut st.scene;
        let pp = self.heat().point_padding;
        let mut fetched = std::mem::take(&mut self.scratch.fetched);
        self.fetch_into(&mut sc.points, sc.time.now_ticks(), &mut fetched);
        for &pid in fetched.iter() {
            let point = &mut sc.points[pid];
            let (px, py, pw, point_id) = (point.x, point.y, point.w, point.id);
            if point.empty || !self.is_visible {
                // CollapseEmptyVisual: the cell fades out where it is
                let secondary = secondary_scale.to_pixels(px);
                let primary = primary_scale.to_pixels(py);
                if let Some(v) = point.visual.take() {
                    let vm = &mut sc.geoms[v];
                    vm.set_x(secondary - uws * 0.5);
                    vm.set_y(primary - uwp * 0.5);
                    vm.set_width(uws);
                    vm.set_height(uwp);
                    vm.remove_on_completed = true;
                    let c = vm.color();
                    vm.set_color(Color::rgba(c.r, c.g, c.b, 0));
                }
                if let Some(l) = point.label.take() {
                    let lm = &mut sc.geoms[l];
                    lm.set_x(secondary - uws * 0.5);
                    lm.set_y(primary - uwp * 0.5);
                    lm.set_opacity(0.0);
                    lm.remove_on_completed = true;
                }
                cleanup.clean(point);
                continue;
            }
            // EnsureVisualForPoint: a new cell fades in where the previous scales had it
            let visual = match point.visual {
                Some(v) => v,
                None => {
                    // the previous scales are never null (GetActualScaler)
                    let xi = previous_secondary.to_pixels(px) - uws * 0.5;
                    let yi = previous_primary.to_pixels(py) - uwp * 0.5;
                    let base = self.heat_color(pw);
                    let r = sc.geom(Kind::ColoredRect);
                    let rm = &mut sc.geoms[r];
                    rm.set_x(xi + pp.l);
                    rm.set_y(yi + pp.t);
                    rm.set_width(uws - pp.l - pp.r);
                    rm.set_height(uwp - pp.t - pp.b);
                    rm.set_color(Color::rgba(base.r, base.g, base.b, 0));
                    sc.points[pid].visual = Some(r);
                    sc.animate_all(r, animation); // OnPointCreated
                    self.ever_fetched.add(point_id, pid);
                    r
                }
            };
            sc.paints[paint].add_geometry(visual);
            // MeasureHeatLayout
            let primary = primary_scale.to_pixels(py);
            let secondary = secondary_scale.to_pixels(px);
            let color = self.heat_color(pw);
            let (lx, ly) = (secondary - uws * 0.5 + pp.l, primary - uwp * 0.5 + pp.t);
            let (lw, lh) = (uws - pp.l - pp.r, uwp - pp.t - pp.b);
            let (hx, hy) = (secondary - uws * 0.5, primary - uwp * 0.5);
            let vm = &mut sc.geoms[visual];
            vm.set_x(lx);
            vm.set_y(ly);
            vm.set_width(lw);
            vm.set_height(lh);
            vm.set_color(color);
            vm.remove_on_completed = false;
            let point = &mut sc.points[pid];
            let mut ha = crate::hover::Area::rect(point.hover_area);
            ha.set_dimensions(hx, hy, uws, uwp).center_x_tooltip().center_y_tooltip();
            point.hover_area = Some(crate::hover::Area::Rect(ha));
            cleanup.clean(point);
            // MeasureDataLabel
            if let Some(paint) = labels_paint {
                let label = match sc.points[pid].label {
                    Some(l) => l,
                    None => {
                        let l = sc.geom(Kind::Label);
                        let lm = &mut sc.geoms[l];
                        lm.set_x(hx);
                        // LiveCharts' quirk, kept: the first Y takes the cell's width (uws), not its height
                        lm.set_y(primary - uws * 0.5);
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
                if is_first_draw {
                    let lm = &mut sc.geoms[label];
                    lm.text_size.finish();
                    lm.x.finish();
                    lm.y.finish();
                    lm.rotate.finish();
                }
                let m = sc.measure(label);
                let position = label_position(lx, ly, lw, lh, m, self.data_labels_position, false, py > 0.0);
                let lm = &mut sc.geoms[label];
                lm.set_x(position.0);
                lm.set_y(position.1);
            }
            self.on_point_measured(sc, pid);
        }
        self.scratch.fetched = fetched;
        self.collect_points(sc, cleanup, &primary_scale, &secondary_scale);
    }

    /// The color of a weight (HeatFunctions.InterpolateColor with the series' bounds, map and stops).
    fn heat_color(&self, weight: f64) -> Color {
        let h = self.heat();
        interpolate_color(weight as f32, h.weight_bounds, &h.heat_map, &h.heat_stops)
    }

    /// CoreHeatSeries.SoftDeleteOrDisposePoint: the cell turns opaque and goes (LiveCharts does not dispose the
    /// point).
    pub(crate) fn soft_delete_heat_point(&mut self, sc: &mut Scene, pid: PointId) {
        let point = &sc.points[pid];
        let Some(v) = point.visual else { return };
        let vm = &mut sc.geoms[v];
        let c = vm.color();
        vm.set_color(Color::rgba(c.r, c.g, c.b, 255));
        vm.remove_on_completed = true;
        let Some(label) = point.label else { return };
        let lm = &mut sc.geoms[label];
        lm.set_text_size(1.0);
        lm.remove_on_completed = true;
    }

    /// CoreHeatSeries' default tooltip text: the Y axis' label of the primary value, and the weight.
    pub(crate) fn heat_tooltip_text(&self, point: &crate::series::Point, y_label: String) -> String {
        format!("{y_label} {}", crate::format::double_default(point.w))
    }
}

/// SKHeatLegend's settings (the spec's {"type": "heatLegend", "badgePadding", "badgeWidth"}).
#[derive(Clone, Copy, Debug)]
pub struct HeatLegend {
    pub badge_padding: Padding,
    pub badge_width: Option<f64>,
}

impl Default for HeatLegend {
    fn default() -> Self {
        HeatLegend { badge_padding: Padding::all(10.0), badge_width: None }
    }
}

/// SKHeatLegend.GetContrastingColor.
fn contrasting_color(c: Color) -> Color {
    let luma = (299 * c.r as i32 + 587 * c.g as i32 + 114 * c.b as i32) / 1000;
    if luma > 128 {
        Color::rgb(0, 0, 0)
    } else {
        Color::rgb(255, 255, 255)
    }
}

/// IHeatLegendSource: what a heat legend reads from the first heat source shown at the legend (a heat series, or a
/// map's heat land series).
#[derive(Clone, Copy)]
pub struct HeatSource<'a> {
    pub heat_map: &'a [Color],
    /// WeightBounds (min, max).
    pub weight_bounds: (f64, f64),
}

/// Chart.EnumerateHeatLegendSources().FirstOrDefault(x => x.IsVisibleAtLegend) of a chart's series.
pub fn heat_source(series: &[Series]) -> Option<HeatSource<'_>> {
    series
        .iter()
        .find(|s| s.kind == crate::series::SeriesKind::Heat && s.is_visible_at_legend)
        .map(|s| s.heat())
        .map(|h| HeatSource { heat_map: &h.heat_map, weight_bounds: h.weight_bounds })
}

impl HeatLegend {
    /// SKHeatLegend.GetLayout: a stack (the badge padding) holding an absolute layout with the gradient bar and
    /// the min and max labels; None when no heat series shows at the legend (the legend hides).
    pub fn layout(
        &self,
        sc: &mut Scene,
        source: Option<HeatSource>,
        vertical: bool,
        text_size: f32,
        draw_margin_size: (f32, f32),
    ) -> (GeomId, bool) {
        let bp = self.badge_padding;
        let absolute = sc.absolute();
        sc.geoms[absolute].set_padding(bp);
        let Some(heat) = source.filter(|h| !h.heat_map.is_empty()) else {
            return (absolute, false);
        };
        let gradient = heat.heat_map;
        let label = |sc: &mut Scene, v: f64, c: Color| {
            let l = sc.geom(Kind::Label);
            let p = sc.add_paint(Paint::solid(contrasting_color(c), 1.0));
            sc.set_fill(l, Some(p));
            let s = sc.geoms[l].label_mut();
            s.text = crate::format::default_label(v);
            s.max_width = crate::legend::MAX_LABELS_WIDTH as f32;
            s.v_align = Align::Start;
            s.h_align = Align::Start;
            let g = &mut sc.geoms[l];
            g.set_padding(Padding { l: 8.0, t: 4.0, r: 8.0, b: 4.0 });
            g.set_text_size(text_size);
            l
        };
        let (wmin, wmax) = heat.weight_bounds;
        let min_label = label(sc, wmin, gradient[0]);
        let max_label = label(sc, wmax, gradient[gradient.len() - 1]);
        let ms = sc.measure(min_label);
        let xs = sc.measure(max_label);
        let auto = match self.badge_width {
            Some(w) => w as f32,
            None if vertical => xs.0.max(ms.0),
            None => xs.1.max(ms.1),
        };
        let s = if vertical { bp.t + bp.b } else { bp.l + bp.r };
        let rect = sc.geom(Kind::Rect);
        let fill = sc.add_paint(Paint::linear_gradient(
            gradient.to_vec(),
            if vertical { (0.5, 0.0) } else { (0.0, 0.5) },
            if vertical { (0.5, 1.0) } else { (1.0, 0.5) },
            0,
        ));
        sc.set_fill(rect, Some(fill));
        let r = &mut sc.geoms[rect];
        r.set_width(if vertical { auto } else { draw_margin_size.0 - s });
        r.set_height(if vertical { draw_margin_size.1 - s } else { auto });
        sc.absolute_mut(absolute).extend([rect, min_label, max_label]);
        if vertical {
            let m = &mut sc.geoms[min_label];
            m.set_x((ms.0 - auto).abs() * 0.5);
            m.set_y(0.0);
            let x = &mut sc.geoms[max_label];
            x.set_x((xs.0 - auto).abs() * 0.5);
            x.set_y(draw_margin_size.1 - s - xs.1);
        } else {
            let m = &mut sc.geoms[min_label];
            m.set_x(0.0);
            m.set_y((ms.1 - auto).abs() * 0.5);
            let x = &mut sc.geoms[max_label];
            x.set_x(draw_margin_size.0 - s - xs.0);
            x.set_y((xs.1 - auto).abs() * 0.5);
        }
        let stack = sc.stack(Orientation::Horizontal);
        sc.geoms[stack].set_padding(bp);
        sc.geoms[stack].stack_mut().children.push(absolute);
        (stack, true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn color_stops_are_evenly_spaced_by_accumulation() {
        let map = [Color::rgb(0, 0, 0), Color::rgb(100, 100, 100), Color::rgb(200, 200, 200), Color::rgb(255, 0, 0)];
        let stops = build_color_stops(&map, None).unwrap();
        // x += 1/3 three times: the last stop is not exactly 1 (LiveCharts accumulates too)
        let s = 1.0 / 3.0;
        assert_eq!(stops.iter().map(|x| x.0).collect::<Vec<_>>(), vec![0.0, s, s + s, s + s + s]);
        assert!(build_color_stops(&map[..1], None).is_err());
        assert!(build_color_stops(&map, Some(&[0.0, 1.0])).is_err());
    }

    #[test]
    fn interpolated_channels_truncate_and_clamp() {
        let map = [Color::rgba(0, 10, 200, 255), Color::rgba(255, 20, 100, 255)];
        let stops = build_color_stops(&map, None).unwrap();
        // a quarter of the way: (byte)(0 + 0.25 * 255) = 63, (byte)(200 - 25) = 175
        assert_eq!(interpolate_color(25.0, (0.0, 100.0), &map, &stops), Color::rgba(63, 12, 175, 255));
        assert_eq!(interpolate_color(-5.0, (0.0, 100.0), &map, &stops), map[0]);
        assert_eq!(interpolate_color(500.0, (0.0, 100.0), &map, &stops), map[1]);
        // one weight: the range is double.Epsilon, every weight at or over it maps to the last color
        assert_eq!(interpolate_color(7.0, (7.0, 7.0), &map, &stops), map[0]);
    }
}
