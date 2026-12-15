using System.Collections;
using System.Collections.ObjectModel;
using System.Runtime.CompilerServices;
using System.Text.Json;
using LiveChartsCore;
using LiveChartsCore.Drawing;
using LiveChartsCore.SkiaSharpView.Drawing;
using LiveChartsCore.SkiaSharpView.Drawing.Geometries;

namespace LiveChartsSpec;

/// <summary>
/// The "lite" table profile (SIZE-LITE.md, phase 2): every spec series kind is ONE closed type,
/// <c>XSeries&lt;object, TVisual, DrawnLabelGeometry&gt;</c>, instead of one per (model, visual, label). The spec format and
/// the data are unchanged; only the series' type arguments are:
/// - model: <c>object</c>. The values collection keeps the type the full build gives it (ObservableCollection&lt;double&gt;,
///   &lt;ObservablePoint&gt;, &lt;SpecModel&gt;...), so LiveCharts treats the data exactly as before: plain numbers go through
///   DataFactory's object-model path to <c>EnumerateIndexedEntities&lt;double&gt;</c> with the default double mapper (identity by
///   index, as a double series), entity models (ObservablePoint, SpecModel...) are tracked as entities. Numbers with a
///   "mapping" become an ObservableCollection&lt;object&gt; of boxed numbers (index identity, the mapping applied as
///   Func&lt;object, int, Coordinate&gt;).
/// - visual: <see cref="ShapeGeometry"/> for the series that hand their visuals a GeometrySvg (line, stepLine, scatter,
///   polarLine, stackedArea, stackedStepArea, column, row, rangeColumn, rangeRow, stackedColumn, stackedRow); the XAML
///   default visual for the others (financial, box, heat, pie/gauges, rangeLine, treemap).
/// - label: <see cref="DrawnLabelGeometry"/> always (plain text while the series has no "dataLabel").
/// The loader code for it is compiled only with LVC_LITE (-p:LvcTable=lite*); this file is in every build so the
/// generator (TableGen, which runs in the full harness) can name these types.
/// </summary>
public static class Lite
{
    /// <summary>The series kinds whose visual is <see cref="ShapeGeometry"/> in the lite profile.</summary>
    public static readonly HashSet<string> ShapeSeries = new(StringComparer.OrdinalIgnoreCase)
    {
        "line", "stepLine", "scatter", "polarLine", "stackedArea", "stackedStepArea",
        "column", "row", "rangeColumn", "rangeRow", "stackedColumn", "stackedRow",
    };

    /// <summary>The visual a series kind has in the lite profile.</summary>
    public static Type Visual(string seriesName) =>
        ShapeSeries.Contains(seriesName) ? typeof(ShapeGeometry) : Registry.DefaultVisuals[seriesName];

    /// <summary>The GeometrySvg that makes a <see cref="ShapeGeometry"/> draw <paramref name="geometry"/>: "@ClassName".</summary>
    public static string ShapeOf(Type geometry) => "@" + geometry.Name;

    // the data model of each lite series (its values' element type: double, ObservablePoint, SpecModel..., object for
    // numbers with a mapping), for the update runtime (Runtime converts JSON items to it)
    private static readonly ConditionalWeakTable<object, Type> s_models = new();

    public static void SetModel(object series, Type model) => s_models.AddOrUpdate(series, model);

    public static Type? ModelOf(object series) => s_models.TryGetValue(series, out var m) ? m : null;

    // ------------------------------------------------------------ chart kinds (-p:LvcKinds, LVC_KINDS)

    /// <summary>The chart kinds a build can leave out (cartesian is always in).</summary>
    public static readonly string[] ChartKinds = ["pie", "polar", "map", "treemap", "sankey"];

    /// <summary>The chart kind of the spec types (series, visuals, axes, models) that belong to one kind; others are shared.</summary>
    public static readonly Dictionary<string, string> KindOf = new(StringComparer.OrdinalIgnoreCase)
    {
        ["pie"] = "pie", ["gauge"] = "pie", ["gaugeBackground"] = "pie", ["angularGauge"] = "pie", ["needle"] = "pie", ["angularTicks"] = "pie",
        ["polar"] = "polar", ["polarLine"] = "polar", ["polarAxis"] = "polar", ["polarPoint"] = "polar",
        ["map"] = "map", ["heatLand"] = "map", ["geoVisual"] = "map", ["geoJson"] = "map", ["landAreaGeometry"] = "map",
        ["treemap"] = "treemap", ["treemapNode"] = "treemap",
        ["sankey"] = "sankey", ["sankeyNode"] = "sankey", ["sankeyArcSegmentGeometry"] = "sankey",
        ["sankeyChordRibbonGeometry"] = "sankey", ["sankeyRibbonGeometry"] = "sankey",
    };

