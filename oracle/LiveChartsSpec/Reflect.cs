using System.Collections;
using System.Collections.Concurrent;
using System.Collections.ObjectModel;
using System.Diagnostics.CodeAnalysis;
using System.Runtime.CompilerServices;
using System.Text.Json;
using LiveChartsCore;
using LiveChartsCore.Drawing;

namespace LiveChartsSpec;

/// <summary>
/// One property as the loader uses it: its C# name, its type and typed accessors (no PropertyInfo).
/// Built by the generated table (<c>Generated/*.g.cs</c>) or, when reflection is allowed, from a PropertyInfo.
/// </summary>
public sealed class Property(string name, Type propertyType, Action<object, object?>? set, Func<object, object?>? get)
{
    /// <summary>The C# name (the visual state machinery addresses properties by it).</summary>
    public string Name { get; } = name;

    /// <summary>The declared type of the property.</summary>
    public Type PropertyType { get; } = propertyType;

    /// <summary>Has a public setter.</summary>
    public bool CanWrite => set is not null;

    /// <summary>Has a public getter.</summary>
    public bool CanRead => get is not null;

    /// <summary>Sets the property (null sets a value type to its default, as PropertyInfo.SetValue does).</summary>
    public void SetValue(object target, object? value) =>
        (set ?? throw new SpecException($"'{target.GetType().Name}.{Name}' is not settable"))(target, value);

    /// <summary>Reads the property.</summary>
    public object? GetValue(object target) =>
        (get ?? throw new SpecException($"'{target.GetType().Name}.{Name}' is not readable"))(target);
}

/// <summary>A public constructor: parameter names and types, and an invoker.</summary>
public sealed record Constructor(string[] Names, Type[] Types, Func<object?[], object> Invoke);

/// <summary>
/// What the loader needs of one type, its own declarations only (base types have their own entry, as
/// reflection's DeclaredOnly): public instance properties, the parameterless factory, constructors, the
/// scalar properties Runtime.ToJson writes, and the model type of a generic series.
/// </summary>
public sealed class TypeAccessors(
    Type type, Property[] properties, Func<object>? create = null, Constructor[]? constructors = null,
    string[]? scalars = null, Type? seriesModel = null)
{
    public Type Type { get; } = type;
    public Property[] Properties { get; } = properties;
    public Func<object>? Create { get; } = create;
    public Constructor[]? Constructors { get; } = constructors;
    public string[]? Scalars { get; } = scalars;
    public Type? SeriesModel { get; } = seriesModel;
}

/// <summary>How a JSON array becomes the collection a property expects (see Spec.ConvertList).</summary>
public enum ListKind { Observable, Array, List }

/// <summary>A typed list builder: the element type, a new ObservableCollection of it, and the final shape.</summary>
public sealed record ListBuilder(Type Element, Func<IList> NewObservable, Func<IList, object> Finish);

/// <summary>A series' typed operations for one model type: its values collection and its mapping.</summary>
public sealed record ModelInfo(Type Model, Func<IList> NewValues, Action<object, JsonElement> SetMapping);

/// <summary>An enum's names and values (Enum.Parse without runtime metadata).</summary>
public sealed record EnumInfo(Type Type, string[] Names, object[] Values, Func<long, object> FromNumber);

/// <summary>
/// The tables the generator fills (<c>Generated/Reflect.Table.g.cs</c>). Entries for types are built lazily,
/// on first use: a type's builder also registers the helpers its property types need (template compilers for
/// delegate types, list builders), so those exist before the loader converts a value for the property.
/// </summary>
public sealed class ReflectTable
{
    private readonly object _gate = new();
    internal readonly Dictionary<Type, Func<ReflectTable, TypeAccessors>> TypeBuilders = [];
    internal readonly Dictionary<Type, TypeAccessors> Types = [];
    internal readonly List<Type> Interfaces = []; // registration order: derived interfaces first
    internal readonly Dictionary<(Type Open, Type Model, Type Visual, Type? Label), Type> Series = [];
    internal readonly ConcurrentDictionary<Type, ModelInfo> Models = new();
    internal readonly ConcurrentDictionary<Type, Func<string, Delegate>> Delegates = new();
    internal readonly ConcurrentDictionary<Type, ListBuilder> Lists = new();
    internal readonly Dictionary<Type, EnumInfo> Enums = [];
    internal readonly Dictionary<string, Func<Func<float, float>>> Easings = new(StringComparer.OrdinalIgnoreCase);
    internal readonly Dictionary<string, (int Arity, Func<float[], Func<float, float>> Build)> EasingBuilders = new(StringComparer.OrdinalIgnoreCase);
    internal readonly Dictionary<string, Type> Geometries = new(StringComparer.OrdinalIgnoreCase);

