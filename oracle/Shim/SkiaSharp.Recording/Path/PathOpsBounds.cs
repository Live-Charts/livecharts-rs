// Portions ported from Skia m88, Copyright (c) 2011 Google Inc., BSD 3-Clause License: see spec/Shim/THIRD-PARTY-NOTICES.md
namespace SkiaSharp.Recording;

/// <summary>
/// SkPathOps' TightBounds, what SKPath.GetTightBounds / SKPath.TightBounds call in SkiaSharp
/// (sk_pathop_tight_bounds; not SkPath::computeTightBounds). Port of Skia m88:
/// - SkPathOpsTightBounds.cpp: a path whose curves keep their control points between their end points
///   returns its plain bounds; otherwise the bounds of the path-ops segments, joined with the move points;
/// - SkOpEdgeBuilder (preFetch + walk): small values forced to zero, curves reduced in order (SkReduceOrder),
///   contours closed, sharp quads and conics chopped at max curvature, complex cubics split (ComplexBreak),
///   exactly opposite consecutive lines dropped;
/// - segment bounds in double precision (SkDRect::setBounds over SkDQuad / SkDConic / SkDCubic), cast to float.
/// The approximate comparisons (SkPathOpsTypes) are kept as they are: they decide which segments exist.
/// </summary>
internal static class PathOpsBounds
{
    private const double FltEpsilon = 1.19209290E-07;
    private const double FltEpsilonHalf = FltEpsilon / 2;
    private const double FltEpsilonCubed = FltEpsilon * FltEpsilon * FltEpsilon;
    private const double FltEpsilonOrderableErr = FltEpsilon * 16;
    private const double FltEpsilonInverse = 1 / FltEpsilon;
    private const double DblEpsilonErr = 2.220446049250313e-16 * 4;
    private const double RoughEpsilon = FltEpsilon * 64;
    private const double Pi = 3.141592653589793;

    private enum V { Move, Line, Quad, Conic, Cubic, Close, Done }

    private static int Points(V v) => v switch { V.Line => 1, V.Quad or V.Conic => 2, V.Cubic => 3, _ => 0 };

    private static bool Between(float a, float b, float c) => (a - b) * (c - b) <= 0;

    public static bool TryGet(PathGeometry g, out SKRect result)
    {
        // ------------------------------------------------ TightBounds: the well-behaved shortcut
        float ml = float.MaxValue, mt = float.MaxValue, mr = -float.MaxValue, mb = -float.MaxValue;
        var wellBehaved = true;
        var pts = g.Points;
        var pi = 0;
        SKPoint last = default;
        foreach (var verb in g.Verbs)
        {
            switch (verb)
            {
                case SKPathVerb.Move:
                    var m = pts[pi++];
                    ml = Math.Min(ml, m.X); mt = Math.Min(mt, m.Y); mr = Math.Max(mr, m.X); mb = Math.Max(mb, m.Y);
                    last = m;
                    break;
                case SKPathVerb.Line:
                    last = pts[pi++];
                    break;
                case SKPathVerb.Quad:
                case SKPathVerb.Conic:
                    if (wellBehaved)
                        wellBehaved = Between(last.X, pts[pi].X, pts[pi + 1].X) && Between(last.Y, pts[pi].Y, pts[pi + 1].Y);
                    last = pts[pi + 1];
                    pi += 2;
                    break;
                case SKPathVerb.Cubic:
                    if (wellBehaved)
                        wellBehaved = Between(last.X, pts[pi].X, pts[pi + 2].X) && Between(last.Y, pts[pi].Y, pts[pi + 2].Y) &&
                                      Between(last.X, pts[pi + 1].X, pts[pi + 2].X) && Between(last.Y, pts[pi + 1].Y, pts[pi + 2].Y);
                    last = pts[pi + 2];
                    pi += 3;
                    break;
            }
        }
        if (wellBehaved)
        {
            result = g.Bounds();
            return true;
        }

        foreach (var p in pts)
            if (!float.IsFinite(p.X) || !float.IsFinite(p.Y)) { result = SKRect.Empty; return false; }

        var builder = new Builder();
        PreFetch(g, builder);
        if (!builder.Walk()) { result = SKRect.Empty; return false; }

        if (!builder.Any)
        {
            result = new SKRect(ml, mt, mr, mb);
            return true;
        }
        var r = builder.Bounds;
        if (ml < mr && mt < mb) // SkRect::join, when the move bounds are not empty
            r = new SKRect(Math.Min(r.Left, ml), Math.Min(r.Top, mt), Math.Max(r.Right, mr), Math.Max(r.Bottom, mb));
        result = r;
        return true;
    }

    // ---------------------------------------------------------------- SkOpEdgeBuilder::preFetch

    private static void PreFetch(PathGeometry g, Builder b)
    {
        var curve = new SKPoint[4];
        var curveStart = default(SKPoint);
        var lastCurve = false;
        int pi = 0, wi = 0;
        foreach (var pathVerb in g.Verbs)
        {
            V verb;
            var w = 1f;
            switch (pathVerb)
            {
                case SKPathVerb.Move:
                    if (lastCurve) b.CloseContour(curve[0], curveStart);
                    b.Verbs.Add(V.Move);
                    curve[0] = Small(g.Points[pi++]);
                    b.Pts.Add(curve[0]);
                    curveStart = curve[0];
                    lastCurve = false;
                    continue;
                case SKPathVerb.Line:
                    curve[1] = Small(g.Points[pi++]);
                    if (ApproximatelyEqual(curve[0], curve[1]))
                    {
                        var lastVerb = b.Verbs[^1];
                        if (lastVerb != V.Line && lastVerb != V.Move) b.Pts[^1] = curve[0] = curve[1];
                        continue; // skip degenerate points
                    }
                    verb = V.Line;
                    break;
                case SKPathVerb.Quad:
                    curve[1] = Small(g.Points[pi++]);
                    curve[2] = Small(g.Points[pi++]);
                    verb = ReduceQuad(curve, curve);
                    if (verb == V.Move) continue;
                    break;
                case SKPathVerb.Conic:
                    curve[1] = Small(g.Points[pi++]);
                    curve[2] = Small(g.Points[pi++]);
                    w = g.Weights[wi++];
                    verb = ReduceQuad(curve, curve);
                    if (verb == V.Quad && w != 1) verb = V.Conic;
                    else if (verb == V.Move) continue;
                    break;
                case SKPathVerb.Cubic:
                    curve[1] = Small(g.Points[pi++]);
                    curve[2] = Small(g.Points[pi++]);
                    curve[3] = Small(g.Points[pi++]);
                    verb = ReduceCubic(curve, curve);
                    if (verb == V.Move) continue;
                    break;
                case SKPathVerb.Close:
                    b.CloseContour(curve[0], curveStart);
                    lastCurve = false;
                    continue;
                default:
                    continue;
            }
            b.Verbs.Add(verb);
            var n = Points(verb);
            for (var i = 1; i <= n; i++) b.Pts.Add(curve[i]);
            if (verb == V.Conic) b.Weights.Add(w);
            curve[0] = curve[n];
            lastCurve = true;
        }
        if (lastCurve) b.CloseContour(curve[0], curveStart);
        b.Verbs.Add(V.Done);
    }

