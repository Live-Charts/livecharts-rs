using System.Collections.Concurrent;
using System.Globalization;
using System.Text;
using System.Text.Json;
using LiveChartsCore.Kernel;

namespace LiveChartsSpec;

/// <summary>
/// Formatters (labelers, data label and tooltip formatters) as text templates instead of lambdas.
/// A template is text with {expression} or {expression:format} parts (see <see cref="Expr"/>):
///   "{value:N2} $"   "{model.name}"   "{series}: {value}"   "{value &lt; 0 ? '−' : '+'}{abs(value):N0}"
/// A string that starts with '=' is a single expression whose result is returned as is (for
/// non-string delegates, e.g. "=index * 0.1").
/// Names for a chart point: value secondary tertiary quaternary quinary index series model
/// stacked (.share .total .start .end) point visual; for a labeler: value (its argument).
/// Formats are the spec's subset of .NET's format strings, in the invariant culture (<see cref="SpecFormat"/>); a
/// format outside it is an error. "@name" names a host function, which the oracle cannot provide (an error).
/// </summary>
public static class Templates
{
    private static readonly ConcurrentDictionary<string, Func<Func<string, object?>, object?>> s_cache = new();

    public static Delegate Compile(JsonElement v, Type delegateType)
    {
        var template = v.ValueKind == JsonValueKind.String ? v.GetString()! : v.GetProperty("template").GetString()!;
        // the generated table holds a typed Make1/Make2 call per delegate type (Reflect)
        return Reflect.CompileTemplate(delegateType, template);
    }

    /// <summary>A one-argument template delegate (a formatter: point -> text, value -> text).</summary>
    public static Func<T, TResult> Make1<T, TResult>(string template)
    {
        var eval = Get(template);
        return arg => Cast<TResult>(eval(Names(arg)));
    }

    /// <summary>A two-argument template delegate ((model, index) mappers and similar).</summary>
    public static Func<T1, T2, TResult> Make2<T1, T2, TResult>(string template)
    {
        var eval = Get(template);
        // (model, index) mappers and similar
        return (a, b) => Cast<TResult>(eval(n => n switch { "model" => a, "index" => b, "value" => a, _ => Names(a)(n) }));
    }

    public static TResult Cast<TResult>(object? v)
    {
        if (v is TResult r) return r;
        if (typeof(TResult) == typeof(string)) return (TResult)(object)Convert.ToString(v, CultureInfo.CurrentCulture)!;
        if (v is null) return default!;
        var t = Nullable.GetUnderlyingType(typeof(TResult)) ?? typeof(TResult);
        // a color string where a color is expected (color mappers: "='#ff0000'", "{model.color}")
        if (v is string color && t == typeof(SkiaSharp.SKColor)) return (TResult)(object)Registry.Color(color);
        if (v is string lvc && t == typeof(LiveChartsCore.Drawing.LvcColor)) { var c = Registry.Color(lvc); return (TResult)(object)new LiveChartsCore.Drawing.LvcColor(c.Red, c.Green, c.Blue, c.Alpha); }
        if (t == typeof(double) || t == typeof(float) || t == typeof(int)) return (TResult)Convert.ChangeType(Expr.Num(v), t, CultureInfo.InvariantCulture);
        if (t == typeof(bool)) return (TResult)(object)Expr.Truthy(v);
        throw new SpecException($"cannot use {v.GetType().Name} as {typeof(TResult).Name}");
    }

    /// <summary>Evaluates a template (or "=expression") with the given names.</summary>
    public static object? Evaluate(string template, Func<string, object?> names) => Get(template)(names);

    private static Func<Func<string, object?>, object?> Get(string template) => s_cache.GetOrAdd(template, Build);

    private static Func<Func<string, object?>, object?> Build(string t)
    {
        // "@name": a host function (spec/SPEC.md 4a, tier 3), which only a host can register; the oracle has none
        if (t.StartsWith('@')) throw new SpecException($"the host function '{t}' is not registered (the oracle has no host functions)");
        if (t.StartsWith('=')) { var e = Expr.Parse(t[1..]); return e.Evaluate; }

        var parts = new List<Func<Func<string, object?>, string>>();
        var text = new StringBuilder();
        for (var i = 0; i < t.Length; i++)
        {
            if (t[i] == '{' && i + 1 < t.Length && t[i + 1] == '{') { text.Append('{'); i++; continue; }
            if (t[i] == '}' && i + 1 < t.Length && t[i + 1] == '}') { text.Append('}'); i++; continue; }
            if (t[i] != '{') { text.Append(t[i]); continue; }

            if (text.Length > 0) { var lit = text.ToString(); parts.Add(_ => lit); text.Clear(); }
            var e = Expr.Parse(t, i + 1, out var end);
            while (end < t.Length && char.IsWhiteSpace(t[end])) end++;
            string? format = null;
            if (end < t.Length && t[end] == ':')
            {
                var close = t.IndexOf('}', end);
                format = t[(end + 1)..close];
                end = close;
                SpecFormat.CheckAny(format);
            }
            if (end >= t.Length || t[end] != '}') throw new SpecException($"expected '}}' in template '{t}'");
            parts.Add(n => e.Evaluate(n) is var v && v is IFormattable f ? SpecFormat.Format(f, format) : v?.ToString() ?? "");
            i = end;
        }
        if (text.Length > 0) { var lit = text.ToString(); parts.Add(_ => lit); }
        return n => string.Concat(parts.Select(p => p(n)));
    }

    /// <summary>The names an expression sees for a delegate argument.</summary>
    public static Func<string, object?> Names(object? arg)
    {
        if (arg is ChartPoint p)
            return name => name switch
            {
                "value" => p.Coordinate.PrimaryValue,
                "secondary" => p.Coordinate.SecondaryValue,
                "tertiary" => p.Coordinate.TertiaryValue,
                "quaternary" => p.Coordinate.QuaternaryValue,
                "quinary" => p.Coordinate.QuinaryValue,
                "index" => (double)p.Index,
                "series" => p.Context.Series?.Name, // null for the empty points of null values
                "model" => p.Context.DataSource,
                "stacked" => p.StackedValue,
                "point" => p,
                "visual" => p.Context.Visual,
                _ => throw new SpecException($"unknown name '{name}'")
            };
        return name => name switch
        {
            "value" => arg,
            _ => throw new SpecException($"unknown name '{name}'")
        };
    }

    public static object? Member(object? source, string path)
    {
        foreach (var part in path.Split('.'))
        {
            if (source is null) return null;
            if (source is IDictionary<string, object?> d) { source = d.TryGetValue(part, out var x) ? x : null; continue; }
            if (int.TryParse(part, out var index) && source is System.Collections.IList list) { source = index < 0 ? list[list.Count + index] : list[index]; continue; }
            var prop = Reflect.FindGetter(source.GetType(), part)
                ?? throw new SpecException($"'{source.GetType().Name}' has no member '{part}'");
            source = prop.GetValue(source);
        }
        return source;
    }
}
