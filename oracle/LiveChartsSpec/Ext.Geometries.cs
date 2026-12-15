using System.Collections.Concurrent;
using System.Text.Json;
using LiveChartsCore.Drawing;
using LiveChartsCore.SkiaSharpView.Drawing;
using LiveChartsCore.SkiaSharpView.Drawing.Geometries;
using SkiaSharp;

namespace LiveChartsSpec;

/// <summary>
/// The "geometry" of a series (its point visual):
///   "geometry": "star"                        a built-in geometry (StarGeometry), by name
///   "geometry": "variableSVGPath" + "geometrySvg": "M0 0 L..."   an SVG path (plain series properties)
///   "geometry": {"draw": [commands]}          a procedural geometry: drawing commands whose arguments
///                                             are expressions over the visual's bounds
/// Commands (each draws with the paint the series assigns: fill, stroke, geometryFill...):
///   {"rect": [x, y, w, h]}   {"line": [x1, y1, x2, y2]}   {"circle": [cx, cy, r]}   {"oval": [x, y, w, h]}
///   {"path": "M...", "bounds": [x, y, w, h], "fit": false}   an SVG path drawn in a box (default: the visual)
///   {"for": "i", "from": e, "to": e, "step": e, "draw": [...]}  repeat while i &lt; to (or > to for step &lt; 0)
/// Arguments are numbers or expressions ("x + width", "y + height / 2"); names: x y width height
/// (the visual's bounds, as BoundedDrawnGeometry.X/Y/Width/Height) plus the loop variables.
/// This replaces a C# class deriving BoundedDrawnGeometry that draws on the SkiaSharp canvas.
/// </summary>
public static class Geometries
{
    /// <summary>The visual type of a series "geometry" value, and the GeometrySvg it needs (or null).</summary>
    public static (Type Visual, string? Svg) Resolve(JsonElement g)
    {
        if (g.ValueKind == JsonValueKind.String) return (Registry.Geometry(g.GetString()!), null);
        if (g.ValueKind == JsonValueKind.Object && g.TryGetProperty("draw", out var draw))
        {
            DrawProgram.Get(draw.GetRawText()); // validate now: errors belong to load time
            return (typeof(DrawnGeometry), draw.GetRawText());
        }
        throw new SpecException($"invalid geometry {Spec.Short(g)}: use a name or {{\"draw\": [...]}}");
    }
}

/// <summary>
/// A geometry drawn by a <see cref="DrawProgram"/>. The program travels as the visual's SVGPath (the
/// series' GeometrySvg) so every visual the series creates gets it, legend and tooltip miniatures too.
/// </summary>
public sealed class DrawnGeometry : BoundedDrawnGeometry, IDrawnElement<SkiaSharpDrawingContext>, IVariableSvgPath, ISpecVariables
{
    private DrawProgram? _program;

    // "vars": {"radius": 20} - animatable numbers the draw commands read by name (a C# geometry's own
    // [MotionProperty] floats); the element's "animation" applies to them, behaviors change them with "set"
    private readonly Dictionary<string, LiveChartsCore.Motion.FloatMotionProperty> _vars = new(StringComparer.OrdinalIgnoreCase);

    public void DefineVariable(string name, float value) => _vars[name] = new LiveChartsCore.Motion.FloatMotionProperty(value);

    public bool HasVariable(string name) => _vars.ContainsKey(name);

    public void SetVariable(string name, float value)
    {
        _vars[name].SetMovement(value, this);
        IsValid = false;
    }

    public void AnimateVariables(LiveChartsCore.Drawing.Animation animation)
    {
        foreach (var v in _vars.Values) { v.Animation = animation; v.Finish(); }
    }

    public string? SVGPath
    {
        get;
        set
        {
            field = value;
            _program = value is null ? null : DrawProgram.Get(value);
        }
    }

    public void Draw(SkiaSharpDrawingContext context) =>
        _program?.Run(context, X, Y, Width, Height,
            _vars.Count == 0 ? null : _vars.Select(v => KeyValuePair.Create(v.Key, (object?)(double)v.Value.GetMovement(this))));
}

