// Portions ported from Skia m88, Copyright (c) 2011 Google Inc., BSD 3-Clause License: see spec/Shim/THIRD-PARTY-NOTICES.md
namespace SkiaSharp.Recording;

/// <summary>
/// The geometry of an SKPath as Skia stores it (verbs, points, conic weights), kept next to the recorded
/// commands so the shim can answer what SkiaSharpView reads back from a path: bounds, tight bounds, the last
/// point, hit tests. Ports of Skia m88 (SkPath.cpp, SkGeometry.cpp, SkParsePath.cpp) where results feed
/// back into drawing coordinates (SVG parsing, SVG arcs, tight bounds); simpler math elsewhere.
/// </summary>
internal sealed class PathGeometry
{
    public readonly List<SKPathVerb> Verbs = [];
    public readonly List<SKPoint> Points = [];
    public readonly List<float> Weights = [];
    private int _lastMoveToIndex = ~0;

    public void Reset()
    {
        Verbs.Clear(); Points.Clear(); Weights.Clear();
        _lastMoveToIndex = ~0;
    }

    public bool TryGetLastPoint(out SKPoint p)
    {
        if (Points.Count == 0) { p = default; return false; }
        p = Points[^1];
        return true;
    }

    public void SetLastPoint(float x, float y)
    {
        if (Points.Count == 0) MoveTo(x, y);
        else Points[^1] = new SKPoint(x, y);
    }

    public void MoveTo(float x, float y)
    {
        _lastMoveToIndex = Points.Count;
        Verbs.Add(SKPathVerb.Move);
        Points.Add(new SKPoint(x, y));
    }

    private void InjectMoveToIfNeeded()
    {
        if (_lastMoveToIndex < 0)
        {
            var p = Verbs.Count == 0 ? default : Points[~_lastMoveToIndex];
            MoveTo(p.X, p.Y);
        }
    }

    public void LineTo(float x, float y)
    {
        InjectMoveToIfNeeded();
        Verbs.Add(SKPathVerb.Line);
        Points.Add(new SKPoint(x, y));
    }

    public void QuadTo(float x1, float y1, float x2, float y2)
    {
        InjectMoveToIfNeeded();
        Verbs.Add(SKPathVerb.Quad);
        Points.Add(new SKPoint(x1, y1)); Points.Add(new SKPoint(x2, y2));
    }

    public void ConicTo(float x1, float y1, float x2, float y2, float w)
    {
        // SkPath::conicTo: w == 1 is a quad; a non-finite or non-positive w is a line
        if (!(w > 0)) { LineTo(x2, y2); return; }
        if (!float.IsFinite(w)) { LineTo(x1, y1); LineTo(x2, y2); return; }
        if (w == 1) { QuadTo(x1, y1, x2, y2); return; }
        InjectMoveToIfNeeded();
        Verbs.Add(SKPathVerb.Conic);
        Points.Add(new SKPoint(x1, y1)); Points.Add(new SKPoint(x2, y2));
        Weights.Add(w);
    }

    public void CubicTo(float x1, float y1, float x2, float y2, float x3, float y3)
    {
        InjectMoveToIfNeeded();
        Verbs.Add(SKPathVerb.Cubic);
        Points.Add(new SKPoint(x1, y1)); Points.Add(new SKPoint(x2, y2)); Points.Add(new SKPoint(x3, y3));
    }

    public void Close()
    {
        if (Verbs.Count > 0 && Verbs[^1] != SKPathVerb.Close) Verbs.Add(SKPathVerb.Close);
        // SkPath::close: the next verb starts a new contour at the last move point
        if (_lastMoveToIndex >= 0) _lastMoveToIndex = ~_lastMoveToIndex;
    }

    // ---------------------------------------------------------------- arcs

