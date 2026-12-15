using System.Collections.Concurrent;
using System.Text.Json;
using LiveChartsCore;
using LiveChartsCore.Kernel;
using LiveChartsCore.Painting;
using LiveChartsCore.SkiaSharpView.Painting;

namespace LiveChartsSpec;

/// <summary>
/// "pointStyle": {"fill": "{model.color}", "rotation": "=model.angle"} - per-point visual settings,
/// the spec version of a PointMeasured callback that styles point.Context.Visual. Each entry is a
/// visual property; its template is evaluated for every measured point (names as in formatters).
/// A color string result becomes a solid paint (cached per color), "null" removes the paint.
/// </summary>
public static class PointStyles
{
    private static readonly ConcurrentDictionary<string, Paint> s_paints = new();

    public static void Attach(ISeries series, JsonElement style)
    {
        var rules = style.EnumerateObject().Select(p => (p.Name, Template: p.Value.ValueKind == JsonValueKind.String ? p.Value.GetString()! : p.Value.GetRawText())).ToArray();
        series.PointMeasured += point =>
        {
            var visual = point.Context.Visual;
            if (visual is null) return;
            var names = Templates.Names(point);
            foreach (var (name, template) in rules)
            {
                var prop = Reflect.FindSetter(visual.GetType(), name)
                    ?? throw new SpecException($"'{visual.GetType().Name}' has no property '{name}' (pointStyle)");
                var value = Templates.Evaluate(template, names);
                prop.SetValue(visual, Coerce(value, prop.PropertyType));
            }
        };
    }

    private static object? Coerce(object? v, Type t)
    {
        if (v is null || (v is string s0 && s0 == "null")) return null;
        if (typeof(Paint).IsAssignableFrom(t) && v is string color) return s_paints.GetOrAdd(color, c => new SolidColorPaint(Registry.Color(c)));
        if (t.IsInstanceOfType(v)) return v;
        var u = Nullable.GetUnderlyingType(t) ?? t;
        // color properties (ColoredRectangleGeometry.Color...) from a color string, as paints are
        if (v is string hex && u == typeof(SkiaSharp.SKColor)) return Registry.Color(hex);
        if (v is string lvc && u == typeof(LiveChartsCore.Drawing.LvcColor)) { var c = Registry.Color(lvc); return new LiveChartsCore.Drawing.LvcColor(c.Red, c.Green, c.Blue, c.Alpha); }
        if (u == typeof(float)) return (float)Expr.Num(v);
        if (u == typeof(double)) return Expr.Num(v);
        if (u == typeof(int)) return (int)Expr.Num(v);
        if (u == typeof(bool)) return Expr.Truthy(v);
        throw new SpecException($"cannot set {t.Name} from {v.GetType().Name} (pointStyle)");
    }
}
