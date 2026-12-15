// Portions ported from Skia m88, Copyright (c) 2011 Google Inc., BSD 3-Clause License: see spec/Shim/THIRD-PARTY-NOTICES.md
namespace SkiaSharp;

/// <summary>
/// Managed ports of the native SkiaSharp entry points that the copied SkiaSharp structs call
/// (Managed/*.cs keep the real library's managed code). The matrix functions follow Skia m88's
/// SkMatrix (the Skia SkiaSharp 2.88 ships) operation by operation, including its type-mask fast
/// paths and the double-precision products of the general case, so results match bit for bit.
/// </summary>
internal static unsafe class SkiaApi
{
    // SkMatrix::TypeMask
    private const int Translate = 1, Scale = 2, Affine = 4, Perspective = 8;

    /// <summary>SkMatrix::computeTypeMask (only the bits the callers here need).</summary>
    internal static int TypeMask(in SKMatrix m)
    {
        if (m.Persp0 != 0 || m.Persp1 != 0 || m.Persp2 != 1) return Translate | Scale | Affine | Perspective;
        var mask = 0;
        if (m.TransX != 0 || m.TransY != 0) mask |= Translate;
        // Skia compares the bit patterns as 2's complement ints, so -0 counts as 0
        if (m.SkewX != 0 || m.SkewY != 0) mask |= Affine | Scale;
        else if (m.ScaleX != 1 || m.ScaleY != 1) mask |= Scale;
        return mask;
    }

    private static float MulAddMul(float a, float b, float c, float d) => (float)((double)a * b + (double)c * d);

    private static float RowCol3(float* row, float* col) => row[0] * col[0] + row[1] * col[3] + row[2] * col[6];

    /// <summary>SkMatrix::setConcat(a, b) = a * b. Matrices handed over by SkiaSharp are built with
    /// SkMatrix::MakeAll, whose type mask is unknown, so the "trivially identity" shortcut never applies.</summary>
    internal static SKMatrix Concat(SKMatrix a, SKMatrix b)
    {
        var at = TypeMask(a);
        var bt = TypeMask(b);
        if (((at | bt) & (Affine | Perspective)) == 0)
        {
            return new SKMatrix(
                a.ScaleX * b.ScaleX, 0, a.ScaleX * b.TransX + a.TransX,
                0, a.ScaleY * b.ScaleY, a.ScaleY * b.TransY + a.TransY,
                0, 0, 1);
        }

        var r = new float[9];
        var fa = new[] { a.ScaleX, a.SkewX, a.TransX, a.SkewY, a.ScaleY, a.TransY, a.Persp0, a.Persp1, a.Persp2 };
        var fb = new[] { b.ScaleX, b.SkewX, b.TransX, b.SkewY, b.ScaleY, b.TransY, b.Persp0, b.Persp1, b.Persp2 };
        if (((at | bt) & Perspective) != 0)
        {
            fixed (float* pa = fa, pb = fb)
            {
                r[0] = RowCol3(pa + 0, pb + 0); r[1] = RowCol3(pa + 0, pb + 1); r[2] = RowCol3(pa + 0, pb + 2);
                r[3] = RowCol3(pa + 3, pb + 0); r[4] = RowCol3(pa + 3, pb + 1); r[5] = RowCol3(pa + 3, pb + 2);
                r[6] = RowCol3(pa + 6, pb + 0); r[7] = RowCol3(pa + 6, pb + 1); r[8] = RowCol3(pa + 6, pb + 2);
            }
        }
        else
        {
            r[0] = MulAddMul(fa[0], fb[0], fa[1], fb[3]);
            r[1] = MulAddMul(fa[0], fb[1], fa[1], fb[4]);
            r[2] = MulAddMul(fa[0], fb[2], fa[1], fb[5]) + fa[2];
            r[3] = MulAddMul(fa[3], fb[0], fa[4], fb[3]);
            r[4] = MulAddMul(fa[3], fb[1], fa[4], fb[4]);
            r[5] = MulAddMul(fa[3], fb[2], fa[4], fb[5]) + fa[5];
            r[6] = 0; r[7] = 0; r[8] = 1;
        }
        return new SKMatrix(r[0], r[1], r[2], r[3], r[4], r[5], r[6], r[7], r[8]);
    }

