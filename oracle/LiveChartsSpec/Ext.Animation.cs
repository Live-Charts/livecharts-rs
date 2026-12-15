using System.Collections;
using System.Globalization;
using System.Runtime.CompilerServices;
using System.Text.Json;
using LiveChartsCore;
using LiveChartsCore.Drawing;

namespace LiveChartsSpec;

/// <summary>
/// Animation settings.
///
/// Easing names: wherever a property takes an easing function (Func&lt;float, float&gt;: easingFunction on
/// charts and series...), a string names one of the LiveCharts EasingFunctions, camelCase:
///   "bounceOut", "cubicInOut", "lineal"...           the EasingFunctions.&lt;Name&gt; functions
///   "customElasticOut(1.5, 0.6)", "cubicBezier(...)"  the EasingFunctions.Build&lt;Name&gt;(args) builders
/// A string starting with '=' is still an expression of t ("=t * t") - names: value (the time t).
///
/// "pointAnimation" on a series: {"duration": 3000, "easing": "customElasticOut(1.5, 0.6)", "delay": "=index / count"}
/// - the transition every point visual uses (the C# of a PointMeasured callback that calls
/// point.Context.Visual.SetTransition(new Animation(easing, duration))). "delay" (optional) is an expression
/// over the point (formatter names plus count = the number of values) giving the fraction of the duration the
/// point waits before it moves: the eased time is easing((t - delay) / (1 - delay)), 0 before the delay.
/// </summary>
public static class Animations
{
    [ModuleInitializer]
    internal static void Register()
    {
        Spec.HostConverters.Add((v, t) =>
            t == typeof(Func<float, float>) && v.ValueKind == JsonValueKind.String && v.GetString() is { } s && !s.StartsWith('=')
                ? (true, Easing(s))
                : (false, null));
        Registry.SeriesKeys["pointAnimation"] = AttachPointAnimation;
    }

    /// <summary>"bounceOut" or "customElasticOut(1.5, 0.6)": an EasingFunctions member by name.</summary>
    public static Func<float, float> Easing(string text)
    {
        var open = text.IndexOf('(');
        var name = (open < 0 ? text : text[..open]).Trim();
        var pascal = char.ToUpperInvariant(name[0]) + name[1..];
        // the EasingFunctions members come from the generated table (Reflect), case-insensitive
        if (open < 0)
            return Reflect.Easing(pascal) ?? throw new SpecException($"unknown easing '{text}'");

        var args = text[(open + 1)..text.LastIndexOf(')')]
            .Split(',', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries)
            .Select(a => float.Parse(a, CultureInfo.InvariantCulture)).ToArray();
        return Reflect.EasingBuilder("Build" + pascal, args) ?? Reflect.EasingBuilder(pascal, args)
            ?? throw new SpecException($"unknown easing builder '{text}'");
    }

    private static void AttachPointAnimation(ISeries series, JsonElement v, SpecContext ctx)
    {
        var duration = v.TryGetProperty("duration", out var d)
            ? (TimeSpan)Spec.Convert(d, typeof(TimeSpan), ctx)!
            : TimeSpan.FromMilliseconds(800);
        var easing = v.TryGetProperty("easing", out var e) ? (Func<float, float>)Spec.Convert(e, typeof(Func<float, float>), ctx)! : EasingFunctions.EaseOut;
        var delay = v.TryGetProperty("delay", out var dl) ? dl.ValueKind == JsonValueKind.Number ? dl.GetRawText() : dl.GetString()! : null;

        series.PointMeasured += point =>
        {
            var visual = point.Context.Visual;
            if (visual is null) return;
            var f = easing;
            if (delay is not null)
            {
                var names = Templates.Names(point);
                var wait = (float)Expr.Num(Templates.Evaluate(delay.StartsWith('=') ? delay : "=" + delay,
                    n => n == "count" ? (double)((series.Values as ICollection)?.Count ?? 0) : names(n)));
                f = t => t <= wait ? 0f : easing(Math.Clamp((t - wait) / (1f - wait), 0f, 1f));
            }
            visual.SetTransition(new Animation(f, duration));
        };
    }
}
