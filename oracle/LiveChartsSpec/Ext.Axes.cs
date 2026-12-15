using System.Runtime.CompilerServices;
using System.Text.Json;
using LiveChartsCore.Kernel.Sketches;
using LiveChartsCore.SkiaSharpView;

namespace LiveChartsSpec;

/// <summary>
/// Scaled axes, as the XAML classes expose them (XamlDateTimeAxis, XamlTimeSpanAxis, XamlLogarithmicAxis):
///   {"type": "dateTimeAxis", "interval": "1.00:00:00", "dateFormatter": "{value:MMMM dd}"}
///   {"type": "timeSpanAxis", "interval": "0:0:0.001", "timeFormatter": "{value:fff}ms"}
///   {"type": "logarithmicAxis", "logBase": 10}
/// interval sets UnitWidth and MinStep (ticks); the formatter is a template whose value is the DateTime /
/// TimeSpan of the label. Defaults are the XAML ones: 1 day + "{value:d}", 1 ms + "{value:fff}ms", base 10.
/// Every other key is an Axis property.
/// </summary>
internal static class AxisTypes
{
    private static readonly HashSet<string> s_dateKeys = ["interval", "dateFormatter"];
    private static readonly HashSet<string> s_timeKeys = ["interval", "timeFormatter"];
    private static readonly HashSet<string> s_logKeys = ["logBase"];

    [ModuleInitializer]
    internal static void Register()
    {
        Registry.Types["dateTimeAxis"] = (v, ctx) =>
        {
            var interval = v.TryGetProperty("interval", out var i) ? (TimeSpan)Spec.Convert(i, typeof(TimeSpan), ctx)! : TimeSpan.FromDays(1);
            var formatter = v.TryGetProperty("dateFormatter", out var f)
                ? (Func<DateTime, string>)Templates.Compile(f, typeof(Func<DateTime, string>))
                : d => d.ToString("d");
            var axis = new DateTimeAxis(interval, formatter);
            Registry.ApplyTypeDefaults(axis, "dateTimeAxis", ctx);
            Spec.SetProperties(axis, v, ctx, s_dateKeys);
            return axis;
        };

        Registry.Types["timeSpanAxis"] = (v, ctx) =>
        {
            var interval = v.TryGetProperty("interval", out var i) ? (TimeSpan)Spec.Convert(i, typeof(TimeSpan), ctx)! : TimeSpan.FromMilliseconds(1);
            var formatter = v.TryGetProperty("timeFormatter", out var f)
                ? (Func<TimeSpan, string>)Templates.Compile(f, typeof(Func<TimeSpan, string>))
                : t => $"{t:fff}ms";
            var axis = new TimeSpanAxis(interval, formatter);
            Registry.ApplyTypeDefaults(axis, "timeSpanAxis", ctx);
            Spec.SetProperties(axis, v, ctx, s_timeKeys);
            return axis;
        };

        Registry.Types["logarithmicAxis"] = (v, ctx) =>
        {
            var axis = new LogarithmicAxis(v.TryGetProperty("logBase", out var b) ? b.GetDouble() : 10d);
            Registry.ApplyTypeDefaults(axis, "logarithmicAxis", ctx);
            Spec.SetProperties(axis, v, ctx, s_logKeys);
            return axis;
        };
    }
}
