//! The geo map (GeoMapChart, MapFactory, CoreHeatLandSeries, GeoVisualElement, SKDefaultGeoTooltip): a chart kind of
//! its own ([`crate::chart::ChartKind::Map`]). Its lands are geometries of the chart's scene, one per contour of the
//! map it shows; the map itself (a parsed GeoJSON file) is shared and never changes ([`crate::geo::GeoMap`]).
//!
//! A map does not use the series pipeline: its heat land series color lands (a new solid paint per land and
//! measure), its hover finds the land under the pointer (its own tooltip, its own HoveredPointsChanged), and a
//! globe rotates through a motion property the chart reads when it measures: while a RotateTo is in flight the
//! chart asks for a forced update after every validated frame ([`crate::chart::Chart::forced_update`]).

use crate::chart::{Chart, ChartState};
use crate::drawing::{Align, Kind, KindState, Orientation, Paint, Placement, ZONE_DRAW_MARGIN, ZONE_NO_CLIP};
use crate::geo::{GeoMap, Ortho, Projection, Projector};
use crate::hover::TooltipPosition;
use crate::json::Json;
use crate::motion::{Anim, Color, Easing, Motion, Padding, Pt, Transitions};
use crate::recorder::verb;
use crate::scene::{GeomId, Marker, PaintId, Scene};
use std::rc::Rc;

/// The name of the world map a host registers (the map a GeoMap shows by default: LiveCharts embeds it, this port
/// gets it from the host, PLAN.md step 10).
pub const WORLD_MAP: &str = "world";

/// IWeigthedMapLand (HeatLand): a land's short name and its weight.
#[derive(Clone, Debug, PartialEq)]
pub struct HeatLand {
    pub name: String,
    pub value: f64,
}

/// HeatLandSeries.
pub struct HeatLandSeries {
    pub spec_id: Option<String>,
    pub type_name: String,
    /// Name (string.Empty by default).
    pub name: String,
    pub heat_map: Vec<Color>,
    pub color_stops: Option<Vec<f64>>,
    pub lands: Vec<HeatLand>,
    pub min_value: Option<f64>,
    pub max_value: Option<f64>,
    /// IsVisible: false by default, and never read by the map.
    pub is_visible: bool,
    pub is_visible_at_legend: bool,
    /// _everUsed: the lands this series colored (map land indexes).
    ever_used: Vec<usize>,
}

impl HeatLandSeries {
    /// new HeatLandSeries(): the light blue to blue heat map. Its _heatPaint (an empty paint task the series adds to
    /// the canvas) draws nothing, so it is left out.
    pub fn new() -> HeatLandSeries {
        HeatLandSeries {
            spec_id: None,
            type_name: "heatLand".into(),
            name: String::new(),
            heat_map: vec![Color::rgba(179, 229, 252, 255), Color::rgba(2, 136, 209, 255)],
            color_stops: None,
            lands: Vec::new(),
            min_value: None,
            max_value: None,
            is_visible: false,
            is_visible_at_legend: true,
            ever_used: Vec::new(),
        }
    }

    /// WeightBounds: the lands' values, then MinValue and MaxValue.
    pub fn weight_bounds(&self) -> (f64, f64) {
        let mut b = crate::chart::Bounds::new();
        for l in self.lands.iter() {
            b.append_value(l.value);
        }
        if let Some(m) = self.min_value {
            b.min = m;
        }
        if let Some(m) = self.max_value {
            b.max = m;
        }
        (b.min, b.max)
    }

    /// TryGetValue: the first land whose name equals the short name, ignoring case.
    fn try_get_value(&self, short_name: &str) -> Option<f64> {
        self.lands.iter().find(|l| eq_ignore_case(&l.name, short_name)).map(|l| l.value)
    }

    /// CoreHeatLandSeries.Measure: every land found in the map gets a new solid paint of its heat color; the lands
    /// colored before and not now lose theirs (ClearHeat).
    fn measure(&mut self, v: &mut MapView, sc: &mut Scene) {
        let bounds = self.weight_bounds();
        // the stops were checked when the series was set
        let stops = crate::heat::build_color_stops(&self.heat_map, self.color_stops.as_deref()).unwrap_or_default();
        let mut to_remove = self.ever_used.clone();
        for land in self.lands.iter() {
            let heat = crate::heat::interpolate_color(land.value as f32, bounds, &self.heat_map, &stops);
            let Some(li) = v.map.find_land(&land.name) else { continue };
            for &shape in v.shapes[li].iter().flatten() {
                let p = sc.add_paint(Paint::solid(heat, 1.0));
                sc.set_fill(shape, Some(p));
            }
            if !self.ever_used.contains(&li) {
                self.ever_used.push(li);
            }
            to_remove.retain(|&l| l != li);
        }
        self.clear_heat(v, sc, &to_remove);
    }

    /// ClearHeat: the lands' shapes lose their heat paint.
    fn clear_heat(&mut self, v: &MapView, sc: &mut Scene, lands: &[usize]) {
        for &li in lands {
            for &shape in v.shapes[li].iter().flatten() {
                sc.geoms[shape].fill = None;
            }
            self.ever_used.retain(|&l| l != li);
        }
    }

    /// Delete: every land it colored loses its heat paint.
    fn delete(&mut self, v: &MapView, sc: &mut Scene) {
        let used = std::mem::take(&mut self.ever_used);
        self.clear_heat(v, sc, &used);
    }
}

/// string.Equals(a, b, StringComparison.OrdinalIgnoreCase).
fn eq_ignore_case(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.chars().zip(b.chars()).all(|(x, y)| x == y || x.to_uppercase().eq(y.to_uppercase()))
}