/// <summary>Compiled drawing commands (see <see cref="Geometries"/>), cached by their JSON text.</summary>
public sealed class DrawProgram
{
    private static readonly ConcurrentDictionary<string, DrawProgram> s_cache = new();
    private readonly List<Action<Scope>> _steps = [];

    private sealed class Scope(SkiaSharpDrawingContext context)
    {
        public readonly SkiaSharpDrawingContext Context = context;
        public readonly SKCanvas Canvas = context.Canvas;
        public SKPaint Paint = context.ActiveSkiaPaint; // a command's own "paint" replaces it while it runs
        public readonly Dictionary<string, object?> Names = [];
        public object? Lookup(string n) => Names.TryGetValue(n, out var v) ? v : throw new SpecException($"unknown name '{n}' in draw commands");
    }

    public static DrawProgram Get(string json) => s_cache.GetOrAdd(json, j =>
    {
        using var doc = JsonDocument.Parse(j);
        return new DrawProgram(doc.RootElement);
    });

    private DrawProgram(JsonElement commands)
    {
        foreach (var c in commands.EnumerateArray()) _steps.Add(Compile(c));
    }

    public void Run(SkiaSharpDrawingContext context, float x, float y, float width, float height) =>
        Run(context, x, y, width, height, null);

    /// <summary>Runs with extra names (a label program sees text and textSize, Ext.Labels.cs).</summary>
    public void Run(SkiaSharpDrawingContext context, float x, float y, float width, float height, IEnumerable<KeyValuePair<string, object?>>? names)
    {
        var s = new Scope(context);
        s.Names["x"] = (double)x; s.Names["y"] = (double)y; s.Names["width"] = (double)width; s.Names["height"] = (double)height;
        if (names is not null) foreach (var (k, v) in names) s.Names[k] = v;
        foreach (var step in _steps) step(s);
    }

    private static Func<Scope, float> Arg(JsonElement v)
    {
        if (v.ValueKind == JsonValueKind.Number) { var d = v.GetSingle(); return _ => d; }
        var text = v.GetString()!;
        var e = Expr.Parse(text.StartsWith('=') ? text[1..] : text);
        return s => (float)Expr.Num(e.Evaluate(s.Lookup));
    }

    private static Func<Scope, float>[] Args(JsonElement v, int n, string cmd)
    {
        if (v.ValueKind != JsonValueKind.Array || v.GetArrayLength() != n) throw new SpecException($"'{cmd}' takes {n} arguments");
        return [.. v.EnumerateArray().Select(Arg)];
    }

    private static Action<Scope> Compile(JsonElement c)
    {
        // "paint": {...} on any command: draw it with its own SKPaint instead of the series paint
        if (c.TryGetProperty("paint", out var own))
        {
            var inner = CompileCommand(c);
            var make = OwnPaint(own);
            return s =>
            {
                var previous = s.Paint;
                using var paint = make();
                s.Paint = paint;
                try { inner(s); } finally { s.Paint = previous; }
            };
        }
        return CompileCommand(c);
    }

    /// <summary>
    /// A command's own paint, the same shape as a spec paint: "#rrggbb" (fill) or
    /// {"color", "style": "fill" | "stroke", "strokeThickness"} (antialiased, as the samples' C# Draw overrides).
    /// </summary>
    private static Func<SKPaint> OwnPaint(JsonElement v)
    {
        if (v.ValueKind == JsonValueKind.String) { var c0 = Registry.Color(v); return () => new SKPaint { Color = c0, Style = SKPaintStyle.Fill, IsAntialias = true }; }
        foreach (var p in v.EnumerateObject())
            if (p.Name is not ("type" or "color" or "style" or "strokeThickness")) throw new SpecException($"drawing paint: unknown key '{p.Name}' (color, style, strokeThickness)");
        var color = v.TryGetProperty("color", out var c) ? Registry.Color(c) : SKColors.Black;
        var style = v.TryGetProperty("style", out var st) ? Reflect.ParseEnum<SKPaintStyle>(st.GetString()!) : SKPaintStyle.Fill;
        float? strokeWidth = v.TryGetProperty("strokeThickness", out var sw) ? sw.GetSingle() : null;
        return () =>
        {
            var p = new SKPaint { Color = color, Style = style, IsAntialias = true };
            if (strokeWidth is { } w) p.StrokeWidth = w;
            return p;
        };
    }

