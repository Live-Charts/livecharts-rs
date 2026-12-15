namespace LiveChartsRs.Win2D;

/// <summary>
/// An SkPath rebuilt from the calls a buffer's Path op recorded (spec/BUFFER.md, "Path verbs"): verbs, points and
/// conic weights, with SkPath's contour rules (the injected moveTo after a close, the last point for relative
/// verbs), its three arcTo forms, the add-shape verbs and SVG path data (SkParsePath). Ported from the web package's
/// painter (packages/livecharts-web/src/painter.js, SkPathModel), which follows Skia m88. Platform-neutral: the
/// Win2D painter turns it into a CanvasGeometry.
/// </summary>
internal sealed class SkPath
{
    public const byte Move = 0, Line = 1, Quad = 2, Conic = 3, Cubic = 4, Close = 5;

    private const float NearlyZeroValue = 1f / 4096; // SK_ScalarNearlyZero
    private const float Root2Over2 = 0.707106781f;    // SK_ScalarRoot2Over2

    public readonly List<byte> Verbs = [];
    public readonly List<float> Points = []; // x, y pairs
    public readonly List<float> Weights = []; // one per conic
    private int _lastMoveTo = ~0; // fLastMoveToIndex: ~index after a close (the next verb injects a moveTo there)

    public bool IsEmpty => Verbs.Count == 0;

    private static bool NearlyZero(float x) => MathF.Abs(x) <= NearlyZeroValue;
    private static bool NearlyEqual(float a, float b) => MathF.Abs(a - b) <= NearlyZeroValue;
    private static float SinSnap(float r) { var v = MathF.Sin(r); return NearlyZero(v) ? 0 : v; }
    private static float CosSnap(float r) { var v = MathF.Cos(r); return NearlyZero(v) ? 0 : v; }

    public void Reset()
    {
        Verbs.Clear();
        Points.Clear();
        Weights.Clear();
        _lastMoveTo = ~0;
    }

    /// <summary>SkPath::getLastPt: the last stored point, (0, 0) when empty.</summary>
    public (float X, float Y) LastPoint() => Points.Count > 0 ? (Points[^2], Points[^1]) : (0, 0);

    private void SetLastPoint(float x, float y)
    {
        if (Points.Count == 0) MoveTo(x, y);
        else
        {
            Points[^2] = x;
            Points[^1] = y;
        }
    }

    public void MoveTo(float x, float y)
    {
        _lastMoveTo = Points.Count >> 1;
        Verbs.Add(Move);
        Points.Add(x);
        Points.Add(y);
    }

    private void InjectMoveToIfNeeded()
    {
        if (_lastMoveTo >= 0) return;
        float x = 0, y = 0;
        if (Verbs.Count > 0)
        {
            var i = ~_lastMoveTo;
            x = Points[2 * i];
            y = Points[2 * i + 1];
        }
        MoveTo(x, y);
    }

    public void LineTo(float x, float y)
    {
        InjectMoveToIfNeeded();
        Verbs.Add(Line);
        Points.Add(x);
        Points.Add(y);
    }

    public void QuadTo(float x1, float y1, float x2, float y2)
    {
        InjectMoveToIfNeeded();
        Verbs.Add(Quad);
        Points.Add(x1); Points.Add(y1); Points.Add(x2); Points.Add(y2);
    }

    /// <summary>SkPath::conicTo: w &lt;= 0 (or NaN) is a line, infinite two lines, 1 a quad.</summary>
    public void ConicTo(float x1, float y1, float x2, float y2, float w)
    {
        if (!(w > 0)) { LineTo(x2, y2); return; }
        if (!float.IsFinite(w)) { LineTo(x1, y1); LineTo(x2, y2); return; }
        if (w == 1) { QuadTo(x1, y1, x2, y2); return; }
        InjectMoveToIfNeeded();
        Verbs.Add(Conic);
        Points.Add(x1); Points.Add(y1); Points.Add(x2); Points.Add(y2);
        Weights.Add(w);
    }

    public void CubicTo(float x1, float y1, float x2, float y2, float x3, float y3)
    {
        InjectMoveToIfNeeded();
        Verbs.Add(Cubic);
        Points.Add(x1); Points.Add(y1); Points.Add(x2); Points.Add(y2); Points.Add(x3); Points.Add(y3);
    }

    public void ClosePath()
    {
        if (Verbs.Count > 0 && Verbs[^1] != Close) Verbs.Add(Close);
        if (_lastMoveTo >= 0) _lastMoveTo = ~_lastMoveTo;
    }

    public void RMoveTo(float dx, float dy)
    {
        var (x, y) = LastPoint();
        MoveTo(x + dx, y + dy);
    }

