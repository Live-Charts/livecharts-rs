//! SKDefaultLegend: a Container (a RectangleGeometry shape) whose content is a stack layout with one item per
//! series shown at the legend (its miniature and its name), drawn by a drawn task in the overlay zone.

use crate::chart::ChartState;
use crate::drawing::{Align, Kind, Orientation, Paint, ZONE_OVERLAY};
use crate::motion::Padding;
use crate::scene::{GeomId, Marker, PaintId, Scene};
use crate::series::Series;

/// LegendPosition.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum LegendPosition {
    Hidden,
    Top,
    Left,
    Right,
    Bottom,
}

impl LegendPosition {
    pub fn parse(s: &str) -> Option<LegendPosition> {
        // Enum.Parse, case-insensitive
        Some(match s.to_ascii_lowercase().as_str() {
            "hidden" => LegendPosition::Hidden,
            "top" => LegendPosition::Top,
            "left" => LegendPosition::Left,
            "right" => LegendPosition::Right,
            "bottom" => LegendPosition::Bottom,
            _ => return None,
        })
    }
}

/// LiveChartsSettings.MaxTooltipsAndLegendsLabelsWidth.
pub const MAX_LABELS_WIDTH: f64 = 170.0;

/// What a legend reads from the chart's view and its theme.
pub struct LegendInput<'a> {
    pub position: LegendPosition,
    pub control_size: (f32, f32),
    pub series: &'a [Series],
    /// View.LegendTextPaint ?? theme.LegendTextPaint.
    pub text_paint: PaintId,
    /// View.LegendTextSize, or the theme's when negative.
    pub text_size: f32,
    pub theme: &'a crate::elements::ThemePaints,
    /// Chart.DrawMarginSize when the legend measures (the control's: the margin is not known yet).
    pub draw_margin_size: (f32, f32),
    /// Chart.EnumerateHeatLegendSources (a heat legend reads the first one shown at the legend).
    pub heat_source: Option<crate::heat::HeatSource<'a>>,
}

/// The spec's legend ({"type": "legend", "layout", "item"}, oracle SpecLegend): with an item template, the layout
/// holds one item per series shown at the legend.
pub struct LegendTemplate {
    pub layout: Option<crate::elements::ElementTemplate>,
    pub item: Option<crate::elements::ElementTemplate>,
}

pub struct Legend {
    pub container: GeomId,
    initialized: bool,
    task: Option<PaintId>,
    pub template: Option<Box<LegendTemplate>>,
    /// SKHeatLegend instead of SKDefaultLegend (the spec's {"type": "heatLegend"}; boxed: few charts have one).
    pub heat: Option<Box<crate::heat::HeatLegend>>,
}

impl Legend {
    pub fn new(sc: &mut Scene) -> Legend {
        Legend { container: sc.container(Kind::Rect), initialized: false, task: None, template: None, heat: None }
    }

    pub fn trace(&self, m: &mut Marker) {
        m.geom(self.container);
        m.paint_opt(self.task);
    }

    /// SKDefaultLegend.Measure (and SKHeatLegend's): the content is built again on every measure; true when the
    /// heat legend found no heat series (it hides).
    pub fn measure(&mut self, sc: &mut Scene, input: &LegendInput) -> ((f32, f32), bool) {
        if let Some(heat) = self.heat.as_deref() {
            let vertical = matches!(input.position, LegendPosition::Left | LegendPosition::Right);
            let (layout, found) = heat.layout(sc, input.heat_source, vertical, input.text_size, input.draw_margin_size);
            sc.geoms[self.container].set_content(Some(layout));
            return (sc.measure(self.container), !found);
        }
        let layout = match self.template.as_deref() {
            // a template that fails to evaluate leaves an empty layout (as a failing label formatter leaves "")
            Some(LegendTemplate { layout, item: Some(item) }) => {
                match Legend::template_layout(sc, layout.as_ref(), item, input) {
                    Ok(l) => l,
                    Err(_) => sc.stack(Orientation::Vertical),
                }
            }
            _ => self.layout(sc, input),
        };
        sc.geoms[self.container].set_content(Some(layout));
        (sc.measure(self.container), false)
    }