    /// <summary>SkPath::arcTo(rx, ry, angle, largeArc, sweep, x, y): the SVG arc, as conics (exact port).</summary>
    public void SvgArcTo(float rx, float ry, float angle, SKPathArcSize arcLarge, SKPathDirection arcSweep, float x, float y)
    {
        InjectMoveToIfNeeded();
        TryGetLastPoint(out var p0);
        if (rx == 0 || ry == 0) { LineTo(x, y); return; }
        var p1 = new SKPoint(x, y);
        if (p0 == p1) { LineTo(x, y); return; }
        rx = MathF.Abs(rx);
        ry = MathF.Abs(ry);
        var midX = (p0.X - p1.X) * 0.5f;
        var midY = (p0.Y - p1.Y) * 0.5f;

        var pointTransform = Affine.Rotate(-angle);
        var tm = pointTransform.Map(midX, midY);
        var squareRx = rx * rx;
        var squareRy = ry * ry;
        var squareX = tm.X * tm.X;
        var squareY = tm.Y * tm.Y;

        var radiiScale = squareX / squareRx + squareY / squareRy;
        if (radiiScale > 1)
        {
            radiiScale = MathF.Sqrt(radiiScale);
            rx *= radiiScale;
            ry *= radiiScale;
        }

        pointTransform = Affine.Scale(1 / rx, 1 / ry).PreConcat(Affine.Rotate(-angle));
        var u0 = pointTransform.Map(p0.X, p0.Y);
        var u1 = pointTransform.Map(p1.X, p1.Y);
        float dx = u1.X - u0.X, dy = u1.Y - u0.Y;
        var d = dx * dx + dy * dy;
        var scaleFactorSquared = MathF.Max(1 / d - 0.25f, 0f);
        var scaleFactor = MathF.Sqrt(scaleFactorSquared);
        if ((arcSweep == SKPathDirection.CounterClockwise) != (arcLarge == SKPathArcSize.Large))
            scaleFactor = -scaleFactor;
        dx *= scaleFactor; dy *= scaleFactor;
        var cx = (u0.X + u1.X) * 0.5f;
        var cy = (u0.Y + u1.Y) * 0.5f;
        cx += -dy; cy += dx;
        var a0 = new SKPoint(u0.X - cx, u0.Y - cy);
        var a1 = new SKPoint(u1.X - cx, u1.Y - cy);
        var theta1 = MathF.Atan2(a0.Y, a0.X);
        var theta2 = MathF.Atan2(a1.Y, a1.X);
        var thetaArc = theta2 - theta1;
        const float pi = 3.14159265f;
        if (thetaArc < 0 && arcSweep == SKPathDirection.Clockwise) thetaArc += pi * 2;
        else if (thetaArc > 0 && arcSweep != SKPathDirection.Clockwise) thetaArc -= pi * 2;

        if (MathF.Abs(thetaArc) < pi / (1000 * 1000)) { LineTo(x, y); return; }

        pointTransform = Affine.Rotate(angle).PreScale(rx, ry);

        var segments = (int)MathF.Ceiling(MathF.Abs(thetaArc / (2 * pi / 3)));
        var thetaWidth = thetaArc / segments;
        var t = MathF.Tan(0.5f * thetaWidth);
        if (!float.IsFinite(t)) return;
        var startTheta = theta1;
        var w = MathF.Sqrt(0.5f + MathF.Cos(thetaWidth) * 0.5f);
        static bool IsInteger(float s) => s == MathF.Floor(s);
        var expectIntegers = NearlyZero(pi / 2 - MathF.Abs(thetaWidth)) &&
            IsInteger(rx) && IsInteger(ry) && IsInteger(x) && IsInteger(y);

        for (var i = 0; i < segments; i++)
        {
            var endTheta = startTheta + thetaWidth;
            var (sinEnd, cosEnd) = SinCosSnapToZero(endTheta);
            var q1 = new SKPoint(cosEnd + cx, sinEnd + cy);
            var q0 = new SKPoint(q1.X + t * sinEnd, q1.Y + -t * cosEnd);
            var m0 = pointTransform.Map(q0.X, q0.Y);
            var m1 = pointTransform.Map(q1.X, q1.Y);
            if (expectIntegers)
            {
                m0 = new SKPoint(RoundToScalar(m0.X), RoundToScalar(m0.Y));
                m1 = new SKPoint(RoundToScalar(m1.X), RoundToScalar(m1.Y));
            }
            ConicTo(m0.X, m0.Y, m1.X, m1.Y, w);
            startTheta = endTheta;
        }
        SetLastPoint(x, y);
    }

