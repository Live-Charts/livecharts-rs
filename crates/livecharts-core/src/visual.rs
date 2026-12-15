//! Visual elements (Chart.VisualElements: Visual subclasses) on cartesian and pie charts: the spec's "visual"
//! (oracle Ext.Visuals.cs, SpecVisual: a drawn element placed in pixels or chart values) and the angular gauge's
//! needle and ticks (NeedleVisual, AngularTicksVisual). A visual owns its drawn element and the drawn task that
//! draws it (Visual._drawnTask); the chart measures its visuals with its sections and series (AddVisual) and removes
//! the ones that left (CollectVisuals).

use crate::chart::ChartState;
use crate::drawing::{Kind, KindState, Paint, ZONE_NO_CLIP, ZONE_UNDERLAY};
use crate::motion::{Color, Pt};
use crate::scene::{GeomId, Marker, PaintId, Scene};

/// SpecVisual's placement: X and Y (None: the element's own), in pixels or chart values.
#[derive(Clone, Copy, Debug, Default)]
pub struct Placement {
    pub x: Option<f64>,
    pub y: Option<f64>,
    /// LocationUnit = ChartValues: X and Y go through the cartesian scalers.
    pub chart_values: bool,
    pub scales_x_at: usize,
    pub scales_y_at: usize,
}

/// What a visual measures (Visual.Measure).
pub enum VisualKind {
    Spec(Placement),
    Needle(Box<Needle>),
    Ticks(Box<Ticks>),
}

