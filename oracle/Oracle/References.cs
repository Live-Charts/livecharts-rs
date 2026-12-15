using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;

namespace Oracle;

/// <summary>
/// Writes the references of one spec: &lt;spec&gt;.frames (every frame's floats, binary) and &lt;spec&gt;.json (the
/// driver's inputs, the schedule and the settled pointer, plus every frame's key, size and hash, and each suite's
/// errors and log), and returns the spec's lines of the manifest.
/// </summary>
public static class References
{
    public static readonly string[] Suites = ["settled", "hover", "anim", "steps"];

    /// <summary>
    /// The .frames format: per frame, the key as a .NET BinaryWriter string (7-bit encoded UTF-8 byte length, then
    /// the bytes), an int32 float count (little endian), then the float32 values (little endian). A count of 0 means
    /// the engine had nothing to draw (the chart did not change since its previous frame).
    /// </summary>
    public static List<string> Write(string outDir, string name, JsonObject schedule, JsonObject? steps, float[]? pointer, List<SuiteResult> results)
    {
        var framesPath = Path.Combine(outDir, name + ".frames");
        Directory.CreateDirectory(Path.GetDirectoryName(framesPath)!);
        using (var w = new BinaryWriter(File.Create(framesPath)))
            foreach (var r in results)
                foreach (var f in r.Frames)
                {
                    w.Write(f.Key);
                    w.Write(f.Floats.Length);
                    foreach (var x in f.Floats) w.Write(x);
                }

        var manifest = new List<string>();
        var suites = new JsonObject();
        foreach (var r in results)
        {
            var frames = new JsonArray();
            using var suiteHash = IncrementalHash.CreateHash(HashAlgorithmName.SHA256);
            if (r.Suite == "anim") suiteHash.AppendData(Encoding.UTF8.GetBytes(schedule.ToJsonString()));
            if (r.Suite == "steps") suiteHash.AppendData(Encoding.UTF8.GetBytes(steps!.ToJsonString()));
            long floats = 0;
            foreach (var f in r.Frames)
            {
                var bytes = Bytes(f.Floats);
                suiteHash.AppendData(Encoding.UTF8.GetBytes(f.Key));
                suiteHash.AppendData(BitConverter.GetBytes(f.Floats.Length));
                suiteHash.AppendData(bytes);
                floats += f.Floats.Length;
                frames.Add(new JsonObject { ["key"] = f.Key, ["floats"] = f.Floats.Length, ["sha256"] = Hex(SHA256.HashData(bytes)) });
            }
            if (r.Error is not null) suiteHash.AppendData(Encoding.UTF8.GetBytes("error: " + r.Error));
            suites[r.Suite] = new JsonObject
            {
                ["error"] = r.Error,
                ["log"] = new JsonArray([.. r.Log.Select(l => (JsonNode)l)]),
                ["frames"] = frames,
            };
            var status = r.Error is null ? "ok" : "error";
            manifest.Add($"{name}\t{r.Suite}\t{status}\t{r.Frames.Count}\t{floats}\t{Hex(suiteHash.GetHashAndReset())[..16]}");
        }

        var doc = new JsonObject
        {
            ["spec"] = name,
            ["width"] = Conformance.Width,
            ["height"] = Conformance.Height,
            ["settledPointer"] = pointer is null ? null : new JsonArray(pointer[0], pointer[1]),
            ["schedule"] = schedule,
            ["suites"] = suites,
        };
        // only specs with "test.steps" have a steps suite (their .json gains its schedule)
        if (steps is not null) doc["steps"] = steps;
        File.WriteAllText(Path.Combine(outDir, name + ".json"), doc.ToJsonString(new JsonSerializerOptions
        {
            WriteIndented = true,
            Encoder = System.Text.Encodings.Web.JavaScriptEncoder.UnsafeRelaxedJsonEscaping,
        }) + "\n");
        return manifest;
    }

    public static byte[] Bytes(float[] floats)
    {
        var bytes = new byte[floats.Length * 4];
        Buffer.BlockCopy(floats, 0, bytes, 0, bytes.Length);
        if (!BitConverter.IsLittleEndian) throw new PlatformNotSupportedException("references are little endian");
        return bytes;
    }

    public static string Hex(byte[] hash) => Convert.ToHexStringLower(hash);
}
