// Portions ported from Skia m88, Copyright (c) 2011 Google Inc., BSD 3-Clause License: see spec/Shim/THIRD-PARTY-NOTICES.md
using LiveChartsBuffer;
using SkiaSharp.Recording;

namespace SkiaSharp;

/// <summary>
/// A canvas that records: every call appends to a <see cref="CommandBuffer"/> (spec/BUFFER.md). It also tracks
/// what callers can read back from a Skia canvas (save count, total matrix, device and local clip bounds),
/// following Skia m88's SkCanvas rules (SkM44 pre-operations, BW clips rounded, AA clips rounded out).
/// </summary>
public class SKCanvas : SKObject
{
    private readonly CommandBuffer _buffer;
    private readonly SKRectI _deviceBounds;
    private readonly Stack<(SKMatrix Matrix, SKRectI Clip)> _stack = new();
    private SKMatrix _matrix = SKMatrix.Identity;
    private SKRectI _clip;

    /// <summary>Records into <paramref name="buffer"/>, which is reset for a <paramref name="width"/> x
    /// <paramref name="height"/> frame.</summary>
    public SKCanvas(CommandBuffer buffer, int width, int height)
    {
        _buffer = buffer;
        _deviceBounds = new SKRectI(0, 0, width, height);
        _clip = _deviceBounds;
        buffer.Reset(width, height);
    }

    /// <summary>The buffer this canvas writes.</summary>
    public CommandBuffer Buffer => _buffer;

    public int SaveCount => _stack.Count + 1;

    public SKMatrix TotalMatrix => _matrix;

    public int Save()
    {
        var count = SaveCount;
        _stack.Push((_matrix, _clip));
        _buffer.Add(Op.Save);
        return count;
    }

    public void Restore()
    {
        if (_stack.Count == 0) return;
        (_matrix, _clip) = _stack.Pop();
        _buffer.Add(Op.Restore);
    }

    public void RestoreToCount(int count)
    {
        if (count < 1) count = 1;
        if (SaveCount <= count) return;
        while (SaveCount > count) (_matrix, _clip) = _stack.Pop();
        _buffer.Add(Op.RestoreToCount, count);
    }

    // ------------------------------------------------------------------ matrix (SkM44 pre-operations)

    public void Translate(SKPoint point) => Translate(point.X, point.Y);

    public void Translate(float dx, float dy)
    {
        if (dx == 0 && dy == 0) return;
        var m = _matrix;
        m.TransX = m.ScaleX * dx + (m.SkewX * dy + m.TransX);
        m.TransY = m.SkewY * dx + (m.ScaleY * dy + m.TransY);
        _matrix = m;
        _buffer.Add(Op.Translate, dx, dy);
    }

    public void Scale(float s) => Scale(s, s);

    public void Scale(SKPoint size) => Scale(size.X, size.Y);

    public void Scale(float sx, float sy)
    {
        if (sx == 1 && sy == 1) return;
        var m = _matrix;
        m.ScaleX *= sx; m.SkewY *= sx; m.Persp0 *= sx;
        m.SkewX *= sy; m.ScaleY *= sy; m.Persp1 *= sy;
        _matrix = m;
        _buffer.Add(Op.Scale, sx, sy);
    }

    public void Scale(float sx, float sy, float px, float py)
    {
        if (sx == 1 && sy == 1) return;
        Translate(px, py);
        Scale(sx, sy);
        Translate(-px, -py);
    }

    public void RotateDegrees(float degrees)
    {
        if (degrees == 0) return;
        var rad = degrees * (3.14159265f / 180);
        var (s, c) = PathGeometry.SinCosSnapToZero(rad);
        PreConcat(new SKMatrix(c, -s, 0, s, c, 0, 0, 0, 1));
        _buffer.Add(Op.RotateDegrees, degrees);
    }

    public void RotateDegrees(float degrees, float px, float py)
    {
        if (degrees == 0) return;
        Translate(px, py);
        RotateDegrees(degrees);
        Translate(-px, -py);
    }

    public void RotateRadians(float radians) => RotateDegrees(radians * 180f / MathF.PI);

    public void Skew(float sx, float sy)
    {
        if (sx == 0 && sy == 0) return;
        PreConcat(new SKMatrix(1, sx, 0, sy, 1, 0, 0, 0, 1));
        _buffer.Add(Op.Skew, sx, sy);
    }

    public void Concat(ref SKMatrix m)
    {
        if (m.IsIdentity) return;
        PreConcat(m);
        _buffer.Add(Op.Concat, m.ScaleX, m.SkewX, m.TransX, m.SkewY, m.ScaleY, m.TransY, m.Persp0, m.Persp1, m.Persp2);
    }

    public void SetMatrix(SKMatrix m)
    {
        _matrix = m;
        _buffer.Add(Op.SetMatrix, m.ScaleX, m.SkewX, m.TransX, m.SkewY, m.ScaleY, m.TransY, m.Persp0, m.Persp1, m.Persp2);
    }

    public void ResetMatrix() => SetMatrix(SKMatrix.Identity);