    /// <summary>SkPath::arcTo(oval, start, sweep, forceMoveTo): start point and end point as Skia places
    /// them (the curve between them is approximated with conics; nothing reads it back).</summary>
    public void OvalArcTo(SKRect oval, float startAngle, float sweepAngle, bool forceMoveTo)
    {
        if (oval.Width < 0 || oval.Height < 0) return;
        if (Verbs.Count == 0) forceMoveTo = true;
        float rx = oval.Width / 2, ry = oval.Height / 2, cx = oval.MidX, cy = oval.MidY;
        SKPoint At(float deg)
        {
            var r = deg * (MathF.PI / 180f);
            return new SKPoint(cx + rx * CosSnapToZero(r), cy + ry * SinSnapToZero(r));
        }
        var start = At(startAngle);
        if (forceMoveTo) MoveTo(start.X, start.Y);
        else if (!TryGetLastPoint(out var last) || !NearlyEqual(last.X, start.X) || !NearlyEqual(last.Y, start.Y)) LineTo(start.X, start.Y);
        if (rx == 0 || ry == 0 || sweepAngle == 0) return;
        var n = Math.Max(1, (int)MathF.Ceiling(MathF.Abs(sweepAngle) / 90f));
        var step = sweepAngle / n;
        for (var i = 0; i < n; i++)
        {
            var a0 = (startAngle + step * i) * (MathF.PI / 180f);
            var a1 = (startAngle + step * (i + 1)) * (MathF.PI / 180f);
            var mid = (a0 + a1) / 2;
            var half = (a1 - a0) / 2;
            var w = MathF.Cos(half);
            var ctrl = new SKPoint(cx + rx * MathF.Cos(mid) / w, cy + ry * MathF.Sin(mid) / w);
            var end = new SKPoint(cx + rx * CosSnapToZero(a1), cy + ry * SinSnapToZero(a1));
            ConicTo(ctrl.X, ctrl.Y, end.X, end.Y, w);
        }
    }

    /// <summary>SkPath::arcTo(x1, y1, x2, y2, radius): the tangent arc (PostScript arct).</summary>
    public void TangentArcTo(float x1, float y1, float x2, float y2, float radius)
    {
        InjectMoveToIfNeeded();
        if (radius == 0) { LineTo(x1, y1); return; }
        TryGetLastPoint(out var start);
        double bx = start.X - x1, by = start.Y - y1, ax = x2 - x1, ay = y2 - y1;
        double lb = Math.Sqrt(bx * bx + by * by), la = Math.Sqrt(ax * ax + ay * ay);
        if (lb == 0 || la == 0) { LineTo(x1, y1); return; }
        bx /= lb; by /= lb; ax /= la; ay /= la;
        var cosh = ax * bx + ay * by;
        var sinh = ax * by - ay * bx;
        if (Math.Abs(sinh) <= 1.0 / (1 << 12)) { LineTo(x1, y1); return; }
        var dist = Math.Abs(radius * (1 - cosh) / sinh);
        var xx = x1 - dist * bx; var yy = y1 - dist * by;
        var ex = x1 + dist * ax; var ey = y1 + dist * ay;
        var w = Math.Sqrt(0.5 + cosh * 0.5);
        LineTo((float)xx, (float)yy);
        ConicTo(x1, y1, (float)ex, (float)ey, (float)w);
    }

    public void AddOval(SKRect r, SKPathDirection dir)
    {
        // four quarter conics from the right-middle point, as SkPath::addOval with start index 1
        const float w = 0.707106781f;
        float l = r.Left, t = r.Top, ri = r.Right, b = r.Bottom, cx = r.MidX, cy = r.MidY;
        MoveTo(ri, cy);
        if (dir == SKPathDirection.Clockwise)
        {
            ConicTo(ri, b, cx, b, w); ConicTo(l, b, l, cy, w); ConicTo(l, t, cx, t, w); ConicTo(ri, t, ri, cy, w);
        }
        else
        {
            ConicTo(ri, t, cx, t, w); ConicTo(l, t, l, cy, w); ConicTo(l, b, cx, b, w); ConicTo(ri, b, ri, cy, w);
        }
        Close();
    }

    public void AddRect(SKRect r, SKPathDirection dir)
    {
        MoveTo(r.Left, r.Top);
        if (dir == SKPathDirection.Clockwise) { LineTo(r.Right, r.Top); LineTo(r.Right, r.Bottom); LineTo(r.Left, r.Bottom); }
        else { LineTo(r.Left, r.Bottom); LineTo(r.Right, r.Bottom); LineTo(r.Right, r.Top); }
        Close();
    }

    public void AddRoundRect(SKRect r, float rx, float ry, SKPathDirection dir)
    {
        if (rx <= 0 || ry <= 0) { AddRect(r, dir); return; }
        rx = MathF.Min(rx, r.Width / 2); ry = MathF.Min(ry, r.Height / 2);
        const float w = 0.707106781f;
        MoveTo(r.Left + rx, r.Top);
        LineTo(r.Right - rx, r.Top); ConicTo(r.Right, r.Top, r.Right, r.Top + ry, w);
        LineTo(r.Right, r.Bottom - ry); ConicTo(r.Right, r.Bottom, r.Right - rx, r.Bottom, w);
        LineTo(r.Left + rx, r.Bottom); ConicTo(r.Left, r.Bottom, r.Left, r.Bottom - ry, w);
        LineTo(r.Left, r.Top + ry); ConicTo(r.Left, r.Top, r.Left + rx, r.Top, w);
        Close();
    }

