//! The hover pipeline's kernel types: FindingStrategy, TooltipPosition, RectangleHoverArea and the
//! TooltipPlacementContext (LiveChartsCore/Measure, LiveChartsCore/Kernel).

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
}

impl HoverArea {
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

    /// RectangleHoverArea.SuggestTooltipPlacement.
    pub fn suggest_tooltip_placement(&self, ctx: &mut PlacementContext, size: (f32, f32)) {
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
        }
    }
}

impl Default for PlacementContext {
    fn default() -> Self {
        Self::new()
    }
}
