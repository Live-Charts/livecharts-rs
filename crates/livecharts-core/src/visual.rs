//! Visual elements (Chart.VisualElements: Visual subclasses) on cartesian and pie charts: the spec's "visual"
//! (oracle Ext.Visuals.cs, SpecVisual: a drawn element placed in pixels or chart values) and the angular gauge's
//! needle and ticks (NeedleVisual, AngularTicksVisual). A visual owns its drawn element and the drawn task that
//! draws it (Visual._drawnTask); the chart measures its visuals with its sections and series (AddVisual) and removes
//! the ones that left (CollectVisuals).

use crate::chart::ChartState;
use crate::drawing::{Paint, ZONE_NO_CLIP, ZONE_UNDERLAY};
use crate::scene::{GeomId, Marker, PaintId};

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
        }
    }

    /// Visual.RemoveFromUI (ChartElement's): its drawn task leaves the canvas.
    pub fn remove_from_ui(&self, st: &mut ChartState) {
        if let Some(t) = self.task {
            st.canvas.remove_task(t);
        }
    }
}
