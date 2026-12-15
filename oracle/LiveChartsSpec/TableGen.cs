using System.Diagnostics.CodeAnalysis;
using System.Globalization;
using System.Reflection;
using System.Text;
using System.Text.Json;
using LiveChartsCore;
using LiveChartsCore.Defaults;
using LiveChartsCore.Drawing;
using LiveChartsCore.Geo;
using LiveChartsCore.Kernel;
using LiveChartsCore.Kernel.Sketches;
using LiveChartsCore.SkiaSharpView.Drawing.Geometries;
using LiveChartsCore.SkiaSharpView.SKCharts;

namespace LiveChartsSpec;

/// <summary>
/// Writes the reflection-free accessor table (<c>LiveChartsSpec/Generated/*.g.cs</c>) that <see cref="Reflect"/>
/// answers from: run as <c>SnapshotTests gentable &lt;dir&gt; [specDirs...]</c>, like <c>schema</c>.
///
/// What it covers (the "instantiation set"):
/// - every type of the <see cref="Catalog"/> (the same source as the JSON Schema), the model types
///   (<see cref="Data.Models"/>), the chart views (interfaces + in-memory SK charts) and the types the loader
///   itself sets or reads (<see cref="ExtraRoots"/>); then, transitively, their base types and the concrete
///   types of their settable properties (objects written without "type", built with the parameterless constructor);
/// - closed series types: every (series, model, visual[, label]) a spec file uses (<c>spec/samples</c>,
///   <c>spec/dynamic</c>, <c>spec/animation</c>, scanned like Registry.Create reads them) plus a default set
///   (<see cref="DefaultSeries"/>): per series, double, double?, SpecModel and the built-in models of its family
///   with the XAML default visual; the marker geometries for marker series; the procedural DrawnGeometry; the
///   DrawnLabelGeometry label ("dataLabel").
///
/// What it writes: one accessor class per type definition (generic definitions once, with their constraints, so
/// every closed instantiation shares the code): typed setters/getters per declared property, the parameterless
/// factory, constructors, the scalar list of Runtime.ToJson, the template compiler (Templates.Make1/Make2) of each
/// delegate-typed property and the list builder of each collection-typed property; plus the registrations
/// (closed types, series keys, model infos, enums, easing functions, geometries).
/// </summary>
[RequiresUnreferencedCode("generator: reflects over the LiveCharts types")]
[RequiresDynamicCode("generator: reflects over the LiveCharts types")]
public static class TableGen
{
    private const BindingFlags Declared = BindingFlags.Public | BindingFlags.Instance | BindingFlags.DeclaredOnly;

    /// <summary>Accessors of generic classes take the owner as object (shared delegate types; see Accessor).</summary>
    public static bool EraseGenericOwners { get; set; } = Environment.GetEnvironmentVariable("LVC_TABLE_TYPED") != "1";

    /// <summary>
    /// Accessors of every class take the owner as object, not only of generic ones (gentable --erase-all, SIZE-LITE.md):
    /// R.P&lt;TOwner, T&gt; then has one instantiation per property type T instead of one per (owner, T).
    /// </summary>
    public static bool EraseAllOwners { get; set; }

    /// <summary>Things the generator could not express (an inaccessible type, an init-only setter...), for the report.</summary>
    public static List<string> Skipped { get; } = [];

    /// <summary>Spec files that use a combination the series class does not accept (generic constraints).</summary>
    public static List<string> Rejected { get; } = [];

    /// <summary>Types the loader sets or reads that the catalog does not name (its Clr is null or a different class).</summary>
    public static Type[] ExtraRoots =>
    [
        typeof(ChartPoint), typeof(StackedValue), typeof(LiveChartsCore.Themes.Theme), // template names: point, stacked, $theme
        typeof(LvcDropShadow), typeof(SpecVisual), typeof(GeoVisualElement), typeof(SpecTooltip), typeof(SpecLegend),
        typeof(SpecTooltip.PaintHolder), typeof(DrawnLabelGeometry), typeof(DrawnGeometry), typeof(HeatLand),
        typeof(IChartView), typeof(ICartesianChartView), typeof(IPieChartView), typeof(IPolarChartView),
        typeof(IGeoMapView), typeof(ITreemapChartView), typeof(ISankeyChartView),
        typeof(SKCartesianChart), typeof(SKPieChart), typeof(SKPolarChart), typeof(SKGeoMap), typeof(SKTreemapChart), typeof(SKSankeyChart),
        // series the Ext files create in code
        typeof(LiveChartsCore.SkiaSharpView.PieSeries<ObservableValue>),
        typeof(LiveChartsCore.SkiaSharpView.SankeySeries<SankeyNode, ColoredRoundedRectangleGeometry, LabelGeometry>),
    ];

    /// <summary>Delegate types the loader compiles templates for outside of properties (Ext.Axes, Ext.Animation).</summary>
    public static Type[] ExtraDelegates => [typeof(Func<DateTime, string>), typeof(Func<TimeSpan, string>), typeof(Func<float, float>)];

    /// <summary>Enums the loader parses outside of properties (Ext.Visuals, Registry.Paint, Ext.Geometries).</summary>
    public static Type[] ExtraEnums => [typeof(Align), typeof(SkiaSharp.SKShaderTileMode), typeof(SkiaSharp.SKPaintStyle)];

