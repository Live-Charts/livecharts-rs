//! Treemaps: TreemapLayout.Squarify, CoreTreemapSeries (TreemapSeries<TreemapNode, RoundedRectangleGeometry,
//! LabelGeometry>) and the treemap chart's partition of the draw margin (TreemapChartEngine).
//!
//! A tree's nodes are entities of their series ([`crate::series::Model::Treemap`]): a node's children are entity ids
//! in the same arena. The series keeps its visuals, labels and points per node in insertion-ordered maps keyed by
//! the node's id, as CoreTreemapSeries keys its dictionaries by the node object; the maps keep their nodes alive
//! (the collector marks their keys) until a measure that no longer reaches a node reaps it.

use crate::chart::ChartState;
use crate::drawing::{Align, Kind, ZONE_NO_CLIP};
use crate::hover::Area;
use crate::motion::{Anim, Padding, Pt};
use crate::netset::{FastMap, NetMap};
use crate::scene::{Arena, GeomId, Marker, PaintId, Scene};
use crate::series::{Entity, EntityId, Item, Model, Point, PointId, Series};

/// A TreemapNode: Value, Name and Children (None: a leaf; a null child is skipped).
pub struct TreeNode {
    pub value: f64,
    pub name: Option<String>,
    pub children: Option<Vec<Option<EntityId>>>,
}

/// LvcRectangle.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// TreemapLayout.Squarify: the items laid out in rows along the shorter side, each row closed when one more item
/// would make its worst aspect ratio worse. Items of no weight (zero, negative, NaN or infinite) are left out; the
/// rest go by weight, descending (List.Sort: unstable).
pub fn squarify<T: Copy>(mut items: Vec<(f64, T)>, rect: Rect) -> Vec<(T, Rect)> {
    let mut placements = Vec::with_capacity(items.len());
    if items.is_empty() || rect.w <= 0.0 || rect.h <= 0.0 {
        return placements;
    }
    items.retain(|p| !(p.0 <= 0.0 || p.0.is_nan() || p.0.is_infinite()));
    if items.is_empty() {
        return placements;
    }
    crate::netsort::sort(&mut items, |a, b| crate::netsort::compare_f64(b.0, a.0));
    let mut total = 0.0;
    for p in items.iter() {
        total += p.0;
    }
    if total <= 0.0 {
        return placements;
    }
    // Width * Height in float, over a double
    let scale = (rect.w * rect.h) as f64 / total;
    let areas: Vec<f64> = items.iter().map(|p| p.0 * scale).collect();
    let mut idx = 0;
    let mut current = rect;
    while idx < items.len() {
        let row_start = idx;
        let mut row_sum = 0.0;
        let mut row_min = f64::MAX;
        let mut row_max = 0.0;
        let mut worst = f64::MAX;
        let shorter = current.w.min(current.h) as f64;
        while idx < items.len() {
            let a = areas[idx];
            let new_sum = row_sum + a;
            let new_min = if a < row_min { a } else { row_min };
            let new_max = if a > row_max { a } else { row_max };
            let new_worst = worst_ratio(new_max, new_min, shorter, new_sum);
            if idx == row_start || new_worst <= worst {
                row_sum = new_sum;
                row_min = new_min;
                row_max = new_max;
                worst = new_worst;
                idx += 1;
            } else {
                break;
            }
        }
        let depth = row_sum / shorter;
        let is_horizontal_row = current.w <= current.h;
        let mut cursor_x = current.x as f64;
        let mut cursor_y = current.y as f64;
        for k in row_start..idx {
            let extent = areas[k] / depth;
            let child = if is_horizontal_row {
                let r = Rect { x: cursor_x as f32, y: cursor_y as f32, w: extent as f32, h: depth as f32 };
                cursor_x += extent;
                r
            } else {
                let r = Rect { x: cursor_x as f32, y: cursor_y as f32, w: depth as f32, h: extent as f32 };
                cursor_y += extent;
                r
            };
            placements.push((items[k].1, child));
        }
        current = if is_horizontal_row {
            Rect {
                x: current.x,
                y: (current.y as f64 + depth) as f32,
                w: current.w,
                h: (current.h as f64 - depth) as f32,
            }
        } else {
            Rect {
                x: (current.x as f64 + depth) as f32,
                y: current.y,
                w: (current.w as f64 - depth) as f32,
                h: current.h,
            }
        };
    }
    placements
}

