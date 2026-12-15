using System.Globalization;
using System.Text;
using System.Text.Json;
using LiveChartsSpec;

namespace Oracle;

/// <summary>
/// The formatting conformance table (spec/SPEC.md 4a): values crossed with the spec's format codes, and the frozen
/// expressions and templates, each with the text (or the value) the C# loader gives, in the invariant culture. Every
/// engine must give the same result on every row (the Rust check: crates/conformance/src/formats.rs). A row whose
/// expected result is "error" is a format or an expression outside the spec: an engine must reject it too.
///
/// One row per line, tab-separated: kind (num, date, span, expr, template), the format or the expression or the
/// template, the input (a double as its round-trip text, ticks for dates and time spans, for expressions and
/// templates the id of a "names" row: the names they see, as JSON), and the expected result: "str:" + text, "num:" + round-trip text, "bool:True",
/// "null", "date:" + ticks, "span:" + ticks, or "error". Text is escaped: \\ \t \n \r.
/// </summary>
public static class FormatTable
{
    private static readonly CultureInfo s_inv = CultureInfo.InvariantCulture;

    private static readonly double[] s_numbers =
    [
        0, -0.0, 1, -1, 0.5, 1.5, 2.5, -2.5, 0.125, 0.375, 1.005, 2.675, 0.045, 0.1, 0.1 + 0.2, 1 / 3.0, 2 / 3.0,
        123.456, -123.456, 999.995, 1234.5, 1234567.891, -1234567.891, 9.99999999, 0.00000005, 0.00012345, 1e-5,
        1.5e-7, 42, -42, 1000, 1e6, 1e15, 1e16, 1e17, 9.999e16, 123456789012345678, 1e20, 1e21, -1e21,
        double.Epsilon, double.MaxValue, double.NaN, double.PositiveInfinity, double.NegativeInfinity,
    ];

    private static readonly string[] s_numberFormats =
    [
        "", "G", "R", "g", "r", "N", "N0", "N1", "N2", "N3", "N5", "N15", "n2", "F", "F0", "F1", "F2", "F3", "F6", "F20",
        "f1", "P", "P0", "P1", "P2", "p3", "C", "C0", "C2", "C3", "c1", "D", "D0", "D3", "D8", "d2", "0", "00", "0.0",
        "0.00", "0.##", "#", "#.#", "#.##", "#,##0", "#,##0.00", "#,#", "00000.00", "######0.#######", "0,.0",
        "#,#,,", "0%", "0.0%", "'$'0.00", "0.0 'kg'", "\"x\"#,##0", "\\#0", "0°C", "0 items", "#,##0.00 ¤", " N1 ",
        "#,##0.###", "0.0#", "000", "#0.0#", ".00", "#.", "0.", ",0", "0,0", "0,0.00", "##,#0.00", "0.00,", "#,##0,",
        "%#", "0.0'%'", "0\"%\"", "-0", "(0)", "0.0\\%",
    ];

    /// <summary>Formats outside the subset: each is an error (checked on a few values).</summary>
    private static readonly string[] s_badNumberFormats =
        ["X", "X2", "E2", "e", "G5", "R3", "N100", "0.0E+0", "0;(0)", "0‰", "'open", "0\\", "K"];

    private static readonly DateTime[] s_dates =
    [
        new(1, 1, 1),
        new(2021, 1, 1),
        new DateTime(2021, 1, 1, 13, 5, 7).AddTicks(1234567),
        new DateTime(2024, 2, 29, 23, 59, 59).AddTicks(9999999),
        new DateTime(1999, 9, 9, 9, 9, 9).AddTicks(90000),
        new(2000, 6, 15, 12, 0, 0),
        new DateTime(2026, 12, 12, 18, 0, 0).AddTicks(1000000),
        DateTime.MaxValue,
        new(2023, 7, 4, 0, 30, 0),
    ];

