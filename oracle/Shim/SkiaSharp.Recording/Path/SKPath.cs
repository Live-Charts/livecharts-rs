// Portions ported from Skia m88, Copyright (c) 2011 Google Inc., BSD 3-Clause License: see spec/Shim/THIRD-PARTY-NOTICES.md
using LiveChartsBuffer;
using SkiaSharp.Recording;

namespace SkiaSharp;

/// <summary>
/// A path that records the SkiaSharp calls made on it (replayed by the painter with the same calls, so the
/// curves are Skia's own) and keeps Skia's geometry for what callers read back (bounds, tight bounds, hit tests).
/// </summary>
public class SKPath : SKObject
{
    internal readonly List<float> Commands = [];
    internal readonly PathGeometry Geometry = new();

    /// <summary>Incremented on every change: the recorder re-defines a path drawn again after a change.</summary>
    internal int Version { get; private set; }

    public SKPath() { }

    public SKPath(SKPath path)
    {
        Commands.AddRange(path.Commands);
        Geometry.Verbs.AddRange(path.Geometry.Verbs);
        Geometry.Points.AddRange(path.Geometry.Points);
        Geometry.Weights.AddRange(path.Geometry.Weights);
        FillType = path.FillType;
    }

    private SKPathFillType _fillType;

    public SKPathFillType FillType
    {
        get => _fillType;
        set { _fillType = value; Version++; }
    }

    public bool IsEmpty => Geometry.Verbs.Count == 0;
    public int PointCount => Geometry.Points.Count;
    public int VerbCount => Geometry.Verbs.Count;
    public SKPoint[] Points => [.. Geometry.Points];
    public SKPoint this[int index] => Geometry.Points[index];
    public SKPoint GetPoint(int index) => Geometry.Points[index];
    public SKPoint LastPoint => Geometry.TryGetLastPoint(out var p) ? p : default;
    public SKRect Bounds => Geometry.Bounds();
    /// <summary>SkiaSharp's TightBounds: the path-ops tight bounds (see <see cref="GetTightBounds"/>).</summary>
    public SKRect TightBounds => GetTightBounds(out var r) ? r : SKRect.Empty;

    public bool GetBounds(out SKRect rect)
    {
        rect = Geometry.Bounds();
        return !IsEmpty;
    }

    /// <summary>SkiaSharp calls SkPathOps' TightBounds here (sk_pathop_tight_bounds), not computeTightBounds.</summary>
    public bool GetTightBounds(out SKRect result) => PathOpsBounds.TryGet(Geometry, out result);

    /// <summary>SkPath::computeTightBounds.</summary>
    public SKRect ComputeTightBounds() => Geometry.TightBounds();

    public bool Contains(float x, float y) => Geometry.Contains(x, y, FillType);

    private void Add(PathVerb verb, params ReadOnlySpan<float> args)
    {
        Commands.Add((float)verb);
        foreach (var a in args) Commands.Add(a);
        Version++;
    }

    public void MoveTo(SKPoint point) => MoveTo(point.X, point.Y);
    public void MoveTo(float x, float y) { Add(PathVerb.MoveTo, x, y); Geometry.MoveTo(x, y); }

    public void RMoveTo(SKPoint point) => RMoveTo(point.X, point.Y);
    public void RMoveTo(float dx, float dy)
    {
        Add(PathVerb.RMoveTo, dx, dy);
        var p = LastPoint;
        Geometry.MoveTo(p.X + dx, p.Y + dy);
    }

    public void LineTo(SKPoint point) => LineTo(point.X, point.Y);
    public void LineTo(float x, float y) { Add(PathVerb.LineTo, x, y); Geometry.LineTo(x, y); }

    public void RLineTo(SKPoint point) => RLineTo(point.X, point.Y);
    public void RLineTo(float dx, float dy)
    {
        Add(PathVerb.RLineTo, dx, dy);
        var p = LastPoint;
        Geometry.LineTo(p.X + dx, p.Y + dy);
    }

    public void QuadTo(SKPoint point0, SKPoint point1) => QuadTo(point0.X, point0.Y, point1.X, point1.Y);
    public void QuadTo(float x0, float y0, float x1, float y1) { Add(PathVerb.QuadTo, x0, y0, x1, y1); Geometry.QuadTo(x0, y0, x1, y1); }

    public void RQuadTo(SKPoint point0, SKPoint point1) => RQuadTo(point0.X, point0.Y, point1.X, point1.Y);
    public void RQuadTo(float dx0, float dy0, float dx1, float dy1)
    {
        Add(PathVerb.RQuadTo, dx0, dy0, dx1, dy1);
        var p = LastPoint;
        Geometry.QuadTo(p.X + dx0, p.Y + dy0, p.X + dx1, p.Y + dy1);
    }

    public void ConicTo(SKPoint point0, SKPoint point1, float w) => ConicTo(point0.X, point0.Y, point1.X, point1.Y, w);
    public void ConicTo(float x0, float y0, float x1, float y1, float w) { Add(PathVerb.ConicTo, x0, y0, x1, y1, w); Geometry.ConicTo(x0, y0, x1, y1, w); }

