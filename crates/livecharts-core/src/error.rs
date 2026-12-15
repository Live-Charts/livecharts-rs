//! The error bars of the line, column and scatter series (IErrorSeries, ErrorVisual): two line geometries per
//! point, the y error and the x error, drawn by the series' ErrorPaint.

use crate::drawing::{Kind, ZONE_DRAW_MARGIN};
use crate::motion::Anim;
use crate::scene::{GeomId, Scene};
use crate::series::{PointId, Series};

/// A line geometry's (X, X1, Y, Y1).
pub(crate) type LinePx = (f32, f32, f32, f32);

fn set_line(sc: &mut Scene, g: GeomId, (x, x1, y, y1): LinePx, remove_on_completed: bool) {
    let gm = &mut sc.geoms[g];
    gm.set_x(x);
    gm.set_x1(x1);
    gm.set_y(y);
    gm.set_y1(y1);
    gm.remove_on_completed = remove_on_completed;
}

impl Series {
    /// `ShowError && ErrorPaint is not null && ErrorPaint != Paint.Default`: the paint, when the bars show.
    pub(crate) fn shown_error_paint(&self) -> Option<crate::scene::PaintId> {
        if self.show_error() {
            self.error_paint()
        } else {
            None
        }
    }

    /// InitializePaints' error paint (SeriesGeometryFillZIndexOffset), when the bars show.
    pub(crate) fn add_error_task(&self, st: &mut crate::chart::ChartState, actual_zindex: f64) {
        if let Some(p) = self.shown_error_paint() {
            st.scene.paints[p].zindex = actual_zindex + 0.3;
            st.canvas.add_task(p, ZONE_DRAW_MARGIN);
        }
    }

    /// EnsureVisualForPoint's error bars: both lines at (x, y), animated (SetDefaultPointTransitions), when the
    /// bars show.
    pub(crate) fn create_error_visuals(&self, sc: &mut Scene, pid: PointId, x: f32, y: f32, animation: Anim) {
        if self.shown_error_paint().is_none() {
            return;
        }
        let ye = sc.geom(Kind::Line);
        let xe = sc.geom(Kind::Line);
        set_line(sc, ye, (x, x, y, y), false);
        set_line(sc, xe, (x, x, y, y), false);
        sc.animate_all(ye, animation);
        sc.animate_all(xe, animation);
        sc.points[pid].more.get_or_insert_with(Box::default).error_visuals = Some((ye, xe));
    }

    /// AttachErrorVisualsToPaint: the point's error bars join the error paint.
    pub(crate) fn attach_error_visuals(&self, sc: &mut Scene, pid: PointId) {
        let Some(p) = self.error_paint() else { return };
        let Some((ye, xe)) = sc.points[pid].error_visuals() else { return };
        sc.paints[p].add_geometry(ye);
        sc.paints[p].add_geometry(xe);
    }

    /// MeasureErrorBars: the bars move to their lines, when the point has an error and the bars show.
    pub(crate) fn measure_error_bars(
        &self,
        sc: &mut Scene,
        pid: PointId,
        f: impl FnOnce([f64; 4]) -> (LinePx, LinePx),
    ) {
        let point = &sc.points[pid];
        let Some(error) = point.error() else { return };
        if self.shown_error_paint().is_none() {
            return;
        }
        let Some((ye, xe)) = point.error_visuals() else { return };
        let (y_line, x_line) = f(error);
        set_line(sc, ye, y_line, false);
        set_line(sc, xe, x_line, false);
    }

    /// SoftDeleteOrDisposePoint's error bars: the y error collapses to `y`, the x error to `x`, and both go.
    pub(crate) fn soft_delete_error_visuals(sc: &mut Scene, pid: PointId, x: f32, y: f32) {
        let Some((ye, xe)) = sc.points[pid].error_visuals() else { return };
        let ym = &mut sc.geoms[ye];
        ym.set_y(y);
        ym.set_y1(y);
        ym.remove_on_completed = true;
        let xm = &mut sc.geoms[xe];
        xm.set_x(x);
        xm.set_x1(x);
        xm.remove_on_completed = true;
    }
}