/// GeoVisualElement wrapping the spec's "visual" (a drawn element at a longitude and a latitude).
pub struct GeoVisual {
    pub longitude: f64,
    pub latitude: f64,
    /// Visual.ZIndex.
    pub zindex: i32,
    /// The visual's drawn element.
    pub element: GeomId,
    /// Visual._drawnTask.
    task: Option<PaintId>,
}

impl GeoVisual {
    pub fn new(longitude: f64, latitude: f64, element: GeomId) -> GeoVisual {
        GeoVisual { longitude, latitude, zindex: 0, element, task: None }
    }

    fn trace(&self, m: &mut Marker) {
        m.geom(self.element);
        m.paint_opt(self.task);
    }
}

/// RotationTracker: the globe's center, two motion properties.
struct Rotation {
    x: Motion<f64>,
    y: Motion<f64>,
    transitions: Transitions,
    /// Animatable.IsValid: false while a transition runs (read by the measure).
    valid: bool,
}

/// SKDefaultGeoTooltip: a pop-up container in the overlay.
struct GeoTooltip {
    container: GeomId,
    initialized: bool,
    last_background: Option<PaintId>,
    last_text: Option<PaintId>,
    task: Option<PaintId>,
    is_open: bool,
}

const WEDGE: f32 = 10.0;
const PY: f32 = 4.0;
const PX: f32 = 8.0;

/// GeoMapChart's own state and the map view's properties.
pub struct MapView {
    /// ActiveMap: the map, shared with every chart showing it.
    pub map: Rc<GeoMap>,
    pub projection: Projection,
    /// MinLatitude, MaxLatitude, MinLongitude, MaxLongitude (NaN: the projection's default).
    pub bounds: [f64; 4],
    /// Stroke and Fill (a white stroke and a light gray fill by default, each view its own).
    pub stroke: Option<PaintId>,
    pub fill: Option<PaintId>,
    previous_stroke: Option<PaintId>,
    previous_fill: Option<PaintId>,
    /// The "default" layer's paints, used where the view's are null (created when first needed).
    layer_paints: Option<(PaintId, PaintId)>,
    pub series: Vec<HeatLandSeries>,
    /// Series that left the chart since the last measure (deleted before the next one measures its series).
    pub removed_series: Vec<HeatLandSeries>,
    pub visuals: Vec<GeoVisual>,
    /// Visual elements that left the chart since the last measure (CollectVisuals removes them from the canvas).
    pub removed_visuals: Vec<GeoVisual>,
    /// LandData.Shape: a land geometry per contour, by land then contour (None until the map first measures).
    shapes: Vec<Vec<Option<GeomId>>>,
    /// MapFactory._globeCircle (orthographic).
    globe: Option<GeomId>,
    rotation: Rotation,
    /// _lastProjector.
    last_projector: Option<Projector>,
    /// _hoveredLand and _hoveredChartPoints (the land of the hovered point).
    hovered_land: Option<usize>,
    hovered_points: Option<usize>,
    tooltip: GeoTooltip,
    is_tooltip_open: bool,
    /// _pointerDownPosition and _pointerDownIsClick.
    pointer_down_position: (f32, f32),
    pointer_down_is_click: bool,
}

/// What [`Chart::map_hover_enter`] leaves for [`Chart::map_hover_show`]: the land to show, or the tooltip to hide.
pub enum MapHover {
    Show { land: usize, center: (f32, f32) },
    Hide,
}

impl MapView {
    pub fn new(map: Rc<GeoMap>, sc: &mut Scene) -> MapView {
        let stroke = sc.add_paint(Paint::solid(Color::rgba(255, 255, 255, 255), 1.0));
        sc.paints[stroke].style = crate::drawing::STYLE_STROKE;
        let fill = sc.add_paint(Paint::solid(Color::rgba(240, 240, 240, 255), 1.0));
        sc.paints[fill].style = crate::drawing::STYLE_FILL;
        let shapes = map.lands.iter().map(|l| vec![None; l.data.len()]).collect();
        MapView {
            map,
            projection: Projection::Default,
            bounds: [f64::NAN; 4],
            stroke: Some(stroke),
            fill: Some(fill),
            previous_stroke: None,
            previous_fill: None,
            layer_paints: None,
            series: Vec::new(),
            removed_series: Vec::new(),
            visuals: Vec::new(),
            removed_visuals: Vec::new(),
            shapes,
            globe: None,
            rotation: Rotation {
                x: Motion::new(0.0),
                y: Motion::new(0.0),
                transitions: Transitions::default(),
                valid: true,
            },
            last_projector: None,
            hovered_land: None,
            hovered_points: None,
            tooltip: GeoTooltip {
                container: sc.container(Kind::PopUp),
                initialized: false,
                last_background: None,
                last_text: None,
                task: None,
                is_open: false,
            },
            is_tooltip_open: false,
            pointer_down_position: (0.0, 0.0),
            pointer_down_is_click: false,
        }
    }

    /// The objects the map keeps alive (the collector's roots).
    pub fn trace(&self, m: &mut Marker) {
        m.paint_opt(self.stroke);
        m.paint_opt(self.fill);
        m.paint_opt(self.previous_stroke);
        m.paint_opt(self.previous_fill);
        if let Some((s, f)) = self.layer_paints {
            m.paint(s);
            m.paint(f);
        }
        for s in self.shapes.iter().flatten().flatten() {
            m.geom(*s);
        }
        m.geom_opt(self.globe);
        for v in self.visuals.iter().chain(self.removed_visuals.iter()) {
            v.trace(m);
        }
        m.geom(self.tooltip.container);
        m.paint_opt(self.tooltip.task);
    }

