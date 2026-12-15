namespace SkiaSharp;

/// <summary>Base of every SkiaSharp object: nothing native to free, so disposing is a no-op.</summary>
public abstract class SKObject : IDisposable
{
    public IntPtr Handle => IntPtr.Zero;

    public void Dispose()
    {
        Dispose(true);
        GC.SuppressFinalize(this);
    }

    protected virtual void Dispose(bool disposing) { }
}

/// <summary>A shader, kept as its parameters; the recorder defines it as a buffer resource.</summary>
public abstract class SKShader : SKObject
{
    public static SKShader CreateLinearGradient(SKPoint start, SKPoint end, SKColor[] colors, float[]? colorPos, SKShaderTileMode mode) =>
        new LinearGradientShader(start, end, (SKColor[])colors.Clone(), (float[]?)colorPos?.Clone(), mode);

    public static SKShader CreateLinearGradient(SKPoint start, SKPoint end, SKColor[] colors, SKShaderTileMode mode) =>
        CreateLinearGradient(start, end, colors, null, mode);

    public static SKShader CreateRadialGradient(SKPoint center, float radius, SKColor[] colors, float[]? colorPos, SKShaderTileMode mode) =>
        new RadialGradientShader(center, radius, (SKColor[])colors.Clone(), (float[]?)colorPos?.Clone(), mode);

    public static SKShader CreateRadialGradient(SKPoint center, float radius, SKColor[] colors, SKShaderTileMode mode) =>
        CreateRadialGradient(center, radius, colors, null, mode);
}

internal sealed class LinearGradientShader(SKPoint start, SKPoint end, SKColor[] colors, float[]? positions, SKShaderTileMode mode) : SKShader
{
    public SKPoint Start { get; } = start;
    public SKPoint End { get; } = end;
    public SKColor[] Colors { get; } = colors;
    public float[]? Positions { get; } = positions;
    public SKShaderTileMode Mode { get; } = mode;
}

internal sealed class RadialGradientShader(SKPoint center, float radius, SKColor[] colors, float[]? positions, SKShaderTileMode mode) : SKShader
{
    public SKPoint Center { get; } = center;
    public float Radius { get; } = radius;
    public SKColor[] Colors { get; } = colors;
    public float[]? Positions { get; } = positions;
    public SKShaderTileMode Mode { get; } = mode;
}

/// <summary>A color filter (SkiaSharpView only uses the blend-mode one, for opacity masks).</summary>
public abstract class SKColorFilter : SKObject
{
    public static SKColorFilter CreateBlendMode(SKColor c, SKBlendMode mode) => new BlendModeColorFilter(c, mode);
}

internal sealed class BlendModeColorFilter(SKColor color, SKBlendMode mode) : SKColorFilter
{
    public SKColor Color { get; } = color;
    public SKBlendMode Mode { get; } = mode;
}

/// <summary>An image filter: drop shadow, blur or a merge of filters.</summary>
public abstract class SKImageFilter : SKObject
{
    /// <summary>SkiaSharp's crop rectangle (accepted for signature compatibility; SkiaSharpView never passes one).</summary>
    public class CropRect(SKRect rect) : SKObject
    {
        public SKRect Rect { get; } = rect;
    }

    public static SKImageFilter CreateDropShadow(float dx, float dy, float sigmaX, float sigmaY, SKColor color, SKImageFilter? input = null, CropRect? cropRect = null) =>
        new DropShadowImageFilter(dx, dy, sigmaX, sigmaY, color, input, false);

    public static SKImageFilter CreateDropShadowOnly(float dx, float dy, float sigmaX, float sigmaY, SKColor color, SKImageFilter? input = null, CropRect? cropRect = null) =>
        new DropShadowImageFilter(dx, dy, sigmaX, sigmaY, color, input, true);

    /// <summary>As SkBlurImageFilter::Make: a (nearly) zero blur is its input (null when there is none).</summary>
    public static SKImageFilter CreateBlur(float sigmaX, float sigmaY, SKImageFilter? input = null, CropRect? cropRect = null) =>
        sigmaX < 1f / 4096 && sigmaY < 1f / 4096 && cropRect is null ? input! : new BlurImageFilter(sigmaX, sigmaY, input);

    public static SKImageFilter CreateMerge(SKImageFilter[] filters, CropRect? cropRect = null) =>
        new MergeImageFilter((SKImageFilter[])filters.Clone());

    public static SKImageFilter CreateMerge(SKImageFilter first, SKImageFilter second, CropRect? cropRect = null) =>
        new MergeImageFilter([first, second]);
}

internal sealed class DropShadowImageFilter(float dx, float dy, float sigmaX, float sigmaY, SKColor color, SKImageFilter? input, bool shadowOnly) : SKImageFilter
{
    public float Dx { get; } = dx;
    public float Dy { get; } = dy;
    public float SigmaX { get; } = sigmaX;
    public float SigmaY { get; } = sigmaY;
    public SKColor Color { get; } = color;
    public SKImageFilter? Input { get; } = input;
    public bool ShadowOnly { get; } = shadowOnly;
}

internal sealed class BlurImageFilter(float sigmaX, float sigmaY, SKImageFilter? input) : SKImageFilter
{
    public float SigmaX { get; } = sigmaX;
    public float SigmaY { get; } = sigmaY;
    public SKImageFilter? Input { get; } = input;
}

internal sealed class MergeImageFilter(SKImageFilter?[] filters) : SKImageFilter
{
    public SKImageFilter?[] Filters { get; } = filters;
}

/// <summary>A path effect: dashes or rounded corners.</summary>
public abstract class SKPathEffect : SKObject
{
    /// <summary>As SkDashPathEffect::Make: null for an invalid pattern (fewer than 2 or an odd number of
    /// intervals, a negative interval, or a non-positive length).</summary>
    public static SKPathEffect CreateDash(float[] intervals, float phase)
    {
        if (intervals.Length < 2 || (intervals.Length & 1) != 0) return null!;
        var sum = 0f;
        foreach (var i in intervals) { if (i < 0 || !float.IsFinite(i)) return null!; sum += i; }
        if (!(sum > 0) || !float.IsFinite(sum)) return null!;
        return new DashPathEffect((float[])intervals.Clone(), phase);
    }

    /// <summary>As SkCornerPathEffect::Make: null unless the radius is positive and finite.</summary>
    public static SKPathEffect CreateCorner(float radius) => float.IsFinite(radius) && radius > 0 ? new CornerPathEffect(radius) : null!;
}

internal sealed class DashPathEffect(float[] intervals, float phase) : SKPathEffect
{
    public float[] Intervals { get; } = intervals;
    public float Phase { get; } = phase;
}

internal sealed class CornerPathEffect(float radius) : SKPathEffect
{
    public float Radius { get; } = radius;
}