    /// <summary>SkM44::preConcat restricted to 2D: column j = c0*b0j + (c1*b1j + (c2*b2j + c3*b3j)).</summary>
    private void PreConcat(SKMatrix b)
    {
        var a = _matrix;
        _matrix = new SKMatrix(
            a.ScaleX * b.ScaleX + (a.SkewX * b.SkewY + a.TransX * b.Persp0),
            a.ScaleX * b.SkewX + (a.SkewX * b.ScaleY + a.TransX * b.Persp1),
            a.ScaleX * b.TransX + (a.SkewX * b.TransY + a.TransX * b.Persp2),
            a.SkewY * b.ScaleX + (a.ScaleY * b.SkewY + a.TransY * b.Persp0),
            a.SkewY * b.SkewX + (a.ScaleY * b.ScaleY + a.TransY * b.Persp1),
            a.SkewY * b.TransX + (a.ScaleY * b.TransY + a.TransY * b.Persp2),
            a.Persp0 * b.ScaleX + (a.Persp1 * b.SkewY + a.Persp2 * b.Persp0),
            a.Persp0 * b.SkewX + (a.Persp1 * b.ScaleY + a.Persp2 * b.Persp1),
            a.Persp0 * b.TransX + (a.Persp1 * b.TransY + a.Persp2 * b.Persp2));
    }

    // ------------------------------------------------------------------ clip

    public void ClipRect(SKRect rect, SKClipOperation operation = SKClipOperation.Intersect, bool antialias = false)
    {
        _buffer.Add(Op.ClipRect, rect.Left, rect.Top, rect.Right, rect.Bottom, (float)operation, antialias ? 1 : 0);
        if (operation != SKClipOperation.Intersect) return;
        var dev = SkiaApi.MapRect(_matrix, rect);
        var scaleTranslate = _matrix.SkewX == 0 && _matrix.SkewY == 0 && _matrix.Persp0 == 0 && _matrix.Persp1 == 0 && _matrix.Persp2 == 1;
        if (antialias && scaleTranslate && NearlyIntegral(dev.Left) && NearlyIntegral(dev.Top) && NearlyIntegral(dev.Right) && NearlyIntegral(dev.Bottom))
            antialias = false;
        Intersect(antialias ? RoundOut(dev) : Round(dev));
    }

    public void ClipPath(SKPath path, SKClipOperation operation = SKClipOperation.Intersect, bool antialias = false)
    {
        _buffer.Add(Op.ClipPath, _buffer.Path(path), (float)operation, antialias ? 1 : 0);
        if (operation != SKClipOperation.Intersect) return;
        var dev = SkiaApi.MapRect(_matrix, path.Bounds);
        Intersect(antialias ? RoundOut(dev) : Round(dev));
    }

    private void Intersect(SKRectI r)
    {
        var c = _clip;
        var l = Math.Max(c.Left, r.Left); var t = Math.Max(c.Top, r.Top);
        var ri = Math.Min(c.Right, r.Right); var b = Math.Min(c.Bottom, r.Bottom);
        _clip = l < ri && t < b ? new SKRectI(l, t, ri, b) : SKRectI.Empty;
    }

    private static bool NearlyIntegral(float x)
    {
        const float domain = 1f / 4;
        x += domain / 2;
        return x - MathF.Floor(x) < domain;
    }

    private static int RoundToInt(float x) => (int)MathF.Floor(x + 0.5f);
    private static SKRectI Round(SKRect r) => new(RoundToInt(r.Left), RoundToInt(r.Top), RoundToInt(r.Right), RoundToInt(r.Bottom));
    private static SKRectI RoundOut(SKRect r) => new((int)MathF.Floor(r.Left), (int)MathF.Floor(r.Top), (int)MathF.Ceiling(r.Right), (int)MathF.Ceiling(r.Bottom));

    public SKRectI DeviceClipBounds => _clip;

    public bool GetDeviceClipBounds(out SKRectI bounds)
    {
        bounds = _clip;
        return !bounds.IsEmpty;
    }

    /// <summary>SkCanvas::getLocalClipBounds: the device clip, outset by 1 (antialiasing), mapped back to local space.</summary>
    public SKRect LocalClipBounds
    {
        get
        {
            GetLocalClipBounds(out var r);
            return r;
        }
    }

    public bool GetLocalClipBounds(out SKRect bounds)
    {
        var ib = _clip;
        if (ib.IsEmpty || !SkiaApi.TryInvert(_matrix, out var inverse))
        {
            bounds = SKRect.Empty;
            return false;
        }
        bounds = SkiaApi.MapRect(inverse, new SKRect(ib.Left - 1, ib.Top - 1, ib.Right + 1, ib.Bottom + 1));
        return true;
    }

    // ------------------------------------------------------------------ draws

    public void Clear() => Clear(SKColors.Empty);

    public void Clear(SKColor color)
    {
        _buffer.Add((float)Op.Clear);
        _buffer.AddColor(color);
    }

