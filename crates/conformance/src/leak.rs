//! The leak test: create, update and remove charts repeatedly, and check that the heap returns to its baseline.
//!
//! One cycle of a spec is its anim suite (drive.rs): load the spec with animations, run the schedule (the updates
//! of the dynamic specs add, change and remove data; the pointer moves run the hover pipeline), record every frame,
//! then remove the document; then, for a spec with a steps suite that passes, the same with its steps (pointer input
//! through the chart's handlers and the spec's behaviors, series instances changed, charts detached and attached). The engine is not reset between cycles, so whatever a removed document leaves behind
//! stays on the heap. Two warm-up cycles fill the engine's caches (text shapes, easings, the frame buffer), then
//! the live heap (the counting allocator, alloc.rs) is the baseline, and every later cycle must end on it, byte for
//! byte.

use crate::alloc;
use crate::drive;
use crate::refs;
use livecharts_core::api;
use serde_json::{json, Value};
use std::path::Path;

/// Warm-up cycles: the first fills the caches, the second checks they are full.
const WARM_UP: usize = 2;

pub struct SpecLeak {
    pub name: String,
    /// Live bytes after each measured cycle, minus the baseline.
    pub growth: Vec<i64>,
    /// The cycle could not run (the spec does not load, an operation is not ported).
    pub error: Option<String>,
}

impl SpecLeak {
    pub fn leaks(&self) -> bool {
        self.error.is_none() && self.growth.iter().any(|&g| g != 0)
    }
}

fn cycle(r: &refs::Reference, json: &str, steps: bool) -> Result<(), String> {
    let mut frames = Vec::new();
    let doc = drive::animated(r, json, &mut frames).map_err(|e| e.to_string())?;
    api::remove(doc).map_err(|e| e.to_string())?;
    api::set_clock(-1.0).expect("the engine is idle");
    if steps && r.has("steps") && r.error("steps").is_none() {
        frames.clear();
        let doc = drive::stepped(r, json, &mut frames).map_err(|e| e.to_string())?;
        api::remove(doc).map_err(|e| e.to_string())?;
        api::set_clock(-1.0).expect("the engine is idle");
    }
    drop(frames);
    Ok(())
}

pub fn run(
    refs_dir: &Path,
    corpus: &Path,
    names: &[String],
    steps: &dyn Fn(&str) -> bool,
    cycles: usize,
) -> Vec<SpecLeak> {
    let mut out = Vec::new();
    for name in names {
        let r = refs::load(refs_dir, name).unwrap_or_else(|e| crate::fail(e));
        let json = refs::spec_json(corpus, name).unwrap_or_else(|e| crate::fail(e));
        api::reset().expect("the engine is idle between specs");
        // the growth list is allocated before the baseline: it must not count as the engine's
        let mut leak = SpecLeak { name: name.clone(), growth: Vec::with_capacity(cycles), error: None };
        let steps = steps(name);
        for _ in 0..WARM_UP {
            if let Err(e) = cycle(&r, &json, steps) {
                leak.error = Some(e);
                break;
            }
        }
        if leak.error.is_none() {
            let baseline = alloc::live() as i64;
            for _ in 0..cycles {
                if let Err(e) = cycle(&r, &json, steps) {
                    leak.error = Some(e);
                    break;
                }
                leak.growth.push(alloc::live() as i64 - baseline);
            }
        }
        out.push(leak);
    }
    api::reset().expect("the engine is idle after the leak test");
    out
}

/// A chart that lives on while it changes: each step applies its operations, measures, and draws until the
/// animations end. The steps repeat with a period of 10, so after the warm-up (two periods) every checkpoint (one
/// period later each) must end on the same live heap: whatever the removed points, visuals and series held is gone.
pub const STREAM: &str = r#"{"id": "chart", "series": [
    {"type": "line", "id": "line", "values": [3, 5, 2, 6, 4, 7, 5, 8, 6, 9, 3, 5, 2, 6, 4, 7, 5, 8, 6, 9]},
    {"type": "column", "id": "columns", "values": [2, 4, 3, 5, 4, 6, 5, 7, 6, 8, 2, 4, 3, 5, 4, 6, 5, 7, 6, 8]}],
    "xAxes": [{"type": "axis", "id": "x"}], "yAxes": [{"type": "axis", "id": "y"}]}"#;

/// The pie streams' chart: two slices and two gauge rings over their background (the rings re-slot, and the
/// background takes new values, whenever a series comes or goes).
pub const PIE_STREAM: &str = r#"{"id": "chart", "chart": "pie", "series": [
    {"type": "pie", "id": "a", "modelType": "observableValue", "values": [4]},
    {"type": "pie", "id": "b", "modelType": "observableValue", "values": [6]},
    {"type": "gauge", "id": "g1", "gaugeValue": 30},
    {"type": "gauge", "id": "g2", "gaugeValue": 70},
    {"type": "gaugeBackground"}]}"#;

/// The polar stream's chart: no axes (a polar chart makes new default axes on every measure, the old ones leave),
/// a line of values and a line of polar points with data labels.
pub const POLAR_STREAM: &str = r#"{"id": "chart", "chart": "polar", "series": [
    {"type": "polarLine", "id": "p", "values": [3, 5, 2, 6, 4, 7, 5, 8, 6, 9]},
    {"type": "polarLine", "id": "q", "modelType": "polarPoint", "showDataLabels": true, "values": [
        {"angle": 0, "radius": 4}, {"angle": 1, "radius": 6}, {"angle": 2, "radius": 3}, {"angle": 3, "radius": 5}]}]}"#;

