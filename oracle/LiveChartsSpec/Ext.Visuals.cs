using System.Runtime.CompilerServices;
using System.Text.Json;
using LiveChartsCore;
using LiveChartsCore.Drawing;
using LiveChartsCore.Drawing.Layouts;
using LiveChartsCore.Geo;
using LiveChartsCore.Kernel;
using LiveChartsCore.Kernel.Sketches;
using LiveChartsCore.Measure;
using LiveChartsCore.Painting;
using LiveChartsCore.SkiaSharpView.Drawing;
using LiveChartsCore.SkiaSharpView.Drawing.Geometries;
using LiveChartsCore.SkiaSharpView.Drawing.Layouts;
using LiveChartsCore.SkiaSharpView.SKCharts;
using LiveChartsCore.VisualElements;

namespace LiveChartsSpec;

/// <summary>
/// Drawn elements (geometries, labels, layouts), visual elements built from them, and tooltip/legend templates.
///
/// Drawn elements mirror the SkiaSharpView classes (type = class name, camelCase; keys = their properties):
///   {"type": "rectangleGeometry", "width": 40, "height": 40, "fill": "#f00"}      any *Geometry class
///   {"type": "labelGeometry", "text": "Hello", "textSize": 10, "paint": "#000"}
///   {"type": "variableSVGPathGeometry", "svgPath": "M ...", "stroke": "#00f"}
///   {"type": "drawnGeometry", "draw": [commands]}       procedural geometry (Ext.Geometries.cs commands)
///   {"type": "stackLayout" | "absoluteLayout", "children": [elements], ...}
///   {"type": "tableLayout", "cells": [{"row": 0, "column": 0, "content": element, "horizontalAlign"?, "verticalAlign"?}]}
///   {"type": "container", "content": element, "geometry": {"fill": ..., "stroke": ...}}   (Container + its shape)
///
/// Visual elements (chart.visualElements, a C# class deriving Visual that returns a DrawnElement):
///   {"type": "visual", "element": element, "x": 5, "y": 5, "locationUnit": "chartValues", "scalesXAt": 0, "scalesYAt": 0, "zIndex": 0}
///   x/y (optional) place the element on every measure: pixels (default) or chart values (cartesian scale).
///   {"type": "geoVisual", "longitude": -74, "latitude": 40.7, "visual": visual}   GeoVisualElement (maps)
///
/// Templates (chart.tooltip / chart.legend, the C# SKDefaultTooltip / SKDefaultLegend subclasses that build a layout):
///   {"type": "tooltip", "wedge": 5, "wedgeThickness": 2, "stroke": paint, "fill": paint,
///    "layout": {"type": "stackLayout", ...}, "item": element}           one item per found point
///   {"type": "legend", "layout": {"type": "stackLayout", ...}, "item": element}   one item per series shown in the legend
///   Inside "item", string properties are templates and "=..." values expressions, evaluated per item: names of
///   a tooltip item are the formatter names (value, model, series, index...); of a legend item: series (name),
///   visible, index. {"type": "miniature", ...} is the series miniature (series.GetMiniatureGeometry), with
///   the given properties set on it. A paint written "$theme.tooltipTextPaint" is that property of the chart theme.
/// </summary>
public static class Elements
{
    // every public concrete *Geometry class with a parameterless constructor, by camelCase name: from the
    // generated table (TableGen lists them with reflection, Reflect.Reflected.Geometries)
    private static readonly IReadOnlyDictionary<string, Type> s_geometries = Reflect.Geometries;

    private static readonly HashSet<string> s_skip = ["children", "cells", "content", "geometry", "draw", "vars", "animation"];

    /// <summary>For the catalog: drawn geometries by spec name.</summary>
    public static IReadOnlyDictionary<string, Type> Geometries => s_geometries;

    /// <summary>Where an element is built: names for templates (null = static), and the chart (theme paints).</summary>
    public sealed record Env(SpecContext Ctx, Func<string, object?>? Names = null, Chart? Chart = null, ISeries? Series = null, ChartPoint? Point = null);

