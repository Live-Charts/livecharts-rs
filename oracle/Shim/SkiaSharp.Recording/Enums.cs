// SkiaSharp 2.88.9 enums (same names and values: the buffer stores them as numbers and the painter casts them back).
namespace SkiaSharp;

public enum SKPaintStyle { Fill, Stroke, StrokeAndFill } 
public enum SKStrokeCap { Butt, Round, Square } 
public enum SKStrokeJoin { Miter, Round, Bevel } 
public enum SKBlendMode { Clear, Src, Dst, SrcOver, DstOver, SrcIn, DstIn, SrcOut, DstOut, SrcATop, DstATop, Xor, Plus, Modulate, Screen, Overlay, Darken, Lighten, ColorDodge, ColorBurn, HardLight, SoftLight, Difference, Exclusion, Multiply, Hue, Saturation, Color, Luminosity } 
public enum SKShaderTileMode { Clamp, Repeat, Mirror, Decal } 
public enum SKPathArcSize { Small, Large } 
public enum SKPathDirection { Clockwise, CounterClockwise } 
public enum SKPathFillType { Winding, EvenOdd, InverseWinding, InverseEvenOdd } 
public enum SKClipOperation { Difference, Intersect } 
public enum SKFontEdging { Alias, Antialias, SubpixelAntialias } 
public enum SKFontHinting { None, Slight, Normal, Full } 
public enum SKFontStyleSlant { Upright, Italic, Oblique } 
public enum SKFontStyleWeight { Invisible = 0, Thin = 100, ExtraLight = 200, Light = 300, Normal = 400, Medium = 500, SemiBold = 600, Bold = 700, ExtraBold = 800, Black = 900, ExtraBlack = 1000 } 
public enum SKFontStyleWidth { UltraCondensed = 1, ExtraCondensed, Condensed, SemiCondensed, Normal, SemiExpanded, Expanded, ExtraExpanded, UltraExpanded } 
public enum SKTextAlign { Left, Center, Right } 
public enum SKTextEncoding { Utf8, Utf16, Utf32, GlyphId } 
public enum SKEncodedImageFormat { Bmp, Gif, Ico, Jpeg, Png, Wbmp, Webp, Pkm, Ktx, Astc, Dng, Heif, Avif } 
public enum SKColorType { Unknown, Alpha8, Rgb565, Argb4444, Rgba8888, Rgb888x, Bgra8888, Rgba1010102, Rgb101010x, Gray8, RgbaF16, RgbaF16Clamped, RgbaF32, Rg88, AlphaF16, RgF16, Alpha16, Rg1616, Rgba16161616, Bgra1010102, Bgr101010x } 
public enum SKAlphaType { Unknown, Opaque, Premul, Unpremul } 
public enum SKFilterQuality { None, Low, Medium, High } 
public enum SKPaintHinting { NoHinting, Slight, Normal, Full } 
public enum SKPathVerb { Move, Line, Quad, Conic, Cubic, Close, Done } 
public enum SKPathAddMode { Append, Extend } 
public enum SKPointMode { Points, Lines, Polygon } 