    /// The first heat land series shown at the legend (GeoMapChart.EnumerateHeatLegendSources).
    pub fn heat_source(&self) -> Option<crate::heat::HeatSource<'_>> {
        self.series
            .iter()
            .find(|s| s.is_visible_at_legend)
            .map(|s| crate::heat::HeatSource { heat_map: &s.heat_map, weight_bounds: s.weight_bounds() })
    }

    /// CenterLongitude and CenterLatitude: the globe looks there at once (no transition).
    pub fn set_center(&mut self, longitude: f64, latitude: f64, now: i64) {
        let r = &mut self.rotation;
        // _rotation.RemoveTransition()
        r.x.set_anim(0);
        r.y.set_anim(0);
        r.x.set(longitude, now, &r.transitions, &mut r.valid);
        r.y.set(latitude, now, &r.transitions, &mut r.valid);
    }

    /// GeoMapChart.RotateTo: an animated rotation, the longitude by the shortest way.
    pub fn rotate_to(&mut self, mut longitude: f64, latitude: f64, duration_ms: i32, now: i64) {
        let r = &mut self.rotation;
        let start_lon = r.x.get(now, &r.transitions, &mut r.valid);
        let delta_lon = longitude - start_lon;
        if delta_lon > 180.0 {
            longitude = start_lon + (delta_lon - 360.0);
        } else if delta_lon < -180.0 {
            longitude = start_lon + (delta_lon + 360.0);
        }
        // SetTransition(new Animation(QuadraticInOut, duration)): every property takes it
        let i = r.transitions.reset(Some(Anim::new(duration_ms as i64, Easing::QuadraticInOut)));
        r.x.set_anim(i);
        r.y.set_anim(i);
        r.x.set(longitude, now, &r.transitions, &mut r.valid);
        r.y.set(latitude, now, &r.transitions, &mut r.valid);
    }

    /// The rotation is in flight: the last measure read it in the middle of a transition (_rotation.IsValid false).
    pub fn rotating(&self) -> bool {
        !self.rotation.valid
    }

    /// GetOrBuildProjector: the last measure's projector, or one for the whole control before the first measure.
    fn projector(&mut self, control: (f32, f32), now: i64) -> Projector {
        if let Some(p) = self.last_projector {
            return p;
        }
        let r = &mut self.rotation;
        let (x, y) = (r.x.get(now, &r.transitions, &mut r.valid), r.y.get(now, &r.transitions, &mut r.valid));
        Projector::build(self.projection, control, (0.0, 0.0), x, y, self.bounds)
    }

    /// MapFactory.GenerateLands (the viewport transform is the identity: no zoom or pan in this port).
    fn generate_lands(&mut self, st: &mut ChartState, projector: &Projector) {
        let sc = &mut st.scene;
        let fill_view = self.fill;
        if let Projector::Orthographic(o) = projector {
            let g = *self.globe.get_or_insert_with(|| sc.geom(Kind::Land));
            set_path(sc, g, vec![verb::ADD_CIRCLE, o.screen_center_x, o.screen_center_y, o.radius, 0.0]);
            if let Some(f) = fill_view {
                sc.paints[f].add_geometry(g);
            }
        } else if let Some(g) = self.globe.take() {
            for p in [self.fill, self.stroke].into_iter().flatten() {
                sc.paints[p].remove_geometry(g);
            }
        }
        // the default layer (the only one): the view's paints, else the layer's
        let (stroke, fill) = match (self.stroke, self.fill) {
            (Some(s), Some(f)) => (s, f),
            (s, f) => {
                let (ls, lf) = *self.layer_paints.get_or_insert_with(|| {
                    let ls = sc.add_paint(Paint::solid(Color::rgba(33, 150, 243, 255), 1.0));
                    let lf = sc.add_paint(Paint::solid(Color::rgba(33, 150, 243, 50), 1.0));
                    (ls, lf)
                });
                (s.unwrap_or(ls), f.unwrap_or(lf))
            }
        };
        st.canvas.add_task(fill, ZONE_DRAW_MARGIN);
        st.canvas.add_task(stroke, ZONE_DRAW_MARGIN);
        let map = self.map.clone();
        for (li, land) in map.lands.iter().enumerate() {
            for (di, data) in land.data.iter().enumerate() {
                let shape = *self.shapes[li][di].get_or_insert_with(|| sc.geom(Kind::Land));
                match projector {
                    Projector::Orthographic(o) => match orthographic_path(o, &data.coordinates) {
                        None => {
                            // the whole polygon is on the far side
                            set_path(sc, shape, Vec::new());
                            sc.paints[stroke].remove_geometry(shape);
                            sc.paints[fill].remove_geometry(shape);
                        }
                        Some(path) => {
                            set_path(sc, shape, path);
                            sc.paints[stroke].add_geometry(shape);
                            sc.paints[fill].add_geometry(shape);
                        }
                    },
                    _ => {
                        sc.paints[stroke].add_geometry(shape);
                        sc.paints[fill].add_geometry(shape);
                        // a segment per point, each at its point (Xi = xp, which is every point's own), drawn as
                        // MoveTo(first), then LineTo every segment
                        let mut path = Vec::with_capacity(3 * data.coordinates.len() + 3);
                        for (i, &(lon, lat)) in data.coordinates.iter().enumerate() {
                            let (x, y) = projector.to_map(lon, lat);
                            if i == 0 {
                                path.extend_from_slice(&[verb::MOVE, x, y]);
                            }
                            path.extend_from_slice(&[verb::LINE, x, y]);
                        }
                        set_path(sc, shape, path);
                    }
                }
            }
        }
    }

    /// FindLandAt: the first land (in the map's order) whose contour contains the point.
    fn find_land_at(&self, sc: &Scene, p: (f32, f32)) -> Option<usize> {
        for (li, shapes) in self.shapes.iter().enumerate() {
            for shape in shapes.iter().flatten() {
                let KindState::Land(path) = &sc.geoms[*shape].state else { continue };
                if path_contains(path, p.0, p.1) {
                    return Some(li);
                }
            }
        }
        None
    }

    /// ComputeLandScreenCenter: the center of the bounds of the land's largest visible contour (the pointer when
    /// none is visible).
    fn land_center(&self, land: usize, projector: &Projector, pointer: (f32, f32)) -> (f32, f32) {
        let (mut best, mut best_area) = ((0f32, 0f32, 0f32, 0f32), -1f32);
        for data in self.map.lands[land].data.iter() {
            let (mut min_x, mut min_y, mut max_x, mut max_y) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
            let mut any = false;
            for &(lon, lat) in data.coordinates.iter() {
                if !projector.is_visible(lon, lat) {
                    continue;
                }
                let (px, py) = projector.to_map(lon, lat);
                if px < min_x {
                    min_x = px;
                }
                if py < min_y {
                    min_y = py;
                }
                if px > max_x {
                    max_x = px;
                }
                if py > max_y {
                    max_y = py;
                }
                any = true;
            }
            if !any {
                continue;
            }
            let area = (max_x - min_x) * (max_y - min_y);
            if area > best_area {
                best_area = area;
                best = (min_x, min_y, max_x, max_y);
            }
        }
        if best_area < 0.0 {
            return pointer;
        }
        ((best.0 + best.2) / 2.0, (best.1 + best.3) / 2.0)
    }

    /// The hovered points' JSON (MapEvents.Points): {"series": null, "land", "landName", "index"}.
    fn points_json(&self, land: Option<usize>) -> Json {
        let Some(l) = land else { return Json::Arr(Vec::new()) };
        let d = &self.map.lands[l];
        Json::Arr(vec![Json::Obj(vec![
            ("series".into(), Json::Null),
            ("land".into(), Json::Str(d.short_name.clone())),
            ("landName".into(), Json::Str(d.name.clone())),
            ("index".into(), Json::Num(0.0)),
        ])])
    }
}

