using System.Collections;
using System.Collections.ObjectModel;
using System.Diagnostics.CodeAnalysis;
using System.Reflection;
using System.Text.Json;
using LiveChartsCore;
using LiveChartsCore.Drawing;
using LiveChartsCore.Kernel;
using LiveChartsCore.SkiaSharpView.Drawing.Geometries;

namespace LiveChartsSpec;

public static partial class Reflect
{
    /// <summary>
    /// The reflection implementation of every <see cref="Reflect"/> operation: what the loader did before the
    /// generated table, kept as the fallback (<see cref="AllowReflection"/>) and used by the generators
    /// (<see cref="TableGen"/>, <see cref="SchemaGen"/>). Under NativeAOT it is trimmed away by the feature switch.
    /// </summary>
    [RequiresUnreferencedCode("reflection fallback of the spec loader")]
    [RequiresDynamicCode("reflection fallback of the spec loader")]
    public static class Reflected
    {
        private const BindingFlags Declared = BindingFlags.Public | BindingFlags.Instance | BindingFlags.DeclaredOnly;

        /// <summary>The declared public properties, factory, constructors and scalars of a type.</summary>
        public static TypeAccessors Accessors(Type t)
        {
            var props = new List<Property>();
            foreach (var p in t.GetProperties(Declared))
            {
                if (p.GetIndexParameters().Length > 0) continue;
                var set = p.CanWrite && p.SetMethod!.IsPublic ? p : null;
                var get = p.CanRead && p.GetMethod!.IsPublic ? p : null;
                if (set is null && get is null) continue;
                props.Add(new Property(p.Name, p.PropertyType,
                    set is null ? null : (o, v) => set.SetValue(o, v),
                    get is null ? null : o => get.GetValue(o)));
            }
            var ctor = !t.IsAbstract && !t.IsInterface ? t.GetConstructor(Type.EmptyTypes) : null;
            return new TypeAccessors(t, [.. props],
                ctor is null ? null : () => Activator.CreateInstance(t)!,
                [.. Constructors(t).Select(c => new Constructor(
                    [.. c.GetParameters().Select(p => p.Name!)], [.. c.GetParameters().Select(p => p.ParameterType)], a => c.Invoke(a)))],
                [.. Scalars(t).Select(p => p.Name)],
                t.IsGenericType && t.GetGenericArguments().Length >= 1 && typeof(ISeries).IsAssignableFrom(t) ? t.GetGenericArguments()[0] : null);
        }

        /// <summary>Public constructors (none for abstract types and interfaces).</summary>
        public static ConstructorInfo[] Constructors(Type t) => t.IsAbstract || t.IsInterface ? [] : t.GetConstructors();

        /// <summary>The properties Runtime.ToJson writes for an object: readable, primitive-like, reflection order.</summary>
        public static IEnumerable<PropertyInfo> Scalars(Type t) =>
            t.GetProperties(BindingFlags.Public | BindingFlags.Instance)
                .Where(p => p.CanRead && p.GetIndexParameters().Length == 0 && (p.PropertyType.IsPrimitive || p.PropertyType == typeof(string)
                    || Nullable.GetUnderlyingType(p.PropertyType) is { IsPrimitive: true } || p.PropertyType == typeof(DateTime)));

        /// <summary>open&lt;model, visual&gt; or the 3-argument class open&lt;model, visual, label&gt;.</summary>
        public static object CreateSeries(Type open, Type model, Type visual, Type? label) =>
            Activator.CreateInstance(label is not null
                ? open.Assembly.GetType(open.FullName![..^1] + "3")!.MakeGenericType(model, visual, label)
                : open.MakeGenericType(model, visual))!;

        /// <summary>ObservableCollection&lt;model&gt; values and Mappings.Build&lt;model&gt;.</summary>
        public static ModelInfo Model(Type model) => new(
            model,
            () => (IList)Activator.CreateInstance(typeof(ObservableCollection<>).MakeGenericType(model))!,
            (series, json) => series.GetType().GetProperty("Mapping")!.SetValue(series,
                typeof(Mappings).GetMethod(nameof(Mappings.Build))!.MakeGenericMethod(model).Invoke(null, [json])));

        /// <summary>The element type of a collection type (arrays, IEnumerable&lt;T&gt;).</summary>
        public static Type? ElementType(Type t)
        {
            if (t.IsArray) return t.GetElementType();
            var e = t.IsGenericType && t.GetGenericArguments().Length == 1 ? t : t.GetInterfaces().FirstOrDefault(i => i.IsGenericType && i.GetGenericTypeDefinition() == typeof(IEnumerable<>));
            return e?.GetGenericArguments()[0];
        }