    private static readonly string[] s_dateFormats =
    [
        "", "G", "d", "D", "t", "T", "g", "yyyy", "yy", "yyy", "yyyyy", "MM", "MMM", "MMMM", "dd", "ddd", "dddd", "HH",
        "hh", "mm", "ss", "tt", "yyyy MMM dd", "MMMM dd", "MMM dd", "MM/dd/yyyy HH:mm", "HH:mm:ss.fff", "fffffff",
        "FFFFFFF", "H:m:s", "h:mm tt", "d MMMM yyyy", "dd 'de' MMMM", "\\d d", "yyyy-MM-dd'T'HH:mm:ss", "M/d/yy",
        "t tt", "ss.FFF", "(dddd)",
    ];

    private static readonly string[] s_badDateFormats =
        ["K", "z", "M", "s", "u", "y", "yyyy-MM-ddTHH", "%d", "HHH", "gg", "fffffffff", "'open", "dd zzz", "N0"];

    private static readonly TimeSpan[] s_spans =
    [
        TimeSpan.Zero, new(1), new(150020000), TimeSpan.FromSeconds(-90.5), new(1, 2, 3, 4, 500), TimeSpan.FromDays(100),
        TimeSpan.FromMilliseconds(12345), new(599999999),
    ];

    private static readonly string[] s_spanFormats =
        ["", "c", "fff", "FFF", "ss\\.fff", "hh\\:mm\\:ss", "mm\\:ss", "d\\.hh\\:mm", "dddddddd", "'x'ss", "h\\h", "s\\s", "ss\\.FFF"];

    private static readonly string[] s_badSpanFormats = ["h", "%h", "hh:mm", "t", "g", "G", "T", "hhh", "x", "fffffffff", "'open"];

    private const string NamesA =
        """{"value": 2.5, "index": 3, "secondary": -1.5, "tertiary": 1234.5678, "model": {"name": "Mexico", "population": 126.7, "flag": true, "nothing": null, "tags": ["a", "b", "c"], "nested": {"x": 4}}}""";
    private const string NamesD = """{"value": {"$date": 630822891070000000}, "index": 0}""";
    private const string NamesS = """{"value": {"$span": 150020000}}""";
    private const string NamesN = """{"value": null}""";

    private static readonly string[] s_exprA =
    [
        "1 + 2 * 3", "(1 + 2) * 3", "10 / 4", "10 / 0", "-10 / 0", "0 / 0", "7 % 3", "-7 % 3", "7.5 % 2", "-value",
        "- -value", "!true", "!0", "!''", "!'x'", "!null", "1 < 2", "2 <= 2", "3 > 4", "3 >= 3", "1 == 1", "1 != 1",
        "'a' == 'a'", "'a' == 'b'", "'1' == 1", "1 == '1.0'", "null == null", "null == 0", "null != 'x'",
        "value == 2.5", "true == 1", "'True' == true", "0 / 0 == 0 / 0", "null < 1", "'2' < 10", "1 < 2 && 2 < 3",
        "1 > 2 || 3 > 2", "0 || ''", "value > 2 ? 'big' : 'small'", "value > 3 ? 'a' : value > 2 ? 'b' : 'c'",
        "true ? 1 : 2 ? 3 : 4", "'a' + 'b'", "'n=' + value", "value + 'x'", "1 + 2 + 'x'", "'x' + 1 + 2", "'x' + null",
        "'x' + true", "1e20 + ''", "1e16 + ''", "0.1 + 0.2", "(0.1 + 0.2) + ''", "'v: ' + 1 / 3", "'a\\tb\\n' + \"c\\\"\"",
        "abs(-3.5)", "abs(-0)", "round(2.5)", "round(3.5)", "round(-2.5)", "round(2.675, 2)", "round(1.005, 2)",
        "round(0.125, 2)", "round(1234.5678, 3)", "round(1e17, 2)", "round(1, 16)", "round(1, -1)", "floor(-1.5)",
        "ceil(-1.5)", "ceil(-0.5)", "sqrt(2)", "sqrt(-1)", "pow(2, 10)", "pow(2, 0.5)", "pow(-8, 1 / 3)", "pow(0, 0)",
        "log(10)", "log(0)", "log(-1)", "log(1000, 10)", "log(8, 2)", "log(1, 1)", "log(2, 0)", "sin(1)", "cos(1)",
        "sin(0)", "min(1, 2)", "max(1, 2)", "min(0 / 0, 1)", "max(-0, 0)", "min(-0, 0)", "sign(-3)", "sign(0)",
        "sign(2.5)", "sign(0 / 0)", "if(1, 'a', 'b')", "if(0, 'a', 'b')", "if('', 'a', 'b')",
        "format(1234.5, 'N0')", "format(value, 'P1')", "format(tertiary, '#,##0.0')", "format(1234.5, 'X')",
        "format('text', 'N2')", "format(null, 'N2')", "format(true, 'N2')", "format(1.5, null)", "format(1.5, 2)",
        "format(date(0), 'yyyy')", "format(-0.001, 'N2')", "upper('abc')", "lower('ABC')", "upper(1e20)",
        "upper(null)", "string(1 / 3)", "string(null)", "string(true)", "isNull(null)", "isNull(0)",
        "isNull(model.nothing)", "isNull(model.missing)", "date(0)", "date(630822816000000000)", "date(-1)",
        "date(1e30)", "date(0 / 0)", "date('5')", "isNull(now())", "now() > date(0)", "model.name",
        "model.population * 2", "model.flag", "model.flag + 1", "model.tags.1", "model.tags.-1", "model.nested.x",
        "model.missing", "model.nested.missing", "index + 1", "secondary", "missingName", "'2' * '3'", "'abc' * 2",
        "' 12.5 ' * 2", "'1,000' * 1", "'1e3' * 1", "'Infinity' * 1", "'-infinity' * 1", "'NaN' * 1", "'0x10' * 1",
        "'.5' + 0 + 1", "'.5' * 1", "1 +", "foo(1)", "abs(1, 2)", "round()", "(1", "'abc", "1 2", "1.2.3", "1e",
        "1 < 2 < 3", "@x", "value.", "",
    ];