    // ---------------------------------------------------------------- bounds

    /// <summary>SkPath::getBounds: the bounds of every point (control points included).</summary>
    public SKRect Bounds()
    {
        if (Points.Count == 0) return SKRect.Empty;
        float l = Points[0].X, t = Points[0].Y, r = l, b = t;
        foreach (var p in Points)
        {
            l = MathF.Min(l, p.X); t = MathF.Min(t, p.Y);
            r = MathF.Max(r, p.X); b = MathF.Max(b, p.Y);
        }
        return new SKRect(l, t, r, b);
    }

    /// <summary>SkPath::computeTightBounds (exact port: curve extrema evaluated as Skia does).</summary>
    public SKRect TightBounds()
    {
        if (Verbs.Count == 0) return SKRect.Empty;
        var linesOnly = true;
        foreach (var v in Verbs) if (v is SKPathVerb.Quad or SKPathVerb.Conic or SKPathVerb.Cubic) { linesOnly = false; break; }
        if (linesOnly) return Bounds();

        float minX = Points[0].X, minY = Points[0].Y, maxX = minX, maxY = minY;
        Span<SKPoint> ex = stackalloc SKPoint[5];
        int pi = 0, wi = 0;
        SKPoint last = default;
        foreach (var verb in Verbs)
        {
            var count = 0;
            switch (verb)
            {
                case SKPathVerb.Move:
                    ex[0] = Points[pi]; last = Points[pi]; pi += 1; count = 1; break;
                case SKPathVerb.Line:
                    ex[0] = Points[pi]; last = Points[pi]; pi += 1; count = 1; break;
                case SKPathVerb.Quad:
                    count = QuadExtremas(last, Points[pi], Points[pi + 1], ex); last = Points[pi + 1]; pi += 2; break;
                case SKPathVerb.Conic:
                    count = ConicExtremas(last, Points[pi], Points[pi + 1], Weights[wi++], ex); last = Points[pi + 1]; pi += 2; break;
                case SKPathVerb.Cubic:
                    count = CubicExtremas(last, Points[pi], Points[pi + 1], Points[pi + 2], ex); last = Points[pi + 2]; pi += 3; break;
            }
            for (var i = 0; i < count; i++)
            {
                minX = MathF.Min(minX, ex[i].X); minY = MathF.Min(minY, ex[i].Y);
                maxX = MathF.Max(maxX, ex[i].X); maxY = MathF.Max(maxY, ex[i].Y);
            }
        }
        return new SKRect(minX, minY, maxX, maxY);
    }

    private static int ValidUnitDivide(float numer, float denom, Span<float> ratio)
    {
        if (numer < 0) { numer = -numer; denom = -denom; }
        if (denom == 0 || numer == 0 || numer >= denom) return 0;
        var r = numer / denom;
        if (float.IsNaN(r) || r == 0) return 0;
        ratio[0] = r;
        return 1;
    }

    private static int FindQuadExtrema(float a, float b, float c, Span<float> t) => ValidUnitDivide(a - b, a - b - b + c, t);

    private static int FindUnitQuadRoots(float A, float B, float C, Span<float> roots)
    {
        if (A == 0) return ValidUnitDivide(-C, B, roots);
        var dr = (double)B * B - 4 * (double)A * C;
        if (dr < 0) return 0;
        dr = Math.Sqrt(dr);
        var R = (float)dr;
        if (!float.IsFinite(R)) return 0;
        var Q = B < 0 ? -(B - R) / 2 : -(B + R) / 2;
        var n = ValidUnitDivide(Q, A, roots);
        n += ValidUnitDivide(C, Q, roots[n..]);
        if (n == 2)
        {
            if (roots[0] > roots[1]) (roots[0], roots[1]) = (roots[1], roots[0]);
            else if (roots[0] == roots[1]) n = 1;
        }
        return n;
    }

    private static int FindCubicExtrema(float a, float b, float c, float d, Span<float> t)
    {
        var A = d - a + 3 * (b - c);
        var B = 2 * (a - b - b + c);
        var C = b - a;
        return FindUnitQuadRoots(A, B, C, t);
    }

