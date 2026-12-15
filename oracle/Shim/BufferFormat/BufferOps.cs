namespace LiveChartsBuffer;

/// <summary>
/// Buffer v2 operations (spec/BUFFER.md). A frame is a flat stream of float32: an op code followed by its
/// arguments. Shared by the recorder (SkiaSharp.Recording) and the painters, which never reference each other.
/// </summary>
public enum Op
{
    // frame and canvas state
    Begin = 1,          // version width height
    Save = 2,
    Restore = 3,
    RestoreToCount = 4, // count
    Translate = 5,      // dx dy
    Scale = 6,          // sx sy
    Concat = 7,         // 9 floats: scaleX skewX transX skewY scaleY transY persp0 persp1 persp2
    SetMatrix = 8,      // 9 floats
    RotateDegrees = 9,  // degrees
    ClipRect = 10,      // l t r b clipOp antialias
    ClipPath = 11,      // pathId clipOp antialias
    Clear = 12,         // r g b a
    Skew = 13,          // sx sy

    // paint state: the full SKPaint the next draws use, emitted only when it changes
    Paint = 20,         // style r g b a strokeWidth cap join miter antialias blendMode shader colorFilter imageFilter pathEffect dither

    // resources: defined once per frame, referenced by id (-1 = none)
    LinearGradient = 30,     // id x0 y0 x1 y1 tileMode n colors(4n: r g b a) hasPos pos(n if hasPos)
    RadialGradient = 31,     // id cx cy radius tileMode n colors(4n) hasPos pos(n if hasPos)
    BlendColorFilter = 32,   // id r g b a blendMode
    DropShadowFilter = 33,   // id dx dy sigmaX sigmaY r g b a input
    BlurFilter = 34,         // id sigmaX sigmaY input
    MergeFilter = 35,        // id n inputs(n)
    DashEffect = 36,         // id n intervals(n) phase
    CornerEffect = 37,       // id radius
    Typeface = 38,           // id origin reqWeight reqWidth reqSlant reqCodepoint reqNameLength reqName weight width slant familyLength family
    Font = 39,               // id typefaceId size scaleX skewX edging hinting flags
    Path = 40,               // id fillType floatCount verbs...(floatCount floats, PathVerb codes + args)
    DropShadowOnlyFilter = 41, // id dx dy sigmaX sigmaY r g b a input

    // draws: use the current Paint
    DrawRect = 50,       // l t r b
    DrawRoundRect = 51,  // l t r b rx ry
    DrawOval = 52,       // l t r b
    DrawCircle = 53,     // cx cy r
    DrawLine = 54,       // x0 y0 x1 y1
    DrawPath = 55,       // pathId
    DrawTextBlob = 56,   // x y fontId glyphCount glyphs(n) positions(2n) textLength text(UTF-16 units)
    DrawText = 57,       // x y fontId textLength text(UTF-16 units)   (SKTextBlob.Create(text, font))
    DrawPaint = 58,      //
    DrawPoints = 59,     // pointMode n points(2n)
}

/// <summary>Path commands inside an <see cref="Op.Path"/> definition; each is followed by its arguments.</summary>
public enum PathVerb
{
    MoveTo = 1,        // x y
    LineTo = 2,        // x y
    QuadTo = 3,        // x1 y1 x2 y2
    ConicTo = 4,       // x1 y1 x2 y2 w
    CubicTo = 5,       // x1 y1 x2 y2 x3 y3
    Close = 6,
    ArcToOval = 7,     // l t r b startAngle sweepAngle forceMoveTo     (SKPath.ArcTo(rect, start, sweep, forceMoveTo))
    ArcToTangent = 8,  // x1 y1 x2 y2 radius                            (SKPath.ArcTo(p1, p2, radius))
    ArcToSvg = 9,      // rx ry xAxisRotate largeArc sweepDirection x y  (SKPath.ArcTo(r, rotation, size, direction, xy))
    AddCircle = 10,    // cx cy r direction
    AddRect = 11,      // l t r b direction
    AddOval = 12,      // l t r b direction
    AddRoundRect = 13, // l t r b rx ry direction
    Svg = 14,          // length text(UTF-16 units): SKPath.ParseSvgPathData(text), appended
    AddArc = 15,       // l t r b startAngle sweepAngle
    RMoveTo = 16,      // dx dy
    RLineTo = 17,      // dx dy
    RCubicTo = 18,     // 6 floats
    RQuadTo = 19,      // 4 floats
    Reset = 20,
}

/// <summary>How a typeface was obtained (the painter obtains it the same way, so it gets the same font).</summary>
public enum TypefaceOrigin
{
    Default = 0,         // SKTypeface.Default
    FamilyName = 1,      // SKTypeface.FromFamilyName(name, weight, width, slant)
    MatchCharacter = 2,  // SKFontManager.Default.MatchCharacter(name or null, weight, width, slant, null, codepoint)
}

/// <summary>Bits of the <see cref="Op.Font"/> flags argument (SKFont properties).</summary>
[Flags]
public enum FontFlags
{
    Subpixel = 1,
    LinearMetrics = 2,
    Embolden = 4,
    BaselineSnap = 8,
    ForceAutoHinting = 16,
    EmbeddedBitmaps = 32,
}

/// <summary>Buffer format constants.</summary>
public static class BufferFormat
{
    public const int Version = 2;
}