    private static readonly string[] s_exprD =
    [
        "value", "value + 1", "date(value)", "format(value, 'MMM dd')", "format(value, 'N0')", "value > date(0)",
        "'d: ' + value", "string(value)", "upper(value)", "isNull(value)", "value - date(630822816000000000)",
        "format(value, 'd')", "format(value, '')", "(value - date(0)) / 10000000", "value == date(630822891070000000)",
    ];

    private static readonly string[] s_exprS =
        ["value", "format(value, 'c')", "format(value, 'fff')", "value / 10000", "'s: ' + value", "string(value)"];

    private static readonly string[] s_exprN =
    [
        "value", "value + 1", "value + 'x'", "isNull(value)", "value == null", "!value", "value ? 1 : 2",
        "format(value, 'N2')", "string(value)",
    ];

    private static readonly string[] s_templatesA =
    [
        "{value:N2} items", "{value}", "{{literal}} {value}", "{model.name}: {model.population:N1}M",
        "{value > 2 ? 'up' : 'down'}",
        "{tertiary:N0} → {value:N0} ({value - tertiary >= 0 ? '+' : '−'}{abs(value - tertiary):N0})",
        "{tertiary:0}°C", "{model.name:N2}", "{model.nothing}", "{model.flag}", "{index:D3}", "{value:D3}", "{1 / 3}",
        "=value * 2", "=value > 2", "=null", "=model.name", "{value:X}", "{value:0.0", "{value", "@host",
        "{date(0):yyyy-MM-dd}", "{value:P}", "This is \nA label {value * 100}", "{ value : N1 }", "}", "{}",
        "{value:}", "{secondary:C}", "a}}b{{c",
    ];

    private static readonly string[] s_templatesD = ["{value:yyyy MMM dd}", "{value}", "{value:d}", "{date(value):MMM dd}", "{value:N2}"];

