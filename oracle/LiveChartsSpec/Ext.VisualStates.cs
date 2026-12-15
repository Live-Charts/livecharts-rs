using System.Runtime.CompilerServices;
using System.Text.Json;
using LiveChartsCore;
using LiveChartsCore.Drawing;
using LiveChartsCore.Motion;
using LiveChartsCore.VisualStates;

namespace LiveChartsSpec;

/// <summary>
/// "visualStates" on a series: named sets of property values for the point visuals (or their labels), the
/// spec version of XAML AdditionalVisualStates (ChartPointState + Set) and of a PointMeasured callback that
/// calls series.VisualStates.SetState / ClearState:
///   "visualStates": {
///     "Danger":      {"when": "=value > 5", "set": {"fill": "#f00"}},
///     "LabelDanger": {"when": "=value > 5", "element": "label", "set": {"paint": "#f00", "textSize": 30}},
///     "Hover":       {"set": {"dropShadow": {"type": "dropShadow", "dx": 4, "dy": 4, "sigmaX": 16, "sigmaY": 16, "color": "#00f"}}}
///   }
/// "set": property -> value on the element (values are converted to the element property's type).
/// "when" (optional): an expression over the point (formatter names); the state is set while it is true and
/// cleared otherwise, evaluated every time the point is measured. Without "when" the state is only activated
/// by the engine (the built-in "Hover" state) or by the host.
/// "element": "visual" (default, point.Context.Visual) or "label" (point.Context.Label).
///
/// {"type": "dropShadow", "dx", "dy", "sigmaX", "sigmaY", "color"} is an LvcDropShadow (XAML {lvc:Shadow}),
/// for DropShadow properties of geometries.
/// </summary>
internal static class VisualStateTypes
{
    [ModuleInitializer]
    internal static void Register()
    {
        Registry.SeriesKeys["visualStates"] = Attach;
        Registry.Types["dropShadow"] = (v, ctx) =>
        {
            var shadow = new LvcDropShadow(0, 0, 0, 0, new LvcColor(0, 0, 0));
            Spec.SetProperties(shadow, v, ctx);
            return shadow;
        };
    }

    private sealed record State(string Name, string? When, bool OnLabel, JsonElement Set);

    private static void Attach(ISeries series, JsonElement json, SpecContext ctx)
    {
        var states = json.EnumerateObject().Select(p => new State(
            p.Name,
            p.Value.TryGetProperty("when", out var w) ? w.GetString() : null,
            p.Value.TryGetProperty("element", out var e) && e.GetString() == "label",
            p.Value.TryGetProperty("set", out var s) ? s : throw new SpecException($"visual state '{p.Name}' needs \"set\""))).ToArray();
        foreach (var p in json.EnumerateObject())
            foreach (var k in p.Value.EnumerateObject())
                if (k.Name is not ("when" or "element" or "set")) throw new SpecException($"visual state '{p.Name}': unknown key '{k.Name}'");

        // the setter values are converted against the element types, known once the first point is measured
        // (always before the engine can hover anything)
        var registered = false;
        series.PointMeasured += point =>
        {
            if (!registered)
            {
                foreach (var state in states)
                {
                    var target = (object?)(state.OnLabel ? point.Context.Label : point.Context.Visual);
                    if (target is null) continue;
                    var setters = new Dictionary<string, DrawnPropertySetter>();
                    foreach (var p in state.Set.EnumerateObject())
                    {
                        var prop = Spec.FindProperty(target.GetType(), p.Name)
                            ?? throw new SpecException($"'{target.GetType().Name}' has no property '{p.Name}' (visual state '{state.Name}')");
                        // the state machinery addresses properties by their C# name
                        setters[prop.Name] = new DrawnPropertySetter(prop.Name, Spec.Convert(p.Value, prop.PropertyType, ctx));
                    }
                    series.VisualStates[state.Name] = new VisualStatesDictionary.DrawnPropertiesDictionary(setters, false);
                }
                registered = true;
            }

            var names = Templates.Names(point);
            foreach (var state in states)
            {
                if (state.When is null) continue;
                var element = (Animatable?)(state.OnLabel ? point.Context.Label : point.Context.Visual);
                if (element is null) continue;
                if (Expr.Truthy(Templates.Evaluate(state.When.StartsWith('=') ? state.When : "=" + state.When, names)))
                    series.VisualStates.SetState(state.Name, element);
                else
                    series.VisualStates.ClearState(state.Name, element);
            }
        };
    }
}
