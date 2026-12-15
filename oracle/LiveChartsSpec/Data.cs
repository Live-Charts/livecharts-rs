using System.Collections;
using System.Text.Json;
using LiveChartsCore.Defaults;

namespace LiveChartsSpec;

/// <summary>
/// Series data. The model type comes from "modelType" or from the values themselves:
/// numbers -> double (double? if any null), [x, y] -> ObservablePoint, objects -> by their keys.
/// An array value fills the model's constructor positionally ([x, y, weight], ["2024-01-01", 5]...).
/// </summary>
public static class Data
{
    private static readonly Dictionary<string, Type> s_models = new(StringComparer.OrdinalIgnoreCase)
    {
        ["number"] = typeof(double),
        ["observableValue"] = typeof(ObservableValue),
        ["point"] = typeof(ObservablePoint),
        ["weightedPoint"] = typeof(WeightedPoint),
        ["dateTimePoint"] = typeof(DateTimePoint),
        ["timeSpanPoint"] = typeof(TimeSpanPoint),
        ["financialPoint"] = typeof(FinancialPoint),
        ["financialPointI"] = typeof(FinancialPointI),
        ["errorPoint"] = typeof(ErrorPoint),
        ["errorValue"] = typeof(ErrorValue),
        ["errorDateTimePoint"] = typeof(ErrorDateTimePoint),
        ["boxValue"] = typeof(BoxValue),
        ["polarPoint"] = typeof(ObservablePolarPoint),
        ["rangeValue"] = typeof(RangeValue),
        ["object"] = typeof(SpecModel),
    };

    /// <summary>Model names for "modelType"; Ext.*.cs files add theirs (treemapNode, sankeyNode...).</summary>
    public static IDictionary<string, Type> Models => s_models;

    public static Type ModelType(JsonElement series)
    {
        if (series.TryGetProperty("modelType", out var m))
            return s_models.TryGetValue(m.GetString()!, out var t) ? t : throw new SpecException($"unknown modelType '{m.GetString()}'");
        if (!series.TryGetProperty("values", out var values) || values.GetArrayLength() == 0) return typeof(double);

        var items = values.EnumerateArray().ToList();
        if (items.All(i => i.ValueKind is JsonValueKind.Number or JsonValueKind.Null))
            return items.Any(i => i.ValueKind == JsonValueKind.Null) ? typeof(double?) : typeof(double);
        var first = items.First(i => i.ValueKind != JsonValueKind.Null);
        if (first.ValueKind == JsonValueKind.Array) return first.GetArrayLength() == 3 ? typeof(WeightedPoint) : typeof(ObservablePoint);
        if (first.ValueKind == JsonValueKind.Object)
        {
            var keys = first.EnumerateObject().Select(p => p.Name.ToLowerInvariant()).ToHashSet();
            if (keys.Contains("weight")) return typeof(WeightedPoint);
            if (keys.Contains("datetime")) return typeof(DateTimePoint);
            if (keys.Contains("timespan")) return typeof(TimeSpanPoint);
            if (keys.Contains("high") && keys.Contains("date")) return typeof(FinancialPoint);
            if (keys.SetEquals(["low", "high"])) return typeof(RangeValue);
            if (keys.Contains("x") || keys.Contains("y")) return typeof(ObservablePoint);
            if (keys.SetEquals(["value"])) return typeof(ObservableValue);
            return typeof(SpecModel);
        }
        throw new SpecException($"cannot infer the model type of {Spec.Short(values)}, set \"modelType\"");
    }

    public static IList Values(JsonElement values, Type model, SpecContext ctx)
    {
        var list = Reflect.CreateValues(model); // ObservableCollection<model>
        foreach (var item in values.EnumerateArray()) list.Add(Item(item, model, ctx));
        return list;
    }

    public static object? Item(JsonElement item, Type model, SpecContext ctx)
    {
        if (item.ValueKind == JsonValueKind.Array && model != typeof(double) && model != typeof(double?))
        {
            // positional arrays only where the order is obvious: [x, y] points and [x, y, weight]
            if (model != typeof(ObservablePoint) && model != typeof(WeightedPoint))
                throw new SpecException($"{model.Name} items are objects with named fields, not arrays");
            var args = item.EnumerateArray().ToArray();
            var ctor = Reflect.Constructors(model).FirstOrDefault(c => c.Types.Length == args.Length)
                ?? throw new SpecException($"{model.Name} has no constructor with {args.Length} arguments");
            return ctor.Invoke(args.Select((a, i) => Spec.Convert(a, ctor.Types[i], ctx)).ToArray());
        }
        if (item.ValueKind == JsonValueKind.Number && model == typeof(ObservableValue)) return new ObservableValue(item.GetDouble());
        if (model == typeof(SpecModel)) return item.ValueKind == JsonValueKind.Null ? null : SpecModel.From(item);
        if (item.ValueKind == JsonValueKind.Object && Normalizers.TryGetValue(model, out var normalize)) item = normalize(item);
        return Spec.Convert(item, model, ctx);
    }

    /// <summary>
    /// Field names the spec uses where the C# model differs: a symmetric error ("yError" = yErrorI and yErrorJ,
    /// same for x) and BoxValue's misspelled FirtQuartile ("firstQuartile").
    /// </summary>
    private static readonly Dictionary<Type, Func<JsonElement, JsonElement>> Normalizers = new()
    {
        [typeof(BoxValue)] = o => Rename(o, ("firstQuartile", "firtQuartile")),
        [typeof(ErrorValue)] = o => Expand(o),
        [typeof(ErrorPoint)] = o => Expand(o),
        [typeof(ErrorDateTimePoint)] = o => Expand(o),
    };

    private static JsonElement Rename(JsonElement o, params (string From, string To)[] names)
    {
        var n = System.Text.Json.Nodes.JsonNode.Parse(o.GetRawText())!.AsObject();
        foreach (var (from, to) in names) if (n.Remove(from, out var v)) n[to] = v;
        return JsonDocument.Parse(n.ToJsonString()).RootElement.Clone();
    }

    private static JsonElement Expand(JsonElement o)
    {
        var n = System.Text.Json.Nodes.JsonNode.Parse(o.GetRawText())!.AsObject();
        foreach (var axis in new[] { "x", "y" })
            if (n.Remove(axis + "Error", out var v)) { n[axis + "ErrorI"] = v?.DeepClone(); n[axis + "ErrorJ"] = v?.DeepClone(); }
        return JsonDocument.Parse(n.ToJsonString()).RootElement.Clone();
    }
}