    /// <summary>The edge list and the segments (only their bounds are kept) of SkOpEdgeBuilder.</summary>
    private sealed class Builder
    {
        public readonly List<V> Verbs = [];
        public readonly List<SKPoint> Pts = [];
        public readonly List<float> Weights = [];
        private bool _lastIsLine;
        private SKPoint _l0, _l1;
        private float _left = float.MaxValue, _top = float.MaxValue, _right = -float.MaxValue, _bottom = -float.MaxValue;

        public bool Any { get; private set; }
        public SKRect Bounds => new(_left, _top, _right, _bottom);

        public void CloseContour(SKPoint curveEnd, SKPoint curveStart)
        {
            if (!ApproximatelyEqual(curveEnd, curveStart))
            {
                Verbs.Add(V.Line);
                Pts.Add(curveStart);
            }
            else if (Verbs[^1] == V.Line && Pts[^2] == curveStart)
            {
                Verbs.RemoveAt(Verbs.Count - 1);
                Pts.RemoveAt(Pts.Count - 1);
            }
            else
            {
                Pts[^1] = curveStart;
            }
            Verbs.Add(V.Close);
        }

        private int _contourCount; // segments added to the current contour (the pending line excluded)

        private void Add(SKRect r)
        {
            _contourCount++;
            // SkPathOpsBounds::add
            if (r.Left < _left) _left = r.Left;
            if (r.Top < _top) _top = r.Top;
            if (r.Right > _right) _right = r.Right;
            if (r.Bottom > _bottom) _bottom = r.Bottom;
            Any = true;
        }

        // SkOpContourBuilder
        private void AddLine(SKPoint a, SKPoint b)
        {
            if (_lastIsLine)
            {
                if (_l0 == b && _l1 == a) { _lastIsLine = false; return; } // exactly opposite: both dropped
                Flush();
            }
            (_l0, _l1) = (a, b);
            _lastIsLine = true;
        }

        public void Flush()
        {
            if (!_lastIsLine) return;
            Add(new SKRect(Math.Min(_l0.X, _l1.X), Math.Min(_l0.Y, _l1.Y), Math.Max(_l0.X, _l1.X), Math.Max(_l0.Y, _l1.Y)));
            _lastIsLine = false;
        }

        private void AddQuad(SKPoint[] p, int o) { Flush(); Add(QuadBounds(p[o], p[o + 1], p[o + 2])); }
        private void AddConic(SKPoint[] p, int o, float w) { Flush(); Add(ConicBounds(p[o], p[o + 1], p[o + 2], w)); }
        private void AddCubic(SKPoint[] p, int o) { Flush(); Add(CubicBounds(p[o], p[o + 1], p[o + 2], p[o + 3])); }

        private void AddCurve(V verb, SKPoint[] p, int o, float w = 1)
        {
            switch (verb)
            {
                case V.Line: AddLine(p[o], p[o + 1]); break;
                case V.Quad: AddQuad(p, o); break;
                case V.Conic: AddConic(p, o, w); break;
                case V.Cubic: AddCubic(p, o); break;
            }
        }

        /// <summary>SkOpEdgeBuilder::walk (one operand, closed contours).</summary>
        public bool Walk()
        {
            var ptr = 0;
            var moveBump = 0;
            var wi = 0;
            var vi = 0;
            V verb;
            while ((verb = Verbs[vi++]) != V.Done)
            {
                switch (verb)
                {
                    case V.Move:
                        // a new contour completes the previous one (flushing its pending line) only if it has segments
                        if (_contourCount > 0) { Flush(); _contourCount = 0; }
                        ptr += moveBump;
                        moveBump = 1;
                        continue;
                    case V.Line:
                        AddLine(Pts[ptr], Pts[ptr + 1]);
                        break;
                    case V.Quad:
                    {
                        var q = new[] { Pts[ptr], Pts[ptr + 1], Pts[ptr + 2] };
                        if (Dot(q[1] - q[0], q[2] - q[1]) < 0)
                        {
                            var t = FindQuadMaxCurvature(q);
                            if (t != 0 && t != 1)
                            {
                                var pair = ChopQuadAt(q, t);
                                foreach (var p in pair) if (!float.IsFinite(p.X) || !float.IsFinite(p.Y)) return false;
                                for (var i = 0; i < 5; i++) pair[i] = Small(pair[i]);
                                var s1 = new SKPoint[2]; var s2 = new SKPoint[2];
                                var v1 = ReduceQuad([pair[0], pair[1], pair[2]], s1);
                                var v2 = ReduceQuad([pair[2], pair[3], pair[4]], s2);
                                var c1 = v1 != V.Line ? new[] { pair[0], pair[1], pair[2] } : s1;
                                var c2 = v2 != V.Line ? new[] { pair[2], pair[3], pair[4] } : s2;
                                if (CanAddCurve(v1, c1) && CanAddCurve(v2, c2))
                                {
                                    AddCurve(v1, c1, 0);
                                    AddCurve(v2, c2, 0);
                                    break;
                                }
                            }
                        }
                        AddQuad(q, 0);
                        break;
                    }
                    case V.Conic:
                    {
                        var q = new[] { Pts[ptr], Pts[ptr + 1], Pts[ptr + 2] };
                        var weight = Weights[wi++];
                        if (Dot(q[1] - q[0], q[2] - q[1]) < 0)
                        {
                            var maxCurvature = FindQuadMaxCurvature(q);
                            if (0 < maxCurvature && maxCurvature < 1)
                            {
                                if (!ChopConicAt(q, weight, maxCurvature, out var a, out var wa, out var b, out var wb))
                                {
                                    AddConic(q, 0, weight);
                                    break;
                                }
                                var s1 = new SKPoint[3]; var s2 = new SKPoint[3];
                                var v1 = ReduceConic(a, wa, s1);
                                var v2 = ReduceConic(b, wb, s2);
                                var c1 = v1 != V.Line ? a : s1;
                                var c2 = v2 != V.Line ? b : s2;
                                if (CanAddCurve(v1, c1) && CanAddCurve(v2, c2))
                                {
                                    AddCurve(v1, c1, 0, wa);
                                    AddCurve(v2, c2, 0, wb);
                                    break;
                                }
                            }
                        }
                        AddConic(q, 0, weight);
                        break;
                    }
                    case V.Cubic:
                    {
                        var c = new[] { Pts[ptr], Pts[ptr + 1], Pts[ptr + 2], Pts[ptr + 3] };
                        var splitT = new float[3];
                        var breaks = ComplexBreak(c, splitT);
                        if (breaks == 0)
                        {
                            AddCubic(c, 0);
                            break;
                        }
                        Array.Sort(splitT, 0, breaks);
                        var splits = new Split[breaks + 1];
                        for (var index = 0; index <= breaks; index++)
                        {
                            var s = splits[index] = new Split();
                            s.T0 = index > 0 ? splitT[index - 1] : 0;
                            s.T1 = index < breaks ? splitT[index] : 1;
                            var part = SubDivide(c, s.T0, s.T1);
                            if (!ToFloatPoints(part, s.Pts)) return false;
                            s.Verb = ReduceCubic(s.Pts, s.Reduced);
                            s.CanAdd = CanAddCurve(s.Verb, s.Verb == V.Cubic ? s.Pts : s.Reduced);
                        }
                        for (var index = 0; index <= breaks; index++)
                        {
                            var s = splits[index];
                            if (!s.CanAdd) continue;
                            var prior = index;
                            while (prior > 0 && !splits[prior - 1].CanAdd) --prior;
                            if (prior < index)
                            {
                                s.T0 = splits[prior].T0;
                                s.Pts[0] = splits[prior].Pts[0];
                            }
                            var next = index;
                            var breakLimit = Math.Min(breaks, 3);
                            while (next < breakLimit && !splits[next + 1].CanAdd) ++next;
                            if (next > index)
                            {
                                s.T1 = splits[next].T1;
                                s.Pts[3] = splits[next].Pts[3];
                            }
                            if (prior < index || next > index) s.Verb = ReduceCubic(s.Pts, s.Reduced);
                            var curve = s.Verb == V.Cubic ? s.Pts : s.Reduced;
                            if (!CanAddCurve(s.Verb, curve)) return false;
                            AddCurve(s.Verb, curve, 0);
                        }
                        break;
                    }
                    case V.Close:
                        Flush();
                        _contourCount = 0;
                        continue;
                }
                ptr += Points(verb);
            }
            Flush();
            return true;
        }