/// A land geometry's path.
fn set_path(sc: &mut Scene, g: GeomId, path: Vec<f32>) {
    if let KindState::Land(p) = &mut sc.geoms[g].state {
        **p = path;
    }
}

/// MapFactory.BuildOrthographicPath: the visible part of a ring, its exits and entries on the horizon joined along
/// the disc's edge; None when no point is visible.
fn orthographic_path(o: &Ortho, coordinates: &[(f64, f64)]) -> Option<Vec<f32>> {
    if coordinates.is_empty() || !coordinates.iter().any(|&(lon, lat)| o.is_visible(lon, lat)) {
        return None;
    }
    let mut path = Vec::with_capacity(3 * coordinates.len() + 3);
    let mut started = false;
    let (mut first_x, mut first_y) = (0f32, 0f32);
    let (mut last_exit_x, mut last_exit_y) = (0f32, 0f32);
    let mut has_pending_exit = false;
    let n = coordinates.len();
    for i in 0..n {
        let cur = coordinates[i];
        let next = coordinates[(i + 1) % n];
        let cur_vis = o.is_visible(cur.0, cur.1);
        let next_vis = o.is_visible(next.0, next.1);
        if cur_vis {
            let (px, py) = o.to_map(cur.0, cur.1);
            if !started {
                path.extend_from_slice(&[verb::MOVE, px, py]);
                first_x = px;
                first_y = py;
                started = true;
            } else {
                path.extend_from_slice(&[verb::LINE, px, py]);
            }
            if !next_vis {
                let hp = find_horizon_point(o, cur, next);
                let (hx, hy) = o.to_map(hp.0, hp.1);
                path.extend_from_slice(&[verb::LINE, hx, hy]);
                last_exit_x = hx;
                last_exit_y = hy;
                has_pending_exit = true;
            }
        } else if next_vis {
            let hp = find_horizon_point(o, next, cur);
            let (hx, hy) = o.to_map(hp.0, hp.1);
            if has_pending_exit {
                emit_horizon_arc(o, &mut path, (last_exit_x, last_exit_y), (hx, hy));
                has_pending_exit = false;
            }
            if !started {
                path.extend_from_slice(&[verb::MOVE, hx, hy]);
                first_x = hx;
                first_y = hy;
                started = true;
            } else {
                path.extend_from_slice(&[verb::LINE, hx, hy]);
            }
        }
    }
    if has_pending_exit {
        emit_horizon_arc(o, &mut path, (last_exit_x, last_exit_y), (first_x, first_y));
    }
    if started {
        path.push(verb::CLOSE);
    }
    started.then_some(path)
}

/// MapFactory.EmitHorizonArc: the disc's edge from one point to another, the short way, in 3° steps.
fn emit_horizon_arc(o: &Ortho, path: &mut Vec<f32>, from: (f32, f32), to: (f32, f32)) {
    use std::f64::consts::PI;
    let (cx, cy, r) = (o.screen_center_x, o.screen_center_y, o.radius);
    let a0 = ((from.1 - cy) as f64).atan2((from.0 - cx) as f64);
    let a1 = ((to.1 - cy) as f64).atan2((to.0 - cx) as f64);
    let mut delta = a1 - a0;
    if delta > PI {
        delta -= 2.0 * PI;
    } else if delta < -PI {
        delta += 2.0 * PI;
    }
    const STEP_RAD: f64 = 3.0 * PI / 180.0;
    let steps = 1.max((delta.abs() / STEP_RAD).ceil() as i32);
    let d_step = delta / steps as f64;
    for i in 1..=steps {
        let a = a0 + d_step * i as f64;
        let x = (cx as f64 + r as f64 * a.cos()) as f32;
        let y = (cy as f64 + r as f64 * a.sin()) as f32;
        path.extend_from_slice(&[verb::LINE, x, y]);
    }
}