    private static int QuadExtremas(SKPoint p0, SKPoint p1, SKPoint p2, Span<SKPoint> ex)
    {
        Span<float> ts = stackalloc float[2];
        var n = FindQuadExtrema(p0.X, p1.X, p2.X, ts);
        n += FindQuadExtrema(p0.Y, p1.Y, p2.Y, ts[n..]);
        // SkQuadCoeff: A = P2 - 2 P1 + P0, B = 2 (P1 - P0), C = P0; eval = (A t + B) t + C
        float bx = (p1.X - p0.X) + (p1.X - p0.X), by = (p1.Y - p0.Y) + (p1.Y - p0.Y);
        float ax = p2.X - (p1.X + p1.X) + p0.X, ay = p2.Y - (p1.Y + p1.Y) + p0.Y;
        for (var i = 0; i < n; i++)
        {
            var t = ts[i];
            ex[i] = new SKPoint((ax * t + bx) * t + p0.X, (ay * t + by) * t + p0.Y);
        }
        ex[n] = p2;
        return n + 1;
    }

    private static int ConicExtrema1(float p0, float p1, float p2, float w, Span<float> t)
    {
        var p20 = p2 - p0;
        var p10 = p1 - p0;
        var wp10 = w * p10;
        Span<float> roots = stackalloc float[2];
        var n = FindUnitQuadRoots(w * p20 - p20, p20 - 2 * wp10, wp10, roots);
        if (n == 1) { t[0] = roots[0]; return 1; }
        return 0;
    }

    private static int ConicExtremas(SKPoint p0, SKPoint p1, SKPoint p2, float w, Span<SKPoint> ex)
    {
        Span<float> ts = stackalloc float[2];
        var n = ConicExtrema1(p0.X, p1.X, p2.X, w, ts);
        n += ConicExtrema1(p0.Y, p1.Y, p2.Y, w, ts[n..]);
        // SkConicCoeff
        float p1wx = p1.X * w, p1wy = p1.Y * w;
        float nax = p2.X - (p1wx + p1wx) + p0.X, nay = p2.Y - (p1wy + p1wy) + p0.Y;
        float nbx = (p1wx - p0.X) + (p1wx - p0.X), nby = (p1wy - p0.Y) + (p1wy - p0.Y);
        var db = (w - 1) + (w - 1);
        var da = 0 - db;
        for (var i = 0; i < n; i++)
        {
            var t = ts[i];
            var den = (da * t + db) * t + 1;
            ex[i] = new SKPoint(((nax * t + nbx) * t + p0.X) / den, ((nay * t + nby) * t + p0.Y) / den);
        }
        ex[n] = p2;
        return n + 1;
    }

    private static int CubicExtremas(SKPoint p0, SKPoint p1, SKPoint p2, SKPoint p3, Span<SKPoint> ex)
    {
        Span<float> ts = stackalloc float[4];
        var n = FindCubicExtrema(p0.X, p1.X, p2.X, p3.X, ts);
        n += FindCubicExtrema(p0.Y, p1.Y, p2.Y, p3.Y, ts[n..]);
        // SkCubicCoeff: A = P3 + 3 (P1 - P2) - P0, B = 3 (P2 - 2 P1 + P0), C = 3 (P1 - P0), D = P0
        float ax = p3.X + 3 * (p1.X - p2.X) - p0.X, ay = p3.Y + 3 * (p1.Y - p2.Y) - p0.Y;
        float bx = 3 * (p2.X - (p1.X + p1.X) + p0.X), by = 3 * (p2.Y - (p1.Y + p1.Y) + p0.Y);
        float cx = 3 * (p1.X - p0.X), cy = 3 * (p1.Y - p0.Y);
        for (var i = 0; i < n; i++)
        {
            var t = ts[i];
            ex[i] = new SKPoint(((ax * t + bx) * t + cx) * t + p0.X, ((ay * t + by) * t + cy) * t + p0.Y);
        }
        ex[n] = p3;
        return n + 1;
    }

    // ---------------------------------------------------------------- hit test