        private sealed class Split
        {
            public double T0, T1;
            public readonly SKPoint[] Pts = new SKPoint[4];
            public readonly SKPoint[] Reduced = new SKPoint[4];
            public V Verb;
            public bool CanAdd;
        }
    }

    // ---------------------------------------------------------------- helpers (SkPathOpsTypes, SkPathOpsPoint)

    private static float Dot(SKPoint a, SKPoint b) => a.X * b.X + a.Y * b.Y;

    /// <summary>force_small_to_zero: |v| below FLT_EPSILON_ORDERABLE_ERR becomes 0.</summary>
    private static SKPoint Small(SKPoint p) =>
        new(Math.Abs(p.X) < FltEpsilonOrderableErr ? 0 : p.X, Math.Abs(p.Y) < FltEpsilonOrderableErr ? 0 : p.Y);

    private static bool CanAddCurve(V verb, SKPoint[] curve)
    {
        if (verb == V.Move) return false;
        for (var i = 0; i <= Points(verb); i++) curve[i] = Small(curve[i]);
        return verb != V.Line || !ApproximatelyEqual(curve[0], curve[1]);
    }

    private static bool ApproximatelyZero(double x) => Math.Abs(x) < FltEpsilon;
    private static bool ApproximatelyEqual(double x, double y) => ApproximatelyZero(x - y);
    private static bool PreciselyNegative(double x) => x < DblEpsilonErr;
    private static bool ApproximatelyZeroWhenComparedTo(double x, double y) => x == 0 || Math.Abs(x) < Math.Abs(y * FltEpsilon);
    private static bool RoughlyNegative(double x) => x < RoughEpsilon;

    private static bool PreciselyBetween(double a, double b, double c) =>
        a <= c ? PreciselyNegative(a - b) && PreciselyNegative(b - c) : PreciselyNegative(b - a) && PreciselyNegative(c - b);

    private static bool RoughlyBetween(double a, double b, double c) =>
        a <= c ? RoughlyNegative(a - b) && RoughlyNegative(b - c) : RoughlyNegative(b - a) && RoughlyNegative(c - b);

    private static bool DBetween(double a, double b, double c) => (a - b) * (c - b) <= 0;

    private static int As2sCompliment(float x)
    {
        var bits = BitConverter.SingleToInt32Bits(x);
        return bits < 0 ? -(bits & 0x7FFFFFFF) : bits;
    }

    private static bool Denormalized(float a, float b, int epsilon)
    {
        var check = (float)(FltEpsilon * epsilon / 2);
        return MathF.Abs(a) <= check && MathF.Abs(b) <= check;
    }

    private static bool EqualUlps(float a, float b, int epsilon, int depsilon)
    {
        if (Denormalized(a, b, depsilon)) return true;
        int ab = As2sCompliment(a), bb = As2sCompliment(b);
        return ab < bb + epsilon && bb < ab + epsilon;
    }

    private static bool AlmostEqualUlps(double a, double b) => EqualUlps((float)a, (float)b, 16, 16);
    private static bool AlmostPequalUlps(double a, double b) => EqualUlps((float)a, (float)b, 8, 8);
    private static bool RoughlyEqualUlps(double a, double b) => EqualUlps((float)a, (float)b, 256, 1024);

    private static bool AlmostEqualUlpsPin(double a, double b)
    {
        float fa = (float)a, fb = (float)b;
        if (!float.IsFinite(fa) || !float.IsFinite(fb)) return false;
        return EqualUlps(fa, fb, 16, 16);
    }

    private static bool AlmostDequalUlps(double a, double b)
    {
        if (Math.Abs(a) < float.MaxValue && Math.Abs(b) < float.MaxValue)
        {
            int ab = As2sCompliment((float)a), bb = As2sCompliment((float)b);
            return ab < bb + 16 && bb < ab + 16;
        }
        return Math.Abs(a - b) / Math.Max(Math.Abs(a), Math.Abs(b)) < FltEpsilon * 16;
    }

    /// <summary>SkDPoint::ApproximatelyEqual(SkPoint, SkPoint).</summary>
    private static bool ApproximatelyEqual(SKPoint a, SKPoint b)
    {
        if (ApproximatelyEqual(a.X, b.X) && ApproximatelyEqual(a.Y, b.Y)) return true;
        if (!RoughlyEqualUlps(a.X, b.X) || !RoughlyEqualUlps(a.Y, b.Y)) return false;
        var dist = Length(a.X - (double)b.X, a.Y - (double)b.Y);
        var tiniest = Math.Min(Math.Min(Math.Min(a.X, b.X), a.Y), b.Y);
        var largest = Math.Max(Math.Max(Math.Max(a.X, b.X), a.Y), b.Y);
        largest = Math.Max(largest, -tiniest);
        return AlmostDequalUlps((double)largest, largest + dist);
    }

    /// <summary>SkDPoint::approximatelyEqual(SkDPoint).</summary>
    private static bool ApproximatelyEqualD(double ax, double ay, double bx, double by)
    {
        if (ApproximatelyEqual(ax, bx) && ApproximatelyEqual(ay, by)) return true;
        if (!RoughlyEqualUlps(ax, bx) || !RoughlyEqualUlps(ay, by)) return false;
        var dist = Length(ax - bx, ay - by);
        var tiniest = Math.Min(Math.Min(Math.Min(ax, bx), ay), by);
        var largest = Math.Max(Math.Max(Math.Max(ax, bx), ay), by);
        largest = Math.Max(largest, -tiniest);
        return AlmostPequalUlps(largest, largest + dist);
    }

