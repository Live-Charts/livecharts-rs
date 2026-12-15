using System.Globalization;
using System.Text;

namespace LiveChartsSpec;

/// <summary>
/// A small expression language for the places where C# samples pass lambdas (formatters, per-point
/// styles, mappings). It is deliberately tiny: literals ('text', 1.5, true, null), names and member
/// access (value, model.name, stacked.share), calls (abs, round, min, max, if, format...), unary - !,
/// * / % + -, comparisons, &amp;&amp; ||, and c ? a : b. '+' joins text when either side is text. Frozen (spec/SPEC.md
/// 4a, tier 2): the function list and the argument counts are fixed, and a call outside them fails when the spec loads.
/// Numbers are doubles; values from the chart (dates, time spans) pass through untouched.
/// </summary>
public sealed class Expr
{
    private readonly Func<Func<string, object?>, object?> _eval;
    private Expr(Func<Func<string, object?>, object?> eval) => _eval = eval;

    /// <summary>The value of a literal ('text', 1.5, true, null), checked when the spec loads (a literal format).</summary>
    private object? Literal { get; init; }

    /// <summary>The fixed function list (spec/SPEC.md 4a, tier 2) and the argument counts each takes.</summary>
    private static readonly Dictionary<string, int[]> s_arity = new()
    {
        ["abs"] = [1], ["round"] = [1, 2], ["floor"] = [1], ["ceil"] = [1], ["sqrt"] = [1], ["pow"] = [2],
        ["log"] = [1, 2], ["sin"] = [1], ["cos"] = [1], ["min"] = [2], ["max"] = [2], ["sign"] = [1], ["if"] = [3],
        ["format"] = [2], ["upper"] = [1], ["lower"] = [1], ["string"] = [1], ["isNull"] = [1], ["now"] = [0],
        ["date"] = [1],
    };

    public object? Evaluate(Func<string, object?> names) => _eval(names);

    /// <summary>
    /// The clock now() reads, in milliseconds: null is the local wall clock (DateTime.Now); a host that controls the
    /// animation clock sets it (HostEngine.SetClock), and now() is then the Unix epoch (1970-01-01T00:00:00, an
    /// unspecified kind) plus that many milliseconds, so a spec that shows it is reproducible (spec/SPEC.md 4a).
    /// </summary>
    public static Func<long>? ControlledClock { get; set; }

    private static DateTime Now() => ControlledClock is { } clock
        ? new DateTime(UnixEpochTicks + clock() * TimeSpan.TicksPerMillisecond)
        : DateTime.Now;

    private const long UnixEpochTicks = 621355968000000000;

    public static Expr Parse(string text) => Parse(text, 0, out var end) is var e && SkipWs(text, end) == text.Length
        ? e
        : throw new SpecException($"unexpected '{text[SkipWs(text, end)..]}' in expression '{text}'");

    /// <summary>Parses from <paramref name="start"/>, stopping at a top-level ':' or '}' (template formats).</summary>
    public static Expr Parse(string text, int start, out int end)
    {
        var p = new Parser(text, start);
        var e = p.Ternary();
        end = p.Pos;
        return e;
    }

    private static int SkipWs(string s, int i) { while (i < s.Length && char.IsWhiteSpace(s[i])) i++; return i; }

    private sealed class Parser(string s, int pos)
    {
        public int Pos = pos;

        private char Peek(int k = 0) { Pos = SkipWs(s, Pos); return Pos + k < s.Length ? s[Pos + k] : '\0'; }
        private bool Eat(string tok) { if (Peek() != tok[0] || string.CompareOrdinal(s, Pos, tok, 0, tok.Length) != 0) return false; Pos += tok.Length; return true; }

        public Expr Ternary()
        {
            var c = Or();
            if (!Eat("?")) return c;
            var a = Ternary();
            if (!Eat(":")) throw new SpecException($"expected ':' in '{s}'");
            var b = Ternary();
            return new(n => Truthy(c.Evaluate(n)) ? a.Evaluate(n) : b.Evaluate(n));
        }