    /// <summary>Number of types with generated accessors.</summary>
    public int TypeCount => TypeBuilders.Count;

    /// <summary>The instantiation profile the table was generated with (TableGen.Profiles; "full" by default).</summary>
    public string Profile { get; set; } = "full";

    /// <summary>The chart kinds of a build with -p:LvcKinds (null = every kind; Lite.KindOf, SIZE-LITE.md).</summary>
    public string[]? Kinds { get; set; }

    /// <summary>Number of closed series types the loader can create.</summary>
    public int SeriesCount => Series.Count;

    // ------------------------------------------------------------ registration (called by generated code)

    /// <summary>A class or struct: its accessors are built on first use.</summary>
    public void Type(Type type, Func<ReflectTable, TypeAccessors> build) => TypeBuilders.TryAdd(type, build);

    /// <summary>An interface (chart views): consulted for host types, which have no class entry.</summary>
    public void Interface(Type type, Func<ReflectTable, TypeAccessors> build)
    {
        if (TypeBuilders.TryAdd(type, build)) Interfaces.Add(type);
    }

    /// <summary>A closed series type for (open spec series, model, visual, label or null).</summary>
    public void SeriesType(Type open, Type model, Type visual, Type? label, Type closed) => Series.TryAdd((open, model, visual, label), closed);

    /// <summary>Data operations for a model type: ObservableCollection&lt;TModel&gt; values and its Mapping.</summary>
    public void Model<TModel>() => Models.TryAdd(typeof(TModel), new ModelInfo(
        typeof(TModel),
        () => new ObservableCollection<TModel>(),
        (series, json) => ((ISeries<TModel>)series).Mapping = Mappings.Build<TModel>(json)));

    /// <summary>A template/expression compiler for a delegate type.</summary>
    public void Delegate<TDelegate>(Func<string, TDelegate> compile) where TDelegate : Delegate =>
        Delegates.TryAdd(typeof(TDelegate), s => compile(s));

    /// <summary>How a JSON array becomes a <typeparamref name="TList"/> of <typeparamref name="TElement"/>.</summary>
    public void List<TList, TElement>(ListKind kind) => Lists.TryAdd(typeof(TList), new ListBuilder(
        typeof(TElement),
        () => new ObservableCollection<TElement>(),
        kind switch
        {
            ListKind.Observable => l => l,
            ListKind.Array => l => ((ObservableCollection<TElement>)l).ToArray(),
            _ => l => new List<TElement>((ObservableCollection<TElement>)l),
        }));

    /// <summary>An enum's names and values.</summary>
    public void Enum(Type type, string[] names, object[] values, Func<long, object> fromNumber) =>
        Enums.TryAdd(type, new EnumInfo(type, names, values, fromNumber));

    /// <summary>An EasingFunctions member (read on every use, as the property getter is).</summary>
    public void Easing(string name, Func<Func<float, float>> get) => Easings.TryAdd(name, get);

    /// <summary>An EasingFunctions builder (BuildCustomElasticOut...) taking <paramref name="arity"/> floats.</summary>
    public void EasingBuilder(string name, int arity, Func<float[], Func<float, float>> build) => EasingBuilders.TryAdd(name, (arity, build));

    /// <summary>A drawn geometry by its spec name (circleGeometry...).</summary>
    public void Geometry(string name, Type type) => Geometries.TryAdd(name, type);

    // ------------------------------------------------------------ helpers for the generated accessors