fn worst_ratio(max_area: f64, min_area: f64, shorter: f64, row_area_sum: f64) -> f64 {
    let s2 = shorter * shorter;
    let sum2 = row_area_sum * row_area_sum;
    let r1 = max_area * s2 / sum2;
    let r2 = sum2 / (min_area * s2);
    if r1 > r2 {
        r1
    } else {
        r2
    }
}

/// CoreTreemapSeries' own properties and its per-node state.
pub struct TreemapProps {
    pub padding: f64,
    pub corner_radius: f64,
    /// AssignedRectangle: the series' part of the draw margin (empty: the whole draw margin).
    pub assigned: Rect,
    node_visuals: NetMap<EntityId, GeomId>,
    node_labels: NetMap<EntityId, GeomId>,
    node_points: NetMap<EntityId, PointId>,
    seen: NetMap<EntityId, ()>,
    labeled: NetMap<EntityId, ()>,
    weights: FastMap<EntityId, f64>,
}

impl Default for TreemapProps {
    fn default() -> Self {
        TreemapProps {
            padding: 2.0,
            corner_radius: 0.0,
            assigned: Rect::default(),
            node_visuals: NetMap::new(),
            node_labels: NetMap::new(),
            node_points: NetMap::new(),
            seen: NetMap::new(),
            labeled: NetMap::new(),
            weights: FastMap::default(),
        }
    }
}

impl TreemapProps {
    /// The visuals, labels and points (the collector's edges).
    pub fn trace(&self, m: &mut Marker) {
        for &g in self.node_visuals.values().chain(self.node_labels.values()) {
            m.geom(g);
        }
        for &p in self.node_points.values() {
            m.point(p);
        }
    }

    /// The nodes the series' maps hold (C# keys its dictionaries by the node objects: they keep them alive).
    pub fn nodes(&self) -> impl Iterator<Item = EntityId> + '_ {
        self.node_visuals
            .iter()
            .chain(self.node_labels.iter())
            .map(|(&k, _)| k)
            .chain(self.node_points.iter().map(|(&k, _)| k))
    }

    /// The node of a point (its DataSource).
    pub fn node_of(&self, p: PointId) -> Option<EntityId> {
        self.node_points.iter().find(|(_, &q)| q == p).map(|(&k, _)| k)
    }

    /// FindPointsInPosition: the points whose tile is under the pointer, in the map's order.
    pub fn points(&self) -> impl Iterator<Item = PointId> + '_ {
        self.node_points.values().copied()
    }
}

/// A node's TreemapNode, or None for an entity of another model.
fn tree_node(entities: &Arena<Entity>, e: EntityId) -> Option<&TreeNode> {
    match &entities.get(e)?.model {
        Model::Treemap(n) => Some(n),
        _ => None,
    }
}

/// ResolveValue: the node's value, or (when it is 0) the sum of its children's, cached for the measure.
fn resolve_value(entities: &Arena<Entity>, cache: &mut FastMap<EntityId, f64>, e: EntityId) -> f64 {
    if let Some(&v) = cache.get(&e) {
        return v;
    }
    let Some(n) = tree_node(entities, e) else { return 0.0 };
    let v = n.value;
    // Math.Abs(v) > double.Epsilon
    if v.abs() > f64::from_bits(1) {
        cache.insert(e, v);
        return v;
    }
    let Some(children) = &n.children else {
        cache.insert(e, 0.0);
        return 0.0;
    };
    let mut sum = 0.0;
    for c in children.iter().flatten() {
        sum += resolve_value(entities, cache, *c);
    }
    cache.insert(e, sum);
    sum
}

/// What a measure reads from the series.
struct Ctx {
    fill: Option<PaintId>,
    stroke: Option<PaintId>,
    /// DataLabelsPaint when ShowDataLabels.
    labels: Option<PaintId>,
    labels_size: f32,
    labels_padding: Padding,
    labels_max_width: f32,
    padding: f32,
    corner_radius: f32,
    animation: Anim,
}