    /// <summary>SkPath::contains for the fill type (curves flattened into 64 segments each; lines exact).</summary>
    public bool Contains(float x, float y, SKPathFillType fillType)
    {
        var winding = 0;
        SKPoint start = default, last = default;
        int pi = 0, wi = 0;
        void Edge(SKPoint a, SKPoint b)
        {
            if (a.Y == b.Y) return;
            var dir = 1;
            if (a.Y > b.Y) { (a, b) = (b, a); dir = -1; }
            if (y < a.Y || y >= b.Y) return;
            // the edge crosses the ray from (x, y) towards +x when its intersection lies right of the point
            var cross = (b.X - a.X) * (y - a.Y) - (x - a.X) * (b.Y - a.Y);
            if (cross <= 0) return;
            winding += dir;
        }
        void Curve(Func<float, SKPoint> at)
        {
            var prev = last;
            for (var i = 1; i <= 64; i++) { var p = at(i / 64f); Edge(prev, p); prev = p; }
            last = prev;
        }
        foreach (var verb in Verbs)
        {
            switch (verb)
            {
                case SKPathVerb.Move:
                    if (last != start) Edge(last, start);
                    start = last = Points[pi++]; break;
                case SKPathVerb.Line:
                    Edge(last, Points[pi]); last = Points[pi++]; break;
                case SKPathVerb.Quad:
                {
                    SKPoint a = last, b = Points[pi], c = Points[pi + 1]; pi += 2;
                    Curve(t => new SKPoint((1 - t) * (1 - t) * a.X + 2 * (1 - t) * t * b.X + t * t * c.X, (1 - t) * (1 - t) * a.Y + 2 * (1 - t) * t * b.Y + t * t * c.Y));
                    break;
                }
                case SKPathVerb.Conic:
                {
                    SKPoint a = last, b = Points[pi], c = Points[pi + 1]; var w = Weights[wi++]; pi += 2;
                    Curve(t =>
                    {
                        float k0 = (1 - t) * (1 - t), k1 = 2 * w * (1 - t) * t, k2 = t * t, den = k0 + k1 + k2;
                        return new SKPoint((k0 * a.X + k1 * b.X + k2 * c.X) / den, (k0 * a.Y + k1 * b.Y + k2 * c.Y) / den);
                    });
                    break;
                }
                case SKPathVerb.Cubic:
                {
                    SKPoint a = last, b = Points[pi], c = Points[pi + 1], d = Points[pi + 2]; pi += 3;
                    Curve(t =>
                    {
                        float u = 1 - t;
                        return new SKPoint(u * u * u * a.X + 3 * u * u * t * b.X + 3 * u * t * t * c.X + t * t * t * d.X,
                                           u * u * u * a.Y + 3 * u * u * t * b.Y + 3 * u * t * t * c.Y + t * t * t * d.Y);
                    });
                    break;
                }
                case SKPathVerb.Close:
                    Edge(last, start); last = start; break;
            }
        }
        if (last != start) Edge(last, start);
        var inside = fillType is SKPathFillType.EvenOdd or SKPathFillType.InverseEvenOdd ? (winding & 1) != 0 : winding != 0;
        return fillType is SKPathFillType.InverseWinding or SKPathFillType.InverseEvenOdd ? !inside : inside;
    }

    // ---------------------------------------------------------------- SVG (SkParsePath::FromSVGString)