        private Expr Or() { var l = And(); while (Eat("||")) { var a = l; var r = And(); l = new(n => Truthy(a.Evaluate(n)) || Truthy(r.Evaluate(n))); } return l; }
        private Expr And() { var l = Cmp(); while (Eat("&&")) { var a = l; var r = Cmp(); l = new(n => Truthy(a.Evaluate(n)) && Truthy(r.Evaluate(n))); } return l; }

        private Expr Cmp()
        {
            var l = Add();
            foreach (var op in new[] { "==", "!=", "<=", ">=", "<", ">" })
            {
                if (!Eat(op)) continue;
                var r = Add(); var a = l;
                return new(n => Compare(op, a.Evaluate(n), r.Evaluate(n)));
            }
            return l;
        }

        private Expr Add()
        {
            var l = Mul();
            while (true)
            {
                if (Eat("+")) { var a = l; var r = Mul(); l = new(n => Plus(a.Evaluate(n), r.Evaluate(n))); }
                else if (Peek() == '-' ) { Pos++; var a = l; var r = Mul(); l = new(n => Num(a.Evaluate(n)) - Num(r.Evaluate(n))); }
                else return l;
            }
        }

        private Expr Mul()
        {
            var l = Unary();
            while (true)
            {
                if (Eat("*")) { var a = l; var r = Unary(); l = new(n => Num(a.Evaluate(n)) * Num(r.Evaluate(n))); }
                else if (Eat("/")) { var a = l; var r = Unary(); l = new(n => Num(a.Evaluate(n)) / Num(r.Evaluate(n))); }
                else if (Eat("%")) { var a = l; var r = Unary(); l = new(n => Num(a.Evaluate(n)) % Num(r.Evaluate(n))); }
                else return l;
            }
        }

        private Expr Unary()
        {
            if (Peek() == '-') { Pos++; var e = Unary(); return new(n => -Num(e.Evaluate(n))); }
            if (Peek() == '!' && Peek(1) != '=') { Pos++; var e = Unary(); return new(n => !Truthy(e.Evaluate(n))); }
            return Primary();
        }

        private Expr Primary()
        {
            var c = Peek();
            if (c == '(') { Pos++; var e = Ternary(); if (!Eat(")")) throw new SpecException($"expected ')' in '{s}'"); return e; }
            if (c == '\'' || c == '"')
            {
                var sb = new StringBuilder(); Pos++;
                while (Pos < s.Length && s[Pos] != c)
                {
                    if (s[Pos] == '\\' && Pos + 1 < s.Length) { Pos++; sb.Append(s[Pos] switch { 'n' => '\n', 't' => '\t', var x => x }); }
                    else sb.Append(s[Pos]);
                    Pos++;
                }
                Pos++;
                var str = sb.ToString();
                return new(_ => str) { Literal = str };
            }
            if (char.IsDigit(c) || (c == '.' && char.IsDigit(Peek(1))))
            {
                var st = Pos;
                while (Pos < s.Length && (char.IsDigit(s[Pos]) || s[Pos] == '.' || s[Pos] == 'e' || s[Pos] == 'E')) Pos++;
                var d = double.Parse(s[st..Pos], CultureInfo.InvariantCulture);
                return new(_ => d);
            }
            if (char.IsLetter(c) || c == '_' || c == '$')
            {
                var st = Pos;
                while (Pos < s.Length && (char.IsLetterOrDigit(s[Pos]) || s[Pos] == '_' || s[Pos] == '$' || s[Pos] == '.')) Pos++;
                var name = s[st..Pos];
                if (name == "true") return new(_ => true);
                if (name == "false") return new(_ => false);
                if (name == "null") return new(_ => null);
                if (Peek() == '(')
                {
                    Pos++;
                    var args = new List<Expr>();
                    if (!Eat(")")) { do args.Add(Ternary()); while (Eat(",")); if (!Eat(")")) throw new SpecException($"expected ')' in '{s}'"); }
                    return Call(name, args);
                }
                var head = name.Split('.')[0];
                var rest = name.Contains('.') ? name[(head.Length + 1)..] : null;
                return new(n => { var v = n(head); return rest is null ? v : Templates.Member(v, rest); });
            }
            throw new SpecException($"unexpected '{c}' in '{s}'");
        }