/// A measure's state: the scene, the series' nodes and its per-node maps.
struct Measure<'a> {
    sc: &'a mut Scene,
    entities: &'a Arena<Entity>,
    props: &'a mut TreemapProps,
    next_point_id: &'a mut u32,
    c: Ctx,
}

impl Measure<'_> {
    fn layout_siblings(&mut self, siblings: &[EntityId], rect: Rect) {
        let mut items = Vec::with_capacity(siblings.len());
        for &n in siblings {
            items.push((resolve_value(self.entities, &mut self.props.weights, n), n));
        }
        for (node, r) in squarify(items, rect) {
            self.emit_tile(node, r);
        }
    }

    fn emit_tile(&mut self, node: EntityId, rect: Rect) {
        let pad = self.c.padding;
        let mut inner_w = rect.w - pad * 2.0;
        let mut inner_h = rect.h - pad * 2.0;
        if inner_w < 0.0 {
            inner_w = 0.0;
        }
        if inner_h < 0.0 {
            inner_h = 0.0;
        }
        let inner = Rect { x: rect.x + pad, y: rect.y + pad, w: inner_w, h: inner_h };
        // EnsureVisualForNode
        let sc = &mut *self.sc;
        let visual = match self.props.node_visuals.get(&node) {
            Some(&v) => v,
            None => {
                let v = sc.geom(Kind::RoundRect);
                let vm = &mut sc.geoms[v];
                vm.set_x(inner.x + inner.w * 0.5);
                vm.set_y(inner.y + inner.h * 0.5);
                vm.set_width(0.0);
                vm.set_height(0.0);
                sc.animate_all(v, self.c.animation);
                self.props.node_visuals.add(node, v);
                v
            }
        };
        if let Some(f) = self.c.fill {
            sc.paints[f].add_geometry(visual);
        }
        if let Some(s) = self.c.stroke {
            sc.paints[s].add_geometry(visual);
        }
        // UpdateVisualGeometry
        let vm = &mut sc.geoms[visual];
        vm.set_x(inner.x);
        vm.set_y(inner.y);
        vm.set_width(inner.w);
        vm.set_height(inner.h);
        vm.remove_on_completed = false;
        vm.set_border_radius(Pt::new(self.c.corner_radius, self.c.corner_radius));
        self.props.seen.add(node, ());
        let kids = tree_node(self.entities, node).and_then(|n| n.children.as_ref());
        match kids {
            None => {
                self.ensure_chart_point(node, visual, inner);
                self.measure_label(node, inner);
            }
            Some(kids) => {
                // a leaf that became a parent: its point and its label go
                self.props.node_points.remove(&node);
                if let Some(l) = self.props.node_labels.remove(&node) {
                    let lm = &mut self.sc.geoms[l];
                    lm.set_opacity(0.0);
                    lm.remove_on_completed = true;
                }
                let kids: Vec<EntityId> = kids.iter().flatten().copied().collect();
                self.layout_siblings(&kids, inner);
            }
        }
    }

    fn ensure_chart_point(&mut self, node: EntityId, visual: GeomId, rect: Rect) {
        let pid = match self.props.node_points.get(&node) {
            Some(&p) => p,
            None => {
                let mut point = Point::new(*self.next_point_id, true);
                *self.next_point_id += 1;
                point.entity_index = self.props.node_points.len() as i32;
                let p = self.sc.points.add(point);
                self.props.node_points.add(node, p);
                p
            }
        };
        let value = resolve_value(self.entities, &mut self.props.weights, node);
        let point = &mut self.sc.points[pid];
        point.visual = Some(visual);
        let mut ha = Area::rect(point.hover_area);
        ha.set_dimensions(rect.x, rect.y, rect.w, rect.h).center_x_tooltip().center_y_tooltip();
        point.hover_area = Some(Area::Rect(ha));
        // Coordinate(EntityIndex, value)
        point.x = point.entity_index as f64;
        point.y = value;
        point.w = 0.0;
        point.empty = value.is_nan();
    }

    fn measure_label(&mut self, node: EntityId, rect: Rect) {
        let Some(paint) = self.c.labels else { return };
        let Some(text) = tree_node(self.entities, node).and_then(|n| n.name.clone()).filter(|t| !t.is_empty()) else {
            return;
        };
        let cx = rect.x + rect.w * 0.5;
        let cy = rect.y + rect.h * 0.5;
        let sc = &mut *self.sc;
        let label = match self.props.node_labels.get(&node) {
            Some(&l) => l,
            None => {
                let l = sc.geom(Kind::Label);
                let lm = &mut sc.geoms[l];
                lm.set_x(cx);
                lm.set_y(cy);
                let ls = lm.label_mut();
                ls.h_align = Align::Middle;
                ls.v_align = Align::Middle;
                ls.max_width = self.c.labels_max_width;
                lm.animate_xy(self.c.animation);
                self.props.node_labels.add(node, l);
                l
            }
        };
        self.props.labeled.add(node, ());
        sc.paints[paint].add_geometry(label);
        let lm = &mut sc.geoms[label];
        lm.label_mut().text = text;
        lm.set_text_size(self.c.labels_size);
        lm.set_padding(self.c.labels_padding);
        sc.set_fill(label, Some(paint));
        let (w, h) = sc.measure(label);
        let lm = &mut sc.geoms[label];
        if w > rect.w || h > rect.h {
            lm.set_opacity(0.0);
            return;
        }
        lm.set_opacity(1.0);
        lm.set_x(cx);
        lm.set_y(cy);
    }
}