    [ModuleInitializer]
    internal static void Register()
    {
        foreach (var name in s_geometries.Keys.Concat(["drawnGeometry", "stackLayout", "absoluteLayout", "tableLayout", "container"]))
            if (!Registry.Types.ContainsKey(name))
                Registry.Types[name] = (v, ctx) => Build(v, new Env(ctx));

        Registry.Types["visual"] = (v, ctx) =>
        {
            var visual = new SpecVisual(Build(v.GetProperty("element"), new Env(ctx)));
            Spec.SetProperties(visual, v, ctx, s_visualKeys);
            return visual;
        };
#if !LVC_NO_MAP
        Registry.Types["geoVisual"] = (v, ctx) =>
        {
            var inner = (Visual)Spec.Convert(v.GetProperty("visual"), typeof(Visual), ctx)!;
            var geo = new GeoVisualElement(inner);
            Spec.SetProperties(geo, v, ctx, s_geoKeys);
            return geo;
        };
#endif
        Registry.Types["tooltip"] = (v, ctx) => new SpecTooltip(v, ctx);
        Registry.Types["legend"] = (v, ctx) => new SpecLegend(v, ctx);
    }

    private static readonly HashSet<string> s_visualKeys = ["element"];
    private static readonly HashSet<string> s_geoKeys = ["visual"];

    /// <summary>Builds a drawn element from its JSON.</summary>
    public static IDrawnElement Build(JsonElement v, Env env)
    {
        var type = v.GetProperty("type").GetString()!;
        IDrawnElement e;
        switch (type)
        {
            case "stackLayout":
            {
                var s = new StackLayout();
                if (v.TryGetProperty("children", out var ch)) foreach (var c in ch.EnumerateArray()) s.Children.Add(Skia(Build(c, env)));
                e = s;
                break;
            }
            case "absoluteLayout":
            {
                var a = new AbsoluteLayout();
                if (v.TryGetProperty("children", out var ch)) foreach (var c in ch.EnumerateArray()) a.Children.Add(Skia(Build(c, env)));
                e = a;
                break;
            }
            case "tableLayout":
            {
                var t = new TableLayout();
                if (v.TryGetProperty("cells", out var cells))
                    foreach (var c in cells.EnumerateArray())
                        _ = t.AddChild(Skia(Build(c.GetProperty("content"), env)), c.GetProperty("row").GetInt32(), c.GetProperty("column").GetInt32(),
                            c.TryGetProperty("horizontalAlign", out var h) ? Reflect.ParseEnum<Align>(h.GetString()!) : null,
                            c.TryGetProperty("verticalAlign", out var va) ? Reflect.ParseEnum<Align>(va.GetString()!) : null);
                e = t;
                break;
            }
            case "container":
            {
                var k = new Container();
                if (v.TryGetProperty("content", out var content)) k.Content = Skia(Build(content, env));
                if (v.TryGetProperty("geometry", out var shape)) SetProperties(k.Geometry, shape, env);
                e = k;
                break;
            }
            case "drawnGeometry":
            {
                var d = new DrawnGeometry { SVGPath = v.GetProperty("draw").GetRawText() };
                if (v.TryGetProperty("vars", out var vars)) foreach (var p in vars.EnumerateObject()) d.DefineVariable(p.Name, p.Value.GetSingle());
                e = d;
                break;
            }
            case "miniature":
                e = (env.Series ?? throw new SpecException("\"miniature\" is only valid in tooltip and legend templates")).GetMiniatureGeometry(env.Point);
                break;
            default:
                e = s_geometries.TryGetValue(type, out var g)
                    ? (IDrawnElement)Reflect.Create(g)
                    : throw new SpecException($"unknown drawn element '{type}'");
                break;
        }
        SetProperties(e, v, env);
        // "animation": {"duration": ms, "easing": "bounceOut"} = element.Animate(new Animation(easing, duration))
        if (v.TryGetProperty("animation", out var an) && e is LiveChartsCore.Drawing.Animatable animatable)
        {
            var animation = new LiveChartsCore.Drawing.Animation(
                an.TryGetProperty("easing", out var ez) ? Animations.Easing(ez.GetString()!) : LiveChartsCore.EasingFunctions.EaseOut,
                (TimeSpan)Spec.Convert(an.GetProperty("duration"), typeof(TimeSpan), env.Ctx)!);
            LiveChartsCore.Kernel.Extensions.Animate(animatable, animation);
            if (e is DrawnGeometry dg) dg.AnimateVariables(animation);
        }
        if (v.TryGetProperty("id", out var id)) env.Ctx.Ids[id.GetString()!] = e;
        return e;
    }

