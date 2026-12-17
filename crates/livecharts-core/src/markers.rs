//! GeometryVisibility and AutoGeometryVisibility (LiveChartsCore/Measure/GeometryVisibility.cs,
//! LiveChartsCore/Kernel/AutoGeometryVisibility.cs): the markers of a line, step line, range line or polar line
//! hide while the points are too close to draw them.

use crate::scene::{GeomId, Scene};

/// When the geometries (the markers on the points) of a line series are drawn.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum GeometryVisibility {
    /// Drawn while the points are far enough apart, hidden when they are so close that the geometries would
    /// overlap. The point under the pointer always shows its geometry.
    #[default]
    Auto,
    /// Always drawn, even when they overlap.
    Always,
    /// Never drawn.
    Never,
}

impl GeometryVisibility {
    /// Enum.Parse, ignoring the case.
    pub fn parse(s: &str) -> Option<GeometryVisibility> {
        Some(match s.to_ascii_lowercase().as_str() {
            "auto" => GeometryVisibility::Auto,
            "always" => GeometryVisibility::Always,
            "never" => GeometryVisibility::Never,
            _ => return None,
        })
    }
}

const HIDE_BELOW: f32 = 1.0;
const SHOW_ABOVE: f32 = 1.3;
const HOVER_STATE: &str = "Hover";

/// AutoGeometryVisibility: a series' measure of the spacing of its points, and whether its geometries are hidden.
#[derive(Default)]
pub struct AutoGeometryVisibility {
    hidden: bool,
    min: f32,
    max: f32,
    length: f32,
    last_x: f32,
    last_y: f32,
    count: i32,
    /// The geometries of the points alone between two gaps (KeepVisible).
    isolated: Vec<GeomId>,
}

impl AutoGeometryVisibility {
    /// GetOpacity: the opacity of a geometry for the given mode.
    fn opacity(&self, mode: GeometryVisibility) -> f32 {
        if mode == GeometryVisibility::Never || (mode == GeometryVisibility::Auto && self.hidden) {
            0.0
        } else {
            1.0
        }
    }

    /// Begin: starts a measure.
    pub fn begin(&mut self) {
        self.min = f32::MAX;
        self.max = f32::MIN;
        self.length = 0.0;
        self.count = 0;
        self.isolated.clear();
    }

    /// Add: a point; on a cartesian chart the spacing is horizontal, on a polar one it is measured along the path.
    pub fn add(&mut self, x: f32, y: f32, along_path: bool) {
        if along_path && self.count > 0 {
            let dx = x - self.last_x;
            let dy = y - self.last_y;
            self.length += ((dx * dx + dy * dy) as f64).sqrt() as f32;
        }
        if x < self.min {
            self.min = x;
        }
        if x > self.max {
            self.max = x;
        }
        self.last_x = x;
        self.last_y = y;
        self.count += 1;
    }

    /// End: ends a measure, true when the geometries changed from shown to hidden or back.
    pub fn end(&mut self, mode: GeometryVisibility, geometry_size: f32, along_path: bool) -> bool {
        let mut hidden = false;
        if mode == GeometryVisibility::Auto && geometry_size > 0.0 && self.count > 1 {
            let spacing = (if along_path { self.length } else { self.max - self.min }) / (self.count - 1) as f32;
            hidden =
                if self.hidden { spacing < SHOW_ABOVE * geometry_size } else { spacing < HIDE_BELOW * geometry_size };
        }
        if hidden == self.hidden {
            return false;
        }
        self.hidden = hidden;
        true
    }

    /// Apply: sets the opacity of a geometry; a geometry under the pointer keeps the opacity of its hover state.
    pub fn apply(&self, sc: &mut Scene, g: Option<GeomId>, mode: GeometryVisibility) {
        let Some(g) = g else { return };
        if is_hovered(sc, g) || self.isolated.contains(&g) {
            return;
        }
        sc.geoms[g].set_opacity(self.opacity(mode));
    }

    /// KeepVisible: draws the geometry of a point that is alone between two gaps, whatever the spacing (not in
    /// Never).
    pub fn keep_visible(&mut self, sc: &mut Scene, g: Option<GeomId>, mode: GeometryVisibility) {
        let Some(g) = g else { return };
        if mode == GeometryVisibility::Never {
            return;
        }
        self.isolated.push(g);
        if !is_hovered(sc, g) {
            sc.geoms[g].set_opacity(1.0);
        }
    }

    /// OnPointerEnter: shows the geometry of the point under the pointer at once, when the geometries are hidden
    /// because they are too close.
    pub fn on_pointer_enter(&self, sc: &mut Scene, g: Option<GeomId>, mode: GeometryVisibility) {
        let Some(g) = g else { return };
        if mode != GeometryVisibility::Auto || !self.hidden {
            return;
        }
        set_opacity_now(sc, g, 1.0);
    }

    /// OnPointerLeft: hides again, at once, the geometry of the point the pointer left, when the geometries are
    /// hidden because they are too close.
    pub fn on_pointer_left(&self, sc: &mut Scene, g: Option<GeomId>, mode: GeometryVisibility) {
        let Some(g) = g else { return };
        if mode != GeometryVisibility::Auto || !self.hidden {
            return;
        }
        if self.isolated.contains(&g) {
            return;
        }
        set_opacity_now(sc, g, 0.0);
    }
}

/// SetOpacityNow: the opacity without the transition of the chart's animation (CompleteTransition of Opacity).
fn set_opacity_now(sc: &mut Scene, g: GeomId, opacity: f32) {
    let gm = &mut sc.geoms[g];
    gm.set_opacity(opacity);
    gm.complete_opacity_transition();
}

/// IsHovered: the geometry's "Hover" state is active.
fn is_hovered(sc: &Scene, g: GeomId) -> bool {
    sc.geoms[g].states.as_ref().is_some_and(|t| t.is_active(HOVER_STATE))
}
