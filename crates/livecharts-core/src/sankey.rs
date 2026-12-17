//! Sankey diagrams: SankeyLayout.Compute (the vertical layout: columns by depth, relaxed toward the linked nodes)
//! and CoreSankeySeries (SankeySeries<SankeyNode, ColoredRoundedRectangleGeometry, LabelGeometry>, its nodes,
//! ribbons and labels).
//!
//! The nodes are entities of their series ([`crate::series::Model::Sankey`]) and a link names its two nodes by
//! entity id, as a C# SankeyLink holds the node objects: a node removed from the values stays alive while a link
//! (or one of the series' maps) holds it, and its links leave the layout. The BipartiteArc layout is not ported.

use crate::chart::ChartState;
use crate::drawing::{Align, Kind, SOURCE_X, SOURCE_Y0, SOURCE_Y1, TARGET_X, TARGET_Y0, TARGET_Y1};
use crate::drawing::{ZONE_DRAW_MARGIN, ZONE_NO_CLIP};
use crate::hover::Area;
use crate::motion::Pt;
use crate::netset::{FastMap, NetMap};
use crate::scene::{Arena, GeomId, Marker, PaintId, Scene};
use crate::series::{Entity, EntityId, Item, KindProps, Model, Point, PointId, Series};
use crate::treemap::Rect;
use std::collections::VecDeque;

/// SankeyLabelPosition.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum LabelPosition {
    Auto,
    Inside,
    Outside,
}

impl LabelPosition {
    /// Enum.Parse, case-insensitive.
    pub fn parse(s: &str) -> Option<LabelPosition> {
        Some(match s.to_ascii_lowercase().as_str() {
            "auto" => LabelPosition::Auto,
            "inside" => LabelPosition::Inside,
            "outside" => LabelPosition::Outside,
            _ => return None,
        })
    }
}

/// A SankeyLink: its nodes (None: a null end) and weight; `id` is its identity (the C# dictionaries key the link
/// object).
pub struct Link {
    pub id: u32,
    pub source: Option<EntityId>,
    pub target: Option<EntityId>,
    pub weight: f64,
}

/// CoreSankeySeries' own properties and its per-node and per-link state.
pub struct SankeyProps {
    pub node_width: f64,
    pub node_padding: f64,
    pub node_corner_radius: f64,
    pub layout_iterations: i32,
    pub label_position: LabelPosition,
    /// ArcSpanDegrees (read by the BipartiteArc layout only).
    pub arc_span_degrees: f64,
    /// LinkFill: the ribbons' paint (the theme sets one when the spec does not).
    pub link_fill: Option<PaintId>,
    pub links: Vec<Link>,
    node_visuals: NetMap<EntityId, GeomId>,
    link_visuals: NetMap<u32, GeomId>,
    node_labels: NetMap<EntityId, GeomId>,
    node_points: NetMap<EntityId, PointId>,
}

impl Default for SankeyProps {
    fn default() -> Self {
        SankeyProps {
            node_width: 12.0,
            node_padding: 8.0,
            node_corner_radius: 0.0,
            layout_iterations: 32,
            label_position: LabelPosition::Auto,
            arc_span_degrees: 150.0,
            link_fill: None,
            links: Vec::new(),
            node_visuals: NetMap::new(),
            link_visuals: NetMap::new(),
            node_labels: NetMap::new(),
            node_points: NetMap::new(),
        }
    }
}

impl SankeyProps {
    /// The visuals, labels and points (the collector's edges).
    pub fn trace(&self, m: &mut Marker) {
        m.paint_opt(self.link_fill);
        for &g in self.node_visuals.values().chain(self.link_visuals.values()).chain(self.node_labels.values()) {
            m.geom(g);
        }
        for &p in self.node_points.values() {
            m.point(p);
        }
    }

    /// The nodes the links and the maps hold (they keep them alive, as C# references do).
    pub fn nodes(&self) -> impl Iterator<Item = EntityId> + '_ {
        self.links
            .iter()
            .flat_map(|l| l.source.into_iter().chain(l.target))
            .chain(self.node_visuals.iter().chain(self.node_labels.iter()).map(|(&k, _)| k))
            .chain(self.node_points.iter().map(|(&k, _)| k))
    }

    /// The node of a point (its DataSource).
    pub fn node_of(&self, p: PointId) -> Option<EntityId> {
        self.node_points.iter().find(|(_, &q)| q == p).map(|(&k, _)| k)
    }

    /// The node points, in the map's order.
    pub fn points(&self) -> impl Iterator<Item = PointId> + '_ {
        self.node_points.values().copied()
    }
}