    /// <summary>SkDPoint::approximatelyDEqual(SkDPoint).</summary>
    private static bool ApproximatelyDEqual(double ax, double ay, double bx, double by)
    {
        if (ApproximatelyEqual(ax, bx) && ApproximatelyEqual(ay, by)) return true;
        if (!RoughlyEqualUlps(ax, bx) || !RoughlyEqualUlps(ay, by)) return false;
        var dist = Length(ax - bx, ay - by);
        var tiniest = Math.Min(Math.Min(Math.Min(ax, bx), ay), by);
        var largest = Math.Max(Math.Max(Math.Max(ax, bx), ay), by);
        largest = Math.Max(largest, -tiniest);
        return AlmostDequalUlps(largest, largest + dist);
    }

    private static double Length(double x, double y) => Math.Sqrt(x * x + y * y);

    // ---------------------------------------------------------------- SkReduceOrder

    /// <summary>SkLineParameters (end points s..e) normalized, then the control point distance.</summary>
    private static (double A, double B, double C) LineParameters(double[] x, double[] y, int s, int e)
    {
        double a = y[s] - y[e], b = x[e] - x[s], c = x[s] * y[e] - x[e] * y[s];
        var normal = Math.Sqrt(a * a + b * b);
        if (ApproximatelyZero(normal)) return (0, 0, 0);
        var reciprocal = 1 / normal;
        return (a * reciprocal, b * reciprocal, c * reciprocal);
    }

    private static bool QuadIsLinear(double[] x, double[] y)
    {
        var (a, b, c) = LineParameters(x, y, 0, 2);
        var distance = a * x[1] + b * y[1] + c;
        var tiniest = Math.Min(Math.Min(Math.Min(Math.Min(Math.Min(x[0], y[0]), x[1]), y[1]), x[2]), y[2]);
        var largest = Math.Max(Math.Max(Math.Max(Math.Max(Math.Max(x[0], y[0]), x[1]), y[1]), x[2]), y[2]);
        largest = Math.Max(largest, -tiniest);
        return ApproximatelyZeroWhenComparedTo(distance, largest);
    }

    private static bool CubicIsLinear(double[] x, double[] y)
    {
        if (ApproximatelyDEqual(x[0], y[0], x[3], y[3])) return QuadIsLinear([x[0], x[1], x[2]], [y[0], y[1], y[2]]);
        var (a, b, c) = LineParameters(x, y, 0, 3);
        var tiniest = Math.Min(Math.Min(Math.Min(Math.Min(Math.Min(Math.Min(Math.Min(x[0], y[0]), x[1]), y[1]), x[2]), y[2]), x[3]), y[3]);
        var largest = Math.Max(Math.Max(Math.Max(Math.Max(Math.Max(Math.Max(Math.Max(x[0], y[0]), x[1]), y[1]), x[2]), y[2]), x[3]), y[3]);
        largest = Math.Max(largest, -tiniest);
        if (!ApproximatelyZeroWhenComparedTo(a * x[1] + b * y[1] + c, largest)) return false;
        return ApproximatelyZeroWhenComparedTo(a * x[2] + b * y[2] + c, largest);
    }

    /// <summary>SkReduceOrder::Quad: Move (degenerate), Line (2 points written to <paramref name="reduce"/>) or Quad.</summary>
    private static V ReduceQuad(SKPoint[] a, SKPoint[] reduce)
    {
        double[] x = [a[0].X, a[1].X, a[2].X], y = [a[0].Y, a[1].Y, a[2].Y];
        int minX = 0, maxX = 0, minY = 0, maxY = 0, minXSet = 0, minYSet = 0;
        for (var i = 1; i < 3; i++)
        {
            if (x[minX] > x[i]) minX = i;
            if (y[minY] > y[i]) minY = i;
            if (x[maxX] < x[i]) maxX = i;
            if (y[maxY] < y[i]) maxY = i;
        }
        for (var i = 0; i < 3; i++)
        {
            if (AlmostEqualUlps(x[i], x[minX])) minXSet |= 1 << i;
            if (AlmostEqualUlps(y[i], y[minY])) minYSet |= 1 << i;
        }
        int order;
        if ((minXSet & 5) == 5 && (minYSet & 5) == 5) order = 1;
        else if (minXSet == 7 || minYSet == 7 || QuadIsLinear(x, y)) order = ApproximatelyEqualD(x[0], y[0], x[2], y[2]) ? 1 : 2;
        else order = 3;
        if (order == 2)
        {
            reduce[0] = new SKPoint((float)x[0], (float)y[0]);
            reduce[1] = new SKPoint((float)x[2], (float)y[2]);
        }
        return order switch { 1 => V.Move, 2 => V.Line, _ => V.Quad };
    }

    private static V ReduceConic(SKPoint[] p, float w, SKPoint[] reduce)
    {
        var verb = ReduceQuad(p, reduce);
        if (verb > V.Line && w == 1) return V.Quad;
        return verb == V.Quad ? V.Conic : verb;
    }

    /// <summary>SkReduceOrder::Cubic (quadratics allowed): Move, Line, Quad (points written to <paramref name="reduce"/>) or Cubic.</summary>
    private static V ReduceCubic(SKPoint[] a, SKPoint[] reduce)
    {
        if (ApproximatelyEqual(a[0], a[1]) && ApproximatelyEqual(a[0], a[2]) && ApproximatelyEqual(a[0], a[3]))
        {
            reduce[0] = a[0];
            return V.Move;
        }
        double[] x = [a[0].X, a[1].X, a[2].X, a[3].X], y = [a[0].Y, a[1].Y, a[2].Y, a[3].Y];
        int minX = 0, maxX = 0, minY = 0, maxY = 0, minXSet = 0, minYSet = 0;
        for (var i = 1; i < 4; i++)
        {
            if (x[minX] > x[i]) minX = i;
            if (y[minY] > y[i]) minY = i;
            if (x[maxX] < x[i]) maxX = i;
            if (y[maxY] < y[i]) maxY = i;
        }
        for (var i = 0; i < 4; i++)
        {
            double cx = x[i], cy = y[i];
            var denom = Math.Max(Math.Abs(cx), Math.Max(Math.Abs(cy), Math.Max(Math.Abs(x[minX]), Math.Abs(y[minY]))));
            if (denom == 0) { minXSet |= 1 << i; minYSet |= 1 << i; continue; }
            var inv = 1 / denom;
            if (Math.Abs(cx * inv - x[minX] * inv) < FltEpsilonHalf) minXSet |= 1 << i;
            if (Math.Abs(cy * inv - y[minY] * inv) < FltEpsilonHalf) minYSet |= 1 << i;
        }
        int order;
        double[] rx = new double[3], ry = new double[3];
        if (minXSet == 0xF && minYSet == 0xF) order = 1;
        else if (minXSet == 0xF || minYSet == 0xF || CubicIsLinear(x, y))
        {
            rx[0] = x[0]; ry[0] = y[0]; rx[1] = x[3]; ry[1] = y[3];
            order = ApproximatelyEqualD(x[0], y[0], x[3], y[3]) ? 1 : 2;
        }
        else if (CheckQuadratic(x, y, out var midX, out var midY))
        {
            rx[0] = x[0]; ry[0] = y[0]; rx[1] = midX; ry[1] = midY; rx[2] = x[3]; ry[2] = y[3];
            order = 3;
        }
        else order = 4;
        if (order is 2 or 3)
            for (var i = 0; i < order; i++) reduce[i] = new SKPoint((float)rx[i], (float)ry[i]);
        return order switch { 1 => V.Move, 2 => V.Line, 3 => V.Quad, _ => V.Cubic };
    }