        private Expr Call(string f, List<Expr> a)
        {
            if (!s_arity.TryGetValue(f, out var arity)) throw new SpecException($"unknown function '{f}'");
            if (!arity.Contains(a.Count)) throw new SpecException($"'{f}' takes {string.Join(" or ", arity)} argument(s), not {a.Count}, in '{s}'");
            if (f == "format" && a[1].Literal is string literal) SpecFormat.CheckAny(literal);
            object? A(Func<string, object?> n, int i) => a[i].Evaluate(n);
            return f switch
            {
                "abs" => new(n => Math.Abs(Num(A(n, 0)))),
                "round" => new(n => a.Count > 1 ? Math.Round(Num(A(n, 0)), (int)Num(A(n, 1))) : Math.Round(Num(A(n, 0)))),
                "floor" => new(n => Math.Floor(Num(A(n, 0)))),
                "ceil" => new(n => Math.Ceiling(Num(A(n, 0)))),
                "sqrt" => new(n => Math.Sqrt(Num(A(n, 0)))),
                "pow" => new(n => Math.Pow(Num(A(n, 0)), Num(A(n, 1)))),
                "log" => new(n => a.Count > 1 ? Math.Log(Num(A(n, 0)), Num(A(n, 1))) : Math.Log(Num(A(n, 0)))),
                "sin" => new(n => Math.Sin(Num(A(n, 0)))),
                "cos" => new(n => Math.Cos(Num(A(n, 0)))),
                "min" => new(n => Math.Min(Num(A(n, 0)), Num(A(n, 1)))),
                "max" => new(n => Math.Max(Num(A(n, 0)), Num(A(n, 1)))),
                "sign" => new(n => (double)Math.Sign(Num(A(n, 0)))),
                "if" => new(n => Truthy(A(n, 0)) ? A(n, 1) : A(n, 2)),
                "format" => new(n => A(n, 0) is IFormattable x ? SpecFormat.Format(x, A(n, 1) as string) : A(n, 0)?.ToString()),
                "upper" => new(n => A(n, 0)?.ToString()?.ToUpperInvariant()),
                "lower" => new(n => A(n, 0)?.ToString()?.ToLowerInvariant()),
                "string" => new(n => A(n, 0)?.ToString()),
                "isNull" => new(n => A(n, 0) is null),
                "now" => new(_ => Now()),
                "date" => new(n => A(n, 0) is DateTime dt ? dt : new DateTime((long)Num(A(n, 0)))), // ticks -> DateTime
                _ => throw new SpecException($"unknown function '{f}'")
            };
        }
    }

    public static double Num(object? v) => v switch
    {
        null => double.NaN,
        double d => d,
        float f => f,
        int i => i,
        long l => l,
        decimal m => (double)m,
        bool b => b ? 1 : 0,
        string s => double.Parse(s, CultureInfo.InvariantCulture),
        DateTime dt => dt.Ticks,
        TimeSpan ts => ts.Ticks,
        IConvertible c => c.ToDouble(CultureInfo.InvariantCulture),
        _ => throw new SpecException($"'{v}' is not a number")
    };

    public static bool Truthy(object? v) => v switch { null => false, bool b => b, string s => s.Length > 0, _ => Num(v) != 0 };

    private static object Plus(object? a, object? b) =>
        a is string || b is string ? $"{a}{b}" : Num(a) + Num(b);

    private static object Compare(string op, object? a, object? b)
    {
        if (op is "==" or "!=")
        {
            var eq = a is string || b is string ? Equals(a?.ToString(), b?.ToString()) : a is null || b is null ? a is null && b is null : Num(a) == Num(b);
            return op == "==" ? eq : !eq;
        }
        var x = Num(a); var y = Num(b);
        return op switch { "<" => x < y, "<=" => x <= y, ">" => x > y, _ => x >= y };
    }
}