    private static Action<Scope> CompileCommand(JsonElement c)
    {
        if (c.TryGetProperty("text", out var tx))
        {
            // {"text": "Chrome" | "{text}", "at": [x, y], "size"?: 16, "bold"?: true}: text at a baseline point
            // (canvas.DrawText with the command's paint); {..} parts see the names
            var template = tx.GetString()!;
            var at = Args(c.GetProperty("at"), 2, "text");
            float? size = c.TryGetProperty("size", out var sz) ? sz.GetSingle() : null;
            var bold = c.TryGetProperty("bold", out var bd) && bd.GetBoolean();
            return s =>
            {
                var text = template.Contains('{') ? Templates.Evaluate(template, s.Lookup)?.ToString() ?? "" : template;
#pragma warning disable CS0618 // the legacy SKPaint text API, as the samples' C# Draw overrides use it
                var (oldSize, oldBold) = (s.Paint.TextSize, s.Paint.FakeBoldText);
                if (size is { } z) s.Paint.TextSize = z;
                if (bold) s.Paint.FakeBoldText = true;
                s.Canvas.DrawText(text, at[0](s), at[1](s), s.Paint);
                (s.Paint.TextSize, s.Paint.FakeBoldText) = (oldSize, oldBold);
#pragma warning restore CS0618
            };
        }
        if (c.TryGetProperty("rect", out var r))
        {
            var a = Args(r, 4, "rect");
            return s => s.Canvas.DrawRect(a[0](s), a[1](s), a[2](s), a[3](s), s.Paint);
        }
        if (c.TryGetProperty("line", out var l))
        {
            var a = Args(l, 4, "line");
            return s => s.Canvas.DrawLine(a[0](s), a[1](s), a[2](s), a[3](s), s.Paint);
        }
        if (c.TryGetProperty("circle", out var ci))
        {
            var a = Args(ci, 3, "circle");
            return s => s.Canvas.DrawCircle(a[0](s), a[1](s), a[2](s), s.Paint);
        }
        if (c.TryGetProperty("oval", out var o))
        {
            var a = Args(o, 4, "oval");
            return s => s.Canvas.DrawOval(SKRect.Create(a[0](s), a[1](s), a[2](s), a[3](s)), s.Paint);
        }
        if (c.TryGetProperty("path", out var p))
        {
            var path = SKPath.ParseSvgPathData(p.GetString()!) ?? throw new SpecException($"invalid svg path {Spec.Short(p)}");
            var b = c.TryGetProperty("bounds", out var bb) ? Args(bb, 4, "bounds") : null;
            var fit = c.TryGetProperty("fit", out var f) && f.GetBoolean();
            return s =>
            {
                float X = b?[0](s) ?? (float)(double)s.Names["x"]!, Y = b?[1](s) ?? (float)(double)s.Names["y"]!;
                float W = b?[2](s) ?? (float)(double)s.Names["width"]!, H = b?[3](s) ?? (float)(double)s.Names["height"]!;
                Svg.Draw(s.Context, s.Paint, path, X, Y, W, H, fit);
            };
        }
        if (c.TryGetProperty("for", out var loopVar))
        {
            var name = loopVar.GetString()!;
            var from = Arg(c.GetProperty("from"));
            var to = Arg(c.GetProperty("to"));
            var step = c.TryGetProperty("step", out var st) ? Arg(st) : _ => 1f;
            var body = c.GetProperty("draw").EnumerateArray().Select(Compile).ToArray();
            return s =>
            {
                var inc = step(s);
                if (inc == 0) throw new SpecException("'for' step is 0");
                var end = to(s);
                for (var i = from(s); inc > 0 ? i < end : i > end; i += inc)
                {
                    s.Names[name] = (double)i;
                    foreach (var b in body) b(s);
                }
                s.Names.Remove(name);
            };
        }
        throw new SpecException($"unknown draw command {Spec.Short(c)}");
    }
}
