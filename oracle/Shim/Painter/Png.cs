using SkiaSharp;

namespace LiveChartsBuffer.Skia;

/// <summary>Paints buffer v2 frames to PNG files with real SkiaSharp and the oracle's font files.</summary>
public sealed class Png(FontFiles fonts)
{
    private readonly BufferPainter _painter = new()
    {
        ResolveTypeface = (_, style) => fonts.Typeface(style.Weight, (int)style.Slant),
        GlyphsAreCodePoints = true,
    };

    /// <summary>Paints <paramref name="frame"/> on a white <paramref name="width"/> x <paramref name="height"/> surface
    /// and writes it to <paramref name="path"/>.</summary>
    public void Write(ReadOnlySpan<float> frame, int width, int height, string path)
    {
        using var bitmap = new SKBitmap(new SKImageInfo(width, height, SKColorType.Rgba8888, SKAlphaType.Premul));
        using (var canvas = new SKCanvas(bitmap))
        {
            canvas.Clear(SKColors.White);
            _painter.Paint(canvas, frame);
        }
        using var data = bitmap.Encode(SKEncodedImageFormat.Png, 100);
        using var file = File.Create(path);
        data.SaveTo(file);
    }
}
