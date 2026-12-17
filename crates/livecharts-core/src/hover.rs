//! The hover pipeline's kernel types: FindingStrategy, TooltipPosition, RectangleHoverArea,
//! SemicircleHoverArea and the TooltipPlacementContext (LiveChartsCore/Measure, LiveChartsCore/Kernel).

use crate::drawing::Placement;

/// FindingStrategy (the order of the C# enum: the "take closest" ones are 4 to 6 and 8).
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum FindingStrategy {
    Automatic,
    CompareAll,
    CompareOnlyX,
    CompareOnlyY,
    CompareAllTakeClosest,
    CompareOnlyXTakeClosest,
    CompareOnlyYTakeClosest,
    ExactMatch,
    ExactMatchTakeClosest,
}

impl FindingStrategy {
    /// Enum.Parse, case-insensitive.
    pub fn parse(s: &str) -> Option<FindingStrategy> {
        use FindingStrategy::*;
        Some(match s.to_ascii_lowercase().as_str() {
            "automatic" => Automatic,
            "compareall" => CompareAll,
            "compareonlyx" => CompareOnlyX,
            "compareonlyy" => CompareOnlyY,
            "comparealltakeclosest" => CompareAllTakeClosest,
            "compareonlyxtakeclosest" => CompareOnlyXTakeClosest,
            "compareonlyytakeclosest" => CompareOnlyYTakeClosest,
            "exactmatch" => ExactMatch,
            "exactmatchtakeclosest" => ExactMatchTakeClosest,
            _ => return None,
        })
    }

    /// `s is (>= 4 and <= 6) or 8`: the strategies that keep only the closest point of a series.
    pub fn takes_closest(self) -> bool {
        matches!(
            self,
            FindingStrategy::CompareAllTakeClosest
                | FindingStrategy::CompareOnlyXTakeClosest
                | FindingStrategy::CompareOnlyYTakeClosest
                | FindingStrategy::ExactMatchTakeClosest
        )
    }
}

/// TooltipPosition.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum TooltipPosition {
    Hidden,
    Auto,
    Top,
    Bottom,
    Left,
    Right,
    Center,
}

impl TooltipPosition {
    /// Enum.Parse, case-insensitive.
    pub fn parse(s: &str) -> Option<TooltipPosition> {
        use TooltipPosition::*;
        Some(match s.to_ascii_lowercase().as_str() {
            "hidden" => Hidden,
            "auto" => Auto,
            "top" => Top,
            "bottom" => Bottom,
            "left" => Left,
            "right" => Right,
            "center" => Center,
            _ => return None,
        })
    }
}

/// RectangleHoverArea: the point's hover box and where its tooltip points to.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct HoverArea {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    /// SuggestedTooltipLocation.
    pub sx: f32,
    pub sy: f32,
    pub less_than_pivot: bool,
    /// MarkerHoverArea: the marker the tooltip points at (line, step line, polar line and scatter points).
    pub marker: Option<Marker>,
}

/// MarkerHoverArea's marker: its center, and the distances from it to the marker's outer edges.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Marker {
    pub cx: f32,
    pub cy: f32,
    pub rx: f32,
    pub ry: f32,
}

impl HoverArea {
    /// MarkerHoverArea.SetMarker: `scale` is the series' "Hover" ScaleTransform (absolute), half of the stroke is
    /// drawn outside; a marker without size is not drawn, the tooltip points at the point itself.
    pub fn set_marker(
        &mut self,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        stroke_thickness: f32,
        scale: (f32, f32),
    ) -> &mut HoverArea {
        let rx = if width == 0.0 { 0.0 } else { (width.abs() + stroke_thickness) * 0.5 * scale.0 };
        let ry = if height == 0.0 { 0.0 } else { (height.abs() + stroke_thickness) * 0.5 * scale.1 };
        self.marker = Some(Marker { cx: x, cy: y, rx, ry });
        self
    }

    pub fn set_dimensions(&mut self, x: f32, y: f32, width: f32, height: f32) -> &mut HoverArea {
        self.x = x;
        self.y = y;
        self.width = width;
        self.height = height;
        self
    }