    /// <summary>Parses SVG path data into this geometry exactly as SkParsePath::FromSVGString; false when invalid.</summary>
    public bool ParseSvg(string data)
    {
        var i = 0;
        var first = new SKPoint(0, 0);
        var c = new SKPoint(0, 0);
        var lastc = new SKPoint(0, 0);
        var points = new SKPoint[3];
        var op = '\0';
        var previousOp = '\0';
        var relative = false;
        for (; ; )
        {
            if (i < 0) return false;
            i = SkipWs(data, i);
            if (i >= data.Length) break;
            var ch = data[i];
            if (char.IsAsciiDigit(ch) || ch == '-' || ch == '+' || ch == '.')
            {
                if (op == '\0') return false;
            }
            else if (IsSep(ch))
            {
                i = SkipSep(data, i);
            }
            else
            {
                op = ch;
                relative = false;
                if (char.IsAsciiLetterLower(op)) { op = char.ToUpperInvariant(op); relative = true; }
                i++;
                i = SkipSep(data, i);
            }
            switch (op)
            {
                case 'M':
                    i = FindPoints(data, i, points, 0, 1, relative, c);
                    MoveTo(points[0].X, points[0].Y);
                    previousOp = '\0';
                    op = 'L';
                    c = points[0];
                    break;
                case 'L':
                    i = FindPoints(data, i, points, 0, 1, relative, c);
                    LineTo(points[0].X, points[0].Y);
                    c = points[0];
                    break;
                case 'H':
                {
                    i = FindScalar(data, i, out var x, relative, c.X);
                    LineTo(x, c.Y);
                    c = new SKPoint(x, c.Y);
                    break;
                }
                case 'V':
                {
                    i = FindScalar(data, i, out var y, relative, c.Y);
                    LineTo(c.X, y);
                    c = new SKPoint(c.X, y);
                    break;
                }
                case 'C':
                    i = FindPoints(data, i, points, 0, 3, relative, c);
                    CubicTo(points[0].X, points[0].Y, points[1].X, points[1].Y, points[2].X, points[2].Y);
                    lastc = points[1];
                    c = points[2];
                    break;
                case 'S':
                    i = FindPoints(data, i, points, 1, 2, relative, c);
                    points[0] = c;
                    if (previousOp is 'C' or 'S')
                        points[0] = new SKPoint(points[0].X - (lastc.X - c.X), points[0].Y - (lastc.Y - c.Y));
                    CubicTo(points[0].X, points[0].Y, points[1].X, points[1].Y, points[2].X, points[2].Y);
                    lastc = points[1];
                    c = points[2];
                    break;
                case 'Q':
                    i = FindPoints(data, i, points, 0, 2, relative, c);
                    QuadTo(points[0].X, points[0].Y, points[1].X, points[1].Y);
                    lastc = points[0];
                    c = points[1];
                    break;
                case 'T':
                    i = FindPoints(data, i, points, 1, 1, relative, c);
                    points[0] = c;
                    if (previousOp is 'Q' or 'T')
                        points[0] = new SKPoint(points[0].X - (lastc.X - c.X), points[0].Y - (lastc.Y - c.Y));
                    QuadTo(points[0].X, points[0].Y, points[1].X, points[1].Y);
                    lastc = points[0];
                    c = points[1];
                    break;
                case 'A':
                {
                    var radii = new SKPoint[1];
                    if ((i = FindPoints(data, i, radii, 0, 1, false, default)) >= 0
                        && (i = SkipSep(data, i)) >= 0
                        && (i = FindScalar(data, i, out var angle, false, 0)) >= 0
                        && (i = SkipSep(data, i)) >= 0
                        && (i = FindFlag(data, i, out var largeArc)) >= 0
                        && (i = SkipSep(data, i)) >= 0
                        && (i = FindFlag(data, i, out var sweep)) >= 0
                        && (i = SkipSep(data, i)) >= 0
                        && (i = FindPoints(data, i, points, 0, 1, relative, c)) >= 0)
                    {
                        SvgArcTo(radii[0].X, radii[0].Y, angle, largeArc ? SKPathArcSize.Large : SKPathArcSize.Small,
                            sweep ? SKPathDirection.Clockwise : SKPathDirection.CounterClockwise, points[0].X, points[0].Y);
                        TryGetLastPoint(out c);
                    }
                    break;
                }
                case 'Z':
                    Close();
                    c = first;
                    break;
                case '~':
                {
                    var args = new SKPoint[2];
                    i = FindPoints(data, i, args, 0, 2, false, default);
                    MoveTo(args[0].X, args[0].Y);
                    LineTo(args[1].X, args[1].Y);
                    break;
                }
                default:
                    return false;
            }
            if (previousOp == '\0') first = c;
            previousOp = op;
        }
        return true;
    }

    private static bool IsWs(char c) => c >= 1 && c <= 32;
    private static bool IsSep(char c) => IsWs(c) || c == ',';

    private static int SkipWs(string s, int i)
    {
        if (i < 0) return i;
        while (i < s.Length && IsWs(s[i])) i++;
        return i;
    }

    private static int SkipSep(string s, int i)
    {
        if (i < 0) return i;
        while (i < s.Length && IsSep(s[i])) i++;
        return i;
    }

    /// <summary>SkParse::FindScalar: strtod after skipping whitespace, cast to float; -1 when nothing parsed.</summary>
    private static int ParseScalar(string s, int i, out float value)
    {
        value = 0;
        if (i < 0) return -1;
        i = SkipWs(s, i);
        var start = i;
        var j = i;
        if (j < s.Length && (s[j] == '+' || s[j] == '-')) j++;
        var digits = 0;
        while (j < s.Length && char.IsAsciiDigit(s[j])) { j++; digits++; }
        if (j < s.Length && s[j] == '.')
        {
            j++;
            while (j < s.Length && char.IsAsciiDigit(s[j])) { j++; digits++; }
        }
        if (digits == 0) return -1;
        if (j < s.Length && (s[j] == 'e' || s[j] == 'E'))
        {
            var k = j + 1;
            if (k < s.Length && (s[k] == '+' || s[k] == '-')) k++;
            var ed = 0;
            while (k < s.Length && char.IsAsciiDigit(s[k])) { k++; ed++; }
            if (ed > 0) j = k;
        }
        value = (float)double.Parse(s.AsSpan(start, j - start), System.Globalization.NumberStyles.Float, System.Globalization.CultureInfo.InvariantCulture);
        return j;
    }

    private static int FindScalar(string s, int i, out float value, bool isRelative, float relative)
    {
        i = ParseScalar(s, i, out value);
        if (i < 0) return -1;
        if (isRelative) value += relative;
        return SkipSep(s, i);
    }

