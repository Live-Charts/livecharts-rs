using System.Runtime.InteropServices;
using SkiaSharp.Recording;

namespace SkiaSharp;

/// <summary>Image size and format (only the size matters to the recorder).</summary>
public struct SKImageInfo
{
    public SKImageInfo(int width, int height)
    {
        Width = width;
        Height = height;
        ColorType = SKColorType.Rgba8888;
        AlphaType = SKAlphaType.Premul;
    }

    public SKImageInfo(int width, int height, SKColorType colorType, SKAlphaType alphaType = SKAlphaType.Premul)
    {
        Width = width;
        Height = height;
        ColorType = colorType;
        AlphaType = alphaType;
    }

    public int Width { get; set; }
    public int Height { get; set; }
    public SKColorType ColorType { get; set; }
    public SKAlphaType AlphaType { get; set; }
}

/// <summary>A surface whose canvas records a frame (no pixels: a painter turns the buffer into pixels).</summary>
public class SKSurface : SKObject
{
    private SKSurface(SKImageInfo info)
    {
        Info = info;
        Canvas = new SKCanvas(new CommandBuffer(), info.Width, info.Height);
    }

    public SKImageInfo Info { get; }

    public SKCanvas Canvas { get; }

    public static SKSurface Create(SKImageInfo info) => info.Width > 0 && info.Height > 0 ? new SKSurface(info) : null!;

    /// <summary>An image holding a copy of the recorded frame.</summary>
    public SKImage Snapshot() => new(Info, Canvas.Buffer.ToArray());
}

/// <summary>A recorded frame (the "image" of a recording surface).</summary>
public class SKImage : SKObject
{
    internal SKImage(SKImageInfo info, float[] buffer)
    {
        Info = info;
        Buffer = buffer;
    }

    public SKImageInfo Info { get; }
    public int Width => Info.Width;
    public int Height => Info.Height;

    /// <summary>The frame in the buffer v2 format.</summary>
    public float[] Buffer { get; }

    /// <summary>No encoder here: the "encoded" data is the buffer itself (little-endian float32), for a painter.</summary>
    public SKData Encode(SKEncodedImageFormat format = SKEncodedImageFormat.Png, int quality = 100) =>
        new(MemoryMarshal.AsBytes(Buffer.AsSpan()).ToArray());
}

/// <summary>Bytes.</summary>
public class SKData : SKObject
{
    private readonly byte[] _bytes;

    internal SKData(byte[] bytes) => _bytes = bytes;

    public long Size => _bytes.Length;

    public byte[] ToArray() => (byte[])_bytes.Clone();

    public void SaveTo(Stream target) => target.Write(_bytes);
}