    /// <summary>The error for a type of a chart kind this build leaves out.</summary>
    public static SpecException NotInBuild(string what, string kind) => new(
        $"'{what}' is not in this build: it has only {string.Join(", ", Reflect.Table.Kinds ?? ["cartesian"])} charts " +
        $"(an engine built with -p:LvcKinds that includes '{kind}' has it)");

    /// <summary>Throws <see cref="NotInBuild"/> when <paramref name="typeName"/> belongs to a kind the table leaves out.</summary>
    public static void CheckKind(string typeName)
    {
        if (Reflect.Table.Kinds is { } kinds && KindOf.TryGetValue(typeName, out var kind) && !kinds.Contains(kind))
            throw NotInBuild(typeName, kind);
    }

    /// <summary>Numbers with a mapping: the values collection the lite series gets (boxed numbers, see the class remarks).</summary>
    public static bool BoxesNumbers(Type model, JsonElement series) =>
        (model == typeof(double) || model == typeof(double?)) && series.TryGetProperty("mapping", out _);
}

/// <summary>
/// The lite profile's one visual for every series whose visual is a <see cref="BoundedDrawnGeometry"/>: it animates like
/// any geometry (X, Y, Width, Height, BorderRadius, opacity, transforms, paints are its own) and delegates the drawing to
/// a shape, chosen by its SVGPath (the series' GeometrySvg, which LiveCharts hands to every point visual and miniature):
///   "@CircleGeometry"   a SkiaSharpView geometry class by name (the series' default, or "geometry": "star"...)
///   "[ ...commands ]"   a procedural geometry ("geometry": {"draw": [...]}, as DrawnGeometry)
///   anything else       SVG path data ("geometry": "variableSVGPath" + "geometrySvg", as VariableSVGPathGeometry)
/// It derives from BaseRoundedRectangleGeometry so the bar series' rounded corners (BorderRadius) reach a rounded
/// rectangle shape exactly as they reach RoundedRectangleGeometry. Without an SVGPath it draws a circle (the default of
/// the marker series; the bar series always set it before drawing).
/// </summary>
public sealed class ShapeGeometry : BaseRoundedRectangleGeometry, IDrawnElement<SkiaSharpDrawingContext>, IVariableSvgPath
{
    private BoundedDrawnGeometry? _shape;
    private IDrawnElement<SkiaSharpDrawingContext>? _draw;
    private BaseRoundedRectangleGeometry? _rounded;

    public string? SVGPath
    {
        get;
        set
        {
            if (value == field) return;
            field = value;
            _shape = null;
        }
    }

    private void Resolve()
    {
        var path = SVGPath;
        BoundedDrawnGeometry shape;
        if (path is null || path.Length == 0) shape = new CircleGeometry();
        else if (path[0] == '@')
            shape = (BoundedDrawnGeometry)Reflect.Create(Reflect.GeometryByClassName(path[1..])
                ?? throw new SpecException($"unknown geometry '{path[1..]}'"));
        else if (path[0] == '[') shape = new DrawnGeometry { SVGPath = path };
        else shape = new VariableSVGPathGeometry { SVGPath = path };
        _shape = shape;
        _draw = shape as IDrawnElement<SkiaSharpDrawingContext> ?? throw new SpecException($"{shape.GetType().Name} cannot be drawn as a point");
        _rounded = shape as BaseRoundedRectangleGeometry;
    }

    public void Draw(SkiaSharpDrawingContext context)
    {
        if (_shape is null) Resolve();
        // the shape never animates (no Animation on its properties): it reads back exactly these values
        _shape!.X = X;
        _shape.Y = Y;
        _shape.Width = Width;
        _shape.Height = Height;
        if (_rounded is not null) _rounded.BorderRadius = BorderRadius;
        _draw!.Draw(context);
    }
}
