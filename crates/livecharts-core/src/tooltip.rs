//! SKDefaultTooltip: a PopUpGeometry container in the overlay, with a stack of the title (the first point's
//! secondary text) and a table of the hovered points (miniature, series name, primary text), placed by
//! GetTooltipLocation.

use crate::chart::ChartState;
use crate::drawing::{Align, Geom, Kind, Orientation, Paint, Placement, ZONE_OVERLAY};
use crate::hover::{HoverArea, PlacementContext, TooltipPosition};
use crate::motion::{Anim, Easing, Padding, Pt};
use std::rc::Rc;

/// LiveCharts.IgnoreToolTipLabel.
pub const IGNORE_TOOLTIP_LABEL: &str = "{IgnoreToolTipLabel}";

/// A hovered point, as the tooltip shows it.
pub struct TooltipRow {
    /// GetSecondaryToolTipText (the title, read for the first row only).
    pub secondary: Option<String>,
    /// GetPrimaryToolTipText.
    pub primary: String,
    /// The series' Name.
    pub name: Option<String>,
    /// GetMiniatureGeometry(point).
    pub miniature: Rc<Geom>,
    pub hover_area: Option<HoverArea>,
}

/// What Show reads from the chart.
pub struct TooltipInput<'a> {
    pub rows: Vec<TooltipRow>,
    pub text_paint: Rc<Paint>,
    pub text_size: f32,
    /// View.TooltipBackgroundPaint (re-initializes on every Show when set).
    pub view_background: Option<&'a Rc<Paint>>,
    pub theme_background: &'a Rc<Paint>,
    pub position: TooltipPosition,
}

pub struct Tooltip {
    pub container: Rc<Geom>,
    initialized: bool,
    task: Option<Rc<Paint>>,
    pub wedge: i32,
    pub easing: Easing,
    pub animations_speed: i64,
}

const PY: f32 = 4.0;
const PX: f32 = 8.0;

impl Tooltip {
    pub fn new() -> Tooltip {
        Tooltip {
            container: Geom::container(Kind::PopUp),
            initialized: false,
            task: None,
            wedge: 10,
            easing: Easing::ease_out(),
            animations_speed: 150,
        }
    }

    /// SKDefaultTooltip.Initialize: the background, the wedge, and the container's transitions.
    fn initialize(&mut self, background: &Rc<Paint>) {
        let shape = self.container.shape();
        shape.set_fill(Some(background.clone()));
        let mut p = shape.popup.get();
        p.wedge = self.wedge as f64;
        p.wedge_thickness = 3.0;
        shape.popup.set(p);
        shape.set_fill(Some(background.clone()));
        let a = Anim { duration: self.animations_speed, easing: Some(self.easing) };
        // Animate(animation, Opacity, ScaleTransform, X, Y)
        let g = &self.container;
        g.opacity.set_anim(Some(a));
        g.opacity.finish();
        g.scale.set_anim(Some(a));
        g.scale.finish();
        g.x.set_anim(Some(a));
        g.x.finish();
        g.y.set_anim(Some(a));
        g.y.finish();
    }

    /// SKDefaultTooltip.Show; `placement` is the chart's AutoToolTipsInfo.ToolTipPlacement.
    pub fn show(&mut self, input: &TooltipInput, st: &mut ChartState, placement: &mut Placement) {
        if !self.initialized || input.view_background.is_some() {
            self.initialize(input.view_background.unwrap_or(input.theme_background));
            self.initialized = true;
        }
        let empty = self.task.as_ref().map(|t| t.geometries.borrow().is_empty()).unwrap_or(true);
        if empty {
            let task = Paint::drawn_task(&self.container);
            task.zindex.set(10100.0);
            st.canvas.add_task(&task, ZONE_OVERLAY);
            self.task = Some(task);
        }
        self.container.set_opacity(1.0);
        self.container.set_scale(Pt::new(1.0, 1.0));

        let layout = self.layout(input);
        let initial = *placement;
        self.align_wedge(initial, &layout);
        self.container.set_content(Some(layout.clone()));
        let mut size = self.container.measure();
        let mut location = tooltip_location(input, size, st.control_size, placement);
        if initial != *placement {
            self.align_wedge(*placement, &layout);
            size = self.container.measure();
            location = tooltip_location(input, size, st.control_size, placement);
        }
        self.container.set_x(location.0);
        self.container.set_y(location.1);
        st.canvas.invalidate();
    }

    /// SKDefaultTooltip.Hide.
    pub fn hide(&mut self, st: &mut ChartState) {
        self.container.set_opacity(0.0);
        self.container.set_scale(Pt::new(0.85, 0.85));
        st.canvas.invalidate();
    }