    pub fn center_x_tooltip(&mut self) -> &mut HoverArea {
        self.sx = self.x + self.width * 0.5;
        self
    }

    pub fn start_x_tooltip(&mut self) -> &mut HoverArea {
        self.sx = self.x;
        self
    }

    pub fn end_x_tooltip(&mut self) -> &mut HoverArea {
        self.sx = self.x + self.width;
        self
    }

    pub fn center_y_tooltip(&mut self) -> &mut HoverArea {
        self.sy = self.y + self.height * 0.5;
        self
    }

    pub fn start_y_tooltip(&mut self) -> &mut HoverArea {
        self.sy = self.y;
        self
    }

    pub fn end_y_tooltip(&mut self) -> &mut HoverArea {
        self.sy = self.y + self.height;
        self
    }

    pub fn is_less_than_pivot(&mut self) -> &mut HoverArea {
        self.less_than_pivot = true;
        self
    }

    /// RectangleHoverArea.DistanceTo (in double, from the float box).
    pub fn distance_to(&self, p: (f32, f32), strategy: FindingStrategy) -> f64 {
        use FindingStrategy::*;
        let mid_x = self.x as f64 + self.width as f64 * 0.5;
        let mid_y = self.y as f64 + self.height as f64 * 0.5;
        match strategy {
            CompareOnlyX | CompareOnlyXTakeClosest => (p.0 as f64 - mid_x).abs(),
            CompareOnlyY | CompareOnlyYTakeClosest => (p.1 as f64 - mid_y).abs(),
            _ => ((p.0 as f64 - mid_x).powf(2.0) + (p.1 as f64 - mid_y).powf(2.0)).sqrt(),
        }
    }

    /// RectangleHoverArea.IsPointerOver: the box normalized, at least one pixel each way.
    pub fn is_pointer_over(&self, p: (f32, f32), strategy: FindingStrategy) -> bool {
        use FindingStrategy::*;
        let x_min = self.x.min(self.x + self.width);
        let mut x_max = self.x.max(self.x + self.width);
        let y_min = self.y.min(self.y + self.height);
        let mut y_max = self.y.max(self.y + self.height);
        if x_max - x_min < 1.0 {
            x_max = x_min + 1.0;
        }
        if y_max - y_min < 1.0 {
            y_max = y_min + 1.0;
        }
        let in_x = p.0 > x_min && p.0 < x_max;
        let in_y = p.1 > y_min && p.1 < y_max;
        match strategy {
            CompareOnlyX | CompareOnlyXTakeClosest => in_x,
            CompareOnlyY | CompareOnlyYTakeClosest => in_y,
            _ => in_x && in_y,
        }
    }

    /// RectangleHoverArea.SuggestTooltipPlacement (MarkerHoverArea's when the area has a marker).
    pub fn suggest_tooltip_placement(&self, ctx: &mut PlacementContext, size: (f32, f32)) {
        if let Some(m) = self.marker {
            // the same rules as a rectangle, but every side points at its own edge of the marker
            let top = m.cy - m.ry;
            let bottom = m.cy + m.ry;
            let left = m.cx - m.rx;
            let right = m.cx + m.rx;
            ctx.are_all_less_than_pivot = self.less_than_pivot && ctx.are_all_less_than_pivot;
            if top < ctx.markers_top {
                ctx.markers_top = top;
            }
            if bottom > ctx.markers_bottom {
                ctx.markers_bottom = bottom;
            }
            if top < ctx.most_top {
                ctx.most_top = top;
            }
            if bottom > ctx.most_bottom {
                ctx.most_bottom = bottom;
            }
            if right > ctx.most_right {
                ctx.most_right = right;
            }
            if left < ctx.most_left {
                ctx.most_left = left;
            }
            // in auto mode a point under the pivot shows the tooltip below the marker
            let auto_y = if self.less_than_pivot { bottom + size.1 } else { top };
            let auto = if ctx.are_all_less_than_pivot { Placement::Bottom } else { Placement::Top };
            if top < ctx.most_auto_top {
                ctx.most_auto_top = auto_y;
                ctx.auto_placement = auto;
            }
            if bottom > ctx.most_auto_bottom {
                ctx.most_auto_bottom = auto_y;
                ctx.auto_placement = auto;
            }
            return;
        }
        ctx.are_all_less_than_pivot = self.less_than_pivot && ctx.are_all_less_than_pivot;
        let auto_y = (if self.less_than_pivot { 1.0 } else { 0.0 }) * size.1;
        if self.y < ctx.most_top {
            ctx.most_top = self.sy;
        }
        if self.y + self.height > ctx.most_bottom {
            ctx.most_bottom = self.sy;
        }
        if self.x + self.width > ctx.most_right {
            ctx.most_right = self.sx;
        }
        if self.x < ctx.most_left {
            ctx.most_left = self.sx;
        }
        let auto = if ctx.are_all_less_than_pivot { Placement::Bottom } else { Placement::Top };
        if self.y < ctx.most_auto_top {
            ctx.most_auto_top = self.sy + auto_y;
            ctx.auto_placement = auto;
        }
        if self.y + self.height > ctx.most_auto_bottom {
            ctx.most_auto_bottom = self.sy + auto_y;
            ctx.auto_placement = auto;
        }
    }
}