/// MapFactory.FindHorizonPoint: 15 bisections between a visible and a hidden point.
fn find_horizon_point(o: &Ortho, vis: (f64, f64), invis: (f64, f64)) -> (f64, f64) {
    let (mut a_lon, mut a_lat) = vis;
    let (mut b_lon, mut b_lat) = invis;
    for _ in 0..15 {
        let mid_lon = (a_lon + b_lon) * 0.5;
        let mid_lat = (a_lat + b_lat) * 0.5;
        if o.is_visible(mid_lon, mid_lat) {
            a_lon = mid_lon;
            a_lat = mid_lat;
        } else {
            b_lon = mid_lon;
            b_lat = mid_lat;
        }
    }
    ((a_lon + b_lon) * 0.5, (a_lat + b_lat) * 0.5)
}

/// SKPath.Contains (the recording shim's PathGeometry.Contains, nonzero winding) for a path of moves, lines and
/// closes: a ray towards +x counts the edges it crosses, each contour closed.
pub fn path_contains(path: &[f32], x: f32, y: f32) -> bool {
    let mut winding = 0i32;
    let (mut start, mut last) = ((0f32, 0f32), (0f32, 0f32));
    let edge = |a: (f32, f32), b: (f32, f32), winding: &mut i32| {
        if a.1 == b.1 {
            return;
        }
        let (mut a, mut b, mut dir) = (a, b, 1);
        if a.1 > b.1 {
            std::mem::swap(&mut a, &mut b);
            dir = -1;
        }
        if y < a.1 || y >= b.1 {
            return;
        }
        let cross = (b.0 - a.0) * (y - a.1) - (x - a.0) * (b.1 - a.1);
        if cross <= 0.0 {
            return;
        }
        *winding += dir;
    };
    let mut i = 0;
    while i < path.len() {
        let v = path[i];
        if v == verb::MOVE {
            if last != start {
                edge(last, start, &mut winding);
            }
            start = (path[i + 1], path[i + 2]);
            last = start;
            i += 3;
        } else if v == verb::LINE {
            let p = (path[i + 1], path[i + 2]);
            edge(last, p, &mut winding);
            last = p;
            i += 3;
        } else if v == verb::CLOSE {
            edge(last, start, &mut winding);
            last = start;
            i += 1;
        } else {
            // AddCircle (the globe's disc, never hit-tested)
            i += 5;
        }
    }
    if last != start {
        edge(last, start, &mut winding);
    }
    winding != 0
}

/// TextInfo.ToTitleCase (invariant): each word's first letter upper case, the rest of it lower case (a word that has
/// no lower case letter stays as it is). An apostrophe continues a word; separators are spaces, punctuation and
/// symbols.
pub fn to_title_case(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    let separator = |c: char| !(c.is_alphanumeric() || c == '\'' || is_mark(c));
    while i < chars.len() {
        let c = chars[i];
        if !c.is_alphabetic() {
            out.push(c);
            i += 1;
            continue;
        }
        out.extend(c.to_uppercase());
        i += 1;
        let start = i;
        let mut has_lower = c.is_lowercase();
        while i < chars.len() {
            let d = chars[i];
            if d.is_alphabetic() {
                has_lower |= d.is_lowercase();
            } else if d == '\'' {
                has_lower = true;
            } else if separator(d) {
                break;
            }
            i += 1;
        }
        for &d in chars[start..i].iter() {
            if has_lower {
                out.extend(d.to_lowercase());
            } else {
                out.push(d);
            }
        }
    }
    out
}

/// A combining mark (NonSpacingMark, SpacingCombiningMark, EnclosingMark), the common ranges.
fn is_mark(c: char) -> bool {
    matches!(c as u32, 0x0300..=0x036F | 0x1AB0..=0x1AFF | 0x1DC0..=0x1DFF | 0x20D0..=0x20FF | 0xFE20..=0xFE2F)
}