    public void CubicTo(SKPoint point0, SKPoint point1, SKPoint point2) =>
        CubicTo(point0.X, point0.Y, point1.X, point1.Y, point2.X, point2.Y);

    public void CubicTo(float x0, float y0, float x1, float y1, float x2, float y2)
    {
        Add(PathVerb.CubicTo, x0, y0, x1, y1, x2, y2);
        Geometry.CubicTo(x0, y0, x1, y1, x2, y2);
    }

    public void RCubicTo(SKPoint point0, SKPoint point1, SKPoint point2) =>
        RCubicTo(point0.X, point0.Y, point1.X, point1.Y, point2.X, point2.Y);

    public void RCubicTo(float dx0, float dy0, float dx1, float dy1, float dx2, float dy2)
    {
        Add(PathVerb.RCubicTo, dx0, dy0, dx1, dy1, dx2, dy2);
        var p = LastPoint;
        Geometry.CubicTo(p.X + dx0, p.Y + dy0, p.X + dx1, p.Y + dy1, p.X + dx2, p.Y + dy2);
    }

    public void ArcTo(SKPoint r, float xAxisRotate, SKPathArcSize largeArc, SKPathDirection sweep, SKPoint xy) =>
        ArcTo(r.X, r.Y, xAxisRotate, largeArc, sweep, xy.X, xy.Y);

    public void ArcTo(float rx, float ry, float xAxisRotate, SKPathArcSize largeArc, SKPathDirection sweep, float x, float y)
    {
        Add(PathVerb.ArcToSvg, rx, ry, xAxisRotate, (float)largeArc, (float)sweep, x, y);
        Geometry.SvgArcTo(rx, ry, xAxisRotate, largeArc, sweep, x, y);
    }

    public void ArcTo(SKRect oval, float startAngle, float sweepAngle, bool forceMoveTo)
    {
        Add(PathVerb.ArcToOval, oval.Left, oval.Top, oval.Right, oval.Bottom, startAngle, sweepAngle, forceMoveTo ? 1 : 0);
        Geometry.OvalArcTo(oval, startAngle, sweepAngle, forceMoveTo);
    }

    public void ArcTo(SKPoint point1, SKPoint point2, float radius) => ArcTo(point1.X, point1.Y, point2.X, point2.Y, radius);

    public void ArcTo(float x1, float y1, float x2, float y2, float radius)
    {
        Add(PathVerb.ArcToTangent, x1, y1, x2, y2, radius);
        Geometry.TangentArcTo(x1, y1, x2, y2, radius);
    }

    public void Close() { Add(PathVerb.Close); Geometry.Close(); }

    public void Reset()
    {
        Commands.Clear();
        Geometry.Reset();
        _fillType = SKPathFillType.Winding;
        Version++;
    }

    public void Rewind() => Reset();

    public void AddRect(SKRect rect, SKPathDirection direction = SKPathDirection.Clockwise)
    {
        Add(PathVerb.AddRect, rect.Left, rect.Top, rect.Right, rect.Bottom, (float)direction);
        Geometry.AddRect(rect, direction);
    }

    public void AddOval(SKRect rect, SKPathDirection direction = SKPathDirection.Clockwise)
    {
        Add(PathVerb.AddOval, rect.Left, rect.Top, rect.Right, rect.Bottom, (float)direction);
        Geometry.AddOval(rect, direction);
    }

    public void AddCircle(float x, float y, float radius, SKPathDirection dir = SKPathDirection.Clockwise)
    {
        Add(PathVerb.AddCircle, x, y, radius, (float)dir);
        Geometry.AddOval(new SKRect(x - radius, y - radius, x + radius, y + radius), dir);
    }

    public void AddRoundRect(SKRect rect, float rx, float ry, SKPathDirection dir = SKPathDirection.Clockwise)
    {
        Add(PathVerb.AddRoundRect, rect.Left, rect.Top, rect.Right, rect.Bottom, rx, ry, (float)dir);
        Geometry.AddRoundRect(rect, rx, ry, dir);
    }

    public void AddArc(SKRect oval, float startAngle, float sweepAngle)
    {
        Add(PathVerb.AddArc, oval.Left, oval.Top, oval.Right, oval.Bottom, startAngle, sweepAngle);
        Geometry.OvalArcTo(oval, startAngle, sweepAngle, true);
    }

    public void AddPoly(SKPoint[] points, bool close = true)
    {
        if (points.Length == 0) return;
        MoveTo(points[0]);
        for (var i = 1; i < points.Length; i++) LineTo(points[i]);
        if (close) Close();
    }

    /// <summary>SkParsePath::FromSVGString: null when the data is invalid (SkiaSharp 2.88's signature is not
    /// nullable-annotated). The painter parses the same text.</summary>
    public static SKPath ParseSvgPathData(string svgPath)
    {
        var path = new SKPath();
        if (!path.Geometry.ParseSvg(svgPath)) return null!;
        path.Commands.Add((float)PathVerb.Svg);
        path.Commands.Add(svgPath.Length);
        foreach (var ch in svgPath) path.Commands.Add(ch);
        return path;
    }
}