/// SemicircleHoverArea: a pie slice's hover area (angles in degrees, `radius` is the slice's diameter).
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct SemicircleArea {
    pub center_x: f32,
    pub center_y: f32,
    pub start_angle: f32,
    pub end_angle: f32,
    pub inner_radius: f32,
    pub radius: f32,
}

impl SemicircleArea {
    /// The start angle normalized to [0, 360).
    fn actual_start(&self) -> f32 {
        let mut a = self.start_angle % 360.0;
        if a < 0.0 {
            a += 360.0;
        }
        a
    }

    /// The end angle normalized like the start (an end at 360 is 0: a slice wrapping past 360).
    fn actual_end(&self) -> f32 {
        let mut a = self.end_angle % 360.0;
        if a < 0.0 {
            a += 360.0;
        }
        a
    }

    /// SemicircleHoverArea.DistanceTo: to the slice's middle (the strategy is ignored).
    pub fn distance_to(&self, p: (f32, f32)) -> f64 {
        let mid_angle = (self.start_angle + self.end_angle) as f64 * 0.5 * std::f64::consts::PI / 180.0;
        let mid_radius = (self.inner_radius + self.radius * 0.5) as f64 * 0.5;
        let mid_x = self.center_x as f64 + mid_radius * mid_angle.cos();
        let mid_y = self.center_y as f64 + mid_radius * mid_angle.sin();
        ((p.0 as f64 - mid_x).powf(2.0) + (p.1 as f64 - mid_y).powf(2.0)).sqrt()
    }

    /// SemicircleHoverArea.IsPointerOver: the pointer's angle in the slice's, its distance in the ring.
    pub fn is_pointer_over(&self, p: (f32, f32)) -> bool {
        let start = self.actual_start();
        let end = self.actual_end();
        // float differences and ratio, the angle and the distance in double
        let dx = self.center_x - p.0;
        let dy = self.center_y - p.1;
        let mut beta = ((dy / dx) as f64).atan() * (180.0 / std::f64::consts::PI);
        if (dx > 0.0 && dy < 0.0) || (dx > 0.0 && dy > 0.0) {
            beta += 180.0;
        }
        if dx < 0.0 && dy > 0.0 {
            beta += 360.0;
        }
        let r = ((dx as f64).powf(2.0) + (dy as f64).powf(2.0)).sqrt();
        let outer = (self.radius * 0.5) as f64;
        let inner = self.inner_radius as f64;
        if end > start {
            return start as f64 <= beta && end as f64 >= beta && r >= inner && r <= outer;
        }
        if beta < start as f64 {
            beta += 360.0;
        }
        start as f64 <= beta && (end + 360.0) as f64 >= beta && r >= inner && r <= outer
    }

    /// SemicircleHoverArea.SuggestTooltipPlacement: the slice furthest from the center places the tooltip.
    pub fn suggest_tooltip_placement(&self, ctx: &mut PlacementContext) {
        const TO_RADIANS: f64 = std::f64::consts::PI / 180.0;
        let start = self.actual_start();
        let end = self.actual_end();
        let mut angle = (start + end) as f64 / 2.0;
        let r = self.radius * 0.5 * 0.95;
        if r <= ctx.pie_most_r {
            return;
        }
        ctx.pie_most_r = r;
        if end <= start {
            angle = (start + end + 360.0) as f64 / 2.0;
        }
        ctx.pie_x = self.center_x + (angle * TO_RADIANS).cos() as f32 * r;
        ctx.pie_y = self.center_y + (angle * TO_RADIANS).sin() as f32 * r;
    }
}

