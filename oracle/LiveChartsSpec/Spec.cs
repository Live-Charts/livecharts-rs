using System.Collections;
using System.Globalization;
using System.Text.Json;
using LiveChartsCore.Drawing;
using LiveChartsCore.Painting;

namespace LiveChartsSpec;

/// <summary>
/// Objects created from a spec that the host can address later (updates, events), by their "id".
/// </summary>
public sealed class SpecContext
{
    public Dictionary<string, object> Ids { get; } = [];
    public Dictionary<string, JsonElement> Resources { get; } = [];
    public Dictionary<string, JsonElement> Defaults { get; } = [];
}

/// <summary>
/// Applies a JSON chart spec to a chart control and builds the LiveCharts objects it describes.
/// Every JSON property maps to the C# property of the same name (case-insensitive); unknown names
/// are errors, so a spec cannot silently lose a setting.
/// </summary>
public static class Spec
{
    private static readonly HashSet<string> s_meta = ["type", "id", "geometry", "$comment", "chart", "resources", "modelType", "defaults", "inject", "row", "column", "rowSpan", "columnSpan", "test", "key", "watch", "on", "state"];

    /// <summary>Sets the chart-level properties of <paramref name="chartView"/> (series, axes, legend...).</summary>
    public static SpecContext Apply(JsonElement root, object chartView, SpecContext? ctx = null)
    {
        ctx ??= new SpecContext();
        if (root.TryGetProperty("id", out var chartId)) ctx.Ids[chartId.GetString()!] = chartView;
        if (root.TryGetProperty("resources", out var resources))
            foreach (var r in resources.EnumerateObject()) ctx.Resources[r.Name] = r.Value;
        if (root.TryGetProperty("defaults", out var defaults))
            foreach (var d in defaults.EnumerateObject()) ctx.Defaults[d.Name] = d.Value;
        SetProperties(chartView, root, ctx, ChartKeys.Count == 0 ? null : new HashSet<string>(ChartKeys.Keys, StringComparer.OrdinalIgnoreCase));
        foreach (var p in root.EnumerateObject())
            if (ChartKeys.TryGetValue(p.Name, out var attach)) attach(chartView, p.Value, ctx);
        foreach (var after in AfterApply) after(chartView, ctx);
        return ctx;
    }

    /// <summary>Run after a chart's properties are set (Ext.*.cs: things that depend on the whole chart,
    /// e.g. a gauge series' slot among the chart's series).</summary>
    public static List<Action<object, SpecContext>> AfterApply { get; } = [];

    /// <summary>Chart-level keys that are not chart properties, handled by Ext.*.cs (like Registry.SeriesKeys):
    /// name -> attach(chartView, json, ctx), called after the chart's own properties are set.</summary>
    public static Dictionary<string, Action<object, JsonElement, SpecContext>> ChartKeys { get; } = new(StringComparer.OrdinalIgnoreCase);

    public static void SetProperties(object target, JsonElement obj, SpecContext ctx, ISet<string>? skip = null)
    {
        var type = target.GetType();
        foreach (var p in obj.EnumerateObject())
        {
            if (s_meta.Contains(p.Name) || (skip?.Contains(p.Name) ?? false)) continue;
            var prop = FindProperty(type, p.Name)
                ?? throw new SpecException($"'{type.Name}' has no settable property '{p.Name}'");
            object? value;
            try { value = Convert(Resolve(p.Value, ctx), prop.PropertyType, ctx); }
            catch (Exception ex) when (ex is not SpecException) { throw new SpecException($"{type.Name}.{prop.Name}: {ex.Message}", ex); }
            prop.SetValue(target, value);
        }
    }

    /// <summary>Converters for host-framework types (an Avalonia brush for the chart background...).</summary>
    public static List<Func<JsonElement, Type, (bool, object?)>> HostConverters { get; } = [];

    /// <summary>The settable property <paramref name="name"/> (case-insensitive); the most derived declaration wins
    /// (new/override hide base members). Answered by the generated table (<see cref="Reflect"/>).</summary>
    public static Property? FindProperty(Type type, string name) => Reflect.FindSetter(type, name);

    /// <summary>"$name" strings refer to an entry of the spec's "resources".</summary>
    public static JsonElement Resolve(JsonElement v, SpecContext ctx) =>
        v.ValueKind == JsonValueKind.String && v.GetString() is { Length: > 1 } s && s[0] == '$' && ctx.Resources.TryGetValue(s[1..], out var r)
            ? r
            : v;

    public static object? Convert(JsonElement v, Type t, SpecContext ctx)
    {
        v = Resolve(v, ctx);
        if (v.ValueKind == JsonValueKind.Null) return null;
        var u = Nullable.GetUnderlyingType(t) ?? t;