    // the built-in models that make sense for each series family (plus double, double?, SpecModel for all)
    private static readonly Type[] s_xy = [typeof(ObservableValue), typeof(ObservablePoint), typeof(WeightedPoint), typeof(DateTimePoint),
        typeof(TimeSpanPoint), typeof(ErrorValue), typeof(ErrorPoint), typeof(ErrorDateTimePoint)];
    private static readonly Dictionary<string, Type[]> s_family = new(StringComparer.OrdinalIgnoreCase)
    {
        ["line"] = s_xy, ["column"] = s_xy, ["row"] = s_xy, ["stepLine"] = s_xy, ["scatter"] = s_xy,
        ["stackedArea"] = s_xy, ["stackedStepArea"] = s_xy, ["stackedColumn"] = s_xy, ["stackedRow"] = s_xy,
        ["rangeColumn"] = [typeof(RangeValue)], ["rangeRow"] = [typeof(RangeValue)], ["rangeLine"] = [typeof(RangeValue)],
        ["candlesticks"] = [typeof(FinancialPoint), typeof(FinancialPointI)], ["ohlc"] = [typeof(FinancialPoint), typeof(FinancialPointI)],
        ["box"] = [typeof(BoxValue)], ["heat"] = [typeof(WeightedPoint)], ["pie"] = [typeof(ObservableValue)],
        ["polarLine"] = [typeof(ObservablePolarPoint), typeof(ObservableValue), typeof(ObservablePoint)],
        ["treemap"] = [typeof(TreemapNode)],
    };
    private static readonly HashSet<string> s_markerSeries = new(StringComparer.OrdinalIgnoreCase) { "line", "stepLine", "scatter", "polarLine", "stackedArea", "stackedStepArea" };
    private static readonly Type[] s_common = [typeof(double), typeof(double?), typeof(SpecModel)];

    /// <summary>
    /// Instantiation profiles (<c>gentable &lt;dir&gt; --profile &lt;name&gt; [specDirs...]</c>): which closed series a table has
    /// besides the spec files' own combinations. Every closed series costs wasm size (PLAN-2-3.md, "Size").
    /// - "full" (default): <see cref="DefaultSeries"/>.
    /// - "geometry": full plus every geometry the series' constraints accept on the non-marker series ("geometry" /
    ///   "geometrySvg" on columns, rows, ranges, financial, heat, treemap).
    /// - "geometry-lite": the same geometries with fewer models: double and SpecModel on xy series, the family's own
    ///   models (RangeValue, FinancialPoint(I), WeightedPoint, TreemapNode) on the others.
    /// - "specs": nothing more: only the combinations of the spec files given (a site's own specs).
    /// - "lite": one closed type per series kind, XSeries&lt;object, visual, DrawnLabelGeometry&gt; (Ext.Lite.cs; the loader
    ///   must be compiled with LVC_LITE: -p:LvcTable=lite); no spec-file combinations and no catalog closures.
    /// Anything outside the table fails at load with a SpecException naming the combination and the profile.
    /// </summary>
    public static readonly string[] Profiles = ["full", "geometry", "geometry-lite", "specs", "lite"];

    /// <summary>Whether a profile is the lite one (its tables need a loader compiled with LVC_LITE).</summary>
    public static bool IsLite(string profile) => profile == "lite";

    private static string s_profile = "full";

    /// <summary>
    /// Leave out the catalog's series closures (each series kind with double and its XAML visual, there for the schema):
    /// gentable --no-catalog-series (SIZE-LITE.md, phase 1: what the catalog alone keeps in a "specs" build).
    /// </summary>
    public static bool NoCatalogSeries { get; set; }

    // -p:LvcKinds builds (SIZE-LITE.md, phase 3): the chart kinds the table covers (null = all), see Lite.KindOf
    private static string[]? s_kinds;

    private static bool InKinds(string name) => s_kinds is null || !Lite.KindOf.TryGetValue(name, out var k) || s_kinds.Contains(k);

    // the loader's extra roots that belong to one chart kind
    private static bool InKinds(Type t) => s_kinds is null || (
        t == typeof(GeoVisualElement) || t == typeof(LiveChartsCore.SkiaSharpView.Drawing.Geometries.HeatLand) || t == typeof(IGeoMapView) || t == typeof(SKGeoMap) ? s_kinds.Contains("map")
        : t == typeof(IPieChartView) || t == typeof(SKPieChart) || t == typeof(LiveChartsCore.SkiaSharpView.PieSeries<ObservableValue>) ? s_kinds.Contains("pie")
        : t == typeof(IPolarChartView) || t == typeof(SKPolarChart) ? s_kinds.Contains("polar")
        : t == typeof(ITreemapChartView) || t == typeof(SKTreemapChart) ? s_kinds.Contains("treemap")
        : t == typeof(ISankeyChartView) || t == typeof(SKSankeyChart) || t == typeof(LiveChartsCore.SkiaSharpView.SankeySeries<SankeyNode, ColoredRoundedRectangleGeometry, LabelGeometry>) ? s_kinds.Contains("sankey")
        : true);