    /// <summary>A property of a reference type <typeparamref name="TOwner"/>.</summary>
    public static Property P<TOwner, TValue>(string name, Action<TOwner, TValue>? set, Func<TOwner, TValue>? get) => new(
        name, typeof(TValue),
        set is null ? null : (o, v) => set((TOwner)o, C<TValue>(v)),
        get is null ? null : o => get((TOwner)o));

    /// <summary>Setter of a struct property, on the boxed value (as PropertyInfo.SetValue on a boxed struct).</summary>
    public delegate void RefSetter<TOwner, TValue>(ref TOwner owner, TValue value);

    /// <summary>A property of a struct <typeparamref name="TOwner"/>.</summary>
    public static Property PS<TOwner, TValue>(string name, RefSetter<TOwner, TValue>? set, Func<TOwner, TValue>? get) where TOwner : struct => new(
        name, typeof(TValue),
        set is null ? null : (o, v) => set(ref Unsafe.Unbox<TOwner>(o), C<TValue>(v)),
        get is null ? null : o => get((TOwner)o));

    /// <summary>The cast reflection does: null is the default of a value type.</summary>
    public static T C<T>(object? v) => v is null ? default! : (T)v;

    internal TypeAccessors? Get(Type type)
    {
        lock (_gate)
        {
            if (Types.TryGetValue(type, out var built)) return built;
            if (!TypeBuilders.TryGetValue(type, out var build)) return null;
            built = build(this);
            Types[type] = built;
            return built;
        }
    }
}

/// <summary>
/// The loader's only door to type information. Every operation that used reflection (set/get a property by
/// name, create an instance, call a constructor, build a closed generic series, a typed list, a template for
/// a delegate type, parse an enum, find an easing function) goes through here and is answered by the
/// generated table (<see cref="Table"/>, written by <see cref="TableGen"/> from the same <see cref="Catalog"/>
/// the JSON Schema comes from), so the loader runs under NativeAOT (wasm, native libraries).
///
/// Lookup rules (the same as the reflection code they replace):
/// - properties are found by name, case-insensitive, the most derived declaration first (Spec.FindProperty);
/// - LiveCharts and loader types ("library" types) must be in the table: a missing one throws a
///   <see cref="SpecException"/> naming it, unless <see cref="AllowReflection"/> lets reflection fill in;
/// - other ("host") types, such as a UI framework's chart controls, use the table's chart-view interfaces for
///   the LiveCharts keys and <see cref="HostTypes"/> for their own keys (background, margin...).
/// </summary>
public static partial class Reflect
{
    private const string SwitchName = "LiveChartsSpec.Reflect.IsReflectionSupported";

    static Reflect() => RegisterGenerated(Table);

    /// <summary>Implemented by the generated table (absent before the first <c>gentable</c>).</summary>
    static partial void RegisterGenerated(ReflectTable table);

    /// <summary>The generated table.</summary>
    public static ReflectTable Table { get; } = new();

    /// <summary>
    /// Whether anything missing from the table may be answered with runtime reflection (default true: the
    /// generator and older hosts). The harness turns it off to prove the table is complete; a NativeAOT host
    /// removes the reflection code entirely with the feature switch
    /// <c>LiveChartsSpec.Reflect.IsReflectionSupported=false</c> (then this is always false).
    /// </summary>
    public static bool AllowReflection
    {
        get => s_allowReflection && IsReflectionSupported;
        set => s_allowReflection = value;
    }

    private static bool s_allowReflection = true;

    /// <summary>
    /// The trimming/AOT feature switch: false removes every reflection fallback at publish time. Also false
    /// without dynamic code (NativeAOT): MakeGenericType/MakeGenericMethod over value types cannot work there.
    /// </summary>
    [FeatureSwitchDefinition(SwitchName)]
    [FeatureGuard(typeof(RequiresUnreferencedCodeAttribute))]
    [FeatureGuard(typeof(RequiresDynamicCodeAttribute))]
#pragma warning disable IL4000 // the unreferenced-code guard is the feature switch itself (no runtime property states it)
    internal static bool IsReflectionSupported => RuntimeFeature.IsDynamicCodeSupported && (!AppContext.TryGetSwitch(SwitchName, out var on) || on);
#pragma warning restore IL4000