    private static bool CheckQuadratic(double[] x, double[] y, out double midX, out double midY)
    {
        midY = 0;
        var dx10 = x[1] - x[0];
        var dx23 = x[2] - x[3];
        midX = x[0] + dx10 * 3 / 2;
        var sideAx = midX - x[3];
        var sideBx = dx23 * 3 / 2;
        if (ApproximatelyZero(sideAx) ? !ApproximatelyEqual(sideAx, sideBx) : !AlmostEqualUlpsPin(sideAx, sideBx)) return false;
        var dy10 = y[1] - y[0];
        var dy23 = y[2] - y[3];
        midY = y[0] + dy10 * 3 / 2;
        var sideAy = midY - y[3];
        var sideBy = dy23 * 3 / 2;
        if (ApproximatelyZero(sideAy) ? !ApproximatelyEqual(sideAy, sideBy) : !AlmostEqualUlpsPin(sideAy, sideBy)) return false;
        return true;
    }

    // ---------------------------------------------------------------- SkGeometry (float)

    private static float FindQuadMaxCurvature(SKPoint[] s)
    {
        var ax = s[1].X - s[0].X;
        var ay = s[1].Y - s[0].Y;
        var bx = s[0].X - s[1].X - s[1].X + s[2].X;
        var by = s[0].Y - s[1].Y - s[1].Y + s[2].Y;
        var numer = -(ax * bx + ay * by);
        var denom = bx * bx + by * by;
        if (denom < 0) { numer = -numer; denom = -denom; }
        if (numer <= 0) return 0;
        if (numer >= denom) return 1;
        return numer / denom;
    }

    private static SKPoint Interp(SKPoint a, SKPoint b, float t) => new(a.X + (b.X - a.X) * t, a.Y + (b.Y - a.Y) * t);

    private static SKPoint[] ChopQuadAt(SKPoint[] s, float t)
    {
        var p01 = Interp(s[0], s[1], t);
        var p12 = Interp(s[1], s[2], t);
        return [s[0], p01, Interp(p01, p12, t), p12, s[2]];
    }

    /// <summary>SkConic::chopAt: false when a result is not finite.</summary>
    private static bool ChopConicAt(SKPoint[] p, float w, float t, out SKPoint[] a, out float wa, out SKPoint[] b, out float wb)
    {
        static float L(float x, float y, float t) => x + (y - x) * t;
        // ratquad_mapTo3D + p3d_interp per coordinate
        float x0 = p[0].X, y0 = p[0].Y, z0 = 1, x1 = p[1].X * w, y1 = p[1].Y * w, z1 = w, x2 = p[2].X, y2 = p[2].Y, z2 = 1;
        float abx = L(x0, x1, t), bcx = L(x1, x2, t), aby = L(y0, y1, t), bcy = L(y1, y2, t), abz = L(z0, z1, t), bcz = L(z1, z2, t);
        float mx = L(abx, bcx, t), my = L(aby, bcy, t), mz = L(abz, bcz, t);
        var mid = new SKPoint(mx / mz, my / mz);
        a = [p[0], new SKPoint(abx / abz, aby / abz), mid];
        b = [mid, new SKPoint(bcx / bcz, bcy / bcz), p[2]];
        var root = MathF.Sqrt(mz);
        wa = abz / root;
        wb = bcz / root;
        foreach (var q in a.Concat(b)) if (!float.IsFinite(q.X) || !float.IsFinite(q.Y)) return false;
        return float.IsFinite(wa) && float.IsFinite(wb);
    }

    // ---------------------------------------------------------------- SkDQuad / SkDCubic roots (double)

    private static int HandleZero(double B, double C, Span<double> s)
    {
        if (ApproximatelyZero(B))
        {
            s[0] = 0;
            return C == 0 ? 1 : 0;
        }
        s[0] = -C / B;
        return 1;
    }

    private static int QuadRootsReal(double A, double B, double C, Span<double> s)
    {
        if (A == 0) return HandleZero(B, C, s);
        var p = B / (2 * A);
        var q = C / A;
        if (ApproximatelyZero(A) && (Math.Abs(p) > FltEpsilonInverse || Math.Abs(q) > FltEpsilonInverse)) return HandleZero(B, C, s);
        var p2 = p * p;
        if (!AlmostDequalUlps(p2, q) && p2 < q) return 0;
        double sqrtD = 0;
        if (p2 > q) sqrtD = Math.Sqrt(p2 - q);
        s[0] = sqrtD - p;
        s[1] = -sqrtD - p;
        return 1 + (AlmostDequalUlps(s[0], s[1]) ? 0 : 1);
    }

    private static int AddValidTs(Span<double> s, int realRoots, Span<double> t)
    {
        var found = 0;
        for (var i = 0; i < realRoots; i++)
        {
            var v = s[i];
            if (!(v > -FltEpsilon && v < 1 + FltEpsilon)) continue;
            if (v < FltEpsilon) v = 0;
            else if (v > 1 - FltEpsilon) v = 1;
            var dup = false;
            for (var k = 0; k < found; k++) if (ApproximatelyEqual(t[k], v)) { dup = true; break; }
            if (!dup) t[found++] = v;
        }
        return found;
    }

    private static int QuadRootsValidT(double A, double B, double C, Span<double> t)
    {
        Span<double> s = stackalloc double[2];
        return AddValidTs(s, QuadRootsReal(A, B, C, s), t);
    }

    private static double CubeRoot(double x)
    {
        if (Math.Abs(x) < FltEpsilonCubed) return 0;
        // Kahan's cbrt start (bit hack on the high word) + 3 Halley iterations, as SkDCubeRoot
        var d = Math.Abs(x);
        var hi = (uint)(BitConverter.DoubleToInt64Bits(d) >> 32);
        var a = BitConverter.Int64BitsToDouble((long)(hi / 3 + 715094163u) << 32);
        for (var i = 0; i < 3; i++)
        {
            var a3 = a * a * a;
            a = a * (a3 + d + d) / (a3 + a3 + d);
        }
        return x < 0 ? -a : a;
    }

