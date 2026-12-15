//! SKDefaultTooltip: a PopUpGeometry container in the overlay, with a stack of the title (the first point's
//! secondary text) and a table of the hovered points (miniature, series name, primary text), placed by
//! GetTooltipLocation.

use crate::chart::ChartState;
use crate::drawing::{Align, Kind, Orientation, Paint, Placement, ZONE_OVERLAY};
use crate::hover::{Area, PlacementContext, TooltipPosition};
use crate::motion::{Anim, Easing, Padding, Pt};
use crate::scene::{GeomId, Marker, PaintId, Scene};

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
    pub miniature: GeomId,
    pub hover_area: Option<Area>,
}

/// What Show reads from the chart.
pub struct TooltipInput {
    pub rows: Vec<TooltipRow>,
    pub text_paint: PaintId,
    pub text_size: f32,
    /// View.TooltipBackgroundPaint (re-initializes on every Show when set).
    pub view_background: Option<PaintId>,
    pub theme_background: PaintId,
    pub position: TooltipPosition,
    /// A pie chart (the pie tooltip location).
    pub pie: bool,
}

pub struct Tooltip {
    pub container: GeomId,
    initialized: bool,
    task: Option<PaintId>,
    pub wedge: i32,
    pub easing: Easing,
    pub animations_speed: i64,
}

const PY: f32 = 4.0;
const PX: f32 = 8.0;

impl Tooltip {
    pub fn new(sc: &mut Scene) -> Tooltip {
        Tooltip {
            container: sc.container(Kind::PopUp),
            initialized: false,
            task: None,
            wedge: 10,
            easing: Easing::ease_out(),
            animations_speed: 150,
        }
    }

    pub fn trace(&self, m: &mut Marker) {
        m.geom(self.container);
        m.paint_opt(self.task);
    }

    /// SKDefaultTooltip.Initialize: the background, the wedge, and the container's transitions.
    fn initialize(&mut self, sc: &mut Scene, background: PaintId) {
        let shape = sc.geoms[self.container].shape();
        sc.set_fill(shape, Some(background));
        let popup = sc.geoms[shape].popup_mut();
        popup.wedge = self.wedge as f64;
        popup.wedge_thickness = 3.0;
        sc.set_fill(shape, Some(background));
        let a = Anim { duration: self.animations_speed, easing: Some(self.easing) };
        // Animate(animation, Opacity, ScaleTransform, X, Y)
        sc.geoms[self.container].animate_opacity_scale_xy(a);
    }

    /// SKDefaultTooltip.Show; `placement` is the chart's AutoToolTipsInfo.ToolTipPlacement.
    pub fn show(&mut self, input: &TooltipInput, st: &mut ChartState, placement: &mut Placement) {
        let sc = &mut st.scene;
        if !self.initialized || input.view_background.is_some() {
            self.initialize(sc, input.view_background.unwrap_or(input.theme_background));
            self.initialized = true;
        }
        let empty = self.task.map(|t| sc.paints[t].geometries.is_empty()).unwrap_or(true);
        if empty {
            let task = sc.add_paint(Paint::drawn_task(self.container));
            sc.paints[task].zindex = 10100.0;
            st.canvas.add_task(task, ZONE_OVERLAY);
            self.task = Some(task);
        }
        let c = &mut sc.geoms[self.container];
        c.set_opacity(1.0);
        c.set_scale(Pt::new(1.0, 1.0));

        let layout = self.layout(sc, input);
        let initial = *placement;
        self.align_wedge(sc, initial, layout);
        sc.geoms[self.container].set_content(Some(layout));
        let mut size = sc.measure(self.container);
        let mut location = tooltip_location(input, size, st.control_size, placement);
        if initial != *placement {
            self.align_wedge(sc, *placement, layout);
            size = sc.measure(self.container);
            location = tooltip_location(input, size, st.control_size, placement);
        }
        let c = &mut sc.geoms[self.container];
        c.set_x(location.0);
        c.set_y(location.1);
        st.canvas.invalidate();
    }