    private static IDrawnElement<SkiaSharpDrawingContext> Skia(IDrawnElement e) =>
        e as IDrawnElement<SkiaSharpDrawingContext> ?? throw new SpecException($"{e.GetType().Name} is not a SkiaSharp drawn element");

    /// <summary>Sets properties; in templates, strings are templates/expressions evaluated with env.Names.</summary>
    public static void SetProperties(object target, JsonElement obj, Env env)
    {
        if (env.Names is null && env.Chart is null)
        {
            Spec.SetProperties(target, obj, env.Ctx, s_skip);
            return;
        }
        foreach (var p in obj.EnumerateObject())
        {
            if (p.Name is "type" or "id" or "$comment" || s_skip.Contains(p.Name)) continue;
            var prop = Spec.FindProperty(target.GetType(), p.Name)
                ?? throw new SpecException($"'{target.GetType().Name}' has no settable property '{p.Name}'");
            prop.SetValue(target, Value(p.Value, prop.PropertyType, env));
        }
    }

    private static object? Value(JsonElement v, Type t, Env env)
    {
        if (v.ValueKind == JsonValueKind.String && v.GetString() is { } s)
        {
            if (typeof(Paint).IsAssignableFrom(t) && s.StartsWith("$theme.") && env.Chart is not null)
                return Templates.Member(env.Chart.GetTheme(), s[7..]);
            if (env.Names is not null && t == typeof(string)) return Templates.Evaluate(s, env.Names)?.ToString();
            if (env.Names is not null && s.StartsWith('='))
            {
                var r = Templates.Evaluate(s, env.Names);
                var u = Nullable.GetUnderlyingType(t) ?? t;
                return r is null || u.IsInstanceOfType(r) ? r
                    : u == typeof(float) ? (float)Expr.Num(r)
                    : u == typeof(double) ? Expr.Num(r)
                    : u == typeof(int) ? (int)Expr.Num(r)
                    : u == typeof(bool) ? Expr.Truthy(r)
                    : throw new SpecException($"cannot use {r.GetType().Name} as {t.Name}");
            }
        }
        return Spec.Convert(v, t, env.Ctx);
    }

    /// <summary>The names a legend item sees.</summary>
    public static Func<string, object?> SeriesNames(ISeries series, int index) => n => n switch
    {
        "series" => series.Name,
        "visible" => series.IsVisible,
        "index" => (double)index,
        _ => throw new SpecException($"unknown name '{n}' in a legend item")
    };
}

/// <summary>A visual element whose drawn element comes from the spec (see <see cref="Elements"/>).</summary>
public sealed class SpecVisual(IDrawnElement element) : Visual
{
    protected override IDrawnElement? DrawnElement => element;

    /// <summary>X location (null: leave the element's own X).</summary>
    public double? X { get; set; }

    /// <summary>Y location (null: leave the element's own Y).</summary>
    public double? Y { get; set; }

    /// <summary>Pixels, or ChartValues to scale X/Y with the cartesian axes.</summary>
    public MeasureUnit LocationUnit { get; set; } = MeasureUnit.Pixels;

    public int ScalesXAt { get; set; }

    public int ScalesYAt { get; set; }