/// SankeyLayout.NodeBox.
#[derive(Clone, Copy)]
struct NodeBox {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    value: f64,
}

/// SankeyLayout.RibbonBox (the link by its index in the series' links).
struct RibbonBox {
    link: usize,
    sx: f32,
    sy0: f32,
    sy1: f32,
    tx: f32,
    ty0: f32,
    ty1: f32,
}

/// SankeyLayout._State.
struct NodeState {
    depth: i32,
    value: f64,
    x: f32,
    y: f32,
    height: f32,
    incoming: Vec<usize>,
    outgoing: Vec<usize>,
}

/// SankeyLayout.Compute: the nodes in columns by their depth (the longest path from a source), heights by their
/// flow, relaxed toward the nodes they link to and from, then the ribbons stacked along each node in the order of
/// the other ends. None when the links make a cycle (C# throws).
fn compute(
    nodes: &[EntityId],
    links: &[Link],
    rect: Rect,
    node_width: f32,
    node_padding: f32,
    iterations: i32,
) -> Option<(Vec<(EntityId, NodeBox)>, Vec<RibbonBox>)> {
    let mut list: Vec<EntityId> = Vec::new();
    let mut by_node: FastMap<EntityId, usize> = FastMap::default();
    let mut st: Vec<NodeState> = Vec::new();
    for &n in nodes {
        if by_node.contains_key(&n) {
            continue;
        }
        by_node.insert(n, st.len());
        st.push(NodeState { depth: 0, value: 0.0, x: 0.0, y: 0.0, height: 0.0, incoming: vec![], outgoing: vec![] });
        list.push(n);
    }
    for (li, l) in links.iter().enumerate() {
        let (Some(s), Some(t)) = (l.source, l.target) else { continue };
        if s == t {
            continue;
        }
        let (Some(&si), Some(&ti)) = (by_node.get(&s), by_node.get(&t)) else { continue };
        if l.weight <= 0.0 || l.weight.is_nan() || l.weight.is_infinite() {
            continue;
        }
        st[si].outgoing.push(li);
        st[ti].incoming.push(li);
    }
    if list.is_empty() || rect.w <= 0.0 || rect.h <= 0.0 {
        return Some((Vec::new(), Vec::new()));
    }
    let end = |li: usize, target: bool| -> usize {
        let l = &links[li];
        by_node[&if target { l.target } else { l.source }.unwrap()]
    };
    // Kahn: the depth is the longest path from a source
    let mut in_degree: Vec<usize> = st.iter().map(|s| s.incoming.len()).collect();
    let mut queue = VecDeque::new();
    for (i, d) in in_degree.iter().enumerate() {
        if *d == 0 {
            st[i].depth = 0;
            queue.push_back(i);
        }
    }
    let mut processed = 0;
    while let Some(n) = queue.pop_front() {
        processed += 1;
        for k in 0..st[n].outgoing.len() {
            let t = end(st[n].outgoing[k], true);
            if st[n].depth + 1 > st[t].depth {
                st[t].depth = st[n].depth + 1;
            }
            in_degree[t] -= 1;
            if in_degree[t] == 0 {
                queue.push_back(t);
            }
        }
    }
    if processed < list.len() {
        return None;
    }
    let max_depth = st.iter().map(|s| s.depth).max().unwrap_or(0).max(0);
    for s in st.iter_mut() {
        let mut in_sum = 0.0;
        for &l in s.incoming.iter() {
            in_sum += links[l].weight;
        }
        let mut out_sum = 0.0;
        for &l in s.outgoing.iter() {
            out_sum += links[l].weight;
        }
        s.value = if in_sum > out_sum { in_sum } else { out_sum };
        if s.value <= 0.0 {
            s.value = 1.0;
        }
    }
    let mut columns: Vec<Vec<usize>> = vec![Vec::new(); max_depth as usize + 1];
    for (i, s) in st.iter().enumerate() {
        columns[s.depth as usize].push(i);
    }
    let mut dx = if max_depth > 0 { (rect.w - node_width) / max_depth as f32 } else { 0.0 };
    if dx < 0.0 {
        dx = 0.0;
    }
    for (d, col) in columns.iter().enumerate() {
        for &n in col {
            st[n].x = rect.x + d as f32 * dx;
        }
    }
    let mut max_column_sum = 0.0;
    let mut max_column_nodes = 0;
    for col in columns.iter() {
        let mut sum = 0.0;
        for &n in col {
            sum += st[n].value;
        }
        if sum > max_column_sum {
            max_column_sum = sum;
        }
        if col.len() > max_column_nodes {
            max_column_nodes = col.len();
        }
    }
    let mut avail_h = rect.h - node_padding * (max_column_nodes as i32 - 1).max(0) as f32;
    if avail_h < 1.0 {
        avail_h = 1.0;
    }
    let y_scale = (avail_h as f64 / max_column_sum) as f32;
    for s in st.iter_mut() {
        s.height = (s.value * y_scale as f64) as f32;
    }
    for col in columns.iter() {
        let mut y = rect.y;
        for &n in col {
            st[n].y = y;
            y += st[n].height + node_padding;
        }
    }
    let center = |st: &[NodeState], n: usize| st[n].y + st[n].height * 0.5f32;
    let mut alpha = 1f32;
    for _ in 0..iterations {
        alpha *= 0.99f32;
        // relaxToTargets
        let mut d = columns.len() as i32 - 2;
        while d >= 0 {
            for &n in columns[d as usize].iter() {
                if st[n].outgoing.is_empty() {
                    continue;
                }
                let (mut weight_sum, mut weighted_y) = (0.0f64, 0.0f64);
                for &l in st[n].outgoing.iter() {
                    let t = end(l, true);
                    weight_sum += links[l].weight;
                    weighted_y += center(&st, t) as f64 * links[l].weight;
                }
                if weight_sum <= 0.0 {
                    continue;
                }
                let c = (weighted_y / weight_sum) as f32;
                st[n].y += (c - center(&st, n)) * alpha;
            }
            d -= 1;
        }
        resolve_collisions(&mut st, &mut columns, rect, node_padding);
        // relaxToSources
        for col in columns.iter().skip(1) {
            for &n in col.iter() {
                if st[n].incoming.is_empty() {
                    continue;
                }
                let (mut weight_sum, mut weighted_y) = (0.0f64, 0.0f64);
                for &l in st[n].incoming.iter() {
                    let s = end(l, false);
                    weight_sum += links[l].weight;
                    weighted_y += center(&st, s) as f64 * links[l].weight;
                }
                if weight_sum <= 0.0 {
                    continue;
                }
                let c = (weighted_y / weight_sum) as f32;
                st[n].y += (c - center(&st, n)) * alpha;
            }
        }
        resolve_collisions(&mut st, &mut columns, rect, node_padding);
    }
    // each node's ribbons in the order of their other ends (List.Sort: unstable)
    let ys: Vec<f32> = st.iter().map(|s| s.y).collect();
    for s in st.iter_mut() {
        crate::netsort::sort(&mut s.outgoing, |&a, &b| {
            crate::netsort::compare_f64(ys[end(a, true)] as f64, ys[end(b, true)] as f64)
        });
        crate::netsort::sort(&mut s.incoming, |&a, &b| {
            crate::netsort::compare_f64(ys[end(a, false)] as f64, ys[end(b, false)] as f64)
        });
    }
    let boxes: Vec<(EntityId, NodeBox)> = list
        .iter()
        .enumerate()
        .map(|(i, &n)| {
            let s = &st[i];
            (n, NodeBox { x: s.x, y: s.y, width: node_width, height: s.height, value: s.value })
        })
        .collect();
    let mut out_running: Vec<f32> = st.iter().map(|s| s.y).collect();
    let mut in_running = out_running.clone();
    let mut ribbons = Vec::new();
    for (i, s) in st.iter().enumerate() {
        for &l in s.outgoing.iter() {
            let t = end(l, true);
            let thickness = (links[l].weight * y_scale as f64) as f32;
            let sy0 = out_running[i];
            let sy1 = sy0 + thickness;
            out_running[i] = sy1;
            let ty0 = in_running[t];
            let ty1 = ty0 + thickness;
            in_running[t] = ty1;
            ribbons.push(RibbonBox { link: l, sx: s.x + node_width, sy0, sy1, tx: st[t].x, ty0, ty1 });
        }
    }
    Some((boxes, ribbons))
}

