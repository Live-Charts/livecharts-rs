using System.Reflection;
using LiveChartsCore;
using LiveChartsCore.Drawing;

namespace Oracle;

/// <summary>
/// LiveChartsCore hooks reached by reflection (from the spike's parity Driver): a synchronous pointer move. A live
/// control runs the hover pipeline from a throttled timer; the oracle runs it at a fixed point of the schedule.
/// </summary>
internal static class Internals
{
    private const BindingFlags Any = BindingFlags.Public | BindingFlags.NonPublic | BindingFlags.Instance | BindingFlags.Static;
    private static readonly FieldInfo s_pointerPosition = typeof(Chart).GetField("_pointerPosition", Any)!;
    private static readonly FieldInfo s_isPointerIn = typeof(Chart).GetField("_isPointerIn", Any)!;

    /// <summary>The chart's own TooltipThrottlerUnlocked: GeoMapChart hides Chart's with a private one.</summary>
    private static MethodInfo TooltipPipeline(Type type)
    {
        for (var t = type; t is not null; t = t.BaseType)
            if (t.GetMethod("TooltipThrottlerUnlocked", Any | BindingFlags.DeclaredOnly, Type.EmptyTypes) is { } m) return m;
        throw new MissingMethodException(type.Name, "TooltipThrottlerUnlocked");
    }

    /// <summary>Moves the pointer and runs the hover pipeline synchronously (what the tooltip throttler does).</summary>
    public static void MovePointer(Chart chart, LvcPoint point)
    {
        s_pointerPosition.SetValue(chart, point);
        s_isPointerIn.SetValue(chart, true);
        ((Task)TooltipPipeline(chart.GetType()).Invoke(chart, null)!).Wait();
    }

    /// <summary>A globe's RotateTo is still in flight: a live control measures again after every validated frame.</summary>
    public static bool RotationInFlight(Chart chart) =>
        chart is GeoMapChart map && typeof(GeoMapChart).GetField("_rotation", Any)!.GetValue(map) is Animatable { IsValid: false };
}