    /// <summary>The default (series, model, visual, label) set; combinations the generic constraints reject are dropped.</summary>
    public static IEnumerable<(string Name, Type Model, Type Visual, Type? Label)> DefaultSeries(string profile = "full")
    {
        if (profile == "specs") yield break;
        if (!Profiles.Contains(profile)) throw new ArgumentException($"unknown table profile '{profile}' ({string.Join(", ", Profiles)})");
        if (IsLite(profile))
        {
            // one closed type per kind: the model is object, the visual ShapeGeometry or the XAML default, one label type
            foreach (var (name, _) in Registry.SeriesTypes.OrderBy(kv => kv.Key))
            {
                yield return (name, typeof(object), Lite.Visual(name), typeof(DrawnLabelGeometry));
                // measurement only (SIZE-LITE.md, phase 4): a second closed type per kind, same code, another label type;
                // the size difference is what one more instantiation of a series costs when its code is shared
                if (Environment.GetEnvironmentVariable("LVC_LITE_X2") == "1")
                    yield return (name, typeof(object), Lite.Visual(name), typeof(LabelGeometry));
            }
            yield break;
        }
        var geometries = Reflect.Reflected.Geometries().Values.Append(typeof(DrawnGeometry)).OrderBy(t => t.Name).ToArray();
        Type[] markerModels = [typeof(double), typeof(double?), typeof(ObservablePoint), typeof(SpecModel)];
        foreach (var (name, _) in Registry.SeriesTypes.OrderBy(kv => kv.Key))
        {
            var visual = Registry.DefaultVisuals[name];
            var models = s_common.Concat(s_family.GetValueOrDefault(name) ?? []).ToArray();
            foreach (var m in models) yield return (name, m, visual, null);
            // "geometry": a marker for marker series, the procedural DrawnGeometry for every series
            foreach (var g in s_markerSeries.Contains(name) ? geometries : [typeof(DrawnGeometry)])
                foreach (var m in s_markerSeries.Contains(name) ? markerModels : s_common)
                    yield return (name, m, g, null);
            // "dataLabel": the DrawnLabelGeometry label
            foreach (var m in models) yield return (name, m, visual, typeof(DrawnLabelGeometry));
            // "geometry" profile: every other geometry on the non-marker series too, with the models of the family
            // (numbers as the marker series have them when the family is xy)
            if (profile is "geometry" or "geometry-lite" && !s_markerSeries.Contains(name))
            {
                var family = s_family.GetValueOrDefault(name);
                var gm = profile == "geometry"
                    ? (family is null || family == s_xy ? markerModels : s_common.Concat(family).ToArray())
                    // lite: numbers and objects (double, SpecModel) for xy series, the family's own models otherwise
                    : (family is null || family == s_xy ? [typeof(double), typeof(SpecModel)] : family);
                foreach (var g in geometries)
                    foreach (var m in gm)
                        yield return (name, m, g, null);
            }
        }
    }

    /// <summary>The (series, model, visual, label) of every series object in the spec files, as Registry.Create reads them.</summary>
    public static IEnumerable<(string Name, Type Model, Type Visual, Type? Label, string File)> SpecSeries(IEnumerable<string> dirs)
    {
        var options = new JsonDocumentOptions { CommentHandling = JsonCommentHandling.Skip, AllowTrailingCommas = true };
        foreach (var dir in dirs)
            foreach (var file in Directory.GetFiles(dir, "*.json").Order())
            {
                using var doc = JsonDocument.Parse(File.ReadAllText(file), options);
                var found = new List<JsonElement>();
                Walk(doc.RootElement, found);
                foreach (var s in found)
                {
                    var name = s.GetProperty("type").GetString()!;
                    Type model, visual;
                    try
                    {
                        model = Data.ModelType(s);
                        visual = s.TryGetProperty("geometry", out var g) ? Geometries.Resolve(g).Visual : Registry.DefaultVisuals[name];
                    }
                    // values that are not literal ("$ref.0.0": the real sample's data, known at run time) are covered by the defaults
                    catch (Exception ex) when (ex is SpecException or InvalidOperationException) { Rejected.Add($"{Path.GetFileName(file)}: {name}: {ex.Message}"); continue; }
                    yield return (name, model, visual, Registry.LabelType(s), Path.GetFileName(file));
                }
            }

        static void Walk(JsonElement e, List<JsonElement> found)
        {
            if (e.ValueKind == JsonValueKind.Object)
            {
                if (e.TryGetProperty("type", out var t) && t.ValueKind == JsonValueKind.String && Registry.SeriesTypes.ContainsKey(t.GetString()!)) found.Add(e);
                foreach (var p in e.EnumerateObject()) Walk(p.Value, found);
            }
            else if (e.ValueKind == JsonValueKind.Array)
                foreach (var x in e.EnumerateArray()) Walk(x, found);
        }
    }

    /// <summary>The closed series type of (name, model, visual, label), or null when its constraints reject it.</summary>
    public static Type? Close(string name, Type model, Type visual, Type? label)
    {
        var open = Registry.SeriesTypes[name];
        try
        {
            return label is null
                ? open.MakeGenericType(model, visual)
                : open.Assembly.GetType(open.FullName![..^1] + "3")!.MakeGenericType(model, visual, label);
        }
        catch (ArgumentException) { return null; }
    }

    // ================================================================= generation

    private sealed class State
    {
        public readonly HashSet<Type> Types = [];                 // closed or non-generic library types
        public readonly SortedSet<string> Enums = [];             // printed enum types (eager)
        public readonly Dictionary<Type, Type> EnumTypes = [];
        public readonly Dictionary<Type, string> Accessors = [];  // type definition -> accessor class name
        public readonly HashSet<string> AccessorNames = [];
        public readonly List<(string Name, Type Model, Type Visual, Type? Label, Type Closed)> Series = [];
    }