    /// SpecLegend.GetLayout: the template's layout (a vertical, centered stack by default) with an item per series.
    fn template_layout(
        sc: &mut Scene,
        layout: Option<&crate::elements::ElementTemplate>,
        item: &crate::elements::ElementTemplate,
        input: &LegendInput,
    ) -> Result<GeomId, String> {
        use crate::elements::Env;
        let now = sc.time.now_ticks();
        let l = match layout {
            Some(t) => t.build(sc, &Env { names: None, series: None, point: None, theme: input.theme, now })?,
            None => {
                let s = sc.stack(Orientation::Vertical);
                let st = sc.geoms[s].stack_mut();
                st.h_align = Align::Middle;
                st.v_align = Align::Middle;
                s
            }
        };
        if sc.geoms[l].kind != Kind::Stack {
            return Err("a legend layout must be a stackLayout".into());
        }
        for (i, series) in input.series.iter().filter(|s| s.is_visible_at_legend).enumerate() {
            let names = |h: &str, m: Option<&str>| -> Result<crate::expr::Val, String> {
                use crate::expr::Val;
                if let Some(m) = m {
                    return Err(format!("'{h}' has no member '{m}'"));
                }
                Ok(match h {
                    "series" => series.name.as_deref().map(Val::str).unwrap_or(Val::Null),
                    "visible" => Val::Bool(series.is_visible),
                    "index" => Val::Num(i as f64),
                    _ => return Err(format!("unknown name '{h}' in a legend item")),
                })
            };
            let env = Env { names: Some(&names), series: Some(series), point: None, theme: input.theme, now };
            let child = item.build(sc, &env)?;
            sc.geoms[l].stack_mut().children.push(child);
        }
        Ok(l)
    }

    /// SKDefaultLegend.GetLayout.
    fn layout(&self, sc: &mut Scene, input: &LegendInput) -> GeomId {
        let vertical = matches!(input.position, LegendPosition::Left | LegendPosition::Right);
        let stack = sc.stack(if vertical { Orientation::Vertical } else { Orientation::Horizontal });
        let g = &mut sc.geoms[stack];
        g.set_padding(Padding { l: 15.0, t: 4.0, r: 15.0, b: 4.0 });
        let s = g.stack_mut();
        s.h_align = Align::Start;
        s.v_align = Align::Middle;
        if vertical {
            s.max_width = f64::MAX;
            s.max_height = input.control_size.1 as f64;
        } else {
            s.max_width = input.control_size.0 as f64;
            s.max_height = f64::MAX;
        }
        for series in input.series.iter().filter(|s| s.is_visible_at_legend) {
            let miniature = series.miniature(sc, None);
            let label = sc.geom(Kind::Label);
            let l = sc.geoms[label].label_mut();
            l.text = series.name.clone().unwrap_or_default();
            l.max_width = MAX_LABELS_WIDTH as f32;
            l.v_align = Align::Start;
            l.h_align = Align::Start;
            sc.set_fill(label, Some(input.text_paint));
            let lg = &mut sc.geoms[label];
            lg.set_text_size(input.text_size);
            lg.set_padding(Padding { l: 8.0, t: 2.0, r: 8.0, b: 2.0 });
            let item = sc.stack(Orientation::Horizontal);
            let ig = &mut sc.geoms[item];
            ig.set_padding(Padding { l: 12.0, t: 6.0, r: 12.0, b: 6.0 });
            let s = ig.stack_mut();
            s.v_align = Align::Middle;
            s.h_align = Align::Middle;
            s.children = vec![miniature, label];
            sc.geoms[stack].stack_mut().children.push(item);
        }
        stack
    }

    /// SKDefaultLegend.Draw: (re)initialized when the view has a background paint, added to the overlay, placed.
    pub fn draw(&mut self, st: &mut ChartState, background: Option<PaintId>, location: (f32, f32)) {
        let sc = &mut st.scene;
        // SKHeatLegend initializes once
        if !self.initialized || (background.is_some() && self.heat.is_none()) {
            // Initialize: Geometry.Fill = View.LegendBackgroundPaint ?? theme.LegendBackgroundPaint (null)
            let shape = sc.geoms[self.container].shape();
            sc.set_fill(shape, background);
            self.initialized = true;
        }
        let empty = self.task.map(|t| sc.paints[t].geometries.is_empty()).unwrap_or(true);
        if empty {
            let task = sc.add_paint(Paint::drawn_task(self.container));
            sc.paints[task].zindex = 10099.0;
            st.canvas.add_task(task, ZONE_OVERLAY);
            self.task = Some(task);
        }
        let c = &mut sc.geoms[self.container];
        c.set_x(location.0);
        c.set_y(location.1);
    }

    /// SKDefaultLegend.Hide: the drawn task leaves the canvas.
    pub fn hide(&mut self, st: &mut ChartState) {
        if let Some(t) = self.task.take() {
            st.canvas.remove_task(t);
            st.scene.paints[t].release_canvas();
        }
    }
}