/// The financial stream's chart: candlesticks and a column series with error bars on a date axis (its range moves
/// with the data), and an axis for the box series the stream adds.
pub const FINANCIAL_STREAM: &str = r#"{"id": "chart", "series": [
    {"type": "candlesticks", "id": "candles", "values": [
        {"date": "2021-01-01", "high": 523, "open": 500, "close": 450, "low": 400},
        {"date": "2021-01-02", "high": 500, "open": 450, "close": 425, "low": 400},
        {"date": "2021-01-03", "high": 490, "open": 425, "close": 400, "low": 380},
        {"date": "2021-01-04", "high": 420, "open": 400, "close": 420, "low": 380},
        {"date": "2021-01-05", "high": 520, "open": 420, "close": 490, "low": 410}]},
    {"type": "column", "id": "errors", "modelType": "errorDateTimePoint", "showError": true, "values": [
        {"dateTime": "2021-01-01", "y": 400, "yError": 20}, {"dateTime": "2021-01-02", "y": 450, "yErrorI": 30,
        "yErrorJ": 10}, {"dateTime": "2021-01-03", "y": 420, "yError": 15},
        {"dateTime": "2021-01-04", "y": 440, "yError": 25}, {"dateTime": "2021-01-05", "y": 410, "yError": 5}]}],
    "xAxes": [{"type": "dateTimeAxis", "id": "x", "interval": "1.00:00:00", "dateFormatter": "{value:MMM dd}"},
        {"type": "axis", "id": "boxes"}],
    "yAxes": [{"type": "axis", "id": "y"}]}"#;

/// The heat stream's chart: a heat series with the heat legend.
pub const HEAT_STREAM: &str = r#"{"id": "chart", "legendPosition": "right", "legend": {"type": "heatLegend"},
    "series": [{"type": "heat", "id": "heat", "values": [[0, 0, 10], [0, 1, 50], [1, 0, 30], [1, 1, 90], [2, 0, 70],
        [2, 1, 20]]}]}"#;

/// The behaviors stream's chart: the spec's own handlers ("on", "state", "watch", SPEC.md 5d) append a point where
/// the pointer goes down and remove the oldest, style the clicked and the hovered columns, toggle a state value and
/// set an axis limit from it (a watched property: propertyChanged), all from pointer input.
pub const BEHAVIOR_STREAM: &str = r##"{"id": "chart", "findingStrategy": "exactMatch",
    "series": [
        {"type": "column", "id": "bars", "values": [3, 5, 2, 6, 4, 7, 5, 8, 6, 9]},
        {"type": "line", "id": "points", "values": [[0, 5], [3, 8], [7, 9]], "fill": null}],
    "xAxes": [{"type": "axis", "id": "x"}], "yAxes": [{"type": "axis", "id": "y"}],
    "state": {"flip": false, "limit": 0},
    "watch": [{"target": "y", "properties": ["minLimit"]}],
    "on": {
        "pointerDown": [
            {"op": "append", "target": "points", "values": [["=event.data.0", "=event.data.1"]]},
            {"op": "remove", "target": "points", "index": 0},
            {"op": "style", "forEach": "=event.points", "if": "=item.series == 'bars'", "target": "=item.series",
                "index": "=item.index", "set": {"fill": "#ffff00"}}],
        "pointerUp": [
            {"op": "state", "set": {"flip": "=!state.flip"}},
            {"op": "set", "target": "y", "path": "minLimit", "value": "=state.flip ? -2 : -1"}],
        "hoveredPointsChanged": [
            {"op": "style", "forEach": "=event.points", "if": "=item.series == 'bars'", "target": "=item.series",
                "index": "=item.index", "set": {"stroke": {"type": "solid", "color": "#000000", "strokeThickness": 3}}},
            {"op": "style", "forEach": "=event.previous", "if": "=item.series == 'bars'", "target": "=item.series",
                "index": "=item.index", "set": {"stroke": null}}],
        "propertyChanged": [{"op": "state", "set": {"limit": "=event.value"}}]}}"##;

/// The treemap stream's chart: leaves and parents, the last top-level node the one the stream replaces.
pub const TREEMAP_STREAM: &str = r##"{"id": "chart", "chart": "treemap", "series": [
    {"type": "treemap", "id": "tree", "modelType": "treemapNode", "dataLabelsPaint": "#ffffff", "values": [
        {"name": "a", "value": 5},
        {"name": "g", "children": [{"name": "g1", "value": 3}, {"name": "g2", "value": 4}]},
        {"name": "h", "children": [{"name": "h1", "value": 2}, {"name": "h2", "value": 6}]},
        {"name": "tail", "value": 1}]}]}"##;

/// The sankey stream's chart: sources, a pass-through node and sinks, and a node with no links the stream replaces.
pub const SANKEY_STREAM: &str = r##"{"id": "chart", "chart": "sankey", "series": [
    {"type": "sankey", "id": "flow", "dataLabelsPaint": "#45454d", "values": [
        {"name": "a"}, {"name": "b"}, {"name": "mid"}, {"name": "x"}, {"name": "y"}, {"name": "tail"}],
     "links": [
        {"source": "a", "target": "mid", "weight": 5}, {"source": "b", "target": "mid", "weight": 3},
        {"source": "mid", "target": "x", "weight": 6}, {"source": "mid", "target": "y", "weight": 2},
        {"source": "a", "target": "y", "weight": 1}]}]}"##;