    private static int CubicRootsReal(double A, double B, double C, double D, Span<double> s)
    {
        if (ApproximatelyZero(A) && ApproximatelyZeroWhenComparedTo(A, B) && ApproximatelyZeroWhenComparedTo(A, C) && ApproximatelyZeroWhenComparedTo(A, D))
            return QuadRootsReal(B, C, D, s);
        if (ApproximatelyZeroWhenComparedTo(D, A) && ApproximatelyZeroWhenComparedTo(D, B) && ApproximatelyZeroWhenComparedTo(D, C))
        {
            var num = QuadRootsReal(A, B, C, s);
            for (var i = 0; i < num; i++) if (ApproximatelyZero(s[i])) return num;
            s[num++] = 0;
            return num;
        }
        if (ApproximatelyZero(A + B + C + D))
        {
            var num = QuadRootsReal(A, A + B, -D, s);
            for (var i = 0; i < num; i++) if (AlmostDequalUlps(s[i], 1)) return num;
            s[num++] = 1;
            return num;
        }
        double a, b, c;
        {
            var invA = 1 / A;
            a = B * invA;
            b = C * invA;
            c = D * invA;
        }
        var a2 = a * a;
        var Q = (a2 - b * 3) / 9;
        var R = (2 * a2 * a - 9 * a * b + 27 * c) / 54;
        var R2 = R * R;
        var Q3 = Q * Q * Q;
        var r2MinusQ3 = R2 - Q3;
        var adiv3 = a / 3;
        var n = 0;
        if (r2MinusQ3 < 0)
        {
            var theta = Math.Acos(Math.Clamp(R / Math.Sqrt(Q3), -1.0, 1.0));
            var neg2RootQ = -2 * Math.Sqrt(Q);
            var r = neg2RootQ * Math.Cos(theta / 3) - adiv3;
            s[n++] = r;
            r = neg2RootQ * Math.Cos((theta + 2 * Pi) / 3) - adiv3;
            if (!AlmostDequalUlps(s[0], r)) s[n++] = r;
            r = neg2RootQ * Math.Cos((theta - 2 * Pi) / 3) - adiv3;
            if (!AlmostDequalUlps(s[0], r) && (n == 1 || !AlmostDequalUlps(s[1], r))) s[n++] = r;
        }
        else
        {
            var sqrtR2MinusQ3 = Math.Sqrt(r2MinusQ3);
            var A2 = Math.Abs(R) + sqrtR2MinusQ3;
            A2 = CubeRoot(A2);
            if (R > 0) A2 = -A2;
            if (A2 != 0) A2 += Q / A2;
            var r = A2 - adiv3;
            s[n++] = r;
            if (AlmostDequalUlps(R2, Q3))
            {
                r = -A2 / 2 - adiv3;
                if (!AlmostDequalUlps(s[0], r)) s[n++] = r;
            }
        }
        return n;
    }

    private static int CubicRootsValidT(double A, double B, double C, double D, Span<double> t)
    {
        Span<double> s = stackalloc double[3];
        var real = CubicRootsReal(A, B, C, D, s);
        var found = AddValidTs(s, real, t);
        for (var i = 0; i < real; i++)
        {
            var v = s[i];
            if (!(v < 1 + FltEpsilon) && DBetween(1, v, 1.00005))
            {
                var dup = false;
                for (var k = 0; k < found; k++) if (ApproximatelyEqual(t[k], 1)) { dup = true; break; }
                if (!dup) t[found++] = 1;
            }
            else if (!(v > -FltEpsilon) && DBetween(-0.00005, v, 0))
            {
                var dup = false;
                for (var k = 0; k < found; k++) if (ApproximatelyEqual(t[k], 0)) { dup = true; break; }
                if (!dup) t[found++] = 0;
            }
        }
        return found;
    }

    // ---------------------------------------------------------------- ComplexBreak (SkDCubic + SkClassifyCubic)

    private static double DotCross(SKPoint p0, SKPoint p1, SKPoint p2)
    {
        var xComp = (double)p0.X * ((double)p1.Y - p2.Y);
        var yComp = (double)p0.Y * ((double)p2.X - p1.X);
        var wComp = (double)p1.X * p2.Y - (double)p1.Y * p2.X;
        return xComp + yComp + wComp;
    }

    private static double PreviousInversePow2(double n)
    {
        var bits = (ulong)BitConverter.DoubleToInt64Bits(n);
        bits = ((1023ul * 2 << 52) + ((1ul << 52) - 1)) - bits;
        bits &= 0x7fful << 52;
        return BitConverter.Int64BitsToDouble((long)bits);
    }

    private enum CubicType { Serpentine, Loop, LocalCusp, CuspAtInfinity, Quadratic, LineOrPoint }

    private static void WriteRoots(double t0, double s0, double t1, double s1, double[] t, double[] s)
    {
        t[0] = t0; s[0] = s0;
        t[1] = -Math.CopySign(t1, t1 * s1);
        s[1] = -Math.Abs(s1);
        if (Math.CopySign(s[1], s[0]) * t[0] > -Math.Abs(s[0]) * t[1])
        {
            (t[0], t[1]) = (t[1], t[0]);
            (s[0], s[1]) = (s[1], s[0]);
        }
    }

    private static CubicType ClassifyCubic(SKPoint[] p, double[] t, double[] s)
    {
        var a1 = DotCross(p[0], p[3], p[2]);
        var a2 = DotCross(p[1], p[0], p[3]);
        var a3 = DotCross(p[2], p[1], p[0]);
        var d3 = 3 * a3;
        var d2 = d3 - a2;
        var d1 = d2 - a2 + a1;
        var dmax = Math.Max(Math.Max(Math.Abs(d1), Math.Abs(d2)), Math.Abs(d3));
        var norm = PreviousInversePow2(dmax);
        d1 *= norm; d2 *= norm; d3 *= norm;
        if (d1 != 0)
        {
            var discr = 3 * d2 * d2 - 4 * d1 * d3;
            if (discr > 0)
            {
                var q = 3 * d2 + Math.CopySign(Math.Sqrt(3 * discr), d2);
                WriteRoots(q, 6 * d1, 2 * d3, q, t, s);
                return CubicType.Serpentine;
            }
            if (discr < 0)
            {
                var q = d2 + Math.CopySign(Math.Sqrt(-discr), d2);
                WriteRoots(q, 2 * d1, 2 * (d2 * d2 - d3 * d1), d1 * q, t, s);
                return CubicType.Loop;
            }
            WriteRoots(d2, 2 * d1, d2, 2 * d1, t, s);
            return CubicType.LocalCusp;
        }
        if (d2 != 0)
        {
            WriteRoots(d3, 3 * d2, 1, 0, t, s);
            return CubicType.CuspAtInfinity;
        }
        WriteRoots(1, 0, 1, 0, t, s);
        return d3 != 0 ? CubicType.Quadratic : CubicType.LineOrPoint;
    }

