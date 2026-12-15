using System.Runtime.CompilerServices;
using System.Text.Json;
using LiveChartsCore;
using LiveChartsCore.SkiaSharpView.Drawing;
using LiveChartsCore.SkiaSharpView.Drawing.Geometries;

namespace LiveChartsSpec;

/// <summary>
/// "dataLabel" on a series: the data labels are drawn by drawing commands (Ext.Geometries.cs) instead of
/// as text, the spec version of a C# class deriving LabelGeometry that overrides Draw (series declared with a
/// third type argument, e.g. PieSeries&lt;double, DoughnutGeometry, SvgLabel&gt;).
///   "dataLabel": {"draw": [commands], "translateTransform": [-25, -25], ...}
/// The commands see x y (the label's anchor, LabelGeometry.X/Y), width height (0), text and textSize (what the
/// series assigned to the label). The other keys are LabelGeometry properties, set on every label when its
/// point is measured (as a PointMeasured handler does in C#). Commands usually carry their own "paint"
/// (labels are drawn inside the series' DataLabelsPaint).
/// </summary>
internal static class LabelTypes
{
    [ModuleInitializer]
    internal static void Register()
    {
        Registry.LabelType = v => v.TryGetProperty("dataLabel", out _) ? typeof(DrawnLabelGeometry) : null;
        Registry.SeriesKeys["dataLabel"] = Attach;
    }

    private static void Attach(ISeries series, JsonElement spec, SpecContext ctx)
    {
        var program = spec.TryGetProperty("draw", out var draw) ? DrawProgram.Get(draw.GetRawText()) : null;
        var props = new List<(Property Prop, object? Value)>();
        foreach (var p in spec.EnumerateObject())
        {
            if (p.Name == "draw") continue;
            var prop = Spec.FindProperty(typeof(DrawnLabelGeometry), p.Name)
                ?? throw new SpecException($"'LabelGeometry' has no settable property '{p.Name}' (dataLabel)");
            props.Add((prop, Spec.Convert(p.Value, prop.PropertyType, ctx)));
        }

        series.PointMeasured += point =>
        {
            if (point.Context.Label is not DrawnLabelGeometry label) return;
            label.Program = program;
            foreach (var (prop, value) in props) prop.SetValue(label, value);
        };
    }
}

/// <summary>A data label drawn by a <see cref="DrawProgram"/> (plain text while it has none).</summary>
public class DrawnLabelGeometry : LabelGeometry
{
    public DrawProgram? Program { get; set; }

    public override void Draw(SkiaSharpDrawingContext context)
    {
        if (Program is null) { base.Draw(context); return; }
        Program.Run(context, X, Y, 0, 0, [new("text", Text), new("textSize", (double)TextSize)]);
    }
}