/// The map stream's chart: a globe (the world map the runner registers) with a heat land series and markers.
pub const MAP_STREAM: &str = r##"{"id": "chart", "chart": "map", "mapProjection": "orthographic",
    "series": [{"type": "heatLand", "id": "lands", "lands": [{"name": "usa", "value": 15}, {"name": "bra", "value": 9}]}],
    "visualElements": [{"type": "geoVisual", "longitude": -74.0, "latitude": 40.71, "visual": {"type": "visual",
        "element": {"type": "circleGeometry", "width": 14, "height": 14, "fill": "#FF5733",
        "translateTransform": [-7, -7]}}}]}"##;

/// The visuals stream's chart: custom point geometries (a static shape, an SVG path, a drawn geometry), a drawn data
/// label, a template tooltip, and visual elements (a drawn element with an animated variable, an SVG path, layouts).
pub const VISUALS_STREAM: &str = r##"{"id": "chart", "series": [
    {"type": "column", "id": "bars", "geometry": "variableSVGPath", "geometrySvg": "M0 0L10 0L10 10L0 10Z",
        "values": [3, 1, 4, 2], "dataLabelsPaint": "#000",
        "dataLabel": {"translateTransform": [-5, -5], "draw": [{"text": "{value}", "at": ["x", "y"], "paint": "#000"}]}},
    {"type": "line", "id": "line", "geometry": "star", "values": [2, 4, 1, 3]},
    {"type": "scatter", "id": "dots", "geometry": {"draw": [{"circle": ["x + width / 2", "y + height / 2", "width / 3"]}]},
        "values": [[0, 1], [1, 3], [2, 2]]}],
    "tooltip": {"type": "tooltip", "wedge": 5, "easing": "bounceOut", "animationsSpeed": 300,
        "layout": {"type": "stackLayout", "orientation": "vertical"},
        "item": {"type": "stackLayout", "children": [{"type": "miniature"},
            {"type": "labelGeometry", "text": "{value:N1}", "paint": "$theme.tooltipTextPaint"}]}},
    "visualElements": [{"type": "visual", "x": 1, "y": 2, "locationUnit": "chartValues", "element": {
        "type": "drawnGeometry", "id": "dot", "fill": "#640000FF", "vars": {"radius": 10},
        "animation": {"duration": 300, "easing": "bounceOut"}, "draw": [{"circle": ["x", "y", "radius"]}]}}]}"##;

/// The angular gauge stream's chart: angular sections, a needle and the ticks.
pub const ANGULAR_STREAM: &str = r##"{"id": "chart", "chart": "pie", "initialRotation": -225, "maxAngle": 270,
    "minValue": 0, "maxValue": 100, "series": [{"type": "angularGauge", "gaugeValue": 60},
        {"type": "angularGauge", "id": "section", "gaugeValue": 30}],
    "visualElements": [{"type": "needle", "id": "needle", "value": 45},
        {"type": "angularTicks", "id": "ticks", "labelsSize": 16, "outerOffset": 65, "ticksLength": 20}]}"##;

/// The shared-axes stream's charts: two charts share their X axes (and crosshairs); a watched limit raises
/// propertyChanged on every zoom and pan.
pub const SHARED_STREAM: &str = r##"{"layout": {"rows": ["*", "*"]}, "charts": [
    {"id": "top", "zoomMode": "x", "series": [{"type": "line", "id": "a", "values": [1, 5, 3, 8, 4, 9, 2, 7]}],
        "xAxes": [{"type": "axis", "id": "x1", "crosshairPaint": "#40FF4500", "crosshairLabelsBackground": "#FF4500",
            "crosshairLabelsPaint": "#FFF"}]},
    {"id": "bottom", "zoomMode": "both", "drawMargin": [70, null, null, null],
        "series": [{"type": "column", "id": "b", "values": [4, 2, 6, 3, 8, 5]}],
        "xAxes": [{"type": "axis", "id": "x2", "crosshairPaint": "#40FF4500"}], "yAxes": [{"type": "axis", "id": "y2"}]}],
    "sharedAxes": [["x1", "x2"]],
    "state": {"min": 0},
    "watch": [{"target": "x1", "properties": ["minLimit", "maxLimit"]}],
    "on": {"propertyChanged": [{"op": "state", "set": {"min": "=event.value"}}]}}"##;

/// The scrollable stream's charts (dynamic/General.Scrollable): a navigator whose drag moves a section and the
/// main chart's limits, read back through `ids`.
pub const SCROLLABLE_STREAM: &str = r##"{"layout": {"rows": ["*", "100"]}, "charts": [
    {"id": "main", "drawMargin": [100, null, 50, null], "zoomMode": "x",
        "series": [{"type": "line", "values": [[0, 1000], [1, 1010], [2, 1005], [3, 1020], [4, 1012], [5, 1030]],
            "geometryStroke": null, "geometryFill": null}],
        "xAxes": [{"type": "axis", "id": "mainX", "minLimit": 1, "maxLimit": 3}]},
    {"id": "scroll", "drawMargin": [100, null, 50, null], "tooltipPosition": "hidden",
        "series": [{"type": "line", "values": [[0, 1000], [1, 1010], [2, 1005], [3, 1020], [4, 1012], [5, 1030]],
            "geometryStroke": null, "geometryFill": null}],
        "xAxes": [{"type": "axis", "isVisible": false}], "yAxes": [{"type": "axis", "isVisible": false}],
        "sections": [{"type": "section", "id": "thumb", "xi": 1, "xj": 3, "fill": "#64FFCDD2"}]}],
    "on": {
        "pointerMove@scroll": [
            {"op": "set", "if": "=event.pressed", "target": "thumb", "path": "xi",
                "value": "=min(max(event.data.0 - (ids.thumb.xj - ids.thumb.xi) / 2, 0), 5 - (ids.thumb.xj - ids.thumb.xi))"},
            {"op": "set", "if": "=event.pressed", "target": "thumb", "path": "xj",
                "value": "=min(max(event.data.0 + (ids.thumb.xj - ids.thumb.xi) / 2, ids.thumb.xj - ids.thumb.xi), 5)"},
            {"op": "set", "if": "=event.pressed", "target": "mainX", "path": "minLimit", "value": "=ids.thumb.xi"},
            {"op": "set", "if": "=event.pressed", "target": "mainX", "path": "maxLimit", "value": "=ids.thumb.xj"}],
        "updateStarted@main": [
            {"op": "set", "target": "thumb", "path": "xi", "value": "=if(isNull(ids.mainX.minLimit), 0, ids.mainX.minLimit)"},
            {"op": "set", "target": "thumb", "path": "xj", "value": "=if(isNull(ids.mainX.maxLimit), 5, ids.mainX.maxLimit)"}]}}"##;

