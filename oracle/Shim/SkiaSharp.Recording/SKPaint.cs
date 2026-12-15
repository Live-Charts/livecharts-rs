namespace SkiaSharp;

/// <summary>
/// A paint: plain state the recorder reads at each draw. Like SkiaSharp 2.88's compat paint it owns a font
/// (legacy text properties) whose edging follows <see cref="IsAntialias"/> and <see cref="LcdRenderText"/>.
/// </summary>
public class SKPaint : SKObject
{
    private readonly SKFont _font = new() { LinearMetrics = true, Edging = SKFontEdging.Alias };
    private bool _isAntialias;
    private bool _lcdRenderText;

    public SKPaint() { }

    public SKPaint(SKFont font)
    {
        _font = font.Clone();
        LcdRenderText = font.Edging == SKFontEdging.SubpixelAntialias;
    }

    public SKColor Color { get; set; } = SKColors.Black;
    public SKColorF ColorF { get => Color; set => Color = (SKColor)value; }
    public SKPaintStyle Style { get; set; }
    public float StrokeWidth { get; set; }
    public SKStrokeCap StrokeCap { get; set; }
    public SKStrokeJoin StrokeJoin { get; set; }
    public float StrokeMiter { get; set; } = 4;
    public SKBlendMode BlendMode { get; set; } = SKBlendMode.SrcOver;
    public bool IsDither { get; set; }
    public bool IsStroke { get => Style != SKPaintStyle.Fill; set => Style = value ? SKPaintStyle.Stroke : SKPaintStyle.Fill; }
    public SKFilterQuality FilterQuality { get; set; }
    public SKShader? Shader { get; set; }
    public SKColorFilter? ColorFilter { get; set; }
    public SKImageFilter? ImageFilter { get; set; }
    public SKPathEffect? PathEffect { get; set; }

    public bool IsAntialias
    {
        get => _isAntialias;
        set { _isAntialias = value; UpdateFontEdging(value); }
    }

    public bool LcdRenderText
    {
        get => _lcdRenderText;
        set { _lcdRenderText = value; UpdateFontEdging(IsAntialias); }
    }

    private void UpdateFontEdging(bool antialias) =>
        _font.Edging = !antialias ? SKFontEdging.Alias : _lcdRenderText ? SKFontEdging.SubpixelAntialias : SKFontEdging.Antialias;

    // legacy text properties, stored on the paint's font
    public SKTypeface? Typeface { get => _font.Typeface; set => _font.Typeface = value; }
    public float TextSize { get => _font.Size; set => _font.Size = value; }
    public float TextScaleX { get => _font.ScaleX; set => _font.ScaleX = value; }
    public float TextSkewX { get => _font.SkewX; set => _font.SkewX = value; }
    public bool FakeBoldText { get => _font.Embolden; set => _font.Embolden = value; }
    public bool SubpixelText { get => _font.Subpixel; set => _font.Subpixel = value; }
    public bool IsLinearText { get => _font.LinearMetrics; set => _font.LinearMetrics = value; }
    public bool IsEmbeddedBitmapText { get => _font.EmbeddedBitmaps; set => _font.EmbeddedBitmaps = value; }
    public bool IsAutohinted { get => _font.ForceAutoHinting; set => _font.ForceAutoHinting = value; }
    public SKPaintHinting HintingLevel { get => (SKPaintHinting)_font.Hinting; set => _font.Hinting = (SKFontHinting)value; }
    public SKTextAlign TextAlign { get; set; }
    public SKTextEncoding TextEncoding { get; set; } = SKTextEncoding.Utf8;

    internal SKFont GetFont() => _font;

    public SKFont ToFont() => _font.Clone();

    public SKFontMetrics FontMetrics => _font.Metrics;

    public float FontSpacing => _font.Spacing;

    public float GetFontMetrics(out SKFontMetrics metrics) => _font.GetFontMetrics(out metrics);

    public float MeasureText(string text) => _font.MeasureText(text);

    public SKPaint Clone()
    {
        var p = new SKPaint(_font)
        {
            Color = Color, Style = Style, StrokeWidth = StrokeWidth, StrokeCap = StrokeCap, StrokeJoin = StrokeJoin,
            StrokeMiter = StrokeMiter, BlendMode = BlendMode, IsDither = IsDither, FilterQuality = FilterQuality,
            Shader = Shader, ColorFilter = ColorFilter, ImageFilter = ImageFilter, PathEffect = PathEffect,
            TextAlign = TextAlign, TextEncoding = TextEncoding,
        };
        p._lcdRenderText = _lcdRenderText;
        p._isAntialias = _isAntialias;
        p._font.Edging = _font.Edging;
        return p;
    }

    public void Reset()
    {
        Color = SKColors.Black; Style = SKPaintStyle.Fill; StrokeWidth = 0; StrokeCap = default; StrokeJoin = default;
        StrokeMiter = 4; BlendMode = SKBlendMode.SrcOver; IsDither = false; Shader = null; ColorFilter = null;
        ImageFilter = null; PathEffect = null; _isAntialias = false; _lcdRenderText = false;
    }
}
