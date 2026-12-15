using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;
using System.Text;

namespace LiveChartsRs.Native;

/// <summary>
/// The host's text measurement (LVC_TEXT_HOST, lvc_text_host): the four questions the engine asks about fonts. The
/// methods run inside the library's calls that load, measure or update a chart, on the calling thread; they must
/// not call the library (it would return <see cref="LvcStatus.Busy"/>). Return false when a question cannot be
/// answered: the library logs a warning once and lays the text out with no size.
/// </summary>
public interface ITextHost
{
    /// <summary>The family the default typeface resolves to (SKTypeface.Default, e.g. "Segoe UI").</summary>
    string DefaultFamily { get; }

    /// <summary>Whether the family exists (the engine falls back to the default family otherwise); null when unknown.</summary>
    bool? HasFamily(string family);

    /// <summary>
    /// The font's metrics at 2048 px, positive: ascent, descent, leading, cap height, x height. weight is a CSS
    /// weight (400 normal, 700 bold); slant is 0 upright, 1 italic, 2 oblique.
    /// </summary>
    bool FontMetrics(string family, int weight, int slant, Span<float> metrics);

    /// <summary>
    /// The advances of <paramref name="text"/> at 512 px, one per code point (advances.Length of them): code point
    /// i's own advance plus the kerning of the pair (i, i + 1); a ligature's later code points get 0.
    /// </summary>
    bool Shape(string family, int weight, int slant, string text, Span<int> advances);
}

/// <summary>The lvc_text_host callbacks, forwarding to the process' <see cref="ITextHost"/>.</summary>
internal static unsafe class TextHostBridge
{
    private const int Ok = 0, NotFound = 7, Internal = 99;

    private static ITextHost? s_host;
    private static byte* s_defaultFamily;
    private static nuint s_defaultFamilyLength;
    private static NativeMethods.TextHost* s_native;
    private static Exception? s_lastException;

    /// <summary>The first exception a callback threw (it is reported as a failed answer).</summary>
    public static Exception? LastException => s_lastException;

    /// <summary>The lvc_text_host for <paramref name="host"/>; native memory kept for the life of the process.</summary>
    public static NativeMethods.TextHost* Create(ITextHost host)
    {
        s_host = host;
        var family = Encoding.UTF8.GetBytes(host.DefaultFamily);
        s_defaultFamily = (byte*)NativeMemory.Alloc((nuint)family.Length + 1);
        family.AsSpan().CopyTo(new Span<byte>(s_defaultFamily, family.Length));
        s_defaultFamily[family.Length] = 0;
        s_defaultFamilyLength = (nuint)family.Length;

        s_native = (NativeMethods.TextHost*)NativeMemory.AllocZeroed((nuint)sizeof(NativeMethods.TextHost));
        s_native->StructSize = (uint)sizeof(NativeMethods.TextHost);
        s_native->DefaultFamily = &DefaultFamily;
        s_native->HasFamily = &HasFamily;
        s_native->FontMetrics = &FontMetrics;
        s_native->Shape = &Shape;
        return s_native;
    }

    private static int Fail(Exception e)
    {
        s_lastException ??= e;
        return Internal;
    }

    [UnmanagedCallersOnly(CallConvs = [typeof(CallConvCdecl)])]
    private static int DefaultFamily(nint userData, byte** family, nuint* length)
    {
        *family = s_defaultFamily;
        *length = s_defaultFamilyLength;
        return Ok;
    }

    [UnmanagedCallersOnly(CallConvs = [typeof(CallConvCdecl)])]
    private static int HasFamily(nint userData, byte* family, nuint familyLength, int* exists)
    {
        try
        {
            var answer = s_host!.HasFamily(NativeMethods.Utf8(family, familyLength));
            if (answer is not { } yes) return NotFound;
            *exists = yes ? 1 : 0;
            return Ok;
        }
        catch (Exception e)
        {
            return Fail(e);
        }
    }

    [UnmanagedCallersOnly(CallConvs = [typeof(CallConvCdecl)])]
    private static int FontMetrics(nint userData, byte* family, nuint familyLength, int weight, int slant, float* metrics)
    {
        try
        {
            Span<float> values = stackalloc float[5];
            if (!s_host!.FontMetrics(NativeMethods.Utf8(family, familyLength), weight, slant, values)) return NotFound;
            values.CopyTo(new Span<float>(metrics, 5));
            return Ok;
        }
        catch (Exception e)
        {
            return Fail(e);
        }
    }

    [UnmanagedCallersOnly(CallConvs = [typeof(CallConvCdecl)])]
    private static int Shape(nint userData, byte* family, nuint familyLength, int weight, int slant, byte* text,
        nuint textLength, int* advances, nuint count)
    {
        try
        {
            var span = new Span<int>(advances, checked((int)count));
            span.Clear();
            return s_host!.Shape(NativeMethods.Utf8(family, familyLength), weight, slant, NativeMethods.Utf8(text, textLength), span)
                ? Ok
                : NotFound;
        }
        catch (Exception e)
        {
            return Fail(e);
        }
    }
}