    public void RLineTo(float dx, float dy)
    {
        InjectMoveToIfNeeded();
        var (x, y) = LastPoint();
        LineTo(x + dx, y + dy);
    }

    public void RQuadTo(float a, float b, float c, float d)
    {
        InjectMoveToIfNeeded();
        var (x, y) = LastPoint();
        QuadTo(x + a, y + b, x + c, y + d);
    }

    public void RCubicTo(float a, float b, float c, float d, float e, float f)
    {
        InjectMoveToIfNeeded();
        var (x, y) = LastPoint();
        CubicTo(x + a, y + b, x + c, y + d, x + e, y + f);
    }

    /// <summary>SkPath::addPath(src, kAppend_AddPathMode).</summary>
    public void AddPath(SkPath src)
    {
        if (src.Verbs.Count == 0) return;
        var b = Points.Count >> 1;
        Verbs.AddRange(src.Verbs);
        Points.AddRange(src.Points);
        Weights.AddRange(src.Weights);
        var idx = src._lastMoveTo + b;
        _lastMoveTo = src._lastMoveTo >= 0 || idx < 0 ? idx : ~idx;
    }

    /// <summary>SkPath::arcTo(oval, startAngle, sweepAngle, forceMoveTo), with Skia's unit-vector arc.</summary>
    public void ArcToOval(float l, float t, float r, float b, float startAngle, float sweepAngle, bool forceMoveTo)
    {
        float w = r - l, h = b - t;
        if (w < 0 || h < 0) return;
        if (Verbs.Count == 0) forceMoveTo = true;
        float cx = (l + r) * 0.5f, cy = (t + b) * 0.5f;
        void Add(float x, float y)
        {
            if (forceMoveTo) MoveTo(x, y);
            else if (Points.Count == 0 || !NearlyEqual(Points[^2], x) || !NearlyEqual(Points[^1], y)) LineTo(x, y);
        }
        if (sweepAngle == 0 && (startAngle == 0 || startAngle == 360)) { Add(r, cy); return; }
        if (w == 0 && h == 0) { Add(r, t); return; }
        var startRad = startAngle * (MathF.PI / 180);
        var stopRad = (startAngle + sweepAngle) * (MathF.PI / 180);
        float sx = CosSnap(startRad), sy = SinSnap(startRad);
        float ex = CosSnap(stopRad), ey = SinSnap(stopRad);
        if (sx == ex && sy == ey)
        {
            var sw = MathF.Abs(sweepAngle);
            if (sw < 360 && sw > 359)
            {
                var delta = MathF.Sign(sweepAngle) / 512f;
                do
                {
                    stopRad -= delta;
                    ex = CosSnap(stopRad);
                    ey = SinSnap(stopRad);
                } while (sx == ex && sy == ey);
            }
        }
        var cw = sweepAngle > 0;
        float rx = w / 2, ry = h / 2;
        if (sx == ex && sy == ey)
        {
            var end = (startAngle + sweepAngle) * (MathF.PI / 180);
            Add(cx + rx * MathF.Cos(end), cy + ry * MathF.Sin(end));
            return;
        }
        var conics = BuildUnitArc(sx, sy, ex, ey, cw);
        if (conics is null) { Add(cx + rx * ex, cy + ry * ey); return; }
        Add(cx + rx * conics[0], cy + ry * conics[1]);
        for (var i = 0; i < conics.Count; i += 7)
            ConicTo(cx + rx * conics[i + 2], cy + ry * conics[i + 3], cx + rx * conics[i + 4], cy + ry * conics[i + 5], conics[i + 6]);
    }

    /// <summary>SkPath::addArc(oval, startAngle, sweepAngle): a full sweep from a quadrant start is an oval.</summary>
    public void AddArc(float l, float t, float r, float b, float startAngle, float sweepAngle)
    {
        if (!(r > l && b > t) || sweepAngle == 0) return;
        if (sweepAngle >= 360 || sweepAngle <= -360)
        {
            var s90 = startAngle / 90;
            var s90i = MathF.Floor(s90 + 0.5f);
            if (NearlyEqual(s90 - s90i, 0))
            {
                var startIndex = (int)((s90i + 1) % 4);
                if (startIndex < 0) startIndex += 4;
                AddOval(l, t, r, b, sweepAngle > 0 ? 0 : 1, startIndex);
                return;
            }
        }
        ArcToOval(l, t, r, b, startAngle, sweepAngle, true);
    }