    /// <summary>SkMatrix::invert (affine cases; perspective falls back to doubles).</summary>
    internal static bool TryInvert(in SKMatrix m, out SKMatrix inv)
    {
        var mask = TypeMask(m);
        if (mask == 0) { inv = SKMatrix.Identity; return true; }
        if ((mask & ~(Scale | Translate)) == 0)
        {
            if ((mask & Scale) != 0)
            {
                if (m.ScaleX == 0 || m.ScaleY == 0) { inv = default; return false; }
                var ix = 1f / m.ScaleX;
                var iy = 1f / m.ScaleY;
                inv = new SKMatrix(ix, 0, -m.TransX * ix, 0, iy, -m.TransY * iy, 0, 0, 1);
                return true;
            }
            inv = new SKMatrix(1, 0, -m.TransX, 0, 1, -m.TransY, 0, 0, 1);
            return true;
        }
        if ((mask & Perspective) != 0)
        {
            // not used by SkiaSharpView; plain double inverse
            double a = m.ScaleX, b = m.SkewX, c = m.TransX, d = m.SkewY, e = m.ScaleY, f = m.TransY, g = m.Persp0, h = m.Persp1, i = m.Persp2;
            var det = a * (e * i - f * h) - b * (d * i - f * g) + c * (d * h - e * g);
            if (Math.Abs(det) < 1e-30) { inv = default; return false; }
            var id = 1 / det;
            inv = new SKMatrix((float)((e * i - f * h) * id), (float)((c * h - b * i) * id), (float)((b * f - c * e) * id),
                (float)((f * g - d * i) * id), (float)((a * i - c * g) * id), (float)((c * d - a * f) * id),
                (float)((d * h - e * g) * id), (float)((b * g - a * h) * id), (float)((a * e - b * d) * id));
            return true;
        }
        var det2 = (double)m.ScaleX * m.ScaleY - (double)m.SkewX * m.SkewY;
        const float nearlyZero = 1f / (1 << 12);
        if (Math.Abs((float)det2) <= nearlyZero * nearlyZero * nearlyZero) { inv = default; return false; }
        var invDet = 1.0 / det2;
        inv = new SKMatrix(
            (float)(m.ScaleY * invDet), (float)(-m.SkewX * invDet), (float)(((double)m.SkewX * m.TransY - (double)m.ScaleY * m.TransX) * invDet),
            (float)(-m.SkewY * invDet), (float)(m.ScaleX * invDet), (float)(((double)m.SkewY * m.TransX - (double)m.ScaleX * m.TransY) * invDet),
            0, 0, 1);
        return float.IsFinite(inv.ScaleX) && float.IsFinite(inv.SkewX) && float.IsFinite(inv.TransX) &&
               float.IsFinite(inv.SkewY) && float.IsFinite(inv.ScaleY) && float.IsFinite(inv.TransY);
    }

    /// <summary>SkMatrix::mapXY.</summary>
    internal static SKPoint MapXY(in SKMatrix m, float x, float y)
    {
        var mask = TypeMask(m);
        if ((mask & Perspective) != 0)
        {
            var px = x * m.ScaleX + y * m.SkewX + m.TransX;
            var py = x * m.SkewY + y * m.ScaleY + m.TransY;
            var z = x * m.Persp0 + y * m.Persp1 + m.Persp2;
            if (z != 0) z = 1 / z;
            return new SKPoint(px * z, py * z);
        }
        if ((mask & Affine) != 0)
            return new SKPoint(x * m.ScaleX + y * m.SkewX + m.TransX, x * m.SkewY + y * m.ScaleY + m.TransY);
        return new SKPoint(x * m.ScaleX + m.TransX, y * m.ScaleY + m.TransY);
    }