/// ChartPointContext.HoverArea: a rectangle (cartesian) or a semicircle (pie).
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Area {
    Rect(HoverArea),
    Semicircle(SemicircleArea),
}

impl Area {
    pub fn is_pointer_over(&self, p: (f32, f32), strategy: FindingStrategy) -> bool {
        match self {
            Area::Rect(a) => a.is_pointer_over(p, strategy),
            Area::Semicircle(a) => a.is_pointer_over(p),
        }
    }

    pub fn distance_to(&self, p: (f32, f32), strategy: FindingStrategy) -> f64 {
        match self {
            Area::Rect(a) => a.distance_to(p, strategy),
            Area::Semicircle(a) => a.distance_to(p),
        }
    }

    pub fn suggest_tooltip_placement(&self, ctx: &mut PlacementContext, size: (f32, f32)) {
        match self {
            Area::Rect(a) => a.suggest_tooltip_placement(ctx, size),
            Area::Semicircle(a) => a.suggest_tooltip_placement(ctx),
        }
    }

    /// The rectangle (a new one when the area was not a rectangle).
    pub fn rect(area: Option<Area>) -> HoverArea {
        match area {
            Some(Area::Rect(a)) => a,
            _ => HoverArea::default(),
        }
    }
}

/// TooltipPlacementContext.
pub struct PlacementContext {
    pub auto_placement: Placement,
    pub are_all_less_than_pivot: bool,
    pub most_top: f32,
    pub most_bottom: f32,
    pub most_right: f32,
    pub most_left: f32,
    pub most_auto_top: f32,
    pub most_auto_bottom: f32,
    /// PieX, PieY, PieMostR (the pie tooltip's anchor).
    pub pie_x: f32,
    pub pie_y: f32,
    pub pie_most_r: f32,
    /// MarkersTop and MarkersBottom: the top of the highest and the bottom of the lowest hovered marker.
    pub markers_top: f32,
    pub markers_bottom: f32,
}

impl PlacementContext {
    pub fn new() -> PlacementContext {
        PlacementContext {
            auto_placement: Placement::Top,
            are_all_less_than_pivot: true,
            most_top: f32::MAX,
            most_bottom: f32::MIN,
            most_right: f32::MIN,
            most_left: f32::MAX,
            most_auto_top: f32::MAX,
            most_auto_bottom: f32::MIN,
            pie_x: 0.0,
            pie_y: 0.0,
            pie_most_r: 0.0,
            markers_top: f32::MAX,
            markers_bottom: f32::MIN,
        }
    }
}

impl Default for PlacementContext {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A pie's semicircle shares the point's hover area slot: the cartesian points do not grow.
    #[test]
    fn the_area_enum_is_as_small_as_a_rectangle() {
        assert_eq!(std::mem::size_of::<Option<Area>>(), std::mem::size_of::<HoverArea>());
    }

    /// NOTE #230206: a slice from 350 to 370 degrees is over the pointer at 5 degrees (the end normalizes to 10).
    #[test]
    fn a_slice_past_360_wraps() {
        let a = SemicircleArea {
            center_x: 100.0,
            center_y: 100.0,
            start_angle: 350.0,
            end_angle: 370.0,
            inner_radius: 0.0,
            radius: 100.0,
        };
        let at = |deg: f64, r: f64| {
            let t = deg.to_radians();
            ((100.0 + t.cos() * r) as f32, (100.0 + t.sin() * r) as f32)
        };
        assert!(a.is_pointer_over(at(5.0, 40.0)));
        assert!(a.is_pointer_over(at(355.0, 40.0)));
        assert!(!a.is_pointer_over(at(20.0, 40.0)));
        // the radius is the slice's diameter
        assert!(!a.is_pointer_over(at(5.0, 60.0)));
    }
}