    /// <summary>SkPath::arcTo(x1, y1, x2, y2, radius): the PostScript arct tangent arc.</summary>
    public void ArcToTangent(float x1, float y1, float x2, float y2, float radius)
    {
        InjectMoveToIfNeeded();
        if (radius == 0) { LineTo(x1, y1); return; }
        var (px, py) = LastPoint();
        double bx = x1 - px, by = y1 - py, ax = x2 - x1, ay = y2 - y1;
        double lb = Math.Sqrt(bx * bx + by * by), la = Math.Sqrt(ax * ax + ay * ay);
        bx /= lb; by /= lb; ax /= la; ay /= la;
        var cosh = bx * ax + by * ay;
        var sinh = bx * ay - by * ax;
        if (!double.IsFinite(bx) || !double.IsFinite(by) || !double.IsFinite(ax) || !double.IsFinite(ay) || NearlyZero((float)sinh))
        {
            LineTo(x1, y1);
            return;
        }
        var dist = MathF.Abs((float)(radius * (1 - cosh) / sinh));
        LineTo(x1 - dist * (float)bx, y1 - dist * (float)by);
        var weight = MathF.Sqrt((float)(0.5 + cosh * 0.5));
        ConicTo(x1, y1, x1 + (float)ax * dist, y1 + (float)ay * dist, weight);
    }

    /// <summary>SkMatrix::setRotate(degrees)'s linear part [a b c d] (sin and cos snapped to zero).</summary>
    private static (float A, float B, float C, float D) Rotation(float degrees)
    {
        var rad = degrees * (3.14159265f / 180);
        float s = SinSnap(rad), c = CosSnap(rad);
        return (c, s, -s, c);
    }

    /// <summary>SkPath::arcTo(rx, ry, xAxisRotate, largeArc, sweep, x, y): the SVG arc as conics (Skia m88).</summary>
    public void ArcToSvg(float rx, float ry, float angle, int large, int sweep, float x, float y)
    {
        InjectMoveToIfNeeded();
        var (p0x, p0y) = LastPoint();
        if (rx == 0 || ry == 0 || (p0x == x && p0y == y)) { LineTo(x, y); return; }
        rx = MathF.Abs(rx);
        ry = MathF.Abs(ry);
        float midX = (p0x - x) * 0.5f, midY = (p0y - y) * 0.5f;
        var rot = Rotation(-angle);
        float tmx = rot.A * midX + rot.C * midY, tmy = rot.B * midX + rot.D * midY;
        var radiiScale = tmx * tmx / (rx * rx) + tmy * tmy / (ry * ry);
        if (radiiScale > 1)
        {
            var s = MathF.Sqrt(radiiScale);
            rx *= s;
            ry *= s;
        }
        float sxi = 1 / rx, syi = 1 / ry;
        float a = rot.A * sxi, bb = rot.B * syi, c = rot.C * sxi, d = rot.D * syi;
        float u0x = a * p0x + c * p0y, u0y = bb * p0x + d * p0y;
        float u1x = a * x + c * y, u1y = bb * x + d * y;
        float dx = u1x - u0x, dy = u1y - u0y;
        var dd = dx * dx + dy * dy;
        var scale = MathF.Sqrt(MathF.Max(1 / dd - 0.25f, 0));
        if ((sweep == 1) != (large == 1)) scale = -scale;
        dx *= scale;
        dy *= scale;
        float cx = (u0x + u1x) * 0.5f - dy, cy = (u0y + u1y) * 0.5f + dx;
        var theta1 = MathF.Atan2(u0y - cy, u0x - cx);
        var theta2 = MathF.Atan2(u1y - cy, u1x - cx);
        var thetaArc = theta2 - theta1;
        const float Pi = 3.14159265f;
        if (thetaArc < 0 && sweep == 0) thetaArc += Pi * 2;
        else if (thetaArc > 0 && sweep != 0) thetaArc -= Pi * 2;
        if (MathF.Abs(thetaArc) < Pi / 1e6f) { LineTo(x, y); return; }
        rot = Rotation(angle);
        float ma = rot.A * rx, mb = rot.B * rx, mc = rot.C * ry, md = rot.D * ry;
        var segments = (int)MathF.Ceiling(MathF.Abs(thetaArc / (2 * Pi / 3)));
        var thetaWidth = thetaArc / segments;
        var t = MathF.Tan(0.5f * thetaWidth);
        if (!float.IsFinite(t)) return;
        var start = theta1;
        var w = MathF.Sqrt(0.5f + MathF.Cos(thetaWidth) * 0.5f);
        static bool IsInt(float v) => v == MathF.Floor(v);
        var expectIntegers = NearlyZero(Pi / 2 - MathF.Abs(thetaWidth)) && IsInt(rx) && IsInt(ry) && IsInt(x) && IsInt(y);
        for (var i = 0; i < segments; i++)
        {
            var end = start + thetaWidth;
            float se = SinSnap(end), ce = CosSnap(end);
            float q1x = ce + cx, q1y = se + cy;
            float q0x = q1x + t * se, q0y = q1y - t * ce;
            float m0x = ma * q0x + mc * q0y, m0y = mb * q0x + md * q0y;
            float m1x = ma * q1x + mc * q1y, m1y = mb * q1x + md * q1y;
            if (expectIntegers)
            {
                m0x = MathF.Floor(m0x + 0.5f); m0y = MathF.Floor(m0y + 0.5f);
                m1x = MathF.Floor(m1x + 0.5f); m1y = MathF.Floor(m1y + 0.5f);
            }
            ConicTo(m0x, m0y, m1x, m1y, w);
            start = end;
        }
        SetLastPoint(x, y);
    }