/// CollapseRemovedVisual: the tile shrinks to its center.
fn collapse(sc: &mut Scene, v: GeomId) {
    let (x, y) = (sc.x(v), sc.y(v));
    let vm = &mut sc.geoms[v];
    let (w, h) = (vm.width(), vm.height());
    let (cx, cy) = (x + w * 0.5, y + h * 0.5);
    vm.set_x(cx);
    vm.set_y(cy);
    vm.set_width(0.0);
    vm.set_height(0.0);
    vm.remove_on_completed = true;
}

/// A label that leaves: it fades out.
fn fade(sc: &mut Scene, l: GeomId) {
    let lm = &mut sc.geoms[l];
    lm.set_opacity(0.0);
    lm.remove_on_completed = true;
}

impl Series {
    /// A treemap series' properties (panics for the other kinds).
    pub fn treemap(&self) -> &TreemapProps {
        match &self.props {
            crate::series::KindProps::Treemap(p) => p,
            _ => panic!("a treemap series"),
        }
    }

    pub fn treemap_mut(&mut self) -> &mut TreemapProps {
        match &mut self.props {
            crate::series::KindProps::Treemap(p) => p,
            _ => panic!("a treemap series"),
        }
    }

    /// The top-level nodes (the null values are skipped).
    fn top_nodes(&self) -> Vec<EntityId> {
        self.values
            .iter()
            .filter_map(|i| match i {
                Item::Entity(e) => Some(*e),
                _ => None,
            })
            .collect()
    }

    /// GetTotalWeight: the sum of the top-level nodes' values.
    pub(crate) fn treemap_total_weight(&mut self) -> f64 {
        let nodes = self.top_nodes();
        let crate::series::KindProps::Treemap(p) = &mut self.props else { return 0.0 };
        p.weights.clear();
        let mut total = 0.0;
        for n in nodes {
            total += resolve_value(&self.entities, &mut p.weights, n);
        }
        total
    }