    private static double DerivativeAtT(double a, double b, double c, double d, double t)
    {
        var oneT = 1 - t;
        return 3 * ((b - a) * oneT * oneT + 2 * (c - b) * t * oneT + (d - c) * t * t);
    }

    private static void F1DotF2(double s0, double s1, double s2, double s3, Span<double> coeff)
    {
        var a = s1 - s0;
        var b = s2 - 2 * s1 + s0;
        var c = s3 + 3 * (s1 - s2) - s0;
        coeff[0] = c * c;
        coeff[1] = 3 * b * c;
        coeff[2] = 2 * b * b + c * a;
        coeff[3] = a * b;
    }

    private static int ComplexBreak(SKPoint[] p, float[] t)
    {
        double[] x = [p[0].X, p[1].X, p[2].X, p[3].X], y = [p[0].Y, p[1].Y, p[2].Y, p[3].Y];
        var monoX = PreciselyBetween(x[0], x[1], x[3]) && PreciselyBetween(x[0], x[2], x[3]);
        var monoY = PreciselyBetween(y[0], y[1], y[3]) && PreciselyBetween(y[0], y[2], y[3]);
        if (monoX && monoY) return 0;
        double[] tt = new double[2], ss = new double[2];
        var type = ClassifyCubic(p, tt, ss);
        if (type == CubicType.Loop)
        {
            double td = tt[0], te = tt[1], sd = ss[0], se = ss[1];
            if (RoughlyBetween(0, td, sd) && RoughlyBetween(0, te, se))
            {
                t[0] = (float)((td * se + te * sd) / (2 * sd * se));
                return t[0] > 0 && t[0] < 1 ? 1 : 0;
            }
        }
        if (type is CubicType.Loop or CubicType.Serpentine or CubicType.LocalCusp or CubicType.CuspAtInfinity)
        {
            // findInflections
            double ax = x[1] - x[0], ay = y[1] - y[0];
            double bx = x[2] - 2 * x[1] + x[0], by = y[2] - 2 * y[1] + y[0];
            double cx = x[3] + 3 * (x[1] - x[2]) - x[0], cy = y[3] + 3 * (y[1] - y[2]) - y[0];
            Span<double> inflectionTs = stackalloc double[2];
            var infTCount = QuadRootsValidT(bx * cy - by * cx, ax * cy - ay * cx, ax * by - ay * bx, inflectionTs);
            // findMaxCurvature
            Span<double> cX = stackalloc double[4], cY = stackalloc double[4];
            F1DotF2(x[0], x[1], x[2], x[3], cX);
            F1DotF2(y[0], y[1], y[2], y[3], cY);
            for (var i = 0; i < 4; i++) cX[i] = cX[i] + cY[i];
            Span<double> maxCurvature = stackalloc double[3];
            var roots = CubicRootsValidT(cX[0], cX[1], cX[2], cX[3], maxCurvature);
            if (infTCount == 2)
            {
                for (var i = 0; i < roots; i++)
                    if (DBetween(inflectionTs[0], maxCurvature[i], inflectionTs[1]))
                    {
                        t[0] = (float)maxCurvature[i];
                        return t[0] > 0 && t[0] < 1 ? 1 : 0;
                    }
            }
            else
            {
                var resultCount = 0;
                var precision = (Length(x[1] - x[0], y[1] - y[0]) + Length(x[2] - x[1], y[2] - y[1]) + Length(x[3] - x[2], y[3] - y[2])) / 256 * 2;
                for (var i = 0; i < roots; i++)
                {
                    var testT = maxCurvature[i];
                    if (0 >= testT || testT >= 1) continue;
                    var len = Length(DerivativeAtT(x[0], x[1], x[2], x[3], testT), DerivativeAtT(y[0], y[1], y[2], y[3], testT));
                    if (len < precision) t[resultCount++] = (float)testT;
                }
                if (resultCount == 0 && infTCount == 1)
                {
                    t[0] = (float)inflectionTs[0];
                    resultCount = t[0] > 0 && t[0] < 1 ? 1 : 0;
                }
                return resultCount;
            }
        }
        return 0;
    }

    private static double InterpCubic(double a, double b, double c, double d, double t)
    {
        static double I(double x, double y, double t) => x + (y - x) * t;
        double ab = I(a, b, t), bc = I(b, c, t), cd = I(c, d, t);
        return I(I(ab, bc, t), I(bc, cd, t), t);
    }

    /// <summary>SkDCubic::SubDivide(points, t1, t2): the cubic between t1 and t2, in doubles.</summary>
    private static double[] SubDivide(SKPoint[] p, double t1, double t2)
    {
        double[] x = [p[0].X, p[1].X, p[2].X, p[3].X], y = [p[0].Y, p[1].Y, p[2].Y, p[3].Y];
        if (t1 == 0 || t2 == 1)
        {
            if (t1 == 0 && t2 == 1) return [x[0], y[0], x[1], y[1], x[2], y[2], x[3], y[3]];
            var t = t1 == 0 ? t2 : t1;
            var cx = ChopAt(x, t);
            var cy = ChopAt(y, t);
            var o = t1 == 0 ? 0 : 3;
            return [cx[o], cy[o], cx[o + 1], cy[o + 1], cx[o + 2], cy[o + 2], cx[o + 3], cy[o + 3]];
        }
        var r = new double[8];
        double ax = r[0] = InterpCubic(x[0], x[1], x[2], x[3], t1);
        double ay = r[1] = InterpCubic(y[0], y[1], y[2], y[3], t1);
        var ex = InterpCubic(x[0], x[1], x[2], x[3], (t1 * 2 + t2) / 3);
        var ey = InterpCubic(y[0], y[1], y[2], y[3], (t1 * 2 + t2) / 3);
        var fx = InterpCubic(x[0], x[1], x[2], x[3], (t1 + t2 * 2) / 3);
        var fy = InterpCubic(y[0], y[1], y[2], y[3], (t1 + t2 * 2) / 3);
        double dx = r[6] = InterpCubic(x[0], x[1], x[2], x[3], t2);
        double dy = r[7] = InterpCubic(y[0], y[1], y[2], y[3], t2);
        var mx = ex * 27 - ax * 8 - dx;
        var my = ey * 27 - ay * 8 - dy;
        var nx = fx * 27 - ax - dx * 8;
        var ny = fy * 27 - ay - dy * 8;
        r[2] = (mx * 2 - nx) / 18;
        r[3] = (my * 2 - ny) / 18;
        r[4] = (nx * 2 - mx) / 18;
        r[5] = (ny * 2 - my) / 18;
        return r;
    }