    /// <summary>SkPath::addRect(rect, dir, startIndex).</summary>
    public void AddRect(float l, float t, float r, float b, int dir, int start = 0)
    {
        Span<float> p = [l, t, r, t, r, b, l, b];
        MoveTo(p[2 * start], p[2 * start + 1]);
        for (var k = 1; k < 4; k++)
        {
            var i = dir == 0 ? (start + k) % 4 : (start - k + 4) % 4;
            LineTo(p[2 * i], p[2 * i + 1]);
        }
        ClosePath();
    }

    /// <summary>SkPath::addOval(oval, dir, startIndex): four quarter conics (weight sqrt(2)/2).</summary>
    public void AddOval(float l, float t, float r, float b, int dir, int start = 1)
    {
        float cx = (l + r) * 0.5f, cy = (t + b) * 0.5f;
        Span<float> ov = [cx, t, r, cy, cx, b, l, cy];
        Span<float> rc = [l, t, r, t, r, b, l, b];
        var step = dir == 0 ? 1 : 3;
        int oi = start, ri = start + (dir == 0 ? 0 : 1);
        MoveTo(ov[2 * oi], ov[2 * oi + 1]);
        for (var k = 0; k < 4; k++)
        {
            ri = (ri + step) % 4;
            oi = (oi + step) % 4;
            ConicTo(rc[2 * ri], rc[2 * ri + 1], ov[2 * oi], ov[2 * oi + 1], Root2Over2);
        }
        ClosePath();
    }

    public void AddCircle(float cx, float cy, float r, int dir)
    {
        if (r > 0) AddOval(cx - r, cy - r, cx + r, cy + r, dir);
    }

    /// <summary>SkRRect::setRectXY: the sorted rect, radii scaled down to fit, and its type.</summary>
    public static (RRectType Type, float L, float T, float R, float B, float Rx, float Ry) RRect(float l, float t, float r, float b, float rx, float ry)
    {
        float L = MathF.Min(l, r), R = MathF.Max(l, r), T = MathF.Min(t, b), B = MathF.Max(t, b);
        float w = R - L, h = B - T;
        if (!(w > 0 && h > 0)) return (RRectType.Empty, L, T, R, B, 0, 0);
        if (!float.IsFinite(rx) || !float.IsFinite(ry)) rx = ry = 0;
        if (w < rx + rx || h < ry + ry)
        {
            var s = MathF.Min(w / (rx + rx), h / (ry + ry));
            rx *= s;
            ry *= s;
        }
        if (rx <= 0 || ry <= 0) return (RRectType.Rect, L, T, R, B, 0, 0);
        return (rx >= w / 2 && ry >= h / 2 ? RRectType.Oval : RRectType.Simple, L, T, R, B, rx, ry);
    }