        if (u == typeof(object)) return Infer(v);
        if (u == typeof(string)) return v.ValueKind == JsonValueKind.String ? v.GetString() : v.GetRawText();
        if (u == typeof(bool)) return v.GetBoolean();
        // rotation sentinels by name: "tangent" / "cotangent" (LiveCharts.TangentAngle / CotangentAngle)
        if ((u == typeof(double) || u == typeof(float)) && v.ValueKind == JsonValueKind.String && v.GetString() is "tangent" or "cotangent")
        {
            double r = v.GetString() == "tangent" ? LiveChartsCore.LiveCharts.TangentAngle : LiveChartsCore.LiveCharts.CotangentAngle;
            return u == typeof(float) ? (float)r : r;
        }
        if (u == typeof(double)) return v.ValueKind == JsonValueKind.String ? DateTicks(v.GetString()!) : v.GetDouble();
        if (u == typeof(float)) return v.GetSingle();
        if (u == typeof(int)) return v.GetInt32();
        if (u == typeof(long)) return v.GetInt64();
        if (u == typeof(decimal)) return v.GetDecimal();
        if (u == typeof(DateTime)) return DateTime.Parse(v.GetString()!, CultureInfo.InvariantCulture, DateTimeStyles.RoundtripKind);
        if (u == typeof(TimeSpan)) return v.ValueKind == JsonValueKind.Number ? TimeSpan.FromMilliseconds(v.GetDouble()) : TimeSpan.Parse(v.GetString()!, CultureInfo.InvariantCulture);
        if (u.IsEnum) return v.ValueKind == JsonValueKind.Number ? Reflect.EnumFromNumber(u, v.GetInt32()) : Reflect.ParseEnum(u, v.GetString()!.Replace('|', ','));

        if (Registry.TryConvertValue(v, u, ctx, out var special)) return special;
        foreach (var host in HostConverters)
            if (host(v, u) is (true, var hosted)) return hosted;
        if (typeof(Delegate).IsAssignableFrom(u)) return Templates.Compile(v, u);

        if (v.ValueKind == JsonValueKind.Object && v.TryGetProperty("type", out _)) return Registry.Create(v, u, ctx);

        if (v.ValueKind == JsonValueKind.Array && u != typeof(string) && typeof(IEnumerable).IsAssignableFrom(u))
            return ConvertList(v, u, ctx);

        if (v.ValueKind == JsonValueKind.Object && !u.IsAbstract && !u.IsInterface && Reflect.Factory(u) is { } create)
        {
            var o = create();
            SetProperties(o, v, ctx);
            return o;
        }

        // no parameterless constructor (ErrorPoint...): the constructor whose parameter names are all keys
        if (v.ValueKind == JsonValueKind.Object && !u.IsAbstract && !u.IsInterface)
        {
            var keys = v.EnumerateObject().Select(p => p.Name).ToHashSet(StringComparer.OrdinalIgnoreCase);
            var ctor = Reflect.Constructors(u)
                .Where(c => c.Names.Length > 0 && c.Names.All(keys.Contains))
                .OrderByDescending(c => c.Names.Length).FirstOrDefault();
            if (ctor is not null)
            {
                var o = ctor.Invoke([.. ctor.Names.Select((n, i) => Convert(v.EnumerateObject().First(x => x.Name.Equals(n, StringComparison.OrdinalIgnoreCase)).Value, ctor.Types[i], ctx))]);
                SetProperties(o, v, ctx, ctor.Names.ToHashSet(StringComparer.OrdinalIgnoreCase));
                return o;
            }
        }

        throw new SpecException($"cannot convert {v.ValueKind} '{Short(v)}' to {u.Name}");
    }

    /// <summary>
    /// Arrays become ObservableCollection when the target allows it (so later updates animate),
    /// otherwise List or T[] (the typed builder for <paramref name="t"/> comes from the generated table).
    /// </summary>
    public static object ConvertList(JsonElement v, Type t, SpecContext ctx)
    {
        var builder = Reflect.List(t);
        var list = builder.NewObservable();
        foreach (var item in v.EnumerateArray()) list.Add(Convert(item, builder.Element, ctx));
        return builder.Finish(list);
    }

    private static object? Infer(JsonElement v) => v.ValueKind switch
    {
        JsonValueKind.Number => v.GetDouble(),
        JsonValueKind.String => v.GetString(),
        JsonValueKind.True => true,
        JsonValueKind.False => false,
        JsonValueKind.Array => v.EnumerateArray().Select(Infer).ToArray(),
        _ => v.GetRawText()
    };

    /// <summary>An ISO date where a number is expected is its ticks, the LiveCharts date convention (DateTimeAxis).</summary>
    public static double DateTicks(string s) =>
        DateTime.TryParse(s, CultureInfo.InvariantCulture, DateTimeStyles.RoundtripKind, out var d)
            ? d.Ticks
            : throw new SpecException($"'{s}' is not a number or an ISO date");

    public static string Short(JsonElement v)
    {
        var s = v.GetRawText();
        return s.Length > 60 ? s[..60] + "…" : s;
    }
}

public sealed class SpecException(string message, Exception? inner = null) : Exception(message, inner);