    private static int FindPoints(string s, int i, SKPoint[] value, int offset, int count, bool isRelative, SKPoint relative)
    {
        // SkParse::FindScalars(str, &value[offset].fX, count * 2): scalars separated by skip_sep
        var n = count * 2;
        var scalars = new float[n];
        for (var k = 0; ;)
        {
            i = ParseScalar(s, i, out scalars[k]);
            if (--n == 0 || i < 0) break;
            i = SkipSep(s, i);
            k++;
        }
        for (var k = 0; k < count; k++)
        {
            var x = scalars[2 * k];
            var y = scalars[2 * k + 1];
            if (isRelative) { x += relative.X; y += relative.Y; }
            value[offset + k] = new SKPoint(x, y);
        }
        return i;
    }

    private static int FindFlag(string s, int i, out bool value)
    {
        value = false;
        i = SkipWs(s, i);
        if (i < 0 || i >= s.Length) return -1;
        if (s[i] != '0' && s[i] != '1') return -1;
        value = s[i] != '0';
        return SkipSep(s, i + 1);
    }

    // ---------------------------------------------------------------- scalar helpers (SkScalar.h)

    private const float NearlyZeroTolerance = 1f / (1 << 12);
    internal static bool NearlyZero(float x) => MathF.Abs(x) <= NearlyZeroTolerance;
    internal static bool NearlyEqual(float a, float b) => MathF.Abs(a - b) <= NearlyZeroTolerance;
    internal static float SinSnapToZero(float r) { var v = MathF.Sin(r); return NearlyZero(v) ? 0 : v; }
    internal static float CosSnapToZero(float r) { var v = MathF.Cos(r); return NearlyZero(v) ? 0 : v; }

    internal static (float Sin, float Cos) SinCosSnapToZero(float r)
    {
        var (s, c) = ShimMath.SinCos(r);
        return (NearlyZero(s) ? 0 : s, NearlyZero(c) ? 0 : c);
    }
    private static float RoundToScalar(float x) => MathF.Floor(x + 0.5f);

    /// <summary>The affine SkMatrix operations the SVG arc uses (setRotate, setScale, preConcat, preScale, mapPoints).</summary>
    private readonly record struct Affine(float Sx, float Kx, float Tx, float Ky, float Sy, float Ty)
    {
        public static Affine Rotate(float degrees)
        {
            var rad = degrees * (3.14159265f / 180);
            var (s, c) = SinCosSnapToZero(rad);
            return new Affine(c, -s, 0, s, c, 0);
        }

        public static Affine Scale(float sx, float sy) => new(sx, 0, 0, 0, sy, 0);

        private bool IsIdentity => Sx == 1 && Kx == 0 && Tx == 0 && Ky == 0 && Sy == 1 && Ty == 0;
        private bool ScaleTranslateOnly => Kx == 0 && Ky == 0;

        private static float MulAddMul(float a, float b, float c, float d) => (float)((double)a * b + (double)c * d);

        /// <summary>SkMatrix::preConcat: this * m.</summary>
        public Affine PreConcat(Affine m)
        {
            if (m.IsIdentity) return this;
            if (IsIdentity) return m;
            if (ScaleTranslateOnly && m.ScaleTranslateOnly)
                return new Affine(Sx * m.Sx, 0, Sx * m.Tx + Tx, 0, Sy * m.Sy, Sy * m.Ty + Ty);
            return new Affine(
                MulAddMul(Sx, m.Sx, Kx, m.Ky), MulAddMul(Sx, m.Kx, Kx, m.Sy), MulAddMul(Sx, m.Tx, Kx, m.Ty) + Tx,
                MulAddMul(Ky, m.Sx, Sy, m.Ky), MulAddMul(Ky, m.Kx, Sy, m.Sy), MulAddMul(Ky, m.Tx, Sy, m.Ty) + Ty);
        }

        /// <summary>SkMatrix::preScale.</summary>
        public Affine PreScale(float sx, float sy) =>
            sx == 1 && sy == 1 ? this : new Affine(Sx * sx, Kx * sy, Tx, Ky * sx, Sy * sy, Ty);

        /// <summary>SkMatrix::mapPoints (scale/translate or affine proc).</summary>
        public SKPoint Map(float x, float y) =>
            ScaleTranslateOnly
                ? new SKPoint(x * Sx + Tx, y * Sy + Ty)
                : new SKPoint(x * Sx + y * Kx + Tx, x * Ky + y * Sy + Ty);
    }
}