/// SankeyLayout._resolveCollisions: each column sorted by Y (List.Sort: unstable), pushed down from the top so
/// the nodes do not overlap, then up from the bottom so they fit.
fn resolve_collisions(st: &mut [NodeState], columns: &mut [Vec<usize>], rect: Rect, padding: f32) {
    let top = rect.y;
    let bottom = rect.y + rect.h;
    for col in columns.iter_mut() {
        if col.is_empty() {
            continue;
        }
        crate::netsort::sort(col, |&a, &b| crate::netsort::compare_f64(st[a].y as f64, st[b].y as f64));
        let mut min_y = top;
        for &n in col.iter() {
            let s = &mut st[n];
            if s.y < min_y {
                s.y = min_y;
            }
            min_y = s.y + s.height + padding;
        }
        let mut max_y = bottom;
        for &n in col.iter().rev() {
            let s = &mut st[n];
            if s.y + s.height > max_y {
                s.y = max_y - s.height;
            }
            max_y = s.y - padding;
        }
    }
}

/// A node's name (ResolveLabel).
fn name_of(entities: &Arena<Entity>, e: EntityId) -> Option<&str> {
    match &entities.get(e)?.model {
        Model::Sankey(n) => n.as_deref(),
        _ => None,
    }
}

/// CollapseRemovedNode: the node shrinks to its center.
fn collapse_node(sc: &mut Scene, v: GeomId) {
    let (x, y) = (sc.x(v), sc.y(v));
    let vm = &mut sc.geoms[v];
    let (w, h) = (vm.width(), vm.height());
    vm.set_x(x + w * 0.5);
    vm.set_y(y + h * 0.5);
    vm.set_width(0.0);
    vm.set_height(0.0);
    vm.remove_on_completed = true;
}