    /// <summary>SkPath::addRoundRect(rect, rx, ry, dir) = SkRRect::setRectXY + SkPath::addRRect (start 6 CW, 7 CCW).</summary>
    public void AddRoundRect(float l, float t, float r, float b, float rx, float ry, int dir)
    {
        if (rx < 0 || ry < 0) return;
        var rr = RRect(l, t, r, b, rx, ry);
        var start = dir == 0 ? 6 : 7;
        if (rr.Type is RRectType.Rect or RRectType.Empty) { AddRect(rr.L, rr.T, rr.R, rr.B, dir, (start + 1) >> 1); return; }
        if (rr.Type == RRectType.Oval) { AddOval(rr.L, rr.T, rr.R, rr.B, dir, start >> 1); return; }
        float L = rr.L, T = rr.T, R = rr.R, B = rr.B, X = rr.Rx, Y = rr.Ry;
        float[] pts = [L + X, T, R - X, T, R, T + Y, R, B - Y, R - X, B, L + X, B, L, B - Y, L, T + Y];
        float[] rc = [L, T, R, T, R, B, L, B];
        int step8 = dir == 0 ? 1 : 7, step4 = dir == 0 ? 1 : 3;
        int pi = start, ri = (start >> 1) + (dir == 0 ? 0 : 1);
        var startsWithConic = ((start & 1) == 1) == (dir == 0);
        MoveTo(pts[2 * pi], pts[2 * pi + 1]);
        void NextLine()
        {
            pi = (pi + step8) % 8;
            LineTo(pts[2 * pi], pts[2 * pi + 1]);
        }
        void NextConic()
        {
            ri = (ri + step4) % 4;
            pi = (pi + step8) % 8;
            ConicTo(rc[2 * ri], rc[2 * ri + 1], pts[2 * pi], pts[2 * pi + 1], Root2Over2);
        }
        if (startsWithConic)
        {
            for (var i = 0; i < 3; i++) { NextConic(); NextLine(); }
            NextConic();
        }
        else
        {
            for (var i = 0; i < 4; i++) { NextLine(); NextConic(); }
        }
        ClosePath();
    }

    /// <summary>
    /// SkConic::BuildUnitArc: the arc on the unit circle from vector (sx, sy) to (ex, ey) in the given direction as
    /// up to 5 conics, flattened [p0x p0y p1x p1y p2x p2y w ...]; null when the vectors coincide.
    /// </summary>
    private static List<float>? BuildUnitArc(float sx, float sy, float ex, float ey, bool cw)
    {
        var x = sx * ex + sy * ey;
        var y = sx * ey - sy * ex;
        var absY = MathF.Abs(y);
        if (absY <= NearlyZeroValue && x > 0 && ((y >= 0 && cw) || (y <= 0 && !cw))) return null;
        if (!cw) y = -y;
        var quadrant = 0;
        if (y == 0) quadrant = 2;
        else if (x == 0) quadrant = y > 0 ? 1 : 3;
        else
        {
            if (y < 0) quadrant += 2;
            if ((x < 0) != (y < 0)) quadrant += 1;
        }
        ReadOnlySpan<float> q = [1, 0, 1, 1, 0, 1, -1, 1, -1, 0, -1, -1, 0, -1, 1, -1, 1, 0];
        var output = new List<float>(35);
        for (var i = 0; i < quadrant; i++)
        {
            output.Add(q[4 * i]); output.Add(q[4 * i + 1]); output.Add(q[4 * i + 2]);
            output.Add(q[4 * i + 3]); output.Add(q[4 * i + 4]); output.Add(q[4 * i + 5]);
            output.Add(Root2Over2);
        }
        float lqx = q[4 * quadrant], lqy = q[4 * quadrant + 1];
        var dot = lqx * x + lqy * y;
        if (dot < 1)
        {
            float ox = lqx + x, oy = lqy + y;
            var cosThetaOver2 = MathF.Sqrt((1 + dot) / 2);
            var len = MathF.Sqrt(ox * ox + oy * oy);
            var want = 1 / cosThetaOver2;
            ox = ox * want / len;
            oy = oy * want / len;
            if (!(NearlyZero(lqx - ox) && NearlyZero(lqy - oy)))
            {
                output.Add(lqx); output.Add(lqy); output.Add(ox); output.Add(oy); output.Add(x); output.Add(y);
                output.Add(cosThetaOver2);
            }
        }
        var ys = cw ? 1 : -1;
        for (var i = 0; i < output.Count; i += 7)
        {
            for (var k = 0; k < 6; k += 2)
            {
                float px = output[i + k], py = output[i + k + 1] * ys;
                output[i + k] = sx * px - sy * py;
                output[i + k + 1] = sy * px + sx * py;
            }
        }
        return output;
    }

    // ------------------------------------------------------------------------------------- SVG path data

