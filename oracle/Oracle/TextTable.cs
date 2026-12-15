using System.Globalization;
using System.Text;
using System.Text.Json;
using LiveChartsBuffer.Skia;

namespace Oracle;

/// <summary>
/// The text-measure table: every question the engine's text backend asked and its answer. The oracle fills it from
/// the font files (<see cref="FontFiles"/>) and writes it next to the references (text.json); the Rust conformance
/// runner (and the oracle's own benchmark) answer from it. A question the table does not have means the engines
/// asked different questions: the run fails instead of guessing.
///
/// The five questions are the ones a browser answers to the spike's JsTextBackend (lvc_js_* imports): the default
/// family, whether a family exists, the metrics of a family/weight/slant at 2048 px, the advances of a text at 512 px
/// (one per code point), the width of a text at a size.
/// </summary>
public sealed class TextTable
{
    private readonly FontFiles? _source;

    private string? _defaultFamily;
    private readonly SortedDictionary<string, bool> _families = new(StringComparer.Ordinal);
    private readonly SortedDictionary<string, float[]> _metrics = new(StringComparer.Ordinal);
    private readonly SortedDictionary<string, int[]> _shapes = new(StringComparer.Ordinal);
    private readonly SortedDictionary<string, float> _measures = new(StringComparer.Ordinal);

    /// <summary>A table that records the answers of <paramref name="source"/>.</summary>
    public TextTable(FontFiles source) => _source = source;

    private TextTable() { }

    /// <summary>Questions the table could not answer (replay mode only).</summary>
    public List<string> Misses { get; } = [];

    public string DefaultFamily() =>
        _defaultFamily ??= _source is not null ? FontFiles.Family : Miss<string>("defaultFamily", "");

    public bool HasFamily(string family)
    {
        if (_families.TryGetValue(family, out var has)) return has;
        if (_source is null) return Miss("family " + family, false);
        return _families[family] = FontFiles.HasFamily(family);
    }

    public float[] Metrics(string family, int weight, int slant)
    {
        var key = Key(family, weight, slant);
        if (_metrics.TryGetValue(key, out var m)) return m;
        if (_source is null) return Miss("metrics " + key, new float[5]);
        return _metrics[key] = _source.Metrics(weight, slant);
    }

    public int[] Shape(string family, int weight, int slant, string text)
    {
        var key = Key(family, weight, slant) + "|" + text;
        if (_shapes.TryGetValue(key, out var a)) return a;
        if (_source is null) return Miss("shape " + key, new int[text.Length]);
        return _shapes[key] = _source.Shape(weight, slant, text);
    }

    public float Measure(string family, int weight, int slant, float size, string text)
    {
        var key = Key(family, weight, slant) + "|" + size.ToString("R", CultureInfo.InvariantCulture) + "|" + text;
        if (_measures.TryGetValue(key, out var w)) return w;
        if (_source is null) return Miss("measure " + key, 0f);
        return _measures[key] = _source.Measure(weight, slant, size, text);
    }

    private static string Key(string family, int weight, int slant) =>
        $"{family}|{weight.ToString(CultureInfo.InvariantCulture)}|{slant.ToString(CultureInfo.InvariantCulture)}";

    private T Miss<T>(string question, T fallback)
    {
        Misses.Add(question);
        return fallback;
    }

    /// <summary>The table as JSON, keys sorted (the same questions always give the same bytes).</summary>
    public byte[] ToJson()
    {
        using var stream = new MemoryStream();
        using (var w = new Utf8JsonWriter(stream, new JsonWriterOptions { Indented = true }))
        {
            w.WriteStartObject();
            w.WriteString("source", "Open Sans 3.003 (oracle/fonts) measured with SkiaSharp 2.88.9 and HarfBuzzSharp 7.3.0.3");
            w.WriteString("defaultFamily", DefaultFamily());
            w.WriteStartObject("families");
            foreach (var (k, v) in _families) w.WriteBoolean(k, v);
            w.WriteEndObject();
            w.WriteStartObject("metrics");
            foreach (var (k, v) in _metrics)
            {
                w.WriteStartArray(k);
                foreach (var f in v) w.WriteNumberValue(f);
                w.WriteEndArray();
            }
            w.WriteEndObject();
            w.WriteStartObject("shape");
            foreach (var (k, v) in _shapes)
            {
                w.WriteStartArray(k);
                foreach (var i in v) w.WriteNumberValue(i);
                w.WriteEndArray();
            }
            w.WriteEndObject();
            w.WriteStartObject("measure");
            foreach (var (k, v) in _measures) w.WriteNumber(k, v);
            w.WriteEndObject();
            w.WriteEndObject();
        }
        return stream.ToArray();
    }

    /// <summary>A replay table: answers only from <paramref name="json"/>, misses are recorded.</summary>
    public static TextTable FromJson(byte[] json)
    {
        var t = new TextTable();
        using var doc = JsonDocument.Parse(json);
        var root = doc.RootElement;
        t._defaultFamily = root.GetProperty("defaultFamily").GetString();
        foreach (var p in root.GetProperty("families").EnumerateObject()) t._families[p.Name] = p.Value.GetBoolean();
        foreach (var p in root.GetProperty("metrics").EnumerateObject())
            t._metrics[p.Name] = [.. p.Value.EnumerateArray().Select(e => e.GetSingle())];
        foreach (var p in root.GetProperty("shape").EnumerateObject())
            t._shapes[p.Name] = [.. p.Value.EnumerateArray().Select(e => e.GetInt32())];
        foreach (var p in root.GetProperty("measure").EnumerateObject()) t._measures[p.Name] = p.Value.GetSingle();
        return t;
    }

    /// <summary>The number of answers, per question kind (for the log).</summary>
    public string Summary() =>
        $"{_families.Count} families, {_metrics.Count} metrics, {_shapes.Count} shapes, {_measures.Count} measures";

    /// <summary>The UTF-8 bytes of a string (helper for hashing).</summary>
    public static byte[] Utf8(string s) => Encoding.UTF8.GetBytes(s);
}
