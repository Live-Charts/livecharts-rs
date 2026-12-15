//! CoreSection<RectangleGeometry, LabelGeometry> (RectangularSection): a rectangle between axis values, drawn
//! with a fill, a stroke and a label; a null limit is the draw margin's edge.

use crate::axis::Axis;
use crate::chart::ChartState;
use crate::drawing::{Align, Geom, Kind, Paint, ZONE_DRAW_MARGIN};
use crate::motion::Padding;
use std::rc::Rc;

#[derive(Default)]
pub struct Section {
    pub spec_id: Option<String>,
    pub xi: Option<f64>,
    pub xj: Option<f64>,
    pub yi: Option<f64>,
    pub yj: Option<f64>,
    pub fill: Option<Rc<Paint>>,
    pub stroke: Option<Rc<Paint>>,
    pub label_paint: Option<Rc<Paint>>,
    pub label: String,
    pub label_size: f32,
    pub zindex: Option<i32>,
    pub is_visible: bool,
    /// The paints replaced since the last measure (ChartElement._deletingTasks).
    pub deleting: Vec<Rc<Paint>>,
    fill_geometry: Option<Rc<Geom>>,
    stroke_geometry: Option<Rc<Geom>>,
    label_geometry: Option<Rc<Geom>>,
}

impl Section {
    pub fn new() -> Section {
        Section { label_size: 12.0, is_visible: true, ..Default::default() }
    }

    /// The setters filter NaN to null.
    pub fn limit(v: Option<f64>) -> Option<f64> {
        v.filter(|x| !x.is_nan())
    }

    /// CoreSection.Invalidate.
    pub fn invalidate(&mut self, st: &mut ChartState, x_axis: &Axis, y_axis: &Axis) {
        let (lx, ly) = st.draw_margin_location;
        let (w, h) = st.draw_margin_size;
        let animation = st.animation;
        let secondary = x_axis.next_scaler(st);
        let primary = y_axis.next_scaler(st);
        let xi = self.xi.map(|v| secondary.to_pixels(v)).unwrap_or(lx);
        let xj = self.xj.map(|v| secondary.to_pixels(v)).unwrap_or(lx + w);
        let yi = self.yi.map(|v| primary.to_pixels(v)).unwrap_or(ly);
        let yj = self.yj.map(|v| primary.to_pixels(v)).unwrap_or(ly + h);
        let zindex = self.zindex.map(|z| z as f64);

        for (paint, slot, z) in [
            (&self.fill, &mut self.fill_geometry, -2.5), // PaintConstants.SectionFillZIndex
            (&self.stroke, &mut self.stroke_geometry, 0.0), // SectionStrokeZIndex
        ] {
            let Some(p) = paint else { continue };
            p.zindex.set(zindex.unwrap_or(z));
            if slot.is_none() {
                let g = Geom::new(Kind::Rect);
                g.set_x(xi);
                g.set_y(yi);
                g.set_width(xj - xi);
                g.set_height(yj - yi);
                g.animate_all(animation);
                *slot = Some(g);
            }
            let g = slot.as_ref().unwrap();
            g.set_x(xi);
            g.set_y(yi);
            g.set_width(xj - xi);
            g.set_height(yj - yi);
            p.add_geometry(g);
            st.canvas.add_task(p, ZONE_DRAW_MARGIN);
        }

        if let Some(p) = &self.label_paint {
            p.zindex.set(zindex.unwrap_or(0.01)); // SectionLabelsZIndex
            if self.label_geometry.is_none() {
                let g = Geom::new(Kind::Label);
                g.set_x(xi);
                g.set_y(yi);
                g.set_padding(Padding::all(6.0));
                g.animate_xy(animation);
                g.with_label(|l| {
                    l.v_align = Align::Start;
                    l.h_align = Align::Start;
                });
                self.label_geometry = Some(g);
            }
            let g = self.label_geometry.as_ref().unwrap();
            g.set_x(xi);
            g.set_y(yi);
            let (text, paint) = (self.label.clone(), Some(p.clone()));
            g.with_label(|l| {
                l.text = text;
                l.paint = paint;
            });
            g.set_text_size(self.label_size);
            p.add_geometry(g);
            st.canvas.add_task(p, ZONE_DRAW_MARGIN);
        }
    }

    /// ChartElement.RemoveOldPaints.
    pub fn remove_old_paints(&mut self, st: &mut ChartState) {
        for p in self.deleting.drain(..) {
            st.canvas.remove_task(&p);
        }
    }
}
