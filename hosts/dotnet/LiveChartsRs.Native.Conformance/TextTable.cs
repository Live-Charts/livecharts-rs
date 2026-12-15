using System.Text.Json;
using LiveChartsRs.Native;

namespace LiveChartsRs.Native.Conformance;

/// <summary>
/// The oracle's recorded text table (references/text.json) as the text host: every question the engine asks is
/// answered from it, and a question it does not have is counted as a miss (the suite fails).
/// </summary>
internal sealed class TextTable : ITextHost
{
    private readonly Dictionary<string, bool> _families = new(StringComparer.Ordinal);
    private readonly Dictionary<string, float[]> _metrics = new(StringComparer.Ordinal);
    private readonly Dictionary<string, int[]> _shapes = new(StringComparer.Ordinal);

    private TextTable(string defaultFamily) => DefaultFamily = defaultFamily;

    public string DefaultFamily { get; }

    public int Misses { get; private set; }

    public string? FirstMiss { get; private set; }

    /// <summary>Questions answered (all suites).</summary>
    public long Answers { get; private set; }

    public static TextTable Load(string path)
    {
        using var doc = JsonDocument.Parse(File.ReadAllBytes(path));
        var root = doc.RootElement;
        var table = new TextTable(root.TryGetProperty("defaultFamily", out var f) ? f.GetString() ?? "" : "");
        if (root.TryGetProperty("families", out var families))
            foreach (var p in families.EnumerateObject()) table._families[p.Name] = p.Value.ValueKind == JsonValueKind.True;
        if (root.TryGetProperty("metrics", out var metrics))
            foreach (var p in metrics.EnumerateObject())
                if (p.Value.ValueKind == JsonValueKind.Array && p.Value.GetArrayLength() == 5)
                    table._metrics[p.Name] = p.Value.EnumerateArray().Select(v => (float)v.GetDouble()).ToArray();
        if (root.TryGetProperty("shape", out var shapes))
            foreach (var p in shapes.EnumerateObject())
                if (p.Value.ValueKind == JsonValueKind.Array)
                    table._shapes[p.Name] = p.Value.EnumerateArray().Select(v => (int)v.GetDouble()).ToArray();
        return table;
    }

    public void ResetMisses()
    {
        Misses = 0;
        FirstMiss = null;
    }

    private void Miss(string what, string key)
    {
        if (Misses++ == 0) FirstMiss = $"{what} {key}";
    }

    public bool? HasFamily(string family)
    {
        if (_families.TryGetValue(family, out var exists))
        {
            Answers++;
            return exists;
        }
        Miss("family", family);
        return null;
    }

    public bool FontMetrics(string family, int weight, int slant, Span<float> metrics)
    {
        var key = $"{family}|{weight}|{slant}";
        if (!_metrics.TryGetValue(key, out var values))
        {
            Miss("metrics", key);
            return false;
        }
        Answers++;
        values.CopyTo(metrics);
        return true;
    }

    public bool Shape(string family, int weight, int slant, string text, Span<int> advances)
    {
        var key = $"{family}|{weight}|{slant}|{text}";
        if (!_shapes.TryGetValue(key, out var values) || values.Length != advances.Length)
        {
            Miss("shape", key);
            return false;
        }
        Answers++;
        values.CopyTo(advances);
        return true;
    }
}