    /// <summary>Parses SVG path data as Skia does (SkParsePath::FromSVGString); null when it is invalid.</summary>
    public static SkPath? ParseSvg(string s)
    {
        var p = new SkPath();
        var n = s.Length;
        static bool IsWs(char c) => c >= 1 && c <= 32;
        static bool IsDigit(char c) => c >= '0' && c <= '9';
        int SkipWs(int i) { if (i < 0) return i; while (i < n && IsWs(s[i])) i++; return i; }
        int SkipSep(int i) { if (i < 0) return i; while (i < n && (IsWs(s[i]) || s[i] == ',')) i++; return i; }
        int Scalar(int i, out float v)
        {
            v = 0;
            if (i < 0) return -1;
            i = SkipWs(i);
            int st = i, j = i, digits = 0;
            if (j < n && (s[j] == '+' || s[j] == '-')) j++;
            while (j < n && IsDigit(s[j])) { j++; digits++; }
            if (j < n && s[j] == '.') { j++; while (j < n && IsDigit(s[j])) { j++; digits++; } }
            if (digits == 0) return -1;
            if (j < n && (s[j] == 'e' || s[j] == 'E'))
            {
                int k = j + 1, ed = 0;
                if (k < n && (s[k] == '+' || s[k] == '-')) k++;
                while (k < n && IsDigit(s[k])) { k++; ed++; }
                if (ed > 0) j = k;
            }
            v = (float)double.Parse(s.AsSpan(st, j - st), System.Globalization.NumberStyles.Float, System.Globalization.CultureInfo.InvariantCulture);
            return j;
        }
        int FindScalar(int i, bool rel, float b, out float v)
        {
            i = Scalar(i, out v);
            if (i < 0) return -1;
            if (rel) v += b;
            return SkipSep(i);
        }
        int FindPoints(int i, int count, bool rel, float cx, float cy, Span<float> pts)
        {
            pts.Clear();
            for (int k = 0, left = count * 2; ; k++)
            {
                i = Scalar(i, out var v);
                pts[k] = v;
                if (--left == 0 || i < 0) break;
                i = SkipSep(i);
            }
            if (rel)
                for (var k = 0; k < count; k++) { pts[2 * k] += cx; pts[2 * k + 1] += cy; }
            return i;
        }
        int FindFlag(int i, out bool flag)
        {
            flag = false;
            i = SkipWs(i);
            if (i < 0 || i >= n || (s[i] != '0' && s[i] != '1')) return -1;
            flag = s[i] != '0';
            return SkipSep(i + 1);
        }
        var index = 0;
        char op = '\0', prev = '\0';
        var rel = false;
        float cX = 0, cY = 0, firstX = 0, firstY = 0, lastcX = 0, lastcY = 0;
        Span<float> pt = stackalloc float[6];
        while (true)
        {
            if (index < 0) return null;
            index = SkipWs(index);
            if (index >= n) break;
            var ch = s[index];
            if (IsDigit(ch) || ch == '-' || ch == '+' || ch == '.')
            {
                if (op == '\0') return null;
            }
            else if (IsWs(ch) || ch == ',')
            {
                index = SkipSep(index);
            }
            else
            {
                op = ch;
                rel = false;
                if (op >= 'a' && op <= 'z')
                {
                    op = char.ToUpperInvariant(op);
                    rel = true;
                }
                index = SkipSep(index + 1);
            }
            switch (op)
            {
                case 'M':
                    index = FindPoints(index, 1, rel, cX, cY, pt);
                    p.MoveTo(pt[0], pt[1]);
                    prev = '\0';
                    op = 'L';
                    (cX, cY) = (pt[0], pt[1]);
                    break;
                case 'L':
                    index = FindPoints(index, 1, rel, cX, cY, pt);
                    p.LineTo(pt[0], pt[1]);
                    (cX, cY) = (pt[0], pt[1]);
                    break;
                case 'H':
                {
                    index = FindScalar(index, rel, cX, out var x);
                    p.LineTo(x, cY);
                    cX = x;
                    break;
                }
                case 'V':
                {
                    index = FindScalar(index, rel, cY, out var y);
                    p.LineTo(cX, y);
                    cY = y;
                    break;
                }
                case 'C':
                    index = FindPoints(index, 3, rel, cX, cY, pt);
                    p.CubicTo(pt[0], pt[1], pt[2], pt[3], pt[4], pt[5]);
                    (lastcX, lastcY) = (pt[2], pt[3]);
                    (cX, cY) = (pt[4], pt[5]);
                    break;
                case 'S':
                {
                    index = FindPoints(index, 2, rel, cX, cY, pt);
                    float p0x = cX, p0y = cY;
                    if (prev is 'C' or 'S') { p0x = cX - (lastcX - cX); p0y = cY - (lastcY - cY); }
                    p.CubicTo(p0x, p0y, pt[0], pt[1], pt[2], pt[3]);
                    (lastcX, lastcY) = (pt[0], pt[1]);
                    (cX, cY) = (pt[2], pt[3]);
                    break;
                }
                case 'Q':
                    index = FindPoints(index, 2, rel, cX, cY, pt);
                    p.QuadTo(pt[0], pt[1], pt[2], pt[3]);
                    (lastcX, lastcY) = (pt[0], pt[1]);
                    (cX, cY) = (pt[2], pt[3]);
                    break;
                case 'T':
                {
                    index = FindPoints(index, 1, rel, cX, cY, pt);
                    float p0x = cX, p0y = cY;
                    if (prev is 'Q' or 'T') { p0x = cX - (lastcX - cX); p0y = cY - (lastcY - cY); }
                    p.QuadTo(p0x, p0y, pt[0], pt[1]);
                    (lastcX, lastcY) = (p0x, p0y);
                    (cX, cY) = (pt[0], pt[1]);
                    break;
                }
                case 'A':
                {
                    Span<float> radii = stackalloc float[2];
                    float angle = 0;
                    bool large = false, sw = false;
                    index = FindPoints(index, 1, false, 0, 0, radii);
                    if (index >= 0) index = SkipSep(index);
                    if (index >= 0) index = FindScalar(index, false, 0, out angle);
                    if (index >= 0) index = SkipSep(index);
                    if (index >= 0) index = FindFlag(index, out large);
                    if (index >= 0) index = SkipSep(index);
                    if (index >= 0) index = FindFlag(index, out sw);
                    if (index >= 0) index = SkipSep(index);
                    if (index >= 0) index = FindPoints(index, 1, rel, cX, cY, pt);
                    if (index >= 0)
                    {
                        p.ArcToSvg(radii[0], radii[1], angle, large ? 1 : 0, sw ? 0 : 1, pt[0], pt[1]);
                        (cX, cY) = p.LastPoint();
                    }
                    break;
                }
                case 'Z':
                    p.ClosePath();
                    (cX, cY) = (firstX, firstY);
                    break;
                case '~':
                    index = FindPoints(index, 2, false, 0, 0, pt);
                    p.MoveTo(pt[0], pt[1]);
                    p.LineTo(pt[2], pt[3]);
                    break;
                default:
                    return null;
            }
            if (prev == '\0') (firstX, firstY) = (cX, cY);
            prev = op;
        }
        return p;
    }