    public void DrawPaint(SKPaint paint)
    {
        _buffer.UsePaint(paint);
        _buffer.Add(Op.DrawPaint);
    }

    public void DrawColor(SKColor color, SKBlendMode mode = SKBlendMode.Src) =>
        DrawPaint(new SKPaint { Color = color, BlendMode = mode });

    public void DrawRect(float x, float y, float w, float h, SKPaint paint) => DrawRect(SKRect.Create(x, y, w, h), paint);

    public void DrawRect(SKRect rect, SKPaint paint)
    {
        _buffer.UsePaint(paint);
        _buffer.Add(Op.DrawRect, rect.Left, rect.Top, rect.Right, rect.Bottom);
    }

    public void DrawRoundRect(float x, float y, float w, float h, float rx, float ry, SKPaint paint) =>
        DrawRoundRect(SKRect.Create(x, y, w, h), rx, ry, paint);

    public void DrawRoundRect(SKRect rect, SKSize r, SKPaint paint) => DrawRoundRect(rect, r.Width, r.Height, paint);

    public void DrawRoundRect(SKRect rect, float rx, float ry, SKPaint paint)
    {
        _buffer.UsePaint(paint);
        _buffer.Add(Op.DrawRoundRect, rect.Left, rect.Top, rect.Right, rect.Bottom, rx, ry);
    }

    public void DrawOval(float cx, float cy, float rx, float ry, SKPaint paint) =>
        DrawOval(new SKRect(cx - rx, cy - ry, cx + rx, cy + ry), paint);

    public void DrawOval(SKPoint c, SKSize r, SKPaint paint) => DrawOval(c.X, c.Y, r.Width, r.Height, paint);

    public void DrawOval(SKRect rect, SKPaint paint)
    {
        _buffer.UsePaint(paint);
        _buffer.Add(Op.DrawOval, rect.Left, rect.Top, rect.Right, rect.Bottom);
    }

    public void DrawCircle(SKPoint c, float radius, SKPaint paint) => DrawCircle(c.X, c.Y, radius, paint);

    public void DrawCircle(float cx, float cy, float radius, SKPaint paint)
    {
        _buffer.UsePaint(paint);
        _buffer.Add(Op.DrawCircle, cx, cy, radius);
    }

    public void DrawLine(SKPoint p0, SKPoint p1, SKPaint paint) => DrawLine(p0.X, p0.Y, p1.X, p1.Y, paint);

    public void DrawLine(float x0, float y0, float x1, float y1, SKPaint paint)
    {
        _buffer.UsePaint(paint);
        _buffer.Add(Op.DrawLine, x0, y0, x1, y1);
    }

    public void DrawPath(SKPath path, SKPaint paint)
    {
        var id = _buffer.Path(path);
        _buffer.UsePaint(paint);
        _buffer.Add(Op.DrawPath, id);
    }

    public void DrawPoints(SKPointMode mode, SKPoint[] points, SKPaint paint)
    {
        _buffer.UsePaint(paint);
        _buffer.Add(Op.DrawPoints, (float)mode, points.Length);
        foreach (var p in points) { _buffer.Add(p.X); _buffer.Add(p.Y); }
    }

    public void DrawText(SKTextBlob text, float x, float y, SKPaint paint)
    {
        var font = _buffer.Font(text.Font);
        _buffer.UsePaint(paint);
        if (text.Glyphs is null)
        {
            // SKTextBlob.Create(text, font, origin)
            _buffer.Add(Op.DrawText, x + text.Origin.X, y + text.Origin.Y, font);
            _buffer.AddText(text.Text!);
            return;
        }
        var n = text.Glyphs.Length;
        _buffer.Add(Op.DrawTextBlob, x, y, font, n);
        foreach (var g in text.Glyphs) _buffer.Add(g);
        foreach (var p in text.Positions!) { _buffer.Add(p.X); _buffer.Add(p.Y); }
        _buffer.AddText(text.Text ?? "");
    }

    public void DrawText(string text, SKPoint p, SKPaint paint) => DrawText(text, p.X, p.Y, paint);

    public void DrawText(string text, float x, float y, SKPaint paint) => DrawText(text, x, y, paint.GetFont(), paint);

    public void DrawText(string text, float x, float y, SKFont font, SKPaint paint)
    {
        if (paint.TextAlign != SKTextAlign.Left)
        {
            var w = font.MeasureText(text);
            if (paint.TextAlign == SKTextAlign.Center) w *= 0.5f;
            x -= w;
        }
        var blob = SKTextBlob.Create(text, font);
        if (blob is not null) DrawText(blob, x, y, paint);
    }

    public void DrawText(string text, float x, float y, SKTextAlign textAlign, SKFont font, SKPaint paint)
    {
        if (textAlign != SKTextAlign.Left)
        {
            var w = font.MeasureText(text);
            if (textAlign == SKTextAlign.Center) w *= 0.5f;
            x -= w;
        }
        var blob = SKTextBlob.Create(text, font);
        if (blob is not null) DrawText(blob, x, y, paint);
    }

    public void Flush() { }
}