impl Chart {
    /// GeoMapChart.Measure; false when the draw margin is empty (nothing is drawn). A map raises neither Measuring
    /// nor UpdateStarted, and never rebuilds its animation (Chart.Animation stays the zero-length default).
    pub(crate) fn measure_map(&mut self, v: &mut MapView) -> bool {
        let now = self.st.scene.time.elapsed;
        // Stroke and Fill (when they changed): the stroke above the fill (GeoMapStrokeZIndex)
        if v.previous_stroke != v.stroke {
            if let Some(p) = v.previous_stroke {
                self.st.canvas.remove_task(p);
            }
            if let Some(p) = v.stroke {
                let paint = &mut self.st.scene.paints[p];
                if paint.zindex == 0.0 {
                    paint.zindex = 2.0;
                }
                paint.style = crate::drawing::STYLE_STROKE;
                self.st.canvas.add_task(p, ZONE_DRAW_MARGIN);
            }
            v.previous_stroke = v.stroke;
        }
        if v.previous_fill != v.fill {
            if let Some(p) = v.previous_fill {
                self.st.canvas.remove_task(p);
            }
            if let Some(p) = v.fill {
                self.st.scene.paints[p].style = crate::drawing::STYLE_FILL;
                self.st.canvas.add_task(p, ZONE_DRAW_MARGIN);
            }
            v.previous_fill = v.fill;
        }
        self.st.control_size = (self.width, self.height);
        // the provisional draw margin (the heat legend sizes its bar with it)
        self.set_draw_margin(Padding::all(0.0));
        let mut m = Padding::all(0.0);
        let (mut ts, mut bs, mut ls, mut rs) = (0f32, 0f32, 0f32, 0f32);
        if let Some(t) = self.title.as_mut() {
            // MeasureTitle
            t.apply_theme(&mut self.st.scene);
            let size = t.hit_box_size(&mut self.st.scene);
            m.t = size.1;
            ts = size.1;
            self.title_height = size.1;
        }
        self.draw_legend(&mut ts, &mut bs, &mut ls, &mut rs, Some(v));
        m.t = ts;
        m.b = bs;
        m.l = ls;
        m.r = rs;
        self.set_draw_margin(m);
        self.add_title_to_chart();
        if self.st.draw_margin_size.0 <= 0.0 || self.st.draw_margin_size.1 <= 0.0 {
            return false; // HidePlotZones (not ported: the specs never get here at 900x600)
        }
        let r = &mut v.rotation;
        r.valid = true;
        let rot_x = r.x.get(now, &r.transitions, &mut r.valid);
        let rot_y = r.y.get(now, &r.transitions, &mut r.valid);
        let projector = Projector::build(
            v.projection,
            self.st.draw_margin_size,
            self.st.draw_margin_location,
            rot_x,
            rot_y,
            v.bounds,
        );
        v.last_projector = Some(projector);
        self.st.canvas.zones[ZONE_NO_CLIP].clip = None;
        self.st.canvas.zones[ZONE_DRAW_MARGIN].clip = Some(projector.rect());
        v.generate_lands(&mut self.st, &projector);
        // the series that left are deleted before the others measure (#962)
        let mut removed = std::mem::take(&mut v.removed_series);
        for s in removed.iter_mut() {
            s.delete(v, &mut self.st.scene);
        }
        let mut series = std::mem::take(&mut v.series);
        for s in series.iter_mut() {
            s.measure(v, &mut self.st.scene);
        }
        v.series = series;
        // the visual elements (AddVisual: GeoVisualElement.Invalidate)
        for i in 0..v.visuals.len() {
            self.invalidate_geo_visual(v, i, now);
        }
        // CollectVisuals: the elements that left
        for gv in std::mem::take(&mut v.removed_visuals) {
            if let Some(t) = gv.task {
                self.st.canvas.remove_task(t);
            }
        }
        if let Some(land) = v.hovered_land {
            if self.tooltip_position != TooltipPosition::Hidden {
                let center = v.land_center(land, &projector, self.pointer_position);
                self.show_geo_tooltip(v, land, center);
            }
        }
        self.st.canvas.invalidate();
        true
    }

    /// GeoVisualElement.Invalidate: the visual at its projected location, or off the canvas when its point is not
    /// visible (the far side of a globe).
    fn invalidate_geo_visual(&mut self, v: &mut MapView, i: usize, now: i64) {
        let control = self.st.control_size;
        let projector = v.projector(control, now);
        let gv = &mut v.visuals[i];
        let sc = &mut self.st.scene;
        if !projector.is_visible(gv.longitude, gv.latitude) {
            // Visual.RemoveFromUI: its drawn task leaves the canvas
            if let Some(t) = gv.task.take() {
                self.st.canvas.remove_task(t);
            }
            return;
        }
        let (x, y) = projector.to_map(gv.longitude, gv.latitude);
        let e = &mut sc.geoms[gv.element];
        e.set_x(x);
        e.set_y(y);
        // Visual.Invalidate: Underlay below the series, NoClip above
        let zone = if gv.zindex < 0 { crate::drawing::ZONE_UNDERLAY } else { ZONE_NO_CLIP };
        let empty = gv.task.map(|t| sc.paints[t].geometries.is_empty()).unwrap_or(true);
        if empty {
            sc.animate_all(gv.element, self.st.animation);
            let t = sc.add_paint(Paint::drawn_task(gv.element));
            self.st.canvas.add_task(t, zone);
            gv.task = Some(t);
        } else if let Some(t) = gv.task {
            self.st.canvas.remove_task(t);
            self.st.canvas.add_task(t, zone);
        }
        let t = gv.task.unwrap();
        sc.paints[t].zindex = gv.zindex as f64;
    }