/// CollapseRemovedRibbon: each end closes at its middle.
fn collapse_ribbon(sc: &mut Scene, v: GeomId) {
    let vm = &mut sc.geoms[v];
    let mid = (vm.rget(SOURCE_Y0) + vm.rget(SOURCE_Y1)) * 0.5;
    vm.rset(SOURCE_Y0, mid);
    vm.rset(SOURCE_Y1, mid);
    let mid = (vm.rget(TARGET_Y0) + vm.rget(TARGET_Y1)) * 0.5;
    vm.rset(TARGET_Y0, mid);
    vm.rset(TARGET_Y1, mid);
    vm.remove_on_completed = true;
}

fn fade(sc: &mut Scene, l: GeomId) {
    let lm = &mut sc.geoms[l];
    lm.set_opacity(0.0);
    lm.remove_on_completed = true;
}

/// ReapAll: every node and ribbon collapses, every label fades.
fn reap_all(p: &mut SankeyProps, sc: &mut Scene) {
    // ReapVerticalVisuals
    if !p.node_visuals.is_empty() || !p.link_visuals.is_empty() {
        for &v in p.node_visuals.values() {
            collapse_node(sc, v);
        }
        p.node_visuals.clear();
        for &v in p.link_visuals.values() {
            collapse_ribbon(sc, v);
        }
        p.link_visuals.clear();
    }
    for &l in p.node_labels.values() {
        fade(sc, l);
    }
    p.node_labels.clear();
    p.node_points.clear();
}

impl Series {
    /// A sankey series' properties (panics for the other kinds).
    pub fn sankey(&self) -> &SankeyProps {
        match &self.props {
            KindProps::Sankey(p) => p,
            _ => panic!("a sankey series"),
        }
    }

    pub fn sankey_mut(&mut self) -> &mut SankeyProps {
        match &mut self.props {
            KindProps::Sankey(p) => p,
            _ => panic!("a sankey series"),
        }
    }