    /// <summary>
    /// Accessors for host types (types outside LiveCharts and the loader: a UI framework's chart control, the
    /// host's own data classes). Return null for unknown types. Consulted after the generated table.
    /// </summary>
    public static Func<Type, TypeAccessors?>? HostTypes { get; set; }

    // ------------------------------------------------------------ properties

    /// <summary>The settable property <paramref name="name"/> of <paramref name="type"/> (most derived first), or null.</summary>
    public static Property? FindSetter(Type type, string name) => Resolve(type).Setters.GetValueOrDefault(name);

    /// <summary>The readable property <paramref name="name"/> of <paramref name="type"/> (most derived first), or null.</summary>
    public static Property? FindGetter(Type type, string name) => Resolve(type).Getters.GetValueOrDefault(name);

    /// <summary>Reads a property by name (case-insensitive).</summary>
    public static object? Get(object target, string name) =>
        (FindGetter(target.GetType(), name) ?? throw new SpecException($"'{target.GetType().Name}' has no member '{name}'")).GetValue(target);

    /// <summary>Reads a property by name if it exists.</summary>
    public static bool TryGet(object target, string name, out object? value)
    {
        var p = FindGetter(target.GetType(), name);
        value = p?.GetValue(target);
        return p is not null;
    }

    /// <summary>The primitive-typed readable properties (reflection order), for Runtime.ToJson.</summary>
    public static IReadOnlyList<string> ScalarProperties(Type type) =>
        Resolve(type).Scalars ?? throw Missing(type, "its scalar properties (Runtime.ToJson)");

    // ------------------------------------------------------------ instances

    /// <summary>The public parameterless constructor of <paramref name="type"/>, or null when it has none.</summary>
    public static Func<object>? Factory(Type type) => Resolve(type).Create;

    /// <summary>Creates an instance with the public parameterless constructor.</summary>
    public static object Create(Type type) =>
        (Factory(type) ?? throw new SpecException($"{type.Name} has no public parameterless constructor"))();

    /// <summary>The public constructors of <paramref name="type"/>, in reflection order.</summary>
    public static IReadOnlyList<Constructor> Constructors(Type type) => Resolve(type).Constructors ?? [];

    // ------------------------------------------------------------ generics

    /// <summary>
    /// A new series of the closed type <paramref name="open"/>&lt;model, visual&gt; (label null) or
    /// &lt;model, visual, label&gt; (the 3-argument class of the same name).
    /// </summary>
    public static object CreateSeries(Type open, Type model, Type visual, Type? label)
    {
        if (Table.Series.TryGetValue((open, model, visual, label), out var closed)) return Create(closed);
        if (AllowReflection && IsReflectionSupported) return Reflected.CreateSeries(open, model, visual, label);
        throw new SpecException(
            $"the generated table has no series {Pretty(open)} of model {Pretty(model)}, visual {visual.Name}{(label is null ? "" : $", label {label.Name}")}: " +
            (Table.Profile == "full"
                ? "add a spec that uses it (or the default set in TableGen) and run 'gentable' (reflection is off)"
                : $"this build's table is the '{Table.Profile}' profile, which does not include it; use a build with a profile that does (gentable --profile)"));
    }

    /// <summary>The model type of a series (its first generic argument), or null.</summary>
    public static Type? SeriesModel(Type seriesType) => Resolve(seriesType).SeriesModel;

    /// <summary>A new ObservableCollection&lt;<paramref name="model"/>&gt; for a series' values.</summary>
    public static IList CreateValues(Type model) => ModelOf(model).NewValues();

    /// <summary>Sets a series' Mapping from a spec "mapping" (Mappings.Build&lt;TModel&gt;).</summary>
    public static void SetMapping(object series, Type model, JsonElement mapping)
    {
#if LVC_LITE
        // a lite series (Ext.Lite.cs) is an ISeries<object> whatever its data
        if (series is ISeries<object> lite) { lite.Mapping = Mappings.Build<object>(mapping); return; }
#endif
        ModelOf(model).SetMapping(series, mapping);
    }

    private static ModelInfo ModelOf(Type model)
    {
        if (Table.Models.TryGetValue(model, out var info)) return info;
        if (AllowReflection && IsReflectionSupported) return Table.Models.GetOrAdd(model, Reflected.Model);
        throw new SpecException($"the generated table has no model type {Pretty(model)} (reflection is off)");
    }