    // ------------------------------------------------------------------------------------- path effects

    /// <summary>SkCornerPathEffect::onFilterPath: rounds the corners between line segments with quads.</summary>
    public SkPath Corner(float radius)
    {
        if (!(radius > 0)) return this;
        var dst = new SkPath();
        // walk the path like SkPath::Iter(path, false): a close emits the closing line first when needed
        var segs = new List<(byte Verb, float[] S)>();
        int pi = 0, wi = 0;
        float mx = 0, my = 0, lx = 0, ly = 0;
        for (var k = 0; k < Verbs.Count; k++)
        {
            switch (Verbs[k])
            {
                case Move:
                {
                    mx = lx = Points[pi];
                    my = ly = Points[pi + 1];
                    pi += 2;
                    var closed = false;
                    for (var j = k + 1; j < Verbs.Count && Verbs[j] != Move; j++)
                        if (Verbs[j] == Close) { closed = true; break; }
                    segs.Add((Move, [mx, my, closed ? 1 : 0]));
                    break;
                }
                case Line:
                    segs.Add((Line, [lx, ly, Points[pi], Points[pi + 1]]));
                    (lx, ly) = (Points[pi], Points[pi + 1]);
                    pi += 2;
                    break;
                case Quad:
                    segs.Add((Quad, [lx, ly, Points[pi], Points[pi + 1], Points[pi + 2], Points[pi + 3]]));
                    (lx, ly) = (Points[pi + 2], Points[pi + 3]);
                    pi += 4;
                    break;
                case Conic:
                    segs.Add((Conic, [lx, ly, Points[pi], Points[pi + 1], Points[pi + 2], Points[pi + 3], Weights[wi++]]));
                    (lx, ly) = (Points[pi + 2], Points[pi + 3]);
                    pi += 4;
                    break;
                case Cubic:
                    segs.Add((Cubic, [lx, ly, Points[pi], Points[pi + 1], Points[pi + 2], Points[pi + 3], Points[pi + 4], Points[pi + 5]]));
                    (lx, ly) = (Points[pi + 4], Points[pi + 5]);
                    pi += 6;
                    break;
                case Close:
                    if (lx != mx || ly != my) segs.Add((Line, [lx, ly, mx, my]));
                    segs.Add((Close, []));
                    (lx, ly) = (mx, my);
                    break;
            }
        }
        var prevVerb = (byte)255;
        var prevIsValid = true;
        float moveX = 0, moveY = 0, lastX = 0, lastY = 0, fsx = 0, fsy = 0, sx = 0, sy = 0;
        bool Step(float ax, float ay, float bx, float by)
        {
            var dist = MathF.Sqrt((bx - ax) * (bx - ax) + (by - ay) * (by - ay));
            sx = bx - ax;
            sy = by - ay;
            if (dist <= radius * 2) { sx *= 0.5f; sy *= 0.5f; return false; }
            sx *= radius / dist;
            sy *= radius / dist;
            return true;
        }
        foreach (var (v, s) in segs)
        {
            switch (v)
            {
                case Move:
                    if (prevVerb == Line) dst.LineTo(lastX, lastY);
                    if (s[2] != 0) { moveX = s[0]; moveY = s[1]; prevIsValid = false; }
                    else { dst.MoveTo(s[0], s[1]); prevIsValid = true; }
                    break;
                case Line:
                {
                    var draw = Step(s[0], s[1], s[2], s[3]);
                    if (!prevIsValid) { dst.MoveTo(moveX + sx, moveY + sy); prevIsValid = true; }
                    else dst.QuadTo(s[0], s[1], s[0] + sx, s[1] + sy);
                    if (draw) dst.LineTo(s[2] - sx, s[3] - sy);
                    (lastX, lastY) = (s[2], s[3]);
                    prevIsValid = true;
                    break;
                }
                case Quad:
                case Conic:
                case Cubic:
                    if (!prevIsValid) { dst.MoveTo(s[0], s[1]); prevIsValid = true; }
                    if (v == Quad) { dst.QuadTo(s[2], s[3], s[4], s[5]); (lastX, lastY) = (s[4], s[5]); }
                    else if (v == Conic) { dst.ConicTo(s[2], s[3], s[4], s[5], s[6]); (lastX, lastY) = (s[4], s[5]); }
                    else { dst.CubicTo(s[2], s[3], s[4], s[5], s[6], s[7]); (lastX, lastY) = (s[6], s[7]); }
                    fsx = 0;
                    fsy = 0;
                    break;
                case Close:
                    if (fsx != 0 || fsy != 0) dst.QuadTo(lastX, lastY, lastX + fsx, lastY + fsy);
                    dst.ClosePath();
                    prevIsValid = false;
                    break;
            }
            if (prevVerb == Move) { fsx = sx; fsy = sy; }
            prevVerb = v;
        }
        if (prevIsValid) dst.LineTo(lastX, lastY);
        return dst;
    }

