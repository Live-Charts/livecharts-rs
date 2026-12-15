using System.ComponentModel;
using System.Text.Json;
using LiveChartsCore;
using LiveChartsCore.Kernel;

namespace LiveChartsSpec;

/// <summary>
/// A data item with arbitrary fields ({"name": "Tsunoda", "value": 500, "color": "#f44336"}): the
/// spec's stand-in for the custom classes samples use. Expressions read its fields as model.name.
/// It raises PropertyChanged, so updating a field animates the point, as an observable class does.
/// </summary>
public sealed class SpecModel : Dictionary<string, object?>, INotifyPropertyChanged, IChartEntity
{
    // A chart entity, as ObservableValue is: LiveCharts then ties each point's visual to this object,
    // not to its position, so re-sorting the same items animates every visual to its new place
    // (with a plain model and a Mapping, visuals stay at their index and the data jumps between them).
    public SpecModel() => MetaData = new ChartEntityMetaData(Recompute);

    public event PropertyChangedEventHandler? PropertyChanged;

    public ChartEntityMetaData? MetaData { get; set; }

    public Coordinate Coordinate { get; private set; } = Coordinate.Empty;

    /// <summary>The series' mapping (model, index) -> coordinate; null = x index, y "value".</summary>
    public Func<SpecModel, int, Coordinate>? Mapper { get; private set; }

    public void Bind(Func<SpecModel, int, Coordinate>? mapper)
    {
        Mapper = mapper;
        Recompute(MetaData?.EntityIndex ?? 0);
    }

    private void Recompute(int index) =>
        Coordinate = Mapper is not null
            ? Mapper(this, index)
            : TryGetValue("value", out var v) && v is not null ? new Coordinate(index, Expr.Num(v)) : Coordinate.Empty;

    public void Set(string field, object? value)
    {
        this[field] = value;
        Recompute(MetaData?.EntityIndex ?? 0);
        PropertyChanged?.Invoke(this, new PropertyChangedEventArgs(field));
    }

    /// <summary>Binds every SpecModel of a series' values to the series' Mapping.</summary>
    public static void BindAll(object series)
    {
#if LVC_LITE
        // a lite series is an ISeries<object> (Ext.Lite.cs): its mapping is a Func<object, int, Coordinate>
        var map = (series as ISeries<SpecModel>)?.Mapping
            ?? ((series as ISeries<object>)?.Mapping is { } o ? (m, i) => o(m, i) : null);
#else
        var map = (series as ISeries<SpecModel>)?.Mapping;
#endif
        if ((series as ISeries)?.Values is System.Collections.IEnumerable values)
            foreach (var m in values.OfType<SpecModel>()) m.Bind(map);
    }

    public static SpecModel From(JsonElement obj)
    {
        var m = new SpecModel();
        foreach (var p in obj.EnumerateObject()) m[p.Name] = Read(p.Value);
        return m;
    }

    public static object? Read(JsonElement v) => v.ValueKind switch
    {
        JsonValueKind.Number => v.GetDouble(),
        JsonValueKind.String => v.GetString(),
        JsonValueKind.True => true,
        JsonValueKind.False => false,
        JsonValueKind.Object => From(v),
        JsonValueKind.Array => v.EnumerateArray().Select(Read).ToArray(),
        _ => null
    };
}

/// <summary>
/// "mapping": {"x": "=index", "y": "=model.value"} - how a data item becomes a coordinate, the spec
/// version of a series Mapping lambda. Keys: x y (cartesian), weight, high open close low (financial),
/// or the raw coordinate slots primary secondary tertiary quaternary quinary senary. Expressions see
/// model and index; a null y gives an empty (gap) point.
/// </summary>
public static class Mappings
{
    public static Func<TModel, int, Coordinate> Build<TModel>(JsonElement mapping)
    {
        var f = mapping.EnumerateObject().ToDictionary(p => p.Name, p => p.Value.GetString()!);
        object? E(string key, TModel m, int i) => f.TryGetValue(key, out var t)
            ? Templates.Evaluate(t.StartsWith('=') ? t : "=" + t, n => n switch { "model" => m, "index" => (double)i, _ => throw new SpecException($"unknown name '{n}' in mapping") })
            : null;
        double D(string key, TModel m, int i, double d = 0) => E(key, m, i) is { } v ? Expr.Num(v) : d;

        if (f.ContainsKey("high"))
            return (m, i) => new Coordinate(D("x", m, i, i), D("high", m, i), D("open", m, i), D("close", m, i), D("low", m, i));
        if (f.ContainsKey("primary"))
            return (m, i) => new Coordinate(D("primary", m, i), D("secondary", m, i, i), D("tertiary", m, i), D("quaternary", m, i), D("quinary", m, i), D("senary", m, i), Error.Empty);
        return (m, i) =>
        {
            var y = E("y", m, i);
            if (y is null) return Coordinate.Empty;
            var x = D("x", m, i, i);
            return f.ContainsKey("weight") ? new Coordinate(x, Expr.Num(y), D("weight", m, i)) : new Coordinate(x, Expr.Num(y));
        };
    }
}