    public static List<string> Rows()
    {
        var rows = new List<string>
        {
            "# The formatting conformance table (spec/SPEC.md 4a; generated by `oracle formats`, do not edit).",
            "# kind\tformat, expression or template\tinput\texpected (str:, num:, bool:, null, date:, span:, error)",
            "# names rows: id, then the names as JSON ({\"$date\": ticks} is a DateTime, {\"$span\": ticks} a TimeSpan)",
        };
        void Row(string kind, string what, string input, Func<string> run)
        {
            string expected;
            try { expected = run(); }
            catch (Exception)
            {
                expected = "error";
            }
            rows.Add($"{kind}\t{Escape(what)}\t{Escape(input)}\t{expected}");
        }

        foreach (var f in s_numberFormats)
            foreach (var v in s_numbers)
                Row("num", f, v.ToString("R", s_inv), () => "str:" + Escape(SpecFormat.Number(v, f)));
        foreach (var f in s_badNumberFormats)
            foreach (var v in new[] { 1.5, -2.0, double.NaN })
                Row("num", f, v.ToString("R", s_inv), () => "str:" + Escape(SpecFormat.Number(v, f)));

        foreach (var f in s_dateFormats.Concat(s_badDateFormats))
            foreach (var d in s_dates)
                Row("date", f, d.Ticks.ToString(s_inv), () => "str:" + Escape(SpecFormat.Date(d, f)));

        foreach (var f in s_spanFormats.Concat(s_badSpanFormats))
            foreach (var t in s_spans)
                Row("span", f, t.Ticks.ToString(s_inv), () => "str:" + Escape(SpecFormat.Span(t, f)));

        // the names expressions and templates see: "names" rows, which the expr and template rows refer to by id
        var envs = new Dictionary<string, string> { ["A"] = NamesA, ["D"] = NamesD, ["S"] = NamesS, ["N"] = NamesN };
        foreach (var (id, json) in envs) rows.Add($"names\t{id}\t{json}\t-");

        foreach (var (id, exprs) in new[] { ("A", s_exprA), ("D", s_exprD), ("S", s_exprS), ("N", s_exprN) })
            foreach (var e in exprs)
                Row("expr", e, id, () => Value(Templates.Evaluate("=" + e, Names(envs[id]))));

        foreach (var (id, templates) in new[] { ("A", s_templatesA), ("D", s_templatesD) })
            foreach (var t in templates)
                Row("template", t, id, () => "str:" + Escape(Templates.Cast<string>(Templates.Evaluate(t, Names(envs[id])))));

        return rows;
    }

    /// <summary>An expression's result, typed.</summary>
    private static string Value(object? v) => v switch
    {
        null => "null",
        double d => "num:" + d.ToString("R", s_inv),
        string s => "str:" + Escape(s),
        bool b => b ? "bool:True" : "bool:False",
        DateTime dt => "date:" + dt.Ticks.ToString(s_inv),
        TimeSpan ts => "span:" + ts.Ticks.ToString(s_inv),
        _ => throw new InvalidOperationException($"a {v.GetType().Name} result"),
    };

    /// <summary>The names an expression sees, from JSON: numbers are doubles, {"$date": ticks}, {"$span": ticks},
    /// other objects are dictionaries (Templates.Member), arrays are lists; an unknown name throws.</summary>
    private static Func<string, object?> Names(string json)
    {
        var root = JsonDocument.Parse(json).RootElement;
        return name => root.TryGetProperty(name, out var v) ? Read(v) : throw new SpecException($"unknown name '{name}'");
    }

    private static object? Read(JsonElement v) => v.ValueKind switch
    {
        JsonValueKind.Number => v.GetDouble(),
        JsonValueKind.String => v.GetString(),
        JsonValueKind.True => true,
        JsonValueKind.False => false,
        JsonValueKind.Object when v.TryGetProperty("$date", out var t) => new DateTime(t.GetInt64()),
        JsonValueKind.Object when v.TryGetProperty("$span", out var t) => new TimeSpan(t.GetInt64()),
        JsonValueKind.Object => v.EnumerateObject().ToDictionary(p => p.Name, p => Read(p.Value)),
        JsonValueKind.Array => v.EnumerateArray().Select(Read).ToArray(),
        _ => null,
    };

    private static string Escape(string s)
    {
        var sb = new StringBuilder(s.Length);
        foreach (var c in s)
            sb.Append(c switch { '\\' => "\\\\", '\t' => "\\t", '\n' => "\\n", '\r' => "\\r", _ => c.ToString() });
        return sb.ToString();
    }
}
