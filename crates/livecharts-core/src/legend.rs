//! SKDefaultLegend: a Container (a RectangleGeometry shape) whose content is a stack layout with one item per
//! series shown at the legend (its miniature and its name), drawn by a drawn task in the overlay zone.

use crate::chart::ChartState;
use crate::drawing::{Align, Geom, Kind, Orientation, Paint, ZONE_OVERLAY};
use crate::motion::Padding;
use crate::series::Series;
use std::rc::Rc;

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
    pub text_paint: Rc<Paint>,
    /// View.LegendTextSize, or the theme's when negative.
    pub text_size: f32,
    pub theme: &'a crate::elements::ThemePaints,
}

/// The spec's legend ({"type": "legend", "layout", "item"}, oracle SpecLegend): with an item template, the layout
/// holds one item per series shown at the legend.
pub struct LegendTemplate {
    pub layout: Option<crate::elements::ElementTemplate>,
    pub item: Option<crate::elements::ElementTemplate>,
}

pub struct Legend {
    pub container: Rc<Geom>,
    initialized: bool,
    task: Option<Rc<Paint>>,
    pub template: Option<LegendTemplate>,
}

impl Legend {
    pub fn new() -> Legend {
        Legend { container: Geom::container(Kind::Rect), initialized: false, task: None, template: None }
    }

    /// SKDefaultLegend.Measure: the content is built again on every measure.
    pub fn measure(&mut self, input: &LegendInput) -> (f32, f32) {
        let layout = match self.template.as_ref() {
            // a template that fails to evaluate leaves an empty layout (as a failing label formatter leaves "")
            Some(LegendTemplate { layout, item: Some(item) }) => Legend::template_layout(layout.as_ref(), item, input)
                .unwrap_or_else(|_| Geom::stack(Orientation::Vertical)),
            _ => self.layout(input),
        };
        self.container.set_content(Some(layout));
        self.container.measure()
    }

    /// SpecLegend.GetLayout: the template's layout (a vertical, centered stack by default) with an item per series.
    fn template_layout(
        layout: Option<&crate::elements::ElementTemplate>,
        item: &crate::elements::ElementTemplate,
        input: &LegendInput,
    ) -> Result<Rc<Geom>, String> {
        use crate::elements::Env;
        let l = match layout {
            Some(t) => t.build(&Env { names: None, series: None, point: None, theme: input.theme })?,
            None => {
                let s = Geom::stack(Orientation::Vertical);
                s.with_stack(|s| {
                    s.h_align = Align::Middle;
                    s.v_align = Align::Middle;
                });
                s
            }
        };
        if l.kind != Kind::Stack {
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
            let env = Env { names: Some(&names), series: Some(series), point: None, theme: input.theme };
            let child = item.build(&env)?;
            l.with_stack(|s| s.children.push(child));
        }
        Ok(l)
    }

    /// SKDefaultLegend.GetLayout.
    fn layout(&self, input: &LegendInput) -> Rc<Geom> {
        let vertical = matches!(input.position, LegendPosition::Left | LegendPosition::Right);
        let stack = Geom::stack(if vertical { Orientation::Vertical } else { Orientation::Horizontal });
        stack.set_padding(Padding { l: 15.0, t: 4.0, r: 15.0, b: 4.0 });
        stack.with_stack(|s| {
            s.h_align = Align::Start;
            s.v_align = Align::Middle;
            if vertical {
                s.max_width = f64::MAX;
                s.max_height = input.control_size.1 as f64;
            } else {
                s.max_width = input.control_size.0 as f64;
                s.max_height = f64::MAX;
            }
        });
        for series in input.series.iter().filter(|s| s.is_visible_at_legend) {
            let miniature = series.miniature(None);
            let label = Geom::new(Kind::Label);
            label.with_label(|l| {
                l.text = series.name.clone().unwrap_or_default();
                l.max_width = MAX_LABELS_WIDTH as f32;
                l.v_align = Align::Start;
                l.h_align = Align::Start;
            });
            label.set_fill(Some(input.text_paint.clone()));
            label.set_text_size(input.text_size);
            label.set_padding(Padding { l: 8.0, t: 2.0, r: 8.0, b: 2.0 });
            let item = Geom::stack(Orientation::Horizontal);
            item.set_padding(Padding { l: 12.0, t: 6.0, r: 12.0, b: 6.0 });
            item.with_stack(|s| {
                s.v_align = Align::Middle;
                s.h_align = Align::Middle;
                s.children = vec![miniature, label];
            });
            stack.with_stack(|s| s.children.push(item));
        }
        stack
    }

    /// SKDefaultLegend.Draw: (re)initialized when the view has a background paint, added to the overlay, placed.
    pub fn draw(&mut self, st: &mut ChartState, background: Option<&Rc<Paint>>, location: (f32, f32)) {
        if !self.initialized || background.is_some() {
            // Initialize: Geometry.Fill = View.LegendBackgroundPaint ?? theme.LegendBackgroundPaint (null)
            self.container.shape().set_fill(background.cloned());
            self.initialized = true;
        }
        let empty = self.task.as_ref().map(|t| t.geometries.borrow().is_empty()).unwrap_or(true);
        if empty {
            let task = Paint::drawn_task(&self.container);
            task.zindex.set(10099.0);
            st.canvas.add_task(&task, ZONE_OVERLAY);
            self.task = Some(task);
        }
        self.container.set_x(location.0);
        self.container.set_y(location.1);
    }

    /// SKDefaultLegend.Hide: the drawn task leaves the canvas.
    pub fn hide(&mut self, st: &mut ChartState) {
        if let Some(t) = self.task.take() {
            st.canvas.remove_task(&t);
            t.release_canvas();
        }
    }
}