    /// SKDefaultGeoTooltip.Show: the land's name and the series' values, above the land's center (below it when
    /// there is no room above), kept in the control.
    fn show_geo_tooltip(&mut self, v: &mut MapView, land: usize, center: (f32, f32)) {
        let background = self.tooltip_background_paint;
        let text = self.tooltip_text_paint;
        let t = &mut v.tooltip;
        let sc = &mut self.st.scene;
        if !t.initialized || background != t.last_background || text != t.last_text {
            // Initialize
            let bg = background.unwrap_or(self.theme.tooltip_background_paint);
            let shape = sc.geoms[t.container].shape();
            sc.set_fill(shape, Some(bg));
            let popup = sc.geoms[shape].popup_mut();
            popup.wedge = WEDGE as f64;
            popup.wedge_thickness = 3.0;
            sc.geoms[t.container].animate_opacity_scale_xy(Anim::new(150, Easing::ease_out()));
            t.initialized = true;
            t.last_background = background;
            t.last_text = text;
        }
        let empty = t.task.map(|p| sc.paints[p].geometries.is_empty()).unwrap_or(true);
        if empty {
            let task = sc.add_paint(Paint::drawn_task(t.container));
            sc.paints[task].zindex = 10100.0;
            self.st.canvas.add_task(task, crate::drawing::ZONE_OVERLAY);
            t.task = Some(task);
        }
        let c = &mut sc.geoms[t.container];
        c.set_opacity(1.0);
        c.set_scale(Pt::new(1.0, 1.0));
        t.is_open = true;

        // the rows: the land's name, then "{series}: {value:N2}" per series with a value for it
        let name = to_title_case(&v.map.lands[land].name);
        let short = &v.map.lands[land].short_name;
        let values: Vec<String> = v
            .series
            .iter()
            .filter_map(|s| {
                s.try_get_value(short).map(|value| {
                    let n = crate::format::number(value, 2);
                    if s.name.is_empty() {
                        n
                    } else {
                        format!("{}: {n}", s.name)
                    }
                })
            })
            .collect();
        let text_size = if self.tooltip_text_size <= 0.0 { 16.0 } else { self.tooltip_text_size as f32 };
        let font = text.unwrap_or(self.theme.tooltip_text_paint);
        let explicit = !matches!(self.tooltip_position, TooltipPosition::Auto | TooltipPosition::Hidden);
        let mut placement =
            if self.tooltip_position == TooltipPosition::Bottom { Placement::Bottom } else { Placement::Top };
        let layout = geo_tooltip_layout(sc, &name, &values, font, text_size, placement);
        sc.geoms[t.container].set_content(Some(layout));
        let mut size = sc.measure(t.container);
        let x0 = center.0 - size.0 / 2.0;
        let mut x = x0;
        let mut y = if placement == Placement::Bottom { center.1 } else { center.1 - size.1 };
        let (cw, ch) = self.st.control_size;
        if !explicit {
            if placement == Placement::Top && y < 0.0 {
                placement = Placement::Bottom;
                let layout = geo_tooltip_layout(sc, &name, &values, font, text_size, placement);
                sc.geoms[t.container].set_content(Some(layout));
                size = sc.measure(t.container);
                y = center.1;
            } else if placement == Placement::Bottom && y + size.1 > ch {
                placement = Placement::Top;
                let layout = geo_tooltip_layout(sc, &name, &values, font, text_size, placement);
                sc.geoms[t.container].set_content(Some(layout));
                size = sc.measure(t.container);
                y = center.1 - size.1;
            }
        }
        if x < 0.0 {
            x = 0.0;
        }
        if x + size.0 > cw {
            x = cw - size.0;
        }
        if y + size.1 > ch {
            y = ch - size.1;
        }
        let c = &mut sc.geoms[t.container];
        c.set_x(x);
        c.set_y(y);
        let shape = sc.geoms[t.container].shape();
        sc.geoms[shape].popup_mut().placement = placement;
        self.st.canvas.invalidate();
    }

    /// SKDefaultGeoTooltip.Hide.
    fn hide_geo_tooltip(&mut self, v: &mut MapView) {
        let t = &mut v.tooltip;
        if !t.is_open {
            return;
        }
        t.is_open = false;
        let c = &mut self.st.scene.geoms[t.container];
        c.set_opacity(0.0);
        c.set_scale(Pt::new(0.85, 0.85));
        self.st.canvas.invalidate();
    }

    /// GeoMapChart.TooltipThrottlerUnlocked, up to HoveredPointsChanged: the land under the pointer, the event when
    /// the hovered land changed. None when there is nothing more to do.
    pub(crate) fn map_hover_enter(&mut self) -> Option<MapHover> {
        let mut kind = std::mem::take(&mut self.kind);
        let r = match &mut kind {
            crate::chart::ChartKind::Map(v) => self.map_hover_enter_in(v),
            _ => None,
        };
        self.kind = kind;
        r
    }

    fn map_hover_enter_in(&mut self, v: &mut MapView) -> Option<MapHover> {
        if !self.loaded || self.panning || !self.is_pointer_in {
            return None;
        }
        let pointer = self.pointer_position;
        let now = self.st.scene.time.elapsed;
        let Some(land) = v.find_land_at(&self.st.scene, pointer) else {
            if let Some(old) = v.hovered_points.take() {
                let previous = v.points_json(Some(old));
                self.raise(
                    "hoveredPointsChanged",
                    vec![("points".into(), Json::Arr(Vec::new())), ("previous".into(), previous)],
                );
            }
            return Some(MapHover::Hide);
        };
        if Some(land) == v.hovered_land {
            return None;
        }
        let projector = v.projector(self.st.control_size, now);
        let center = v.land_center(land, &projector, pointer);
        let old = v.hovered_points.replace(land);
        v.hovered_land = Some(land);
        let points = v.points_json(Some(land));
        let previous = v.points_json(old);
        self.raise("hoveredPointsChanged", vec![("points".into(), points), ("previous".into(), previous)]);
        Some(MapHover::Show { land, center })
    }

    /// GeoMapChart.TooltipThrottlerUnlocked, after HoveredPointsChanged: the tooltip shows the land, or hides.
    pub(crate) fn map_hover_show(&mut self, h: MapHover) {
        let mut kind = std::mem::take(&mut self.kind);
        if let crate::chart::ChartKind::Map(v) = &mut kind {
            let enabled = self.tooltip_position != TooltipPosition::Hidden;
            match h {
                MapHover::Hide => {
                    if enabled && v.is_tooltip_open {
                        v.hovered_land = None;
                        v.is_tooltip_open = false;
                        self.hide_geo_tooltip(v);
                        self.st.canvas.invalidate();
                    }
                }
                MapHover::Show { land, center } => {
                    if enabled && land < v.map.lands.len() {
                        v.is_tooltip_open = true;
                        self.show_geo_tooltip(v, land, center);
                        self.st.canvas.invalidate();
                    }
                }
            }
        }
        self.kind = kind;
    }

    /// GeoMapChart.InvokePointerLeft: the tooltip hides and the hovered land leaves (HoveredPointsChanged).
    pub(crate) fn map_pointer_left(&mut self, v: &mut MapView) {
        if v.is_tooltip_open {
            v.hovered_land = None;
            v.is_tooltip_open = false;
            self.hide_geo_tooltip(v);
            self.st.canvas.invalidate();
        }
        if let Some(old) = v.hovered_points.take() {
            let previous = v.points_json(Some(old));
            self.raise(
                "hoveredPointsChanged",
                vec![("points".into(), Json::Arr(Vec::new())), ("previous".into(), previous)],
            );
        }
    }