    /// SKDefaultTooltip.GetLayout.
    fn layout(&self, input: &TooltipInput) -> Rc<Geom> {
        let stack = Geom::stack(Orientation::Vertical);
        let table = Geom::table();
        let lw = crate::legend::MAX_LABELS_WIDTH as f32;
        let label = |text: String, padding: Padding| {
            let l = Geom::new(Kind::Label);
            l.with_label(|s| {
                s.text = text;
                s.max_width = lw;
                s.v_align = Align::Start;
                s.h_align = Align::Start;
            });
            l.set_fill(Some(input.text_paint.clone()));
            l.set_text_size(input.text_size);
            l.set_padding(padding);
            l
        };
        let mut i = 0;
        for row in input.rows.iter() {
            if i == 0 {
                let title = row.secondary.clone().unwrap_or_default();
                if title != IGNORE_TOOLTIP_LABEL {
                    let l = label(title, Padding { l: 0.0, t: 0.0, r: 0.0, b: 8.0 });
                    stack.with_stack(|s| s.children.push(l));
                }
            }
            if row.primary != IGNORE_TOOLTIP_LABEL {
                table.with_table(|t| t.add_child(row.miniature.clone(), i, 0, None, None));
                if row.name.as_deref() != Some(crate::series::IGNORE_SERIES_NAME) {
                    let l = label(row.name.clone().unwrap_or_default(), Padding { l: 10.0, t: 0.0, r: 10.0, b: 0.0 });
                    table.with_table(|t| t.add_child(l, i, 1, Some(Align::Start), None));
                }
                let l = label(row.primary.clone(), Padding { l: 8.0, t: 2.0, r: 8.0, b: 2.0 });
                table.with_table(|t| t.add_child(l, i, 2, Some(Align::End), None));
                i += 1;
            }
        }
        stack.with_stack(|s| s.children.push(table));
        stack
    }

    /// AlignWedge: the shape's placement and the layout's padding on the wedge's side.
    fn align_wedge(&self, placement: Placement, layout: &Rc<Geom>) {
        let shape = self.container.shape();
        let mut p = shape.popup.get();
        p.placement = placement;
        shape.popup.set(p);
        let w = self.wedge as f32;
        layout.set_padding(match placement {
            Placement::Top => Padding { l: PX, t: PY, r: PX, b: PY + w },
            Placement::Bottom => Padding { l: PX, t: PY + w, r: PX, b: PY },
            Placement::Left => Padding { l: PX, t: PY, r: PX + w, b: PY },
            Placement::Right => Padding { l: PX + w, t: PY, r: PX, b: PY },
        });
    }
}

impl Default for Tooltip {
    fn default() -> Self {
        Self::new()
    }
}

/// Extensions.GetTooltipLocation (cartesian): the hover areas' extremes, the position, then kept in the control.
fn tooltip_location(
    input: &TooltipInput,
    size: (f32, f32),
    control: (f32, f32),
    placement: &mut Placement,
) -> (f32, f32) {
    let mut location = cartesian_location(input, size, control, placement);
    if location.1 < 0.0 {
        location.1 = 0.0;
    }
    if location.0 < 0.0 {
        location.0 = 0.0;
    }
    if location.1 + size.1 > control.1 {
        location.1 = control.1 - size.1;
    }
    if location.0 + size.0 > control.0 {
        location.0 = control.0 - size.0;
    }
    location
}

fn cartesian_location(
    input: &TooltipInput,
    size: (f32, f32),
    control: (f32, f32),
    placement: &mut Placement,
) -> (f32, f32) {
    let mut count = 0.0f32;
    let mut ctx = PlacementContext::new();
    for row in input.rows.iter() {
        let Some(ha) = &row.hover_area else { continue };
        ha.suggest_tooltip_placement(&mut ctx, size);
        count += 1.0;
    }
    if count == 0.0 {
        return (0.0, 0.0);
    }
    let avrg_x = (ctx.most_right + ctx.most_left) * 0.5 - size.0 * 0.5;
    let avrg_y = (ctx.most_top + ctx.most_bottom) * 0.5 - size.1 * 0.5;
    let mut x = avrg_x;
    let mut y = ctx.most_auto_top - size.1;
    *placement = ctx.auto_placement;
    match input.position {
        TooltipPosition::Top => {
            x = avrg_x;
            y = ctx.most_top - size.1;
            *placement = Placement::Top;
        }
        TooltipPosition::Bottom => {
            x = avrg_x;
            y = ctx.most_bottom;
            *placement = Placement::Bottom;
        }
        TooltipPosition::Left => {
            x = ctx.most_left - size.0;
            y = avrg_y;
            *placement = Placement::Left;
        }
        TooltipPosition::Right => {
            x = ctx.most_right;
            y = avrg_y;
            *placement = Placement::Right;
        }
        TooltipPosition::Center => {
            x = avrg_x;
            y = avrg_y;
            *placement = Placement::Top;
        }
        TooltipPosition::Hidden | TooltipPosition::Auto => {}
    }
    if x < 0.0 {
        *placement = Placement::Right;
        return (ctx.most_right, avrg_y);
    }
    if x + size.0 > control.0 {
        *placement = Placement::Left;
        return (ctx.most_left - size.0, avrg_y);
    }
    if y < 0.0 {
        y += size.1;
        *placement = Placement::Bottom;
    }
    if y + size.1 > control.1 {
        y -= size.1;
        *placement = Placement::Top;
    }
    (x, y)
}