    /// <summary>How a JSON array becomes a value of the collection type <paramref name="listType"/>.</summary>
    public static ListBuilder List(Type listType)
    {
        if (Table.Lists.TryGetValue(listType, out var builder)) return builder;
        if (AllowReflection && IsReflectionSupported) return Table.Lists.GetOrAdd(listType, Reflected.List);
        throw new SpecException($"the generated table has no list builder for {Pretty(listType)} (reflection is off)");
    }

    /// <summary>A template/expression compiled to <paramref name="delegateType"/> (Templates.Make1/Make2).</summary>
    public static Delegate CompileTemplate(Type delegateType, string template)
    {
        if (Table.Delegates.TryGetValue(delegateType, out var compile)) return compile(template);
        if (AllowReflection && IsReflectionSupported) return Table.Delegates.GetOrAdd(delegateType, Reflected.Compiler)(template);
        throw new SpecException($"no template support for {Pretty(delegateType)}: the generated table has no compiler for it (reflection is off)");
    }

    // ------------------------------------------------------------ enums

    /// <summary>Enum.Parse(type, text, ignoreCase: true), including "a,b" flag combinations and numbers.</summary>
    public static object ParseEnum(Type enumType, string text)
    {
        if (!Table.Enums.TryGetValue(enumType, out var info))
            return IsReflectionSupported && AllowReflection ? Reflected.ParseEnum(enumType, text) : throw MissingEnum(enumType);
        long bits = 0;
        object? single = null;
        var parts = text.Split(',');
        foreach (var raw in parts)
        {
            var part = raw.Trim();
            var i = Array.FindIndex(info.Names, n => n.Equals(part, StringComparison.OrdinalIgnoreCase));
            if (i >= 0) { single = info.Values[i]; bits |= System.Convert.ToInt64(info.Values[i], System.Globalization.CultureInfo.InvariantCulture); continue; }
            if (long.TryParse(part, out var n)) { bits |= n; single = null; continue; }
            throw new ArgumentException($"Requested value '{text}' was not found.");
        }
        return parts.Length == 1 && single is not null ? single : info.FromNumber(bits);
    }

    /// <summary>Enum.ToObject(type, value).</summary>
    public static object EnumFromNumber(Type enumType, long value) =>
        Table.Enums.TryGetValue(enumType, out var info) ? info.FromNumber(value)
        : IsReflectionSupported && AllowReflection ? Reflected.EnumFromNumber(enumType, value)
        : throw MissingEnum(enumType);

    /// <summary>A typed <see cref="ParseEnum(Type, string)"/>.</summary>
    public static T ParseEnum<T>(string text) where T : struct, Enum => (T)ParseEnum(typeof(T), text);

    /// <summary>The name of an enum value (its ToString), from the table when it has the enum.</summary>
    public static string EnumName(Enum value)
    {
        if (Table.Enums.TryGetValue(value.GetType(), out var info))
        {
            var i = Array.IndexOf(info.Values, value);
            if (i >= 0) return info.Names[i];
        }
        return value.ToString();
    }

    private static SpecException MissingEnum(Type enumType) => new($"the generated table has no enum {Pretty(enumType)} (reflection is off)");

    // ------------------------------------------------------------ easing functions and geometries

    /// <summary>An EasingFunctions member by name (case-insensitive), or null.</summary>
    public static Func<float, float>? Easing(string name)
    {
        if (Table.Easings.TryGetValue(name, out var get)) return get();
        return AllowReflection && IsReflectionSupported ? Reflected.Easing(name) : null;
    }

    /// <summary>An EasingFunctions builder by name (BuildCustomElasticOut...), applied to <paramref name="args"/>; null if unknown.</summary>
    public static Func<float, float>? EasingBuilder(string name, float[] args)
    {
        if (Table.EasingBuilders.TryGetValue(name, out var b))
            return b.Arity == args.Length ? b.Build(args) : throw new SpecException($"easing '{name}' takes {b.Arity} arguments");
        return AllowReflection && IsReflectionSupported ? Reflected.EasingBuilder(name, args) : null;
    }