/// The streams: (name, what a step does).
pub const STREAMS: [(&str, &str); 19] = [
    ("stream/data", "a value appended to and the oldest removed from a line and a column series"),
    ("stream/series", "a scatter series added, drawn, then removed"),
    ("stream/hover", "the pointer moves over the chart (tooltips, hover states)"),
    (
        "stream/delays",
        "a column series with per-point delays and an elastic easing, one more point each period: every delay is new",
    ),
    ("stream/pie", "a pie slice added, its value updated in place, the pointer over the slices, then removed"),
    ("stream/gauge", "the gauge values set in place, a ring added and removed (the rings re-slot)"),
    (
        "stream/polar",
        "a polar line's value appended and the oldest removed, a polar line added and removed, the pointer over the \
         points; the default axes are new on every measure",
    ),
    (
        "stream/financial",
        "a candle and an error column appended a day later and the oldest removed while the pointer is over them \
         (the date axis scrolls), a box series on its own axis added and removed",
    ),
    (
        "stream/heat",
        "a heat cell appended and the oldest removed while hovered; the heat legend is new on every measure",
    ),
    (
        "stream/behaviors",
        "the pointer moves, goes down and up over the chart (and leaves it every other step); the spec's handlers \
         append and remove points, style the clicked and hovered columns, toggle state and set a watched axis limit",
    ),
    (
        "stream/instances",
        "the chart's series collection replaced by new instances (a column and a line, then a scatter and a step \
         line), the pointer over them",
    ),
    (
        "stream/reattach",
        "the chart detached, its data changed while detached, attached again, then the pointer over it",
    ),
    (
        "stream/treemap",
        "a treemap's last node replaced by a leaf or a parent, a node's value updated and another turned from a \
         parent into a leaf and back, a treemap series added and removed, all while hovered",
    ),
    (
        "stream/visuals",
        "a drawn element's variable set (it animates), the visual elements replaced (a drawn element, an SVG path, a \
         layout of labels and shapes: one set, then another), custom-geometry points appended and removed, the \
         pointer over them (a template tooltip)",
    ),
    (
        "stream/angular",
        "an angular gauge's needle value set, a section's value set, the max value changed (ticks added and \
         removed)",
    ),
    (
        "stream/map",
        "a globe's lands set (one land more, one less, a new value), its markers replaced (one added, one gone), a \
         rotation to a new center run to its end one measure per validated frame, the pointer over the lands; the \
         heat paints are new on every measure",
    ),
    (
        "stream/sankey",
        "a sankey's node with no links replaced, a node renamed, a sankey series with links added, one of its linked \
         nodes removed (its links leave the layout), then the series removed, all while hovered",
    ),
    (
        "stream/shared",
        "two charts sharing their X axes: wheel zooms, drag pans, zooming sections, pinches, the debounced fits and \
         pointer leaves on either chart; every other step the second chart is detached while the first zooms and \
         pans, then attached again",
    ),
    (
        "stream/scrollable",
        "a navigator chart and a main chart: drags on the navigator move its section and the main chart's limits \
         (behaviors reading `ids`), wheel zooms on the main chart and their fits copy its limits back",
    ),
];

const PERIOD: usize = 10;

