using System.Text.Json;
using System.Text.Json.Nodes;

namespace Oracle;

// From the spike's parity Driver (spec/Shim/Parity/Driver.cs), unchanged: the seeded generator that resolves the
// animation suites' placeholders. The resolved operations are written into the references, so the Rust runner
// replays them as they are and never needs this class.

/// <summary>
/// Replaces the placeholders that, in spec/animation, stand for data the real sample generated at random
/// ("$ref.c.s", "$ref.c.s.i", "$changed.c.s", "$changedItem.c.s", "$vm.Name") with deterministic values (a
/// seeded generator, by spec), so both processes apply the same operations. Items take the shape of the spec's
/// own data for that series (or the chart's first series): map lands, objects with numeric fields, numbers, or
/// {"value": n} for observable values; "$vm" values take the type their name implies (colors, enums, sizes).
/// </summary>
public sealed class RefResolver(JsonElement root)
{
    private readonly Random _random = new(StableHash(root.GetRawText()));
    private readonly List<List<JsonElement>> _series = SeriesOf(root);

    private static int StableHash(string s)
    {
        var h = 17;
        foreach (var c in s) h = unchecked(h * 31 + c);
        return h;
    }

    private static List<List<JsonElement>> SeriesOf(JsonElement root) =>
        [.. (root.TryGetProperty("charts", out var cs) ? cs.EnumerateArray().ToList() : [root])
            .Select(c => c.TryGetProperty("series", out var s) && s.ValueKind == JsonValueKind.Array ? s.EnumerateArray().ToList() : [])];

    public JsonElement Resolve(JsonElement op)
    {
        var node = Map(JsonNode.Parse(op.GetRawText()), null);
        return JsonDocument.Parse(node!.ToJsonString()).RootElement.Clone();
    }

    private JsonNode? Map(JsonNode? n, string? key) => n switch
    {
        JsonObject o => new JsonObject(o.Select(kv => KeyValuePair.Create(kv.Key, Map(kv.Value, kv.Key)))),
        JsonArray a => new JsonArray([.. a.Select(x => Map(x, key))]),
        JsonValue v when v.TryGetValue<string>(out var s) && s.StartsWith('$') => Value(s, key) ?? JsonValue.Create(s),
        _ => n?.DeepClone(),
    };

    private double Number() => _random.Next(1, 11);

    /// <summary>The spec series a placeholder refers to (chart c, series s), else the chart's first series.</summary>
    private JsonElement? Template(int c, int s)
    {
        if (c >= _series.Count || _series[c].Count == 0) return null;
        return s < _series[c].Count ? _series[c][s] : _series[c][0];
    }

    /// <summary>A new item shaped like the series' items (numbers in objects randomized).</summary>
    private JsonNode Item(JsonElement? series, bool asObject)
    {
        if (series is { } t)
        {
            var list = t.TryGetProperty("lands", out var lands) ? lands : t.TryGetProperty("values", out var vals) ? vals : default;
            if (list.ValueKind == JsonValueKind.Array && list.GetArrayLength() > 0)
            {
                var sample = list[_random.Next(list.GetArrayLength())];
                if (sample.ValueKind == JsonValueKind.Object) return Randomize(JsonNode.Parse(sample.GetRawText())!);
                var observable = t.TryGetProperty("modelType", out var mt) && mt.GetString() == "observableValue";
                if (asObject || observable) return new JsonObject { ["value"] = Number() };
            }
        }
        return asObject ? new JsonObject { ["value"] = Number() } : JsonValue.Create(Number());
    }

    private JsonNode Randomize(JsonNode n)
    {
        if (n is JsonObject o)
            foreach (var (k, v) in o.ToList())
                if (v is JsonValue jv && jv.TryGetValue<double>(out _)) o[k] = Number();
        return n;
    }

    private JsonNode? Value(string s, string? key)
    {
        if (s.StartsWith("$vm."))
            return s[4..] switch
            {
                "Color" or "Fill" or "Stroke" or "GeometryFill" or "GeometryStroke" =>
                    JsonValue.Create($"#{_random.Next(0x40, 0xF0):x2}{_random.Next(0x40, 0xF0):x2}{_random.Next(0x40, 0xF0):x2}"),
                "Position" => JsonValue.Create(_random.Next(2) == 0 ? "start" : "end"),
                "Smoothness" => JsonValue.Create(Math.Round(_random.NextDouble(), 2)),
                "GeometrySize" => JsonValue.Create(_random.Next(5, 30)),
                _ => JsonValue.Create(_random.Next(0, 100)),
            };
        if (!s.StartsWith("$ref.") && !s.StartsWith("$changed.") && !s.StartsWith("$changedItem.")) return null;
        var parts = s[(s.IndexOf('.') + 1)..].Split('.').Select(int.Parse).ToArray();
        var series = Template(parts[0], parts[1]);
        if (s.StartsWith("$changed.")) return JsonValue.Create(0);
        if (s.StartsWith("$changedItem.")) return Item(series, false);
        if (parts.Length == 2)
        {
            var count = series is { } t && (t.TryGetProperty("lands", out var l) ? l : t.TryGetProperty("values", out var v) ? v : default) is { ValueKind: JsonValueKind.Array } a
                ? Math.Max(1, a.GetArrayLength()) : 5;
            return new JsonArray([.. Enumerable.Range(0, count).Select(_ => (JsonNode?)Item(series, false))]);
        }
        // one item: an update's "fields" are an object
        return Item(series, key == "fields");
    }
}