    // ------------------------------------------------------------------------------------- conics

    /// <summary>
    /// SkConic::computeQuadPOW2 for the conic at <paramref name="scale"/> device pixels per unit, with a quarter-pixel
    /// tolerance (Skia's scan converter), at most 2^5 quads.
    /// </summary>
    public static int ConicPow2(float scale, float x0, float y0, float x1, float y1, float x2, float y2, float w)
    {
        var a = w - 1;
        var k = a / (4 * (2 + a));
        float x = k * (x0 - 2 * x1 + x2) * scale, y = k * (y0 - 2 * y1 + y2) * scale;
        var error = MathF.Sqrt(x * x + y * y);
        var pow2 = 0;
        for (; pow2 < 5; pow2++)
        {
            if (error <= 0.25f) break;
            error *= 0.25f;
        }
        return pow2;
    }

    /// <summary>SkConic::chopIntoQuadsPOW2: the conic as 2^level quads, passed to <paramref name="quad"/> (control, end).</summary>
    public static void ConicToQuads(Action<float, float, float, float> quad, float x0, float y0, float x1, float y1,
        float x2, float y2, float w, int level)
    {
        if (level == 0)
        {
            quad(x1, y1, x2, y2);
            return;
        }
        var scale = 1 / (1 + w);
        var nw = MathF.Sqrt(0.5f + w * 0.5f);
        float wx = w * x1, wy = w * y1;
        float mx = (x0 + 2 * wx + x2) * scale * 0.5f, my = (y0 + 2 * wy + y2) * scale * 0.5f;
        float ax = (x0 + wx) * scale, ay = (y0 + wy) * scale;
        float bx = (wx + x2) * scale, by = (wy + y2) * scale;
        static bool Between(float a, float b, float c) => (a - b) * (c - b) <= 0;
        if (Between(y0, y1, y2))
        {
            if (!Between(y0, my, y2)) my = MathF.Abs(my - y0) < MathF.Abs(my - y2) ? y0 : y2;
            if (!Between(y0, ay, my)) ay = y0;
            if (!Between(my, by, y2)) by = y2;
        }
        ConicToQuads(quad, x0, y0, ax, ay, mx, my, nw, level - 1);
        ConicToQuads(quad, mx, my, bx, by, x2, y2, nw, level - 1);
    }
}

internal enum RRectType
{
    Empty,
    Rect,
    Oval,
    Simple,
}