    /// <summary>SkMatrix::mapRect: scale/translate maps two corners and sorts, otherwise the bounds of four.</summary>
    internal static SKRect MapRect(in SKMatrix m, SKRect src)
    {
        var mask = TypeMask(m);
        if ((mask & (Affine | Perspective)) == 0)
        {
            float l = src.Left * m.ScaleX + m.TransX, t = src.Top * m.ScaleY + m.TransY;
            float r = src.Right * m.ScaleX + m.TransX, b = src.Bottom * m.ScaleY + m.TransY;
            return new SKRect(Math.Min(l, r), Math.Min(t, b), Math.Max(l, r), Math.Max(t, b));
        }
        var p0 = MapXY(m, src.Left, src.Top);
        var p1 = MapXY(m, src.Right, src.Top);
        var p2 = MapXY(m, src.Right, src.Bottom);
        var p3 = MapXY(m, src.Left, src.Bottom);
        return new SKRect(
            Math.Min(Math.Min(p0.X, p1.X), Math.Min(p2.X, p3.X)), Math.Min(Math.Min(p0.Y, p1.Y), Math.Min(p2.Y, p3.Y)),
            Math.Max(Math.Max(p0.X, p1.X), Math.Max(p2.X, p3.X)), Math.Max(Math.Max(p0.Y, p1.Y), Math.Max(p2.Y, p3.Y)));
    }

    internal static bool sk_matrix_try_invert(SKMatrix* matrix, SKMatrix* result)
    {
        var ok = TryInvert(*matrix, out var inv);
        if (ok && result != null) *result = inv;
        return ok;
    }

    internal static void sk_matrix_concat(SKMatrix* result, SKMatrix* first, SKMatrix* second) => *result = Concat(*first, *second);
    internal static void sk_matrix_pre_concat(SKMatrix* result, SKMatrix* matrix) => *result = Concat(*result, *matrix);
    internal static void sk_matrix_post_concat(SKMatrix* result, SKMatrix* matrix) => *result = Concat(*matrix, *result);
    internal static void sk_matrix_map_rect(SKMatrix* matrix, SKRect* dest, SKRect* source) => *dest = MapRect(*matrix, *source);
    internal static void sk_matrix_map_xy(SKMatrix* matrix, float x, float y, SKPoint* result) => *result = MapXY(*matrix, x, y);

    internal static void sk_matrix_map_points(SKMatrix* matrix, SKPoint* dst, SKPoint* src, int count)
    {
        for (var i = 0; i < count; i++) dst[i] = MapXY(*matrix, src[i].X, src[i].Y);
    }

    internal static void sk_matrix_map_vector(SKMatrix* matrix, float x, float y, SKPoint* result)
    {
        var m = *matrix;
        m.TransX = 0; m.TransY = 0;
        *result = MapXY(m, x, y);
    }

    internal static void sk_matrix_map_vectors(SKMatrix* matrix, SKPoint* dst, SKPoint* src, int count)
    {
        for (var i = 0; i < count; i++) sk_matrix_map_vector(matrix, src[i].X, src[i].Y, dst + i);
    }

    internal static float sk_matrix_map_radius(SKMatrix* matrix, float radius)
    {
        SKPoint a, b;
        sk_matrix_map_vector(matrix, radius, 0, &a);
        sk_matrix_map_vector(matrix, 0, radius, &b);
        return MathF.Sqrt(a.Length * b.Length);
    }

    internal static void sk_color4f_from_color(uint color, SKColorF* result) =>
        *result = new SKColorF(((color >> 16) & 0xFF) / 255f, ((color >> 8) & 0xFF) / 255f, (color & 0xFF) / 255f, ((color >> 24) & 0xFF) / 255f);

    internal static SKColor sk_color4f_to_color(SKColorF* c)
    {
        static byte B(float v) => (byte)(int)MathF.Floor(Math.Clamp(v, 0, 1) * 255 + 0.5f);
        return new SKColor(B(c->Red), B(c->Green), B(c->Blue), B(c->Alpha));
    }
}
