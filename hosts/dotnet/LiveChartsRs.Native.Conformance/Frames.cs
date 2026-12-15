using System.Text;

namespace LiveChartsRs.Native.Conformance;

/// <summary>The references' .frames files.</summary>
internal static class Frames
{
    /// <summary>Per frame: a 7-bit-encoded length + UTF-8 key, an int32 count, count float32 (little endian).</summary>
    public static Dictionary<string, float[]> Read(string path)
    {
        var frames = new Dictionary<string, float[]>(StringComparer.Ordinal);
        using var r = new BinaryReader(File.OpenRead(path), Encoding.UTF8);
        while (r.BaseStream.Position < r.BaseStream.Length)
        {
            var key = r.ReadString();
            var data = new float[r.ReadInt32()];
            for (var k = 0; k < data.Length; k++) data[k] = r.ReadSingle();
            frames[key] = data;
        }
        return frames;
    }
}