    /// CoreTreemapSeries.Invalidate: the tiles of the tree in the series' rectangle (every level squarified in its
    /// parent's tile, inset by the padding), the leaves' points and labels; the nodes not reached collapse.
    pub(crate) fn invalidate_treemap(&mut self, st: &mut ChartState) {
        let animation = st.animation;
        let p = self.treemap();
        let assigned = p.assigned;
        let rect = if assigned.w > 0.0 && assigned.h > 0.0 {
            assigned
        } else {
            let (l, s) = (st.draw_margin_location, st.draw_margin_size);
            Rect { x: l.0, y: l.1, w: s.0, h: s.1 }
        };
        let (padding, corner_radius) = (p.padding as f32, p.corner_radius as f32);

        // InitializePaints
        let actual_zindex = if self.zindex == 0.0 { self.series_id as f64 } else { self.zindex };
        self.initialize_fill_and_stroke(st, actual_zindex);
        let labels = if self.show_data_labels { self.data_labels_paint } else { None };
        if let Some(l) = labels {
            st.scene.paints[l].zindex = 1000.0 + actual_zindex + 0.3;
            st.canvas.add_task(l, ZONE_NO_CLIP);
        }

        let nodes = self.top_nodes();
        let is_visible = self.is_visible;
        let c = Ctx {
            fill: self.fill,
            stroke: self.stroke,
            labels,
            labels_size: self.data_labels_size as f32,
            labels_padding: self.data_labels_padding,
            labels_max_width: self.data_labels_max_width as f32,
            padding,
            corner_radius,
            animation,
        };
        let crate::series::KindProps::Treemap(props) = &mut self.props else { unreachable!() };
        props.seen.clear();
        props.labeled.clear();
        props.weights.clear();
        let mut m =
            Measure { sc: &mut st.scene, entities: &self.entities, props, next_point_id: &mut self.next_point_id, c };
        // a hidden series lays out no tile, the reap below collapses the ones it had
        if is_visible {
            m.layout_siblings(&nodes, rect);
        }

        let sc = &mut st.scene;
        if props.node_visuals.len() != props.seen.len() {
            let gone: Vec<(EntityId, GeomId)> =
                props.node_visuals.iter().filter(|(k, _)| !props.seen.contains(k)).map(|(&k, &v)| (k, v)).collect();
            for &(_, v) in gone.iter() {
                collapse(sc, v);
            }
            for (k, _) in gone {
                props.node_visuals.remove(&k);
                props.node_points.remove(&k);
            }
        }
        if props.node_labels.len() != props.labeled.len() {
            let gone: Vec<(EntityId, GeomId)> =
                props.node_labels.iter().filter(|(k, _)| !props.labeled.contains(k)).map(|(&k, &v)| (k, v)).collect();
            for &(_, l) in gone.iter() {
                fade(sc, l);
            }
            for (k, _) in gone {
                props.node_labels.remove(&k);
            }
        }
    }

    /// CoreTreemapSeries.SoftDeleteOrDispose: every tile collapses, every label fades, the paints leave.
    pub(crate) fn soft_delete_treemap(&mut self, st: &mut ChartState) {
        let props = self.treemap_mut();
        let visuals: Vec<GeomId> = props.node_visuals.values().copied().collect();
        let labels: Vec<GeomId> = props.node_labels.values().copied().collect();
        props.node_visuals.clear();
        props.node_points.clear();
        props.node_labels.clear();
        props.seen.clear();
        props.labeled.clear();
        props.weights.clear();
        for v in visuals {
            collapse(&mut st.scene, v);
        }
        for l in labels {
            fade(&mut st.scene, l);
        }
        for p in self.paints() {
            st.canvas.remove_task(p);
            st.scene.paints[p].release_canvas();
        }
    }

    /// GetPrimaryToolTipText: "{name}: {value}", or the value without a name.
    pub(crate) fn node_tooltip_text(&self, point: PointId, sc: &Scene) -> String {
        let p = &sc.points[point];
        let value = crate::expr::Val::Num(p.y).text().unwrap_or_default();
        let node = match &self.props {
            crate::series::KindProps::Treemap(t) => t.node_of(point),
            crate::series::KindProps::Sankey(s) => s.node_of(point),
            _ => None,
        };
        let name = node.and_then(|e| match &self.entities.get(e)?.model {
            Model::Treemap(n) => n.name.clone(),
            Model::Sankey(n) => n.clone(),
            _ => None,
        });
        match name.filter(|n| !n.is_empty()) {
            Some(n) => format!("{n}: {value}"),
            None => value,
        }
    }
}

/// TreemapChartEngine.Measure's partition: the visible series share the rectangle by their totals; every series
/// gets its part (the invisible ones and the ones of no weight an empty one: the whole draw margin).
pub(crate) fn partition(series: &mut [Series], rect: Rect) {
    let mut items = Vec::new();
    for (i, s) in series.iter_mut().enumerate() {
        if s.is_visible {
            items.push((s.treemap_total_weight(), i));
        }
    }
    let assignments = squarify(items, rect);
    for (i, s) in series.iter_mut().enumerate() {
        s.treemap_mut().assigned = assignments.iter().find(|(j, _)| *j == i).map(|(_, r)| *r).unwrap_or_default();
    }
}