    /// <summary>One coordinate of SkDCubic::chopAt: 7 values (first cubic 0..3, second 3..6).</summary>
    private static double[] ChopAt(double[] c, double t)
    {
        if (t == 0.5)
            return [c[0], (c[0] + c[1]) / 2, (c[0] + 2 * c[1] + c[2]) / 4, (c[0] + 3 * (c[1] + c[2]) + c[3]) / 8,
                    (c[1] + 2 * c[2] + c[3]) / 4, (c[2] + c[3]) / 2, c[3]];
        static double I(double x, double y, double t) => x + (y - x) * t;
        double ab = I(c[0], c[1], t), bc = I(c[1], c[2], t), cd = I(c[2], c[3], t);
        double abc = I(ab, bc, t), bcd = I(bc, cd, t), abcd = I(abc, bcd, t);
        return [c[0], ab, abc, abcd, bcd, cd, c[3]];
    }

    private static bool ToFloatPoints(double[] d, SKPoint[] pts)
    {
        var f = new float[8];
        for (var i = 0; i < 8; i++)
        {
            f[i] = (float)d[i];
            if (Math.Abs(f[i]) < FltEpsilonOrderableErr) f[i] = 0;
        }
        for (var i = 0; i < 4; i++) pts[i] = new SKPoint(f[2 * i], f[2 * i + 1]);
        return f.All(float.IsFinite);
    }

    // ---------------------------------------------------------------- segment bounds (SkDRect::setBounds)

    private static SKRect Rect(double l, double t, double r, double b) => new((float)l, (float)t, (float)r, (float)b);

    private static int QuadExtrema(double a, double b, double c, Span<double> t)
    {
        double numer = a - b, denom = a - b - b + c;
        if (numer < 0) { numer = -numer; denom = -denom; }
        if (denom == 0 || numer == 0 || numer >= denom) return 0;
        var r = numer / denom;
        if (r == 0) return 0;
        t[0] = r;
        return 1;
    }

    private static SKRect QuadBounds(SKPoint p0, SKPoint p1, SKPoint p2)
    {
        double l = Math.Min(p0.X, p2.X), t = Math.Min(p0.Y, p2.Y), r = Math.Max(p0.X, p2.X), b = Math.Max(p0.Y, p2.Y);
        Span<double> ts = stackalloc double[2];
        var n = 0;
        if (!DBetween(p0.X, p1.X, p2.X)) n += QuadExtrema(p0.X, p1.X, p2.X, ts[n..]);
        if (!DBetween(p0.Y, p1.Y, p2.Y)) n += QuadExtrema(p0.Y, p1.Y, p2.Y, ts[n..]);
        for (var i = 0; i < n; i++)
        {
            var tv = ts[i];
            double x, y;
            if (tv == 0) { x = p0.X; y = p0.Y; }
            else if (tv == 1) { x = p2.X; y = p2.Y; }
            else
            {
                var u = 1 - tv;
                double a = u * u, bb = 2 * u * tv, c = tv * tv;
                x = a * p0.X + bb * p1.X + c * p2.X;
                y = a * p0.Y + bb * p1.Y + c * p2.Y;
            }
            l = Math.Min(l, x); t = Math.Min(t, y); r = Math.Max(r, x); b = Math.Max(b, y);
        }
        return Rect(l, t, r, b);
    }

    private static int ConicExtrema(double p0, double p1, double p2, float w, Span<double> t)
    {
        var p20 = p2 - p0;
        var p10 = p1 - p0;
        var wp10 = w * p10;
        Span<double> roots = stackalloc double[2];
        var n = QuadRootsValidT(w * p20 - p20, p20 - 2 * wp10, wp10, roots);
        if (n == 1) { t[0] = roots[0]; return 1; }
        return 0;
    }

    private static double ConicNumerator(double s0, double s1, double s2, float w, double t)
    {
        var s1w = s1 * w;
        var C = s0;
        var A = s2 - 2 * s1w + C;
        var B = 2 * (s1w - C);
        return (A * t + B) * t + C;
    }

    private static SKRect ConicBounds(SKPoint p0, SKPoint p1, SKPoint p2, float w)
    {
        double l = Math.Min(p0.X, p2.X), t = Math.Min(p0.Y, p2.Y), r = Math.Max(p0.X, p2.X), b = Math.Max(p0.Y, p2.Y);
        Span<double> ts = stackalloc double[2];
        var n = 0;
        if (!DBetween(p0.X, p1.X, p2.X)) n += ConicExtrema(p0.X, p1.X, p2.X, w, ts[n..]);
        if (!DBetween(p0.Y, p1.Y, p2.Y)) n += ConicExtrema(p0.Y, p1.Y, p2.Y, w, ts[n..]);
        for (var i = 0; i < n; i++)
        {
            var tv = ts[i];
            double x, y;
            if (tv == 0) { x = p0.X; y = p0.Y; }
            else if (tv == 1) { x = p2.X; y = p2.Y; }
            else
            {
                double B = 2 * (w - 1); // float arithmetic, then widened (conic_eval_denominator)
                var den = (-B * tv + B) * tv + 1;
                x = ConicNumerator(p0.X, p1.X, p2.X, w, tv) / den;
                y = ConicNumerator(p0.Y, p1.Y, p2.Y, w, tv) / den;
            }
            l = Math.Min(l, x); t = Math.Min(t, y); r = Math.Max(r, x); b = Math.Max(b, y);
        }
        return Rect(l, t, r, b);
    }

    private static int CubicExtrema(double a, double b, double c, double d, Span<double> t)
    {
        var A = d - a + 3 * (b - c);
        var B = 2 * (a - b - b + c);
        var C = b - a;
        return QuadRootsValidT(A, B, C, t);
    }

    private static SKRect CubicBounds(SKPoint p0, SKPoint p1, SKPoint p2, SKPoint p3)
    {
        double l = Math.Min(p0.X, p3.X), t = Math.Min(p0.Y, p3.Y), r = Math.Max(p0.X, p3.X), b = Math.Max(p0.Y, p3.Y);
        Span<double> ts = stackalloc double[4];
        var n = 0;
        if (!(PreciselyBetween(p0.X, p1.X, p3.X) && PreciselyBetween(p0.X, p2.X, p3.X))) n += CubicExtrema(p0.X, p1.X, p2.X, p3.X, ts[n..]);
        if (!(PreciselyBetween(p0.Y, p1.Y, p3.Y) && PreciselyBetween(p0.Y, p2.Y, p3.Y))) n += CubicExtrema(p0.Y, p1.Y, p2.Y, p3.Y, ts[n..]);
        for (var i = 0; i < n; i++)
        {
            var tv = ts[i];
            double x, y;
            if (tv == 0) { x = p0.X; y = p0.Y; }
            else if (tv == 1) { x = p3.X; y = p3.Y; }
            else
            {
                var u = 1 - tv;
                var u2 = u * u;
                var a = u2 * u;
                var bb = 3 * u2 * tv;
                var t2 = tv * tv;
                var c = 3 * u * t2;
                var d = t2 * tv;
                x = a * p0.X + bb * p1.X + c * p2.X + d * p3.X;
                y = a * p0.Y + bb * p1.Y + c * p2.Y + d * p3.Y;
            }
            l = Math.Min(l, x); t = Math.Min(t, y); r = Math.Max(r, x); b = Math.Max(b, y);
        }
        return Rect(l, t, r, b);
    }
}