    /// MeasureOutsideLabelReserve: the widest label of the sources (left) and of the sinks (right), plus a gap.
    fn sankey_label_reserve(
        &self,
        sc: &mut Scene,
        nodes: &[EntityId],
        degrees: &FastMap<EntityId, (i32, i32)>,
        labels: Option<PaintId>,
    ) -> (f32, f32) {
        let Some(paint) = labels else { return (0.0, 0.0) };
        let position = self.sankey().label_position;
        if position == LabelPosition::Inside {
            return (0.0, 0.0);
        }
        const GAP: f32 = 4.0;
        let probe = sc.geom(Kind::Label);
        let pm = &mut sc.geoms[probe];
        pm.set_text_size(self.data_labels_size as f32);
        pm.set_padding(self.data_labels_padding);
        pm.label_mut().max_width = self.data_labels_max_width as f32;
        sc.set_fill(probe, Some(paint));
        let (mut left_max, mut right_max) = (0f32, 0f32);
        for &n in nodes {
            let Some(text) = name_of(&self.entities, n).filter(|t| !t.is_empty()) else { continue };
            sc.geoms[probe].label_mut().text = text.to_string();
            let (w, _) = sc.measure(probe);
            let (in_deg, out_deg) = degrees.get(&n).copied().unwrap_or((0, 0));
            if position == LabelPosition::Outside {
                if w > left_max {
                    left_max = w;
                }
                if w > right_max {
                    right_max = w;
                }
            } else if in_deg == 0 && out_deg > 0 && w > left_max {
                left_max = w;
            } else if out_deg == 0 && in_deg > 0 && w > right_max {
                right_max = w;
            }
        }
        (if left_max > 0.0 { left_max + GAP } else { 0.0 }, if right_max > 0.0 { right_max + GAP } else { 0.0 })
    }