    protected override void Measure(Chart chart)
    {
        if (X is null && Y is null) return;
        var x = X ?? element.X;
        var y = Y ?? element.Y;
        if (LocationUnit == MeasureUnit.ChartValues)
        {
            var p = ((ICartesianChartView)chart.View).ScaleDataToPixels(new LvcPointD(x, y), ScalesXAt, ScalesYAt);
            (x, y) = (p.X, p.Y);
        }
        element.X = (float)x;
        element.Y = (float)y;
    }
}

/// <summary>A tooltip whose content is a template (see <see cref="Elements"/>).</summary>
public sealed class SpecTooltip : SKDefaultTooltip
{
    private static readonly HashSet<string> s_keys = ["layout", "item", "wedgeThickness", "fill", "stroke"];
    private readonly JsonElement _spec;
    private readonly SpecContext _ctx;

    public SpecTooltip(JsonElement spec, SpecContext ctx)
    {
        _spec = spec;
        _ctx = ctx;
        Spec.SetProperties(this, spec, ctx, s_keys);
    }

    protected override void Initialize(Chart chart)
    {
        base.Initialize(chart);
        var env = new Elements.Env(_ctx, null, chart);
        if (_spec.TryGetProperty("fill", out var f)) Geometry.Fill = (Paint?)ValueOf(f, env);
        if (_spec.TryGetProperty("stroke", out var s)) Geometry.Stroke = (Paint?)ValueOf(s, env);
        if (_spec.TryGetProperty("wedgeThickness", out var w)) Geometry.WedgeThickness = w.GetInt32();
    }

    private static object? ValueOf(JsonElement v, Elements.Env env)
    {
        var holder = new PaintHolder();
        Elements.SetProperties(holder, JsonDocument.Parse($"{{\"paint\":{v.GetRawText()}}}").RootElement, env);
        return holder.Paint;
    }

    protected override Layout<SkiaSharpDrawingContext> GetLayout(IEnumerable<ChartPoint> foundPoints, Chart chart)
    {
        if (!_spec.TryGetProperty("item", out var item)) return base.GetLayout(foundPoints, chart);
        var layout = Layout(_spec, _ctx, chart);
        foreach (var point in foundPoints)
            layout.Children.Add((IDrawnElement<SkiaSharpDrawingContext>)Elements.Build(item,
                new Elements.Env(_ctx, Templates.Names(point), chart, point.Context.Series, point)));
        return layout;
    }

    internal static StackLayout Layout(JsonElement spec, SpecContext ctx, Chart chart) =>
        spec.TryGetProperty("layout", out var l)
            ? (StackLayout)Elements.Build(l, new Elements.Env(ctx, null, chart))
            : new StackLayout { Orientation = ContainerOrientation.Vertical, HorizontalAlignment = Align.Middle, VerticalAlignment = Align.Middle };

    // internal (not private) so the generated accessor table can name it
    internal sealed class PaintHolder { public Paint? Paint { get; set; } }
}

/// <summary>A legend whose content is a template (see <see cref="Elements"/>).</summary>
public sealed class SpecLegend : SKDefaultLegend
{
    private static readonly HashSet<string> s_keys = ["layout", "item"];
    private readonly JsonElement _spec;
    private readonly SpecContext _ctx;

    public SpecLegend(JsonElement spec, SpecContext ctx)
    {
        _spec = spec;
        _ctx = ctx;
        Spec.SetProperties(this, spec, ctx, s_keys);
    }

    protected override Layout<SkiaSharpDrawingContext> GetLayout(Chart chart)
    {
        if (!_spec.TryGetProperty("item", out var item)) return base.GetLayout(chart);
        var layout = SpecTooltip.Layout(_spec, _ctx, chart);
        var i = 0;
        foreach (var series in chart.Series.Where(x => x.IsVisibleAtLegend))
            layout.Children.Add((IDrawnElement<SkiaSharpDrawingContext>)Elements.Build(item,
                new Elements.Env(_ctx, Elements.SeriesNames(series, i++), chart, series, null)));
        return layout;
    }
}