/// The chart a visual measures in.
pub enum Host<'a> {
    Cartesian(&'a crate::chart::CartesianView),
    Pie(&'a crate::pie::PieView),
}

pub struct Visual {
    pub kind: VisualKind,
    /// Visual.ZIndex.
    pub zindex: i32,
    /// The drawn element (Visual.DrawnElement).
    pub element: GeomId,
    /// Visual._drawnTask.
    task: Option<PaintId>,
    /// The ids of the elements inside it ("id" in the element templates): targets of the update API.
    pub element_ids: Vec<(String, GeomId)>,
    /// The visual's own id ("id"), a target of the update API.
    pub id: Option<String>,
}

impl Visual {
    pub fn new(kind: VisualKind, element: GeomId, zindex: i32) -> Visual {
        Visual { kind, zindex, element, task: None, element_ids: Vec::new(), id: None }
    }

    pub fn trace(&self, m: &mut Marker) {
        m.geom(self.element);
        m.paint_opt(self.task);
        match &self.kind {
            VisualKind::Spec(_) => {}
            VisualKind::Needle(n) => n.trace(m),
            VisualKind::Ticks(t) => t.trace(m),
        }
    }

    /// Visual.Invalidate: ApplyTheme, Measure, then the drawn task: added (the element animated with the chart's
    /// animation) when there is none or it is empty, else moved to the zone; its ZIndex is the visual's.
    pub fn invalidate(&mut self, st: &mut ChartState, host: Host) {
        self.measure(st, &host);
        let zone = if self.zindex < 0 { ZONE_UNDERLAY } else { ZONE_NO_CLIP };
        let sc = &mut st.scene;
        let empty = self.task.map(|t| sc.paints[t].geometries.is_empty()).unwrap_or(true);
        if empty {
            sc.animate_all(self.element, st.animation);
            let t = sc.add_paint(Paint::drawn_task(self.element));
            st.canvas.add_task(t, zone);
            self.task = Some(t);
        } else if let Some(t) = self.task {
            st.canvas.remove_task(t);
            st.canvas.add_task(t, zone);
        }
        let t = self.task.unwrap();
        sc.paints[t].zindex = self.zindex as f64;
    }

    fn measure(&mut self, st: &mut ChartState, host: &Host) {
        match &mut self.kind {
            VisualKind::Spec(p) => {
                // SpecVisual.Measure
                if p.x.is_none() && p.y.is_none() {
                    return;
                }
                let e = &mut st.scene.geoms[self.element];
                let (now, valid) = (e.now, &mut e.valid);
                let mut x = p.x.unwrap_or_else(|| e.x.get(now, &e.transitions, valid) as f64);
                let mut y = p.y.unwrap_or_else(|| e.y.get(now, &e.transitions, valid) as f64);
                if p.chart_values {
                    // ScaleDataToPixels(new LvcPointD(x, y), ScalesXAt, ScalesYAt)
                    let Host::Cartesian(v) = host else { return };
                    let (xa, ya) = (&v.x_axes[p.scales_x_at], &v.y_axes[p.scales_y_at]);
                    x = xa.next_scaler(st).to_pixels(x) as f64;
                    y = ya.next_scaler(st).to_pixels(y) as f64;
                }
                let e = &mut st.scene.geoms[self.element];
                e.set_x(x as f32);
                e.set_y(y as f32);
            }
            VisualKind::Needle(n) => {
                n.apply_theme(&mut st.scene);
                if let Host::Pie(v) = host {
                    n.measure(st, v, self.element);
                }
            }
            VisualKind::Ticks(t) => {
                t.apply_theme(&mut st.scene);
                if let Host::Pie(v) = host {
                    t.measure(st, v, self.element);
                }
            }
        }
    }

    /// Visual.RemoveFromUI (ChartElement's): its drawn task leaves the canvas.
    pub fn remove_from_ui(&self, st: &mut ChartState) {
        if let Some(t) = self.task {
            st.canvas.remove_task(t);
        }
    }
}

/// NeedleVisual (BaseNeedleVisual): a NeedleGeometry at the pie's center, rotated to its value.
pub struct Needle {
    pub value: f64,
    pub width: f64,
    pub translate: Pt,
    pub fill: Option<PaintId>,
    /// The properties the user set (the theme's rule leaves them).
    pub user_set: Vec<&'static str>,
    themed: bool,
}

impl Needle {
    /// A NeedleVisual and its geometry (ZIndex = PaintConstants.NeedleFillZIndex).
    pub fn visual(sc: &mut Scene) -> Visual {
        let g = sc.geom(Kind::Needle);
        let n = Needle {
            value: 0.0,
            width: 0.0,
            translate: Pt::new(0.0, 0.0),
            fill: None,
            user_set: Vec::new(),
            themed: false,
        };
        Visual::new(VisualKind::Needle(Box::new(n)), g, 999)
    }

    fn trace(&self, m: &mut Marker) {
        m.paint_opt(self.fill);
    }

    /// ApplyStyle: the theme's BaseNeedleVisual rule (Width 20, a (30, 30, 30) fill), once.
    fn apply_theme(&mut self, sc: &mut Scene) {
        if std::mem::replace(&mut self.themed, true) {
            return;
        }
        if !self.user_set.contains(&"width") {
            self.width = 20.0;
        }
        if !self.user_set.contains(&"fill") {
            self.fill = Some(crate::axis::fill_paint(sc, Color::rgb(30, 30, 30)));
        }
    }

    /// BaseNeedleVisual.Measure.
    fn measure(&mut self, st: &mut ChartState, view: &crate::pie::PieView, g: GeomId) {
        let (lx, ly) = st.draw_margin_location;
        let (w, h) = st.draw_margin_size;
        let min_dimension = if w < h { w } else { h };
        let cx = lx + w * 0.5;
        let cy = ly + h * 0.5;
        let radius = min_dimension * 0.45;
        let initial_rotation = view.initial_rotation.trunc() as f32;
        let complete_angle = view.max_angle as f32;
        let p = (self.value - view.min_value) / (view.max_value - view.min_value);
        let sc = &mut st.scene;
        let gm = &mut sc.geoms[g];
        gm.set_x(cx);
        gm.set_y(cy);
        gm.set_height(radius); // Radius
        gm.set_width(self.width as f32);
        // -90 to match the pie start angle
        gm.set_rotate((initial_rotation as f64 + p * complete_angle as f64 - 90.0) as f32);
        gm.set_translate(self.translate);
        sc.set_fill(g, self.fill);
    }
}

/// A tick of AngularTicksVisual: its label, its line and the lines between it and the next tick.
struct Tick {
    label: GeomId,
    line: GeomId,
    subseparators: [Option<GeomId>; SUB_SECTIONS],
    update: u64,
}

const SUB_SECTIONS: usize = 5;

/// AngularTicksVisual (BaseAngularTicksVisual): an arc, a line per tick and its subseparators, and the labels, in an
/// AbsoluteLayout at the origin.
pub struct Ticks {
    pub labels_paint: Option<PaintId>,
    pub stroke: Option<PaintId>,
    pub outer_offset: f64,
    pub labels_outer_offset: f64,
    pub ticks_length: f64,
    pub labels_size: f64,
    pub user_set: Vec<&'static str>,
    themed: bool,
    arc: GeomId,
    /// Dictionary<string, TickVisual> by the tick's text: its entries in slots (a removed one frees its slot, the
    /// next added takes the last freed: the Dictionary's enumeration order).
    ticks: Vec<Option<(String, Tick)>>,
    free: Vec<usize>,
    updates: u64,
}

impl Ticks {
    /// An AngularTicksVisual (ZIndex = PaintConstants.AngularTicksStrokeZIndex) and its layout.
    pub fn visual(sc: &mut Scene) -> Visual {
        let layout = sc.absolute();
        let t = Ticks {
            labels_paint: None,
            stroke: None,
            outer_offset: 0.0,
            labels_outer_offset: 0.0,
            ticks_length: 0.0,
            labels_size: 12.0,
            user_set: Vec::new(),
            themed: false,
            arc: sc.geom(Kind::OpenArc),
            ticks: Vec::new(),
            free: Vec::new(),
            updates: 0,
        };
        Visual::new(VisualKind::Ticks(Box::new(t)), layout, 998)
    }

    fn trace(&self, m: &mut Marker) {
        m.paint_opt(self.labels_paint);
        m.paint_opt(self.stroke);
        m.geom(self.arc);
        for (_, t) in self.ticks.iter().flatten() {
            m.geom(t.label);
            m.geom(t.line);
            for s in t.subseparators.iter().flatten() {
                m.geom(*s);
            }
        }
    }

    /// ApplyStyle: the theme's BaseAngularTicksVisual rule ((30, 30, 30) stroke and labels), once.
    fn apply_theme(&mut self, sc: &mut Scene) {
        if std::mem::replace(&mut self.themed, true) {
            return;
        }
        let c = Color::rgb(30, 30, 30);
        if !self.user_set.contains(&"stroke") {
            self.stroke = Some(crate::axis::stroke_paint(sc, c, 1.0));
        }
        if !self.user_set.contains(&"labelsPaint") {
            self.labels_paint = Some(crate::axis::text_paint(sc, c));
        }
    }

    /// BaseAngularTicksVisual.Measure, then BuildChildren and SetChildren.
    fn measure(&mut self, st: &mut ChartState, view: &crate::pie::PieView, layout: GeomId) {
        let (lx, ly) = st.draw_margin_location;
        let (w, h) = st.draw_margin_size;
        let min_dimension = if w < h { w } else { h };
        let initial_rotation = view.initial_rotation.trunc() as f32;
        let complete_angle = view.max_angle as f32;
        let (start_value, end_value) = (view.min_value, view.max_value);
        let cx = lx + w * 0.5;
        let cy = ly + h * 0.5;
        let hh = min_dimension;
        let outer_radius = hh * 0.5;
        let ticks_diameter = hh - self.outer_offset as f32;
        let ticks_radius = ticks_diameter * 0.5;
        let inner_radius = ticks_diameter * 0.5 - self.ticks_length as f32;
        let subtick_inner_radius = ticks_diameter * 0.5 - self.ticks_length as f32 * 0.5;
        let labels_radius = outer_radius - self.labels_outer_offset as f32;
        let sweep = complete_angle - 0.1;
        let sc = &mut st.scene;
        let arc = &mut sc.geoms[self.arc];
        arc.state = KindState::OpenArc(Box::new([cx, cy, initial_rotation, sweep]));
        arc.set_x(lx + (w - ticks_diameter) * 0.5);
        arc.set_y(ly + (h - ticks_diameter) * 0.5);
        arc.set_width(ticks_diameter);
        arc.set_height(ticks_diameter);

        let (max, min) = (end_value, start_value);
        let mut range = max - min;
        if range == 0.0 {
            range = min;
        }
        let separations = 10.0;
        let minimum = range / separations;
        let magnitude = 10f64.powf((minimum.ln() / 10f64.ln()).floor());
        let residual = minimum / magnitude;
        let tick = if residual > 5.0 {
            10.0 * magnitude
        } else if residual > 2.0 {
            5.0 * magnitude
        } else if residual > 1.0 {
            2.0 * magnitude
        } else {
            magnitude
        };
        let labels_size = self.labels_size as f32;
        self.updates += 1;
        let update = self.updates;
        const TO_RADIANS: f64 = std::f64::consts::PI / 180.0;
        let mut i = (min / tick).trunc() * tick - tick;
        while i <= max {
            let mut beta = (i - min) / range * sweep as f64;
            beta += initial_rotation as f64;
            beta *= TO_RADIANS;
            let mut next_beta = (i - min + tick) / range * sweep as f64;
            next_beta += initial_rotation as f64;
            next_beta *= TO_RADIANS;
            let key = crate::format::default_label(i);
            let key_text = crate::expr::Val::Num(i).text().unwrap_or_default();
            let slot = match self.ticks.iter().position(|t| t.as_ref().is_some_and(|(k, _)| *k == key_text)) {
                Some(s) => s,
                None => {
                    let t = Tick {
                        label: sc.geom(Kind::Label),
                        line: sc.geom(Kind::Line),
                        subseparators: [None; 5],
                        update: 0,
                    };
                    match self.free.pop() {
                        Some(s) => {
                            self.ticks[s] = Some((key_text.clone(), t));
                            s
                        }
                        None => {
                            self.ticks.push(Some((key_text.clone(), t)));
                            self.ticks.len() - 1
                        }
                    }
                }
            };
            let (_, t) = self.ticks[slot].as_mut().unwrap();
            let (cos, sin) = (beta.cos() as f32, beta.sin() as f32);
            let line = &mut sc.geoms[t.line];
            line.set_x(cx + cos * inner_radius);
            line.set_y(cy + sin * inner_radius);
            line.set_x1(cx + cos * ticks_radius);
            line.set_y1(cy + sin * ticks_radius);
            let label = &mut sc.geoms[t.label];
            label.label_mut().text = key;
            label.set_x(cx + cos * labels_radius);
            label.set_y(cy + sin * labels_radius);
            label.set_text_size(labels_size);
            sc.set_fill(t.label, self.labels_paint);
            if i + tick <= max {
                // the last subseparator stays null (the loop stops at Length - 1)
                for (j, slot) in t.subseparators.iter_mut().enumerate().take(SUB_SECTIONS - 1) {
                    let s = *slot.get_or_insert_with(|| sc.geom(Kind::Line));
                    let alpha = beta + (next_beta - beta) * (j + 1) as f64 / SUB_SECTIONS as f64;
                    let (cos, sin) = (alpha.cos() as f32, alpha.sin() as f32);
                    let sg = &mut sc.geoms[s];
                    sg.set_x(cx + cos * ticks_radius);
                    sg.set_y(cy + sin * ticks_radius);
                    sg.set_x1(cx + cos * subtick_inner_radius);
                    sg.set_y1(cy + sin * subtick_inner_radius);
                    let at = i + tick * (j + 1) as f64 / SUB_SECTIONS as f64;
                    sg.set_opacity(if at >= min { 1.0 } else { 0.0 });
                }
            }
            let opacity = if i >= min { 1.0 } else { 0.0 };
            sc.geoms[t.label].set_opacity(opacity);
            sc.geoms[t.line].set_opacity(opacity);
            t.update = update;
            i += tick;
        }
        for s in 0..self.ticks.len() {
            if self.ticks[s].as_ref().is_some_and(|(_, t)| t.update != update) {
                // a stale tick is not handed to the layout again
                self.ticks[s] = None;
                self.free.push(s);
            }
        }

        // BuildChildren: the arc and the ticks first, the labels last; SetChildren
        let stroke = self.stroke;
        let thickness = stroke.map(|p| sc.paints[p].stroke_thickness.to_value());
        let mut children = Vec::with_capacity(1 + self.ticks.len() * 7);
        let mut style = |sc: &mut Scene, g: GeomId| {
            sc.set_stroke(g, stroke);
            if let Some(w) = thickness {
                sc.geoms[g].set_stroke_thickness(w);
            }
            children.push(g);
        };
        style(sc, self.arc);
        for (_, t) in self.ticks.iter().flatten() {
            style(sc, t.line);
            for s in t.subseparators.iter().flatten() {
                style(sc, *s);
            }
        }
        for (_, t) in self.ticks.iter().flatten() {
            children.push(t.label);
        }
        *sc.absolute_mut(layout) = children;
    }
}