    /// CoreSankeySeries.Invalidate (the vertical layout): the nodes, their points and labels, the ribbons; what the
    /// layout no longer has collapses.
    pub(crate) fn invalidate_sankey(&mut self, st: &mut ChartState) {
        let anim = st.animation;
        // InitializePaints (the ribbons' paint under the nodes')
        let actual_zindex = if self.zindex == 0.0 { self.series_id as f64 } else { self.zindex };
        let ribbon_paint = self.sankey().link_fill;
        if let Some(p) = ribbon_paint {
            st.scene.paints[p].zindex = actual_zindex + 0.1;
            st.canvas.add_task(p, ZONE_DRAW_MARGIN);
        }
        if let Some(f) = self.fill {
            st.scene.paints[f].zindex = actual_zindex + 0.1 + 1.0;
            st.canvas.add_task(f, ZONE_DRAW_MARGIN);
        }
        if let Some(s) = self.stroke {
            st.scene.paints[s].zindex = actual_zindex + 0.2;
            st.canvas.add_task(s, ZONE_DRAW_MARGIN);
        }
        let labels = if self.show_data_labels { self.data_labels_paint } else { None };
        if let Some(l) = labels {
            st.scene.paints[l].zindex = 1000.0 + actual_zindex + 0.3;
            st.canvas.add_task(l, ZONE_NO_CLIP);
        }
        // a hidden series draws nothing, its visuals collapse like the ones of removed nodes
        if self.values.is_empty() || !self.is_visible {
            reap_all(self.sankey_mut(), &mut st.scene);
            return;
        }
        let nodes: Vec<EntityId> = self
            .values
            .iter()
            .filter_map(|i| match i {
                Item::Entity(e) => Some(*e),
                _ => None,
            })
            .collect();

        // MeasureVertical: the degrees decide where the labels go
        let mut degrees: FastMap<EntityId, (i32, i32)> = FastMap::default();
        for &n in nodes.iter() {
            degrees.insert(n, (0, 0));
        }
        for l in self.sankey().links.iter() {
            if let Some(d) = l.source.and_then(|s| degrees.get_mut(&s)) {
                d.1 += 1;
            }
            if let Some(d) = l.target.and_then(|t| degrees.get_mut(&t)) {
                d.0 += 1;
            }
        }
        let sc = &mut st.scene;
        let (left, right) = self.sankey_label_reserve(sc, &nodes, &degrees, labels);
        let (dl, dms) = (st.draw_margin_location, st.draw_margin_size);
        let rect = Rect { x: dl.0 + left, y: dl.1, w: dms.0 - left - right, h: dms.1 };
        let p = self.sankey();
        let layout = compute(&nodes, &p.links, rect, p.node_width as f32, p.node_padding as f32, p.layout_iterations);
        // a cycle throws in LiveCharts (the spec loader refuses one): nothing is laid out
        let (boxes, ribbons) = layout.unwrap_or_default();

        let chart_center_x = rect.x + rect.w * 0.5;
        let corner = p.node_corner_radius as f32;
        let position = p.label_position;
        let (fill, stroke) = (self.fill, self.stroke);
        let (labels_size, labels_padding, max_width) =
            (self.data_labels_size as f32, self.data_labels_padding, self.data_labels_max_width as f32);
        let KindProps::Sankey(p) = &mut self.props else { unreachable!() };
        let mut seen_nodes: NetMap<EntityId, ()> = NetMap::new();
        for &(node, b) in boxes.iter() {
            // EnsureVisualForNode
            let visual = match p.node_visuals.get(&node) {
                Some(&v) => v,
                None => {
                    // ColoredRoundedRectangleGeometry: its Color stays Empty (the node color mapper is a function,
                    // not in the spec), so it draws as a rounded rectangle
                    let v = sc.geom(Kind::RoundRect);
                    let vm = &mut sc.geoms[v];
                    vm.set_x(b.x + b.width * 0.5);
                    vm.set_y(b.y + b.height * 0.5);
                    vm.set_width(0.0);
                    vm.set_height(0.0);
                    p.node_visuals.add(node, v);
                    v
                }
            };
            if let Some(f) = fill {
                sc.paints[f].add_geometry(visual);
            }
            if let Some(s) = stroke {
                sc.paints[s].add_geometry(visual);
            }
            // EnsureNodeAnimation: Animate on every measure (a running transition completes)
            sc.animate_all(visual, anim);
            let vm = &mut sc.geoms[visual];
            vm.set_x(b.x);
            vm.set_y(b.y);
            vm.set_width(b.width);
            vm.set_height(b.height);
            vm.remove_on_completed = false;
            vm.set_border_radius(Pt::new(corner, corner));

            // EnsureChartPointForRect
            let pid = match p.node_points.get(&node) {
                Some(&q) => q,
                None => {
                    let mut point = Point::new(self.next_point_id, true);
                    self.next_point_id += 1;
                    point.entity_index = p.node_points.len() as i32;
                    let q = sc.points.add(point);
                    p.node_points.add(node, q);
                    q
                }
            };
            let point = &mut sc.points[pid];
            point.visual = Some(visual);
            let mut ha = Area::rect(point.hover_area);
            ha.set_dimensions(b.x, b.y, b.width, b.height).center_x_tooltip().center_y_tooltip();
            point.hover_area = Some(Area::Rect(ha));
            point.x = point.entity_index as f64;
            point.y = b.value;
            point.w = 0.0;
            point.empty = b.value.is_nan();

            // MeasureNodeLabel
            let text = name_of(&self.entities, node).filter(|t| !t.is_empty());
            if let (Some(paint), Some(text)) = (labels, text) {
                let (in_deg, out_deg) = degrees[&node];
                let node_center_x = b.x + b.width * 0.5;
                let (inside, on_right) = match position {
                    LabelPosition::Inside => (true, false),
                    LabelPosition::Outside => (false, node_center_x > chart_center_x),
                    LabelPosition::Auto => {
                        if in_deg == 0 && out_deg > 0 {
                            (false, false)
                        } else if out_deg == 0 && in_deg > 0 {
                            (false, true)
                        } else {
                            (true, false)
                        }
                    }
                };
                const GAP: f32 = 4.0;
                let label_y = b.y + b.height * 0.5;
                let (label_x, h_align) = if inside {
                    (b.x + b.width * 0.5, Align::Middle)
                } else if on_right {
                    (b.x + b.width + GAP, Align::Start)
                } else {
                    (b.x - GAP, Align::End)
                };
                let label = match p.node_labels.get(&node) {
                    Some(&l) => l,
                    None => {
                        let l = sc.geom(Kind::Label);
                        let lm = &mut sc.geoms[l];
                        lm.set_x(label_x);
                        lm.set_y(label_y);
                        let ls = lm.label_mut();
                        ls.h_align = h_align;
                        ls.v_align = Align::Middle;
                        ls.max_width = max_width;
                        lm.animate_xy(anim);
                        p.node_labels.add(node, l);
                        l
                    }
                };
                sc.paints[paint].add_geometry(label);
                let text = text.to_string();
                let lm = &mut sc.geoms[label];
                lm.label_mut().text = text;
                lm.set_text_size(labels_size);
                lm.set_padding(labels_padding);
                sc.set_fill(label, Some(paint));
                let lm = &mut sc.geoms[label];
                let ls = lm.label_mut();
                ls.h_align = h_align;
                ls.v_align = Align::Middle;
                lm.set_x(label_x);
                lm.set_y(label_y);
                lm.set_opacity(1.0);
                lm.remove_on_completed = false;
            }
            seen_nodes.add(node, ());
        }

        // the ribbons
        let mut seen_links: NetMap<u32, ()> = NetMap::new();
        for rb in ribbons.iter() {
            let key = p.links[rb.link].id;
            let visual = match p.link_visuals.get(&key) {
                Some(&v) => v,
                None => {
                    let v = sc.geom(Kind::Ribbon);
                    let mid = (rb.sy0 + rb.sy1) * 0.5;
                    let vm = &mut sc.geoms[v];
                    vm.rset(SOURCE_X, rb.sx);
                    vm.rset(SOURCE_Y0, mid);
                    vm.rset(SOURCE_Y1, mid);
                    vm.rset(TARGET_X, rb.tx);
                    vm.rset(TARGET_Y0, mid);
                    vm.rset(TARGET_Y1, mid);
                    p.link_visuals.add(key, v);
                    v
                }
            };
            if let Some(rp) = ribbon_paint {
                sc.paints[rp].add_geometry(visual);
            }
            sc.animate_all(visual, anim);
            let vm = &mut sc.geoms[visual];
            vm.rset(SOURCE_X, rb.sx);
            vm.rset(SOURCE_Y0, rb.sy0);
            vm.rset(SOURCE_Y1, rb.sy1);
            vm.rset(TARGET_X, rb.tx);
            vm.rset(TARGET_Y0, rb.ty0);
            vm.rset(TARGET_Y1, rb.ty1);
            vm.remove_on_completed = false;
            seen_links.add(key, ());
        }

        // the orphans
        if p.node_visuals.len() != seen_nodes.len() {
            let gone: Vec<(EntityId, GeomId)> =
                p.node_visuals.iter().filter(|(k, _)| !seen_nodes.contains(k)).map(|(&k, &v)| (k, v)).collect();
            for (k, v) in gone {
                collapse_node(sc, v);
                p.node_visuals.remove(&k);
                p.node_points.remove(&k);
            }
        }
        if p.link_visuals.len() != seen_links.len() {
            let gone: Vec<(u32, GeomId)> =
                p.link_visuals.iter().filter(|(k, _)| !seen_links.contains(k)).map(|(&k, &v)| (k, v)).collect();
            for (k, v) in gone {
                collapse_ribbon(sc, v);
                p.link_visuals.remove(&k);
            }
        }
        if !p.node_labels.is_empty() {
            let gone: Vec<(EntityId, GeomId)> =
                p.node_labels.iter().filter(|(k, _)| !seen_nodes.contains(k)).map(|(&k, &v)| (k, v)).collect();
            for (k, l) in gone {
                fade(sc, l);
                p.node_labels.remove(&k);
            }
        }
    }

    /// CoreSankeySeries.SoftDeleteOrDispose: ReapAll, the paints leave.
    pub(crate) fn soft_delete_sankey(&mut self, st: &mut ChartState) {
        reap_all(self.sankey_mut(), &mut st.scene);
        for p in self.paints() {
            st.canvas.remove_task(p);
            st.scene.paints[p].release_canvas();
        }
    }
}

/// The links make a cycle (SankeyLayout.Compute throws): the links the layout keeps among the nodes.
pub fn has_cycle(nodes: &[EntityId], links: &[Link]) -> bool {
    compute(nodes, links, Rect { x: 0.0, y: 0.0, w: 100.0, h: 100.0 }, 1.0, 0.0, 0).is_none()
}