        /// <summary>The shape a JSON array takes for <paramref name="t"/>: ObservableCollection if it fits, else an array or a List.</summary>
        public static ListKind Kind(Type t, Type element) =>
            t.IsAssignableFrom(typeof(ObservableCollection<>).MakeGenericType(element)) ? ListKind.Observable
            : t.IsArray ? ListKind.Array
            : ListKind.List;

        public static ListBuilder List(Type t)
        {
            var element = ElementType(t) ?? typeof(object);
            var kind = Kind(t, element);
            return new ListBuilder(
                element,
                () => (IList)Activator.CreateInstance(typeof(ObservableCollection<>).MakeGenericType(element))!,
                list =>
                {
                    if (kind == ListKind.Observable) return list;
                    if (kind == ListKind.Array)
                    {
                        var array = Array.CreateInstance(element, list.Count);
                        list.CopyTo(array, 0);
                        return array;
                    }
                    var typed = (IList)Activator.CreateInstance(typeof(List<>).MakeGenericType(element))!;
                    foreach (var item in list) typed.Add(item);
                    return typed;
                });
        }

        /// <summary>Templates.Make1/Make2 closed over the delegate's parameter and return types.</summary>
        public static Func<string, Delegate> Compiler(Type delegateType)
        {
            var invoke = delegateType.GetMethod("Invoke")!;
            var args = invoke.GetParameters();
            var make = typeof(Templates).GetMethod(args.Length switch
            {
                1 => nameof(Templates.Make1),
                2 => nameof(Templates.Make2),
                _ => throw new SpecException($"no template support for {delegateType.Name}")
            }, BindingFlags.NonPublic | BindingFlags.Public | BindingFlags.Static)!
                .MakeGenericMethod([.. args.Select(a => a.ParameterType), invoke.ReturnType]);
            return template => (Delegate)make.Invoke(null, [template])!;
        }

        public static object ParseEnum(Type enumType, string text) => Enum.Parse(enumType, text, true);

        public static object EnumFromNumber(Type enumType, long value) => Enum.ToObject(enumType, value);

        private const BindingFlags StaticIgnoreCase = BindingFlags.Public | BindingFlags.Static | BindingFlags.IgnoreCase;

        public static Func<float, float>? Easing(string name) =>
            typeof(EasingFunctions).GetProperty(name, StaticIgnoreCase)?.GetValue(null) as Func<float, float>;

        public static Func<float, float>? EasingBuilder(string name, float[] args) =>
            typeof(EasingFunctions).GetProperty(name, StaticIgnoreCase)?.GetValue(null) is Delegate builder
                ? builder.DynamicInvoke([.. args.Cast<object>()]) as Func<float, float> ?? throw new SpecException($"'{name}' is not an easing builder")
                : null;

        /// <summary>Every public, concrete, non-generic *Geometry class with a parameterless constructor (Elements).</summary>
        public static Dictionary<string, Type> Geometries() => typeof(CircleGeometry).Assembly.GetTypes()
            .Where(t => t.Namespace == typeof(CircleGeometry).Namespace && t.IsPublic && !t.IsAbstract && !t.IsGenericType
                && t.Name.EndsWith("Geometry") && t.GetConstructor(Type.EmptyTypes) is not null && typeof(IDrawnElement).IsAssignableFrom(t))
            .ToDictionary(t => char.ToLowerInvariant(t.Name[0]) + t.Name[1..], StringComparer.OrdinalIgnoreCase);

        public static Type? GeometryByClassName(string className) =>
            typeof(CircleGeometry).Assembly.GetType($"{typeof(CircleGeometry).Namespace}.{className}");

        /// <summary>The EasingFunctions members: Func&lt;float, float&gt; properties and float-argument builders.</summary>
        public static (List<PropertyInfo> Functions, List<(PropertyInfo Builder, int Arity)> Builders) EasingMembers()
        {
            var functions = new List<PropertyInfo>();
            var builders = new List<(PropertyInfo, int)>();
            foreach (var p in typeof(EasingFunctions).GetProperties(BindingFlags.Public | BindingFlags.Static))
            {
                if (p.PropertyType == typeof(Func<float, float>)) { functions.Add(p); continue; }
                if (!typeof(Delegate).IsAssignableFrom(p.PropertyType)) continue;
                var invoke = p.PropertyType.GetMethod("Invoke")!;
                if (invoke.ReturnType == typeof(Func<float, float>) && invoke.GetParameters().All(x => x.ParameterType == typeof(float)))
                    builders.Add((p, invoke.GetParameters().Length));
            }
            return (functions, builders);
        }
    }
}