    /// <summary>The drawn geometry classes by spec name (circleGeometry...), from the table.</summary>
    public static IReadOnlyDictionary<string, Type> Geometries =>
        Table.Geometries.Count > 0 || !(AllowReflection && IsReflectionSupported) ? Table.Geometries : Reflected.Geometries();

    /// <summary>A geometry class by its exact class name (StarGeometry), or null.</summary>
    public static Type? GeometryByClassName(string className)
    {
        foreach (var t in Table.Geometries.Values) if (t.Name == className) return t;
        return AllowReflection && IsReflectionSupported ? Reflected.GeometryByClassName(className) : null;
    }

    // ------------------------------------------------------------ resolution

    private sealed record Resolved(
        Dictionary<string, Property> Setters, Dictionary<string, Property> Getters, Func<object>? Create,
        Constructor[]? Constructors, string[]? Scalars, Type? SeriesModel);

    private static readonly ConcurrentDictionary<Type, Resolved> s_resolved = new();

    /// <summary>Clears the merged per-type views (after changing <see cref="AllowReflection"/> or <see cref="HostTypes"/>).</summary>
    public static void Reset() => s_resolved.Clear();

    /// <summary>LiveCharts and loader types: they must be in the table.</summary>
    public static bool IsLibrary(Type t)
    {
        var a = t.Assembly;
        return a == typeof(Chart).Assembly || a == typeof(Reflect).Assembly
            || a == typeof(LiveChartsCore.SkiaSharpView.LiveChartsSkiaSharp).Assembly;
    }

    private static Resolved Resolve(Type type) => s_resolved.GetOrAdd(type, Build);

    private static Resolved Build(Type type)
    {
        var setters = new Dictionary<string, Property>(StringComparer.OrdinalIgnoreCase);
        var getters = new Dictionary<string, Property>(StringComparer.OrdinalIgnoreCase);
        void Add(TypeAccessors a)
        {
            foreach (var p in a.Properties)
            {
                if (p.CanWrite) setters.TryAdd(p.Name, p);
                if (p.CanRead) getters.TryAdd(p.Name, p);
            }
        }

        TypeAccessors? own = null;
        Type? seriesModel = null;
        var library = false;
        // 1. the class chain, most derived first (Spec.FindProperty's order): library types from the table, host
        //    types (a UI framework's control, the host's data classes) from HostTypes, or reflection when allowed
        for (var t = type; t is not null && t != typeof(object); t = t.BaseType)
        {
            TypeAccessors? a;
            if (IsLibrary(t))
            {
                library = true;
                a = Table.Get(t)
                    ?? (AllowReflection && IsReflectionSupported ? Reflected.Accessors(t) : throw Missing(t, type == t ? null : $"a base of {Pretty(type)}"));
            }
            else a = HostTypes?.Invoke(t) ?? (AllowReflection && IsReflectionSupported ? Reflected.Accessors(t) : null);
            if (a is null) continue;
            if (t == type) own = a;
            seriesModel ??= a.SeriesModel;
            Add(a);
        }
        // 2. no LiveCharts class in the chain (a host's chart control, an interface): the LiveCharts keys come from
        //    the chart-view interfaces of the table
        if (!library)
            foreach (var i in Table.Interfaces)
                if (i.IsAssignableFrom(type) && Table.Get(i) is { } a)
                {
                    if (i == type) own = a;
                    Add(a);
                }
        return new Resolved(setters, getters, own?.Create, own?.Constructors, own?.Scalars, seriesModel);
    }

    private static SpecException Missing(Type t, string? context) => new(
        $"the generated accessor table has no entry for {Pretty(t)}{(context is null ? "" : $" ({context})")}: " +
        "add the type to the Catalog or the TableGen roots and run 'gentable' (reflection is off)");

    /// <summary>A readable type name: LineSeries&lt;Double, CircleGeometry&gt;.</summary>
    public static string Pretty(Type t) =>
        Nullable.GetUnderlyingType(t) is { } u ? Pretty(u) + "?"
        : t.IsGenericType ? $"{t.Name.Split('`')[0]}<{string.Join(", ", t.GetGenericArguments().Select(Pretty))}>"
        : t.Name;
}