    /// <summary>Writes Generated/Reflect.Table.g.cs and Generated/Accessors.g.cs into <paramref name="dir"/>; returns a summary.</summary>
    public static string Write(string dir, IEnumerable<string> specDirs, string profile = "full", string[]? kinds = null)
    {
        s_kinds = kinds is null ? null : ["cartesian", .. kinds.Where(k => k != "cartesian")];
        foreach (var k in s_kinds ?? []) if (k != "cartesian" && !Lite.ChartKinds.Contains(k)) throw new ArgumentException($"unknown chart kind '{k}'");
        Skipped.Clear();
        s_registrars.Clear();
        Rejected.Clear();
        s_profile = profile;
        var lite = IsLite(profile);
        var st = new State();

        // 1. closed series types: the spec files, then the default set
        var seen = new HashSet<Type>();
        var fromSpecs = 0;
        foreach (var (name, model, visual, label, file) in lite ? [] : SpecSeries(specDirs))
        {
            var closed = Close(name, model, visual, label);
            if (!InKinds(name)) continue;
            if (closed is null) { Rejected.Add($"{file}: {name}<{Reflect.Pretty(model)}, {visual.Name}{(label is null ? "" : ", " + label.Name)}> violates the series' constraints"); continue; }
            if (seen.Add(closed)) { st.Series.Add((name, model, visual, label, closed)); fromSpecs++; }
        }
        foreach (var (name, model, visual, label) in DefaultSeries(profile))
            if (InKinds(name) && Close(name, model, visual, label) is { } closed && seen.Add(closed)) st.Series.Add((name, model, visual, label, closed));

        // 2. roots and closure
        var models = Data.Models.Where(m => InKinds(m.Key)).Select(m => m.Value).Append(typeof(double?)).Distinct().ToList();
        // lite: values of numbers with a mapping are an ObservableCollection<object>; the catalog's series closures
        // (each series with double and its XAML visual, for the schema) and the gauge's PieSeries<ObservableValue> are
        // replaced by the lite closures
        if (lite) models.Add(typeof(object));
        var roots = Catalog.All.Where(t => !((lite || NoCatalogSeries) && t.Kind == Kind.Series && t.Clr is { IsGenericType: true }) && InKinds(t.Name)).Select(t => t.Clr).OfType<Type>()
            .Concat(ExtraRoots.Where(t => !(lite && t == typeof(LiveChartsCore.SkiaSharpView.PieSeries<ObservableValue>)) && InKinds(t)));
        if (lite) roots = roots.Append(typeof(ShapeGeometry)); // point styles and visual states set its properties
        foreach (var t in roots.Concat(models).Concat(st.Series.Select(s => s.Closed)))
            Add(st, t);

        // 3. accessor classes, one per type definition
        var accessors = new StringBuilder();
        foreach (var def in st.Types.Select(Def).Distinct().OrderBy(t => t.FullName, StringComparer.Ordinal))
            accessors.Append(Accessor(st, def, models));

        // 4. registrations. A closed series registers its whole base chain (and its ChartPoint type) through the
        //    registrar of its class (written once per series class, over its type parameters); the remaining
        //    types are registered one by one.
        var reg = new StringBuilder();
        void L(string s) => reg.Append("        ").AppendLine(s);
        var registrars = new StringBuilder();
        var covered = new HashSet<Type>();
        // the spec/default series, then series the Ext files create (PieSeries<ObservableValue>...) not already in a chain
        var seriesClosed = st.Series.Select(s => s.Closed).Distinct().ToList();
        foreach (var c in seriesClosed.SelectMany(Chain)) covered.Add(c);
        seriesClosed.AddRange(st.Types.Where(t => t.IsGenericType && !t.IsAbstract && typeof(ISeries).IsAssignableFrom(t) && !covered.Contains(t)));
        if (profile != "full") L($"t.Profile = \"{profile}\";");
        if (s_kinds is not null) L($"t.Kinds = [{string.Join(", ", s_kinds.Select(k => $"\"{k}\""))}];");
        L("// closed series types (with their base chains and point types)");
        foreach (var closed in seriesClosed.OrderBy(Print, StringComparer.Ordinal))
        {
            L($"global::LiveChartsSpec.Generated.{Registrar(st, Def(closed), registrars)}<{string.Join(", ", closed.GetGenericArguments().Select(Print))}>.Register(t);");
            foreach (var c in Chain(closed)) covered.Add(c);
        }
        L("// other types (accessors are built on first use)");
        foreach (var t in st.Types.Where(t => !t.IsInterface && !covered.Contains(t)).OrderBy(Print, StringComparer.Ordinal))
            L($"t.Type(typeof({Print(t)}), {AccessorRef(st, t)}.Build);");
        L("// chart-view interfaces (host chart controls), derived interfaces first");
        foreach (var t in st.Types.Where(t => t.IsInterface).OrderByDescending(t => t.GetInterfaces().Length).ThenBy(t => t.Name, StringComparer.Ordinal))
            L($"t.Interface(typeof({Print(t)}), {AccessorRef(st, t)}.Build);");
        L("// model types: values collections and mappings");
        foreach (var m in models) L($"t.Model<{Print(m)}>();");
        L("// template compilers for delegate types used outside properties");
        foreach (var d in ExtraDelegates) L(DelegateLine(d)!);
        L("// enums");
        foreach (var e in ExtraEnums) EnumOf(st, e);
        foreach (var e in st.EnumTypes.Keys.OrderBy(Print, StringComparer.Ordinal)) L(EnumLine(e));
        L("// EasingFunctions");
        var (functions, builders) = Reflect.Reflected.EasingMembers();
        foreach (var f in functions) L($"t.Easing(\"{f.Name}\", () => {Print(typeof(EasingFunctions))}.{f.Name});");
        foreach (var (b, arity) in builders)
            L($"t.EasingBuilder(\"{b.Name}\", {arity}, a => {Print(typeof(EasingFunctions))}.{b.Name}({string.Join(", ", Enumerable.Range(0, arity).Select(i => $"a[{i}]"))}));");
        L("// drawn geometries by spec name");
        foreach (var (name, type) in Reflect.Reflected.Geometries().Where(kv => InKinds(kv.Key)).OrderBy(kv => kv.Key, StringComparer.Ordinal))
            L($"t.Geometry(\"{name}\", typeof({Print(type)}));");

        var defs = st.Types.Select(Def).Distinct().Count();
        var summary = (profile == "full" ? "" : $"profile {profile}: ") + (s_kinds is null ? "" : $"kinds {string.Join(",", s_kinds)}: ") +
            $"{st.Types.Count} types ({defs} type definitions), {st.Series.Count} closed series ({fromSpecs} from spec files), " +
            $"{models.Count} models, {st.EnumTypes.Count} enums, {functions.Count + builders.Count} easing members";

        Directory.CreateDirectory(dir);
        const string header = """
            // <auto-generated>
            // Written by LiveChartsSpec.TableGen (SnapshotTests gentable). Do not edit: change the Catalog, the
            // TableGen roots/default set or the spec files, then run gentable again.
            // </auto-generated>
            #nullable disable
            #pragma warning disable

            """;
        File.WriteAllText(Path.Combine(dir, "Reflect.Table.g.cs"), header + Aliases + $$"""
            namespace LiveChartsSpec;

            // {{summary}}
            public static partial class Reflect
            {
                static partial void RegisterGenerated(global::LiveChartsSpec.ReflectTable t)
                {
            {{reg}}    }
            }

            """);
        File.WriteAllText(Path.Combine(dir, "Accessors.g.cs"), header + Aliases + $$"""
            namespace LiveChartsSpec.Generated;

            {{accessors}}
            {{registrars}}
            """);
        return summary;
    }

    // ----------------------------------------------------------------- closure

    private static Type Def(Type t) => t.IsGenericType ? t.GetGenericTypeDefinition() : t;

    private static void Add(State st, Type t)
    {
        if (Nullable.GetUnderlyingType(t) is { } u) t = u;
        if (t.IsPrimitive || t.IsEnum || t.IsGenericTypeDefinition || t.ContainsGenericParameters || !Reflect.IsLibrary(t)) return;
        if (!Visible(t)) { Skipped.Add($"type {t.FullName}: not accessible from generated code"); return; }
        if (!st.Types.Add(t)) return;

        if (t.BaseType is { } b && b != typeof(object)) Add(st, b);
        if (t.IsInterface) foreach (var i in t.GetInterfaces()) Add(st, i);
        // a series' points are ChartPoint<TModel, TVisual, TLabel> (template name "point", getters)
        for (var c = t; c is not null; c = c.BaseType)
            if (c.IsGenericType && c.GetGenericTypeDefinition() == typeof(Series<,,>))
                Add(st, typeof(ChartPoint<,,>).MakeGenericType(c.GetGenericArguments()));
        // concrete property types: a JSON object without "type" is built with their parameterless constructor
        foreach (var p in t.GetProperties(Declared))
        {
            if (!(p.CanWrite && p.SetMethod!.IsPublic) || p.GetIndexParameters().Length > 0) continue;
            var pt = Nullable.GetUnderlyingType(p.PropertyType) ?? p.PropertyType;
            foreach (var c in new[] { pt, pt == typeof(string) ? null : Reflect.Reflected.ElementType(pt) })
                if (c is not null && c.IsClass && !c.IsAbstract && !typeof(Delegate).IsAssignableFrom(c) && c.GetConstructor(Type.EmptyTypes) is not null)
                    Add(st, c);
        }
    }

    // ----------------------------------------------------------------- accessor classes

    private static string AccessorName(State st, Type def)
    {
        if (st.Accessors.TryGetValue(def, out var n)) return n;
        var baseName = "A_" + new string(def.Name.Split('`')[0].Select(ch => char.IsLetterOrDigit(ch) ? ch : '_').ToArray())
            + (def.IsGenericTypeDefinition ? "_" + def.GetGenericArguments().Length : "");
        n = baseName;
        for (var i = 2; !st.AccessorNames.Add(n); i++) n = baseName + "_" + i;
        st.Accessors[def] = n;
        return n;
    }

    private static string AccessorRef(State st, Type t) =>
        "global::LiveChartsSpec.Generated." +
        (t.IsGenericType ? $"{AccessorName(st, Def(t))}<{string.Join(", ", t.GetGenericArguments().Select(Print))}>" : AccessorName(st, t));

    /// <summary>A type and its base classes (library types only), plus the ChartPoint of a series.</summary>
    private static IEnumerable<Type> Chain(Type t)
    {
        for (var c = t; c is not null && c != typeof(object) && Reflect.IsLibrary(c); c = c.BaseType)
        {
            yield return c;
            if (c.IsGenericType && c.GetGenericTypeDefinition() == typeof(Series<,,>))
                yield return typeof(ChartPoint<,,>).MakeGenericType(c.GetGenericArguments());
        }
    }

    private static readonly Dictionary<Type, string> s_registrars = [];

    /// <summary>
    /// The registrar of a series class: registers the class, its base chain and its point type over its own type
    /// parameters (the chain of LineSeries&lt;TModel, TVisual&gt; is LineSeries&lt;TModel, TVisual, LabelGeometry&gt;,
    /// CoreLineSeries&lt;...&gt;...), and its key in the series table when it is a spec series class.
    /// </summary>
    private static string Registrar(State st, Type def, StringBuilder output)
    {
        if (s_registrars.TryGetValue(def, out var name)) return name;
        name = "S_" + AccessorName(st, def)[2..];
        s_registrars[def] = name;
        var ps = def.GetGenericArguments();
        var self = def.MakeGenericType(ps);
        var sb = new StringBuilder();
        sb.AppendLine($"/// <summary>Registers {Esc(Reflect.Pretty(def))}, its base chain and its point type.</summary>");
        sb.AppendLine($"internal static class {name}<{string.Join(", ", ps.Select(p => p.Name))}>");
        foreach (var c in Constraints(ps)) sb.AppendLine($"    {c}");
        sb.AppendLine("{");
        sb.AppendLine("    public static void Register(R t)");
        sb.AppendLine("    {");
        foreach (var c in Chain(self))
            sb.AppendLine($"        t.Type(typeof({Print(c)}), {AccessorRef(st, c)}.Build);");
        // the spec series key: (open 2-argument class, model, visual, label or null)
        foreach (var (spec, open) in Registry.SeriesTypes)
        {
            var open3 = open.Assembly.GetType(open.FullName![..^1] + "3");
            if (def == open)
                sb.AppendLine($"        t.SeriesType(typeof({PrintOpen(open)}), typeof({ps[0].Name}), typeof({ps[1].Name}), null, typeof({Print(self)}));");
            else if (def == open3)
                sb.AppendLine($"        t.SeriesType(typeof({PrintOpen(open)}), typeof({ps[0].Name}), typeof({ps[1].Name}), typeof({ps[2].Name}), typeof({Print(self)}));");
        }
        sb.AppendLine("    }");
        sb.AppendLine("}");
        sb.AppendLine();
        output.Append(sb);
        return name;
    }

    private static string Accessor(State st, Type def, List<Type> models)
    {
        var name = AccessorName(st, def);
        var ps = def.IsGenericTypeDefinition ? def.GetGenericArguments() : [];
        var owner = Print(def.IsGenericTypeDefinition ? def.MakeGenericType(ps) : def);
        var sb = new StringBuilder();
        sb.AppendLine($"/// <summary>Accessors of {Esc(Reflect.Pretty(def))}.</summary>");
        sb.Append($"internal static class {name}");
        if (ps.Length > 0) sb.Append($"<{string.Join(", ", ps.Select(p => p.Name))}>");
        sb.AppendLine();
        foreach (var c in Constraints(ps)) sb.AppendLine($"    {c}");
        sb.AppendLine("{");
        sb.AppendLine("    public static global::LiveChartsSpec.TypeAccessors Build(R t)");
        sb.AppendLine("    {");

        var props = new List<string>();
        var helpers = new SortedSet<string>(StringComparer.Ordinal);
        foreach (var p in def.GetProperties(Declared).OrderBy(p => p.MetadataToken))
        {
            if (p.GetIndexParameters().Length > 0 || p.PropertyType.IsByRef || p.PropertyType.IsPointer) continue;
            if (p.GetCustomAttribute<ObsoleteAttribute>()?.IsError == true) { Skipped.Add($"{def.Name}.{p.Name}: obsolete (error)"); continue; }
            var canSet = p.CanWrite && p.SetMethod!.IsPublic;
            var canGet = p.CanRead && p.GetMethod!.IsPublic;
            if (canSet && p.SetMethod!.ReturnParameter.GetRequiredCustomModifiers().Any(m => m.FullName == "System.Runtime.CompilerServices.IsExternalInit"))
            {
                Skipped.Add($"{def.Name}.{p.Name}: init-only setter");
                canSet = false;
            }
            if (!canSet && !canGet) continue;
            if (!Visible(p.PropertyType)) { Skipped.Add($"{def.Name}.{p.Name}: type {p.PropertyType} not accessible"); continue; }
            var pt = Print(p.PropertyType);
            var id = Id(p.Name);
            if (IsLite(s_profile) && def == typeof(Series<,,>) && p.Name == "Values")
            {
                // lite: a Series<object, ...> holds the values collection the full build gives its model
                // (ObservableCollection<double>...), which is not an IReadOnlyCollection<object>: read and write it
                // through ISeries.Values (what the typed property does, without its cast)
                props.Add($"R.P<object, global::System.Collections.IEnumerable>(\"Values\", (o, v) => ((C::ISeries)o).Values = v, o => ((C::ISeries)o).Values)");
                continue;
            }
            props.Add(def.IsValueType
                ? $"R.PS<{owner}, {pt}>(\"{p.Name}\", {(canSet ? $"(ref {owner} o, {pt} v) => o.{id} = v" : "null")}, {(canGet ? $"o => o.{id}" : "null")})"
                // a generic class has one closed type per instantiation (690 closed series and their base chains): its
                // accessors take the owner as object, so the delegate types (Action<object, T>, Func<object, T>) and
                // ReflectTable.P's closure are shared by every instantiation instead of existing once per closed owner
                // (PLAN-2-3.md, "Size": -294 KB brotli of wasm with the full profile)
                : (def.IsGenericTypeDefinition || EraseAllOwners) && EraseGenericOwners
                ? $"R.P<object, {pt}>(\"{p.Name}\", {(canSet ? $"(o, v) => (({owner})o).{id} = v" : "null")}, {(canGet ? $"o => (({owner})o).{id}" : "null")})"
                : $"R.P<{owner}, {pt}>(\"{p.Name}\", {(canSet ? $"(o, v) => o.{id} = v" : "null")}, {(canGet ? $"o => o.{id}" : "null")})");
            if (!canSet) continue;
            // what converting a JSON value to the property's type needs: a template compiler, a list builder, enum names
            var u = Nullable.GetUnderlyingType(p.PropertyType) ?? p.PropertyType;
            if (u.IsEnum) EnumOf(st, u);
            if (typeof(Delegate).IsAssignableFrom(u) && DelegateLine(u) is { } d) helpers.Add(d);
            if (u != typeof(string) && typeof(System.Collections.IEnumerable).IsAssignableFrom(u))
            {
                var e = Reflect.Reflected.ElementType(u) ?? typeof(object);
                if (Visible(e))
                {
                    helpers.Add($"t.List<{Print(u)}, {Print(e)}>(global::LiveChartsSpec.ListKind.{Reflect.Reflected.Kind(u, e)});");
                    var eu = Nullable.GetUnderlyingType(e) ?? e;
                    if (eu.IsEnum) EnumOf(st, eu);
                }
            }
        }
        foreach (var h in helpers) sb.AppendLine($"        {h}");

        var concrete = !def.IsAbstract && !def.IsInterface;
        var create = concrete && def.GetConstructor(Type.EmptyTypes) is not null ? $"() => new {owner}()" : "null";
        // constructors: the models (positional [x, y] items, named fields) and types without a parameterless one
        var ctors = "null";
        if (concrete && !def.IsGenericTypeDefinition && (models.Contains(def) || create == "null"))
        {
            var list = Reflect.Reflected.Constructors(def)
                .Where(c => c.GetParameters().All(x => !x.ParameterType.IsByRef && x.Name is not null && Visible(x.ParameterType)))
                .Select(c =>
                {
                    var a = c.GetParameters();
                    return $"new global::LiveChartsSpec.Constructor([{string.Join(", ", a.Select(x => $"\"{x.Name}\""))}], " +
                        $"[{string.Join(", ", a.Select(x => $"typeof({Print(x.ParameterType)})"))}], " +
                        $"a => new {owner}({string.Join(", ", a.Select((x, i) => $"R.C<{Print(x.ParameterType)}>(a[{i}])"))}))";
                }).ToList();
            ctors = $"[{string.Join(", ", list)}]";
        }
        var scalars = concrete && !def.IsGenericTypeDefinition
            ? $"[{string.Join(", ", Reflect.Reflected.Scalars(def).Select(p => $"\"{p.Name}\""))}]"
            : "null";
        var seriesModel = def.IsGenericTypeDefinition && typeof(ISeries).IsAssignableFrom(def) ? $"typeof({ps[0].Name})" : "null";

        sb.AppendLine($"        return new global::LiveChartsSpec.TypeAccessors(typeof({owner}),");
        sb.AppendLine("        [");
        foreach (var p in props) sb.AppendLine($"            {p},");
        sb.AppendLine("        ],");
        sb.AppendLine($"        {create}, {ctors}, {scalars}, {seriesModel});");
        sb.AppendLine("    }");
        sb.AppendLine("}");
        sb.AppendLine();
        return sb.ToString();
    }

    private static IEnumerable<string> Constraints(Type[] ps)
    {
        foreach (var p in ps)
        {
            var parts = new List<string>();
            var a = p.GenericParameterAttributes;
            var isStruct = a.HasFlag(GenericParameterAttributes.NotNullableValueTypeConstraint);
            if (a.HasFlag(GenericParameterAttributes.ReferenceTypeConstraint)) parts.Add("class");
            if (isStruct) parts.Add("struct");
            foreach (var c in p.GetGenericParameterConstraints().OrderBy(c => c.IsInterface ? 1 : 0))
                if (!(isStruct && c == typeof(ValueType))) parts.Add(Print(c));
            if (a.HasFlag(GenericParameterAttributes.DefaultConstructorConstraint) && !isStruct) parts.Add("new()");
            if (parts.Count > 0) yield return $"where {p.Name} : {string.Join(", ", parts)}";
        }
    }

    /// <summary>t.Delegate for Func&lt;T, TResult&gt; (Make1) and Func&lt;T1, T2, TResult&gt; (Make2); null for other delegates.</summary>
    private static string? DelegateLine(Type d)
    {
        if (!d.IsGenericType || !Visible(d)) return null;
        var def = d.GetGenericTypeDefinition();
        var a = d.GetGenericArguments().Select(Print).ToArray();
        if (def == typeof(Func<,>)) return $"t.Delegate<{Print(d)}>(s => global::LiveChartsSpec.Templates.Make1<{a[0]}, {a[1]}>(s));";
        if (def == typeof(Func<,,>)) return $"t.Delegate<{Print(d)}>(s => global::LiveChartsSpec.Templates.Make2<{a[0]}, {a[1]}, {a[2]}>(s));";
        return null;
    }

    private static void EnumOf(State st, Type e)
    {
        if (Visible(e)) st.EnumTypes.TryAdd(e, e);
        else Skipped.Add($"enum {e.FullName}: not accessible");
    }

    private static string EnumLine(Type e)
    {
        var names = Enum.GetNames(e);
        var values = names.Select(n => System.Convert.ToInt64(Enum.Parse(e, n), CultureInfo.InvariantCulture)).ToArray();
        var p = Print(e);
        return $"t.Enum(typeof({p}), [{string.Join(", ", names.Select(n => $"\"{n}\""))}], " +
            $"[{string.Join(", ", values.Select(v => $"({p})({v}L)"))}], n => ({p})n);";
    }

    // ----------------------------------------------------------------- type names

    // short aliases for the namespaces the table names most (G::CircleGeometry)
    private static readonly (string Alias, string Namespace)[] s_aliases =
    [
        ("G", "LiveChartsCore.SkiaSharpView.Drawing.Geometries"), ("V", "LiveChartsCore.SkiaSharpView"),
        ("D", "LiveChartsCore.Defaults"), ("K", "LiveChartsCore.Kernel"), ("C", "LiveChartsCore"), ("S", "LiveChartsSpec"),
        ("Sys", "System"),
    ];

    private static string Aliases =>
        string.Concat(s_aliases.Select(a => $"using {a.Alias} = global::{a.Namespace};\n")) + "using R = global::LiveChartsSpec.ReflectTable;\n\n";

    private static readonly Dictionary<Type, string> s_keywords = new()
    {
        [typeof(bool)] = "bool", [typeof(byte)] = "byte", [typeof(sbyte)] = "sbyte", [typeof(char)] = "char", [typeof(decimal)] = "decimal",
        [typeof(double)] = "double", [typeof(float)] = "float", [typeof(int)] = "int", [typeof(uint)] = "uint", [typeof(long)] = "long",
        [typeof(ulong)] = "ulong", [typeof(short)] = "short", [typeof(ushort)] = "ushort", [typeof(object)] = "object", [typeof(string)] = "string",
    };

    /// <summary>The C# name of a type (global::-qualified; generic parameters by name).</summary>
    public static string Print(Type t)
    {
        if (t.IsGenericParameter) return t.Name;
        if (s_keywords.TryGetValue(t, out var k)) return k;
        if (t.IsArray) return Print(t.GetElementType()!) + "[" + new string(',', t.GetArrayRank() - 1) + "]";
        if (Nullable.GetUnderlyingType(t) is { } u) return Print(u) + "?";
        return Qualified(t, t.IsGenericType ? t.GetGenericArguments().Select(Print).ToArray() : []);
    }

    /// <summary>typeof form of an open generic type: LineSeries&lt;,&gt;.</summary>
    private static string PrintOpen(Type def) => Qualified(def, new string[def.GetGenericArguments().Length]);

    private static string Qualified(Type t, string?[] args)
    {
        var chain = new List<Type>();
        for (var d = t.IsGenericType ? t.GetGenericTypeDefinition() : t; d is not null; d = d.DeclaringType) chain.Insert(0, d);
        var alias = s_aliases.FirstOrDefault(a => a.Namespace == chain[0].Namespace).Alias;
        var sb = new StringBuilder(alias is not null ? alias + "::" : "global::");
        if (alias is null && chain[0].Namespace is { } ns) sb.Append(ns).Append('.');
        var used = 0;
        for (var i = 0; i < chain.Count; i++)
        {
            var n = chain[i].Name;
            var tick = n.IndexOf('`');
            var count = tick < 0 ? 0 : int.Parse(n[(tick + 1)..], CultureInfo.InvariantCulture);
            sb.Append(tick < 0 ? n : n[..tick]);
            if (count > 0)
            {
                var part = args[used..(used + count)];
                // open form (typeof(X<,>)): no names, just commas
                sb.Append('<').Append(part.All(a => a is null) ? new string(',', count - 1) : string.Join(", ", part)).Append('>');
                used += count;
            }
            if (i < chain.Count - 1) sb.Append('.');
        }
        return sb.ToString();
    }

    /// <summary>Can generated code in the loader assembly name this type?</summary>
    private static bool Visible(Type t)
    {
        if (t.IsGenericParameter) return true;
        if (t.HasElementType) return Visible(t.GetElementType()!);
        if (t.IsGenericType && !t.IsGenericTypeDefinition && !t.GetGenericArguments().All(Visible)) return false;
        if (t.IsNested)
            return (t.IsNestedPublic || ((t.IsNestedAssembly || t.IsNestedFamORAssem) && t.Assembly == typeof(TableGen).Assembly)) && Visible(t.DeclaringType!);
        return t.IsPublic || t.Assembly == typeof(TableGen).Assembly;
    }

    private static readonly HashSet<string> s_csKeywords = ["object", "string", "class", "event", "base", "this", "params", "default", "checked", "fixed", "lock", "operator", "out", "ref", "in", "is", "as", "new", "null", "true", "false"];

    private static string Id(string name) => s_csKeywords.Contains(name) ? "@" + name : name;

    private static string Esc(string s) => s.Replace("<", "&lt;").Replace(">", "&gt;");
}
