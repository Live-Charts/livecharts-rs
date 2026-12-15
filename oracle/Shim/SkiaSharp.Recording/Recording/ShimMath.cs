namespace SkiaSharp.Recording;

/// <summary>Math the shim must compute exactly as the native Skia it stands in for.</summary>
public static class ShimMath
{
    /// <summary>
    /// Sine and cosine of the same angle, as Skia gets them where it asks for both (SkMatrix::setRotate, the SVG
    /// arc loop): the compiler merges the two calls into one sincos call, which on Apple platforms
    /// (__sincosf_stret) differs from separate sinf/cosf in the last bit for ~1% of inputs, enough to move an SVG
    /// arc's control points. Hosts install the platform's sincos (SkiaText/NativeMath.cs does on macOS); the
    /// default is MathF.Sin / MathF.Cos.
    /// </summary>
    public static Func<float, (float Sin, float Cos)> SinCos { get; set; } = r => (MathF.Sin(r), MathF.Cos(r));
}