    /// GeoMapChart.InvokePointerDown: a click starts.
    pub(crate) fn map_pointer_down(&mut self, v: &mut MapView, p: (f32, f32)) {
        v.pointer_down_position = p;
        v.pointer_down_is_click = true;
    }

    /// GeoMapChart.InvokePointerMove: a move past 5 px is not a click.
    pub(crate) fn map_pointer_move(&mut self, v: &mut MapView, p: (f32, f32)) {
        if self.pointer_down {
            let (dx, dy) = (p.0 - v.pointer_down_position.0, p.1 - v.pointer_down_position.1);
            if dx * dx + dy * dy > 25.0 {
                v.pointer_down_is_click = false;
            }
        }
    }

    /// GeoMapChart.InvokePointerUp: a click on a land raises DataPointerDown with it.
    pub(crate) fn map_pointer_up(&mut self, v: &mut MapView, p: (f32, f32)) {
        let was_click = v.pointer_down_is_click;
        v.pointer_down_is_click = false;
        if was_click {
            if let Some(land) = v.find_land_at(&self.st.scene, p) {
                let points = v.points_json(Some(land));
                self.raise("dataPointerDown", vec![("points".into(), points)]);
            }
        }
    }

    /// GeoMap.GetPointsAt: the land at a position.
    pub(crate) fn map_points_at(&self, v: &MapView, p: (f32, f32)) -> Json {
        v.points_json(v.find_land_at(&self.st.scene, p))
    }

    /// GeoMapChart.Unload: the tooltip hides, the hovered land and the map's paints leave, the series are measured
    /// again from scratch (MapFactory.Dispose: the lands' shapes are new on the next load).
    pub(crate) fn map_unload(&mut self, v: &mut MapView) {
        if v.is_tooltip_open {
            self.hide_geo_tooltip(v);
            v.is_tooltip_open = false;
        }
        v.hovered_land = None;
        // the hovered land leaves its hover as on a pointer leave, so the next hover does not report it as the
        // previous one
        if let Some(old) = v.hovered_points.take() {
            let previous = v.points_json(Some(old));
            self.raise(
                "hoveredPointsChanged",
                vec![("points".into(), Json::Arr(Vec::new())), ("previous".into(), previous)],
            );
        }
        for p in [v.stroke, v.fill].into_iter().flatten() {
            self.st.canvas.remove_task(p);
        }
        v.previous_stroke = None;
        v.previous_fill = None;
        for s in v.series.iter_mut() {
            s.ever_used.clear();
        }
        v.removed_series.clear();
        // MapFactory.Dispose: LandData.Shape = null, the globe forgotten
        for shapes in v.shapes.iter_mut() {
            for s in shapes.iter_mut() {
                *s = None;
            }
        }
        v.globe = None;
    }
}

/// SKDefaultGeoTooltip.GetLayout: a vertical stack, centered, padded on the wedge's side.
fn geo_tooltip_layout(
    sc: &mut Scene,
    name: &str,
    values: &[String],
    paint: PaintId,
    text_size: f32,
    placement: Placement,
) -> GeomId {
    let stack = sc.stack(Orientation::Vertical);
    sc.geoms[stack].set_padding(if placement == Placement::Bottom {
        Padding { l: PX, t: PY + WEDGE, r: PX, b: PY }
    } else {
        Padding { l: PX, t: PY, r: PX, b: PY + WEDGE }
    });
    let lw = crate::legend::MAX_LABELS_WIDTH as f32;
    let label = |sc: &mut Scene, text: String, padding: Padding| {
        let l = sc.geom(Kind::Label);
        let s = sc.geoms[l].label_mut();
        s.text = text;
        s.max_width = lw;
        s.v_align = Align::Start;
        s.h_align = Align::Start;
        sc.set_fill(l, Some(paint));
        let g = &mut sc.geoms[l];
        g.set_text_size(text_size);
        g.set_padding(padding);
        l
    };
    let pad = if values.is_empty() { 0.0 } else { 8.0 };
    let title = label(sc, name.to_string(), Padding { l: 0.0, t: 0.0, r: 0.0, b: pad });
    sc.geoms[stack].stack_mut().children.push(title);
    for v in values {
        let l = label(sc, v.clone(), Padding::all(0.0));
        sc.geoms[stack].stack_mut().children.push(l);
    }
    stack
}

#[cfg(test)]
mod tests {
    use super::*;

    /// TextInfo.ToTitleCase on the world map's names.
    #[test]
    fn title_case_as_dotnet() {
        assert_eq!(to_title_case("united states of america"), "United States Of America");
        assert_eq!(to_title_case("côte d'ivoire"), "Côte D'ivoire");
        assert_eq!(to_title_case("guinea-bissau"), "Guinea-Bissau");
        assert_eq!(to_title_case("dem. rep. congo"), "Dem. Rep. Congo");
        assert_eq!(to_title_case("USA and FR"), "USA And FR");
    }

    /// The shim's winding test: inside a square, outside it, on its edges (the bottom and left in, the top and right
    /// out), and an unclosed contour closed implicitly.
    #[test]
    fn path_contains_counts_windings() {
        let sq = [
            verb::MOVE,
            0.0,
            0.0,
            verb::LINE,
            0.0,
            0.0,
            verb::LINE,
            10.0,
            0.0,
            verb::LINE,
            10.0,
            10.0,
            verb::LINE,
            0.0,
            10.0,
        ];
        assert!(path_contains(&sq, 5.0, 5.0));
        assert!(!path_contains(&sq, 15.0, 5.0));
        assert!(path_contains(&sq, 5.0, 0.0));
        assert!(!path_contains(&sq, 5.0, 10.0));
        assert!(!path_contains(&[], 1.0, 1.0));
    }
}
