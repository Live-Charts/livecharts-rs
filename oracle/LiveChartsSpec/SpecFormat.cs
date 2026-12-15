using System.Globalization;

namespace LiveChartsSpec;

/// <summary>
/// The spec-defined formatting (spec/SPEC.md 4a, tier 1): the format codes templates and <c>format()</c> accept, a
/// subset of .NET's, in the invariant culture. Inside the subset the text is .NET's own; a format outside it is an
/// error, never a silent fallback, so every engine implements the same list (the formatting conformance table,
/// conformance/formatting.tsv, checks it). The Rust engine's port is crates/livecharts-core/src/format.rs.
/// <list type="bullet">
/// <item>numbers: the default (empty, G, R), N, F, P, C and D with an optional precision of 0 to 99 digits (D is
/// defined for doubles that hold an integer: .NET has no D for doubles), and custom patterns of 0 # . , % with quoted
/// text and \ escapes (no sections, exponents or per mille);</item>
/// <item>dates: the standard d, D, t, T, g, G, and custom patterns of yyyy..y, MMMM..M, dddd..d, HH, H, hh, h, mm, m,
/// ss, s, tt, t, f and F (1 to 7), quoted text, \ escapes and non-letter separators;</item>
/// <item>time spans: c (and empty), and custom patterns of d (1 to 8), hh, h, mm, m, ss, s, f and F (1 to 7), quoted
/// text and \ escapes.</item>
/// </list>
/// </summary>
public static class SpecFormat
{
    private static readonly CultureInfo s_inv = CultureInfo.InvariantCulture;

    /// <summary>IFormattable.ToString(format) for a template part or <c>format()</c>: the subset for doubles, dates
    /// and time spans; other IFormattable values as before (the current culture is invariant in the oracle).</summary>
    public static string Format(IFormattable value, string? format) => value switch
    {
        double d => Number(d, format),
        DateTime dt => Date(dt, format),
        TimeSpan ts => Span(ts, format),
        _ => value.ToString(format, CultureInfo.CurrentCulture)
    };

    public static string Number(double v, string? format)
    {
        var f = format ?? "";
        if (IsStandard(f, out var c, out var digits) && char.ToUpperInvariant(c) == 'D')
        {
            CheckNumber(f);
            if (!double.IsFinite(v) || v != Math.Floor(v) || Math.Abs(v) >= 9.2e18)
                throw new SpecException($"the format 'D' needs an integer, and {v.ToString(s_inv)} is not one");
            return ((long)v).ToString("D" + digits, s_inv);
        }
        CheckNumber(f);
        return v.ToString(f, s_inv);
    }

    public static string Date(DateTime v, string? format)
    {
        var f = format ?? "";
        CheckDate(f);
        return v.ToString(f, s_inv);
    }

    public static string Span(TimeSpan v, string? format)
    {
        var f = format ?? "";
        CheckSpan(f);
        return v.ToString(f, s_inv);
    }

    /// <summary>A format whose value's kind is not known yet (a template part): in the subset for some kind.</summary>
    public static void CheckAny(string format)
    {
        try { CheckNumber(format); return; }
        catch (SpecException e)
        {
            if (IsDate(format) || IsSpan(format)) return;
            throw new SpecException($"the format '{format}' is not in the spec's subset for numbers, dates or time spans ({e.Message})");
        }
    }

    private static bool IsDate(string f) { try { CheckDate(f); return true; } catch (SpecException) { return false; } }
    private static bool IsSpan(string f) { try { CheckSpan(f); return true; } catch (SpecException) { return false; } }

    /// <summary>.NET's standard numeric format: a letter, then only digits.</summary>
    private static bool IsStandard(string f, out char letter, out string digits)
    {
        letter = f.Length > 0 ? f[0] : '\0';
        digits = f.Length > 1 ? f[1..] : "";
        return f.Length > 0 && char.IsAsciiLetter(f[0]) && f.Skip(1).All(char.IsAsciiDigit);
    }