    /// SKDefaultTooltip.Hide.
    pub fn hide(&mut self, st: &mut ChartState) {
        let c = &mut st.scene.geoms[self.container];
        c.set_opacity(0.0);
        c.set_scale(Pt::new(0.85, 0.85));
        st.canvas.invalidate();
    }

    /// SKDefaultTooltip.GetLayout.
    fn layout(&self, sc: &mut Scene, input: &TooltipInput) -> GeomId {
        let stack = sc.stack(Orientation::Vertical);
        let table = sc.table();
        let lw = crate::legend::MAX_LABELS_WIDTH as f32;
        let label = |sc: &mut Scene, text: String, padding: Padding| {
            let l = sc.geom(Kind::Label);
            let s = sc.geoms[l].label_mut();
            s.text = text;
            s.max_width = lw;
            s.v_align = Align::Start;
            s.h_align = Align::Start;
            sc.set_fill(l, Some(input.text_paint));
            let g = &mut sc.geoms[l];
            g.set_text_size(input.text_size);
            g.set_padding(padding);
            l
        };
        let mut i = 0;
        for row in input.rows.iter() {
            if i == 0 {
                let title = row.secondary.clone().unwrap_or_default();
                if title != IGNORE_TOOLTIP_LABEL {
                    let l = label(sc, title, Padding { l: 0.0, t: 0.0, r: 0.0, b: 8.0 });
                    sc.geoms[stack].stack_mut().children.push(l);
                }
            }
            if row.primary != IGNORE_TOOLTIP_LABEL {
                sc.geoms[table].table_mut().add_child(row.miniature, i, 0, None, None);
                if row.name.as_deref() != Some(crate::series::IGNORE_SERIES_NAME) {
                    let name = row.name.clone().unwrap_or_default();
                    let l = label(sc, name, Padding { l: 10.0, t: 0.0, r: 10.0, b: 0.0 });
                    sc.geoms[table].table_mut().add_child(l, i, 1, Some(Align::Start), None);
                }
                let l = label(sc, row.primary.clone(), Padding { l: 8.0, t: 2.0, r: 8.0, b: 2.0 });
                sc.geoms[table].table_mut().add_child(l, i, 2, Some(Align::End), None);
                i += 1;
            }
        }
        sc.geoms[stack].stack_mut().children.push(table);
        stack
    }

    /// AlignWedge: the shape's placement and the layout's padding on the wedge's side.
    fn align_wedge(&self, sc: &mut Scene, placement: Placement, layout: GeomId) {
        let shape = sc.geoms[self.container].shape();
        sc.geoms[shape].popup_mut().placement = placement;
        let w = self.wedge as f32;
        sc.geoms[layout].set_padding(match placement {
            Placement::Top => Padding { l: PX, t: PY, r: PX, b: PY + w },
            Placement::Bottom => Padding { l: PX, t: PY + w, r: PX, b: PY },
            Placement::Left => Padding { l: PX, t: PY, r: PX + w, b: PY },
            Placement::Right => Padding { l: PX + w, t: PY, r: PX, b: PY },
        });
    }
}

/// Extensions.GetTooltipLocation: the hover areas' extremes (cartesian) or the furthest slice (pie), then kept in
/// the control.
fn tooltip_location(
    input: &TooltipInput,
    size: (f32, f32),
    control: (f32, f32),
    placement: &mut Placement,
) -> (f32, f32) {
    let mut location = if input.pie {
        pie_location(input, size, placement)
    } else {
        cartesian_location(input, size, control, placement)
    };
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

/// _getPieTooltipLocation: above the furthest slice's anchor, or below it when there is no room.
fn pie_location(input: &TooltipInput, size: (f32, f32), placement: &mut Placement) -> (f32, f32) {
    let mut ctx = PlacementContext::new();
    for row in input.rows.iter() {
        let Some(ha) = &row.hover_area else { continue };
        ha.suggest_tooltip_placement(&mut ctx, size);
    }
    *placement = Placement::Top;
    let p = (ctx.pie_x - size.0 * 0.5, ctx.pie_y - size.1);
    if p.1 < 0.0 {
        *placement = Placement::Bottom;
        return (ctx.pie_x - size.0 * 0.5, ctx.pie_y);
    }
    p
}