pub fn stream(name: &str, checkpoints: usize) -> SpecLeak {
    let mut leak = SpecLeak { name: name.to_string(), growth: Vec::with_capacity(checkpoints), error: None };
    api::reset().expect("the engine is idle between specs");
    let result = (|| -> Result<(), livecharts_core::Error> {
        let mut clock = 0.0;
        api::set_clock(clock).expect("the engine is idle");
        let pie = name == "stream/pie" || name == "stream/gauge";
        let spec = match name {
            _ if pie => PIE_STREAM,
            "stream/polar" => POLAR_STREAM,
            "stream/financial" => FINANCIAL_STREAM,
            "stream/heat" => HEAT_STREAM,
            "stream/behaviors" => BEHAVIOR_STREAM,
            "stream/treemap" => TREEMAP_STREAM,
            "stream/sankey" => SANKEY_STREAM,
            "stream/map" => MAP_STREAM,
            "stream/visuals" => VISUALS_STREAM,
            "stream/angular" => ANGULAR_STREAM,
            "stream/shared" => SHARED_STREAM,
            "stream/scrollable" => SCROLLABLE_STREAM,
            _ => STREAM,
        };
        let doc = api::load(spec, true)?;
        let hs = api::charts(doc)?;
        let h = hs[0];
        for &c in &hs {
            api::resize(c, drive::WIDTH, drive::HEIGHT)?;
            api::measure(c)?;
            api::frame(c, |_| ())?;
        }
        let settle = |clock: &mut f64| -> Result<(), livecharts_core::Error> {
            for &c in &hs {
                api::measure(c)?;
            }
            for _ in 0..3 {
                *clock += 600.0;
                api::set_clock(*clock).expect("the engine is idle");
                for &c in &hs {
                    api::frame(c, |_| ())?;
                }
            }
            Ok(())
        };
        // a drag: a move, the press, moves, the release (button 2: the secondary one)
        let drag = |c: usize, from: (f32, f32), to: (f32, f32), button: f32| -> Result<(), livecharts_core::Error> {
            api::pointer(c, 0, from.0, from.1, 0.0)?;
            api::pointer(c, 1, from.0, from.1, button)?;
            api::pointer(c, 0, (from.0 + to.0) / 2.0, (from.1 + to.1) / 2.0, 0.0)?;
            api::pointer(c, 0, to.0, to.1, 0.0)?;
            api::pointer(c, 2, to.0, to.1, button)
        };
        // the zooms' debounced fits, as a host's timer runs them
        let fit = |clock: &mut f64| -> Result<(), livecharts_core::Error> {
            *clock += 300.0;
            api::set_clock(*clock).expect("the engine is idle");
            for &c in &hs {
                api::zoom_fit(c)?;
            }
            Ok(())
        };
        let mut baseline = None;
        for i in 0..PERIOD * (checkpoints + WARM_UP) {
            let v = (i % PERIOD) as f64;
            match name {
                "stream/data" => {
                    api::apply(
                        doc,
                        &format!(
                            r#"[{{"op": "append", "target": "line", "values": [{v}]}}, {{"op": "remove", "target": "line", "index": 0}},
                               {{"op": "append", "target": "columns", "values": [{v}]}}, {{"op": "remove", "target": "columns", "index": 0}}]"#
                        ),
                    )?;
                    settle(&mut clock)?;
                }
                "stream/series" => {
                    api::apply(
                        doc,
                        &format!(
                            r#"{{"op": "addSeries", "target": "chart", "value": {{"type": "scatter", "name": "extra", "values": [1, {v}, 3]}}}}"#
                        ),
                    )?;
                    settle(&mut clock)?;
                    api::apply(doc, r#"{"op": "removeSeries", "target": "chart", "series": -1}"#)?;
                    settle(&mut clock)?;
                }
                "stream/delays" => {
                    // each period adds the series with one point more than the last, so the delays (index / count)
                    // differ from every earlier period's: custom easings kept anywhere but in the visuals would grow
                    if v == 0.0 {
                        let count = 3 + i / PERIOD;
                        let values: Vec<String> = (0..count).map(|k| (k % 7 + 1).to_string()).collect();
                        api::apply(
                            doc,
                            &format!(
                                r#"{{"op": "addSeries", "target": "chart", "value": {{"type": "column", "id": "delayed",
                                    "values": [{}], "pointAnimation": {{"duration": 500,
                                    "easing": "customElasticOut(1.1, 0.4)", "delay": "=index / count"}}}}}}"#,
                                values.join(", ")
                            ),
                        )?;
                    } else if v == (PERIOD - 1) as f64 {
                        api::apply(doc, r#"{"op": "removeSeries", "target": "chart", "series": -1}"#)?;
                    } else {
                        // the count changes within the period too (a point is appended)
                        api::apply(doc, &format!(r#"{{"op": "append", "target": "delayed", "values": [{v}]}}"#))?;
                    }
                    settle(&mut clock)?;
                }
                "stream/pie" => {
                    if v == 0.0 {
                        api::apply(
                            doc,
                            r#"{"op": "addSeries", "target": "chart", "value": {"type": "pie", "id": "extra",
                                "modelType": "observableValue", "values": [3]}}"#,
                        )?;
                    } else if v == (PERIOD - 1) as f64 {
                        api::apply(doc, r#"{"op": "removeSeries", "target": "chart", "series": "extra"}"#)?;
                    } else {
                        api::apply(
                            doc,
                            &format!(
                                r#"{{"op": "update", "target": "extra", "index": 0, "fields": {{"value": {v}}}}}"#
                            ),
                        )?;
                    }
                    api::pointer(h, 0, 450.0 + v as f32 * 20.0, 300.0 - v as f32 * 15.0, 0.0)?;
                    settle(&mut clock)?;
                }
                "stream/gauge" => {
                    api::apply(
                        doc,
                        &format!(
                            r#"[{{"op": "set", "target": "g1", "path": "gaugeValue", "value": {}}},
                               {{"op": "set", "target": "g2", "path": "gaugeValue", "value": {}}}]"#,
                            v * 10.0,
                            100.0 - v * 10.0
                        ),
                    )?;
                    if v == 0.0 {
                        api::apply(
                            doc,
                            r#"{"op": "addSeries", "target": "chart", "value": {"type": "gauge", "id": "g3", "gaugeValue": 50}}"#,
                        )?;
                    } else if v == (PERIOD - 1) as f64 {
                        api::apply(doc, r#"{"op": "removeSeries", "target": "chart", "series": "g3"}"#)?;
                    }
                    settle(&mut clock)?;
                }
                "stream/visuals" => {
                    api::apply(
                        doc,
                        &format!(
                            r#"[{{"op": "set", "target": "dot", "path": "radius", "value": {}}},
                               {{"op": "append", "target": "bars", "values": [{v}]}}, {{"op": "remove", "target": "bars", "index": 0}},
                               {{"op": "append", "target": "line", "values": [{v}]}}, {{"op": "remove", "target": "line", "index": 0}},
                               {{"op": "append", "target": "dots", "values": [[{}, {v}]]}},
                               {{"op": "remove", "target": "dots", "index": 0}}]"#,
                            10.0 + v * 3.0,
                            v * 0.5
                        ),
                    )?;
                    if v == 2.0 || v == 6.0 {
                        let more = if v == 2.0 {
                            r##"{"type": "visual", "x": 100, "y": 80, "element": {"type": "variableSVGPathGeometry",
                                "width": 30, "height": 30, "fill": "#008000", "svgPath": "M0 0L10 5L0 10Z"}},
                               {"type": "visual", "x": 300, "y": 80, "zIndex": -1, "element": {"type": "absoluteLayout",
                                "width": 60, "height": 40, "children": [{"type": "rectangleGeometry", "width": 60,
                                "height": 40, "fill": "#808080"}, {"type": "labelGeometry", "text": "A", "paint": "#000"}]}}"##
                        } else {
                            r##"{"type": "visual", "x": 200, "y": 60, "element": {"type": "container",
                                "content": {"type": "labelGeometry", "text": "B", "textSize": 20, "padding": 10,
                                "paint": "#000"}, "geometry": {"fill": "#D3D3D3"}}},
                               {"type": "visual", "x": 400, "y": 60, "element": {"type": "tableLayout", "cells": [
                                {"row": 0, "column": 0, "content": {"type": "diamondGeometry", "width": 20, "height": 20,
                                "fill": "#B0C4DE"}}, {"row": 0, "column": 1, "content": {"type": "labelGeometry",
                                "text": "C", "paint": "#000"}}]}}"##
                        };
                        api::apply(
                            doc,
                            &format!(
                                r##"{{"op": "set", "target": "chart", "path": "visualElements", "value": [
                                    {{"type": "visual", "x": 1, "y": 2, "locationUnit": "chartValues", "element": {{
                                    "type": "drawnGeometry", "id": "dot", "fill": "#640000FF", "vars": {{"radius": 10}},
                                    "animation": {{"duration": 300, "easing": "bounceOut"}},
                                    "draw": [{{"circle": ["x", "y", "radius"]}}]}}}}, {more}]}}"##
                            ),
                        )?;
                    }
                    api::pointer(h, 0, v as f32 * 90.0 + 10.0, 200.0 + (v % 3.0) as f32 * 100.0, 0.0)?;
                    settle(&mut clock)?;
                }
                "stream/angular" => {
                    api::apply(
                        doc,
                        &format!(
                            r#"[{{"op": "set", "target": "needle", "path": "value", "value": {}}},
                               {{"op": "set", "target": "section", "path": "gaugeValue", "value": {}}},
                               {{"op": "set", "target": "chart", "path": "maxValue", "value": {}}}]"#,
                            v * 10.0,
                            20.0 + v,
                            if i % 2 == 0 { 100.0 } else { 120.0 }
                        ),
                    )?;
                    settle(&mut clock)?;
                }
                "stream/polar" => {
                    api::apply(
                        doc,
                        &format!(
                            r#"[{{"op": "append", "target": "p", "values": [{v}]}}, {{"op": "remove", "target": "p", "index": 0}},
                               {{"op": "append", "target": "q", "values": [{{"angle": {}, "radius": {v}}}]}},
                               {{"op": "remove", "target": "q", "index": 0}}]"#,
                            (i + 4) % PERIOD
                        ),
                    )?;
                    if v == 0.0 {
                        api::apply(
                            doc,
                            &format!(
                                r#"{{"op": "addSeries", "target": "chart", "value": {{"type": "polarLine", "id": "extra",
                                    "values": [1, {v}, 3, 2]}}}}"#
                            ),
                        )?;
                    } else if v == (PERIOD - 1) as f64 {
                        api::apply(doc, r#"{"op": "removeSeries", "target": "chart", "series": "extra"}"#)?;
                    }
                    // around the center, over the points and between them
                    let a = v as f32 * 0.7;
                    api::pointer(h, 0, 450.0 + a.cos() * 120.0, 300.0 + a.sin() * 120.0, 0.0)?;
                    settle(&mut clock)?;
                }
                "stream/financial" => {
                    let o = 400.0 + v * 10.0;
                    api::apply(
                        doc,
                        &format!(
                            r#"[{{"op": "remove", "target": "candles", "index": 0}},
                               {{"op": "append", "target": "candles", "values": [{{"date": "2021-01-{0:02}", "high": {1},
                                   "open": {o}, "close": {2}, "low": {3}}}]}},
                               {{"op": "remove", "target": "errors", "index": 0}},
                               {{"op": "append", "target": "errors", "values": [{{"dateTime": "2021-01-{0:02}", "y": {o},
                                   "yError": {v}}}]}}]"#,
                            6 + i % PERIOD,
                            o + 40.0,
                            if i % 2 == 0 { o + 20.0 } else { o - 20.0 },
                            o - 40.0
                        ),
                    )?;
                    if v == 0.0 {
                        api::apply(
                            doc,
                            r#"{"op": "addSeries", "target": "chart", "value": {"type": "box", "id": "box",
                                "scalesXAt": 1, "modelType": "boxValue", "values": [{"max": 500, "thirdQuartile": 470,
                                "firstQuartile": 430, "min": 400, "median": 450}]}}"#,
                        )?;
                    } else if v == (PERIOD - 1) as f64 {
                        api::apply(doc, r#"{"op": "removeSeries", "target": "chart", "series": "box"}"#)?;
                    }
                    api::pointer(h, 0, 100.0 + v as f32 * 75.0, 300.0, 0.0)?;
                    settle(&mut clock)?;
                }
                "stream/heat" => {
                    api::apply(
                        doc,
                        &format!(
                            r#"[{{"op": "append", "target": "heat", "values": [[{}, {}, {}]]}},
                               {{"op": "remove", "target": "heat", "index": 0}}]"#,
                            3 + i % PERIOD / 2,
                            i % 2,
                            10.0 + v * 9.0
                        ),
                    )?;
                    api::pointer(h, 0, 100.0 + v as f32 * 60.0, 150.0 + (i % 2) as f32 * 300.0, 0.0)?;
                    settle(&mut clock)?;
                }
                "stream/treemap" => {
                    let tail = if i % 2 == 0 {
                        format!(r#"{{"name": "t{v}", "value": {}}}"#, v + 1.0)
                    } else {
                        format!(
                            r#"{{"name": "t{v}", "children": [{{"name": "c", "value": {}}}, {{"name": "d", "value": 2}}]}}"#,
                            v + 1.0
                        )
                    };
                    // "g" turns into a leaf and back into a parent (its label and point come and go)
                    let g = if i % 2 == 0 {
                        r#"{"value": 7, "children": null}"#.to_string()
                    } else {
                        r#"{"value": 0, "children": [{"name": "g1", "value": 3}, {"name": "g2", "value": 4}]}"#
                            .to_string()
                    };
                    api::apply(
                        doc,
                        &format!(
                            r#"[{{"op": "update", "target": "tree", "index": 0, "fields": {{"value": {}}}}},
                               {{"op": "update", "target": "tree", "index": 1, "fields": {g}}},
                               {{"op": "remove", "target": "tree", "index": -1}},
                               {{"op": "append", "target": "tree", "values": [{tail}]}}]"#,
                            v + 2.0
                        ),
                    )?;
                    if v == 0.0 {
                        api::apply(
                            doc,
                            r#"{"op": "addSeries", "target": "chart", "value": {"type": "treemap", "id": "extra",
                                "modelType": "treemapNode", "values": [{"name": "e1", "value": 4},
                                {"name": "e2", "children": [{"name": "e3", "value": 2}]}]}}"#,
                        )?;
                    } else if v == (PERIOD - 1) as f64 {
                        api::apply(doc, r#"{"op": "removeSeries", "target": "chart", "series": "extra"}"#)?;
                    }
                    api::pointer(h, 0, 60.0 + v as f32 * 85.0, 80.0 + (i % 5) as f32 * 110.0, 0.0)?;
                    settle(&mut clock)?;
                }
                "stream/sankey" => {
                    api::apply(
                        doc,
                        &format!(
                            r#"[{{"op": "remove", "target": "flow", "index": -1}},
                               {{"op": "append", "target": "flow", "values": [{{"name": "tail {v}"}}]}},
                               {{"op": "update", "target": "flow", "index": 1, "fields": {{"name": "b {v}"}}}}]"#
                        ),
                    )?;
                    if v == 0.0 {
                        api::apply(
                            doc,
                            r#"{"op": "addSeries", "target": "chart", "value": {"type": "sankey", "id": "extra",
                                "values": [{"name": "p"}, {"name": "q"}, {"name": "r"}],
                                "links": [{"source": "p", "target": "q", "weight": 2},
                                    {"source": "q", "target": "r", "weight": 1}, {"source": "p", "target": "r", "weight": 1}]}}"#,
                        )?;
                    } else if v == 5.0 {
                        // its links to "p" leave the layout; "p" lives on in them until the series goes
                        api::apply(doc, r#"{"op": "remove", "target": "extra", "index": 0}"#)?;
                    } else if v == (PERIOD - 1) as f64 {
                        api::apply(doc, r#"{"op": "removeSeries", "target": "chart", "series": "extra"}"#)?;
                    }
                    api::pointer(h, 0, 40.0 + v as f32 * 90.0, 80.0 + (i % 5) as f32 * 110.0, 0.0)?;
                    settle(&mut clock)?;
                }
                "stream/map" => {
                    let lands = ["chn", "ind", "aus", "deu", "jpn"][i % 5];
                    api::apply(
                        doc,
                        &format!(
                            r#"{{"op": "set", "target": "lands", "path": "lands", "value": [{{"name": "usa", "value": {v}}},
                                {{"name": "{lands}", "value": 12}}, {{"name": "bra", "value": 9}}]}}"#
                        ),
                    )?;
                    let markers = if i % 2 == 0 {
                        "[]".to_string()
                    } else {
                        format!(
                            r##"[{{"type": "geoVisual", "longitude": {}, "latitude": 35.69, "visual": {{"type": "visual",
                                "element": {{"type": "circleGeometry", "width": 14, "height": 14, "fill": "#FF5733"}}}}}},
                               {{"type": "geoVisual", "longitude": -3.7, "latitude": 40.42, "visual": {{"type": "visual",
                                "element": {{"type": "rectangleGeometry", "width": 8, "height": 8, "fill": "#3355FF"}}}}}}]"##,
                            100.0 + v * 4.0
                        )
                    };
                    api::apply(
                        doc,
                        &format!(r#"{{"op": "set", "target": "chart", "path": "visualElements", "value": {markers}}}"#),
                    )?;
                    api::apply(
                        doc,
                        &format!(
                            r#"{{"op": "command", "target": "chart", "name": "rotateTo",
                                "args": {{"longitude": {}, "latitude": {}, "durationMs": 300}}}}"#,
                            -95.0 + v * 25.0,
                            20.0 + v * 2.0
                        ),
                    )?;
                    api::measure(h)?;
                    // the rotation: a frame, then the forced measure it asks for, until it ends
                    for _ in 0..20 {
                        clock += 50.0;
                        api::set_clock(clock).expect("the engine is idle");
                        api::frame(h, |_| ())?;
                        if api::forced(h)? {
                            api::measure(h)?;
                        }
                    }
                    api::pointer(h, 0, 300.0 + v as f32 * 30.0, 200.0 + (i % 2) as f32 * 100.0, 0.0)?;
                    settle(&mut clock)?;
                }
                "stream/shared" => {
                    let (top, bottom) = (hs[0], hs[1]);
                    if i % PERIOD == 0 {
                        // every period starts from the data's limits (zooming and panning drift otherwise, and
                        // every period would draw new labels)
                        for a in ["x1", "x2", "y2"] {
                            api::apply(
                                doc,
                                &format!(
                                    r#"[{{"op": "set", "target": "{a}", "path": "minLimit", "value": null}},
                                       {{"op": "set", "target": "{a}", "path": "maxLimit", "value": null}}]"#
                                ),
                            )?;
                        }
                    }
                    let x = 200.0 + v as f32 * 40.0;
                    api::pointer(top, 0, x, 300.0, 0.0)?; // the crosshairs, shared
                    if i % 2 == 0 {
                        api::pointer(top, 4, x, 300.0, -1.0)?;
                        drag(bottom, (300.0, 300.0), (450.0, 320.0), 0.0)?;
                        drag(top, (200.0, 150.0), (500.0, 400.0), 2.0)?;
                        api::pointer(bottom, 5, 450.0, 300.0, 1.25)?;
                        api::pointer(top, 3, 0.0, 0.0, 0.0)?;
                    } else {
                        // the second chart leaves while the first zooms and pans, then comes back
                        api::detach(bottom)?;
                        api::pointer(top, 4, x, 300.0, 1.0)?;
                        drag(top, (450.0, 300.0), (300.0, 300.0), 0.0)?;
                        api::pointer(top, 3, 0.0, 0.0, 0.0)?;
                        fit(&mut clock)?;
                        api::attach(bottom)?;
                        api::pointer(top, 5, 450.0, 300.0, 0.8)?;
                    }
                    fit(&mut clock)?;
                    settle(&mut clock)?;
                }
                "stream/scrollable" => {
                    let (main, scroll) = (hs[0], hs[1]);
                    drag(scroll, (300.0 + v as f32 * 20.0, 300.0), (500.0 - v as f32 * 10.0, 310.0), 0.0)?;
                    settle(&mut clock)?;
                    api::pointer(main, 4, 450.0, 250.0, if i % 2 == 0 { -1.0 } else { 1.0 })?;
                    fit(&mut clock)?;
                    settle(&mut clock)?;
                }
                "stream/behaviors" => {
                    let (x, y) = (v as f32 * 85.0 + 60.0, 250.0 + (i % 3) as f32 * 100.0);
                    api::pointer(h, 0, x, y, 0.0)?;
                    api::pointer(h, 1, x, y, 0.0)?;
                    api::pointer(h, 2, x, y, 0.0)?;
                    if i % 2 == 1 {
                        api::pointer(h, 3, x, y, 0.0)?;
                    }
                    settle(&mut clock)?;
                }
                "stream/instances" => {
                    let series = if i % 2 == 0 {
                        format!(
                            r#"[{{"type": "column", "values": [3, 1, {v}, 2, 5]}}, {{"type": "line", "values": [1, 2, 3, {v}, 1]}}]"#
                        )
                    } else {
                        format!(
                            r#"[{{"type": "scatter", "values": [[0, 1], [1, {v}], [2, 3]]}}, {{"type": "stepLine", "values": [2, {v}, 1, 4]}}]"#
                        )
                    };
                    api::apply(
                        doc,
                        &format!(r#"{{"op": "set", "target": "chart", "path": "series", "value": {series}}}"#),
                    )?;
                    api::measure(h)?;
                    api::pointer(h, 0, v as f32 * 90.0 + 10.0, 300.0, 0.0)?;
                    settle(&mut clock)?;
                }
                "stream/reattach" => {
                    api::detach(h)?;
                    api::apply(
                        doc,
                        &format!(
                            r#"[{{"op": "append", "target": "line", "values": [{v}]}}, {{"op": "remove", "target": "line", "index": 0}}]"#
                        ),
                    )?;
                    api::measure(h)?; // detached: nothing happens
                    api::attach(h)?;
                    api::pointer(h, 0, v as f32 * 90.0 + 10.0, 300.0, 0.0)?;
                    settle(&mut clock)?;
                }
                _ => {
                    api::pointer(h, 0, v as f32 * 90.0 + 10.0, 300.0, 0.0)?;
                    settle(&mut clock)?;
                }
            }
            // a host drains the events (the queue keeps at most EVENT_CAPACITY)
            api::events(doc)?;
            if (i + 1) % PERIOD == 0 && i + 1 >= PERIOD * WARM_UP {
                // what the chart no longer reaches is garbage, not a leak: collect it before reading the heap
                api::collect()?;
                let live = alloc::live() as i64;
                match baseline {
                    None => baseline = Some(live),
                    Some(b) => leak.growth.push(live - b),
                }
            }
        }
        api::remove(doc)?;
        Ok(())
    })();
    api::set_clock(-1.0).expect("the engine is idle");
    if let Err(e) = result {
        leak.error = Some(e.to_string());
    }
    api::reset().expect("the engine is idle after the leak test");
    leak
}

pub fn to_json(leaks: &[SpecLeak], cycles: usize) -> Value {
    let specs: serde_json::Map<String, Value> =
        leaks.iter().map(|l| (l.name.clone(), json!({ "growthBytes": l.growth, "error": l.error }))).collect();
    json!({ "cycles": cycles, "warmUp": WARM_UP, "specs": specs })
}