    public static void CheckNumber(string f)
    {
        if (f.Length == 0) return;
        if (IsStandard(f, out var c, out var digits))
        {
            var outside = new SpecException(
                $"the number format '{f}' is not in the spec's subset (N, F, P, C, D with 0 to 99 decimals, G, R, or a custom pattern of 0 # . , % and quoted text)");
            if (digits.Length > 2) throw outside;
            switch (char.ToUpperInvariant(c))
            {
                case 'N' or 'F' or 'P' or 'C' or 'D': return;
                case 'G' or 'R' when digits.Length == 0: return;
                default: throw outside;
            }
        }
        for (var i = 0; i < f.Length; i++)
        {
            switch (f[i])
            {
                case ';' or 'E' or 'e' or '‰':
                    throw new SpecException($"'{f[i]}' in the number format '{f}' is not in the spec's subset (no sections, exponents or per mille)");
                case '\'' or '"':
                    var q = f[i++];
                    while (i < f.Length && f[i] != q) i++;
                    if (i >= f.Length) throw new SpecException($"an unterminated quote in the number format '{f}'");
                    break;
                case '\\':
                    if (++i >= f.Length) throw new SpecException($"a trailing '\\' in the number format '{f}'");
                    break;
            }
        }
    }

    private static int Repeat(string f, int i)
    {
        var n = 1;
        while (i + n < f.Length && f[i + n] == f[i]) n++;
        return n;
    }

    /// <summary>A quoted literal from <paramref name="i"/> (the quote; '\' escapes inside): the index after it.</summary>
    private static int Quoted(string f, int i, string what)
    {
        var q = f[i++];
        while (i < f.Length && f[i] != q)
        {
            if (f[i] == '\\' && i + 1 < f.Length) i++;
            i++;
        }
        if (i >= f.Length) throw new SpecException($"an unterminated quote in the {what} format '{f}'");
        return i + 1;
    }

    public static void CheckDate(string f)
    {
        const string list = "the standard d, D, t, T, g, G, or a pattern of yyyy yy y MMMM MMM MM M dddd ddd dd d HH H hh h mm m ss s tt t f F, separators and quoted text";
        if (f is "" or "G" or "d" or "D" or "t" or "T" or "g") return;
        if (f.Length == 1) throw new SpecException($"the date format '{f}' is not in the spec's subset of date formats ({list})");
        for (var i = 0; i < f.Length;)
        {
            var c = f[i];
            var n = Repeat(f, i);
            int max;
            switch (c)
            {
                case 'd' or 'M': max = 4; break;
                case 'y': max = 5; break;
                case 'H' or 'h' or 'm' or 's' or 't': max = 2; break;
                case 'f' or 'F': max = 7; break;
                case '\'' or '"': i = Quoted(f, i, "date"); continue;
                case '\\':
                    if (i + 1 >= f.Length) throw new SpecException($"a trailing '\\' in the date format '{f}'");
                    i += 2;
                    continue;
                case '%':
                    throw new SpecException($"'%' in the date format '{f}' is not in the spec's subset of date formats ({list})");
                default:
                    if (char.IsLetter(c)) throw new SpecException($"'{c}' in the date format '{f}' is not in the spec's subset of date formats ({list})");
                    i++;
                    continue;
            }
            if (n > max) throw new SpecException($"'{f.Substring(i, n)}' in the date format '{f}' is not in the spec's subset of date formats ({list})");
            i += n;
        }
    }

    public static void CheckSpan(string f)
    {
        const string list = "c, or a pattern of d h hh m mm s ss f F, quoted text and \\ escapes";
        if (f is "" or "c") return;
        if (f.Length == 1) throw new SpecException($"the time span format '{f}' is not in the spec's subset of time span formats ({list})");
        for (var i = 0; i < f.Length;)
        {
            var c = f[i];
            var n = Repeat(f, i);
            int max;
            switch (c)
            {
                case 'd': max = 8; break;
                case 'h' or 'm' or 's': max = 2; break;
                case 'f' or 'F': max = 7; break;
                case '\'' or '"': i = Quoted(f, i, "time span"); continue;
                case '\\':
                    if (i + 1 >= f.Length) throw new SpecException($"a trailing '\\' in the time span format '{f}'");
                    i += 2;
                    continue;
                default:
                    throw new SpecException($"'{c}' in the time span format '{f}' is not in the spec's subset of time span formats ({list})");
            }
            if (n > max) throw new SpecException($"'{f.Substring(i, n)}' in the time span format '{f}' is not in the spec's subset of time span formats ({list})");
            i += n;
        }
    }
}
