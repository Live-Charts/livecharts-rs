using System.Reflection;
using System.Text.Json;
using System.Text.Json.Nodes;
using LiveChartsCore;
using LiveChartsCore.Drawing;
using LiveChartsCore.Kernel.Sketches;
using LiveChartsCore.Painting;
using SkiaSharp;

namespace LiveChartsSpec;

/// <summary>
/// Generates the JSON Schemas (draft 2020-12) of the spec from the <see cref="Catalog"/> and the LiveCharts
/// types themselves: every settable property becomes a key with the JSON shape its C# type takes in a spec.
/// Writes livecharts.schema.json (a chart), livecharts.ops.schema.json (update operations) and
/// livecharts.events.schema.json (event messages). Properties whose type has no spec form are listed in
/// <see cref="Skipped"/> (not silently dropped).
/// </summary>
[System.Diagnostics.CodeAnalysis.RequiresUnreferencedCode("generator: reflects over the LiveCharts types")]
[System.Diagnostics.CodeAnalysis.RequiresDynamicCode("generator: reflects over the LiveCharts types")]
public static class SchemaGen
{
    public static List<string> Skipped { get; } = [];
    private static readonly SortedDictionary<string, JsonNode> s_enums = [];

    private static JsonNode R(string def) => new JsonObject { ["$ref"] = $"#/$defs/{def}" };
    private static JsonNode S(string json) => JsonNode.Parse(json)!;
    /// <summary>camelCase with acronyms: SVGPath -> svgPath, XAxes -> xAxes, IsVisible -> isVisible.</summary>
    public static string Camel(string s)
    {
        var n = 0;
        while (n < s.Length && char.IsUpper(s[n])) n++;
        if (n == 0) return s;
        if (n == 1 || n == s.Length) return s[..n].ToLowerInvariant() + s[n..];
        return s[..(n - 1)].ToLowerInvariant() + s[(n - 1)..]; // the last capital starts the next word
    }

    // properties that are not configuration (or that the spec sets through its own keys)
    private static readonly HashSet<string> s_never = ["Values", "Mapping", "Tag", "CoreChart", "SyncContext", "IsLoaded",
        "DesignerMode", "CoreCanvas", "AutoUpdateEnabled", "UpdaterThrottler", "CoreChartView", "Parent", "IsDisposed", "ChartElementSource"];

    public static void Write(string dir)
    {
        Directory.CreateDirectory(dir);
        var o = new JsonSerializerOptions { WriteIndented = true };
        File.WriteAllText(Path.Combine(dir, "livecharts.schema.json"), Chart().ToJsonString(o));
        File.WriteAllText(Path.Combine(dir, "livecharts.ops.schema.json"), Ops().ToJsonString(o));
        File.WriteAllText(Path.Combine(dir, "livecharts.events.schema.json"), Events().ToJsonString(o));
    }

    // ------------------------------------------------------------------ chart schema

    private static JsonObject Chart()
    {
        Skipped.Clear();
        s_enums.Clear();
        var defs = new JsonObject();

        var defaults = new JsonObject();
        foreach (var t in Catalog.All.Where(t => t.Kind != Kind.Model))
        {
            // a chart kind and a series can share a name (pie): charts live in chart.*, the rest in type.*;
            // props.* holds a type's keys, so "defaults" entries (no "type" key) validate against them too
            var o = TypeObject(t);
            if (t.Kind == Kind.Chart) { defs[$"chart.{t.Name}"] = o; continue; }
            var props = o["properties"]!.DeepClone().AsObject();
            props.Remove("type");
            defs[$"props.{t.Name}"] = new JsonObject { ["type"] = "object", ["properties"] = props };
            o.Remove("properties");
            o.Remove("additionalProperties");
            o["$ref"] = $"#/$defs/props.{t.Name}";
            o["properties"] = new JsonObject { ["type"] = new JsonObject { ["const"] = t.Name } };
            o["unevaluatedProperties"] = false;
            defs[$"type.{t.Name}"] = o;
            defaults[t.Name] = new JsonObject { ["$ref"] = $"#/$defs/props.{t.Name}", ["unevaluatedProperties"] = false };
        }
        defaults["series"] = new JsonObject { ["type"] = "object", ["description"] = "applied to every series (keys of any series type)" };

        JsonNode AnyOf(Kind k) => new JsonObject { ["anyOf"] = new JsonArray([.. Catalog.All.Where(t => t.Kind == k).Select(t => R($"type.{t.Name}"))]) };
        defs["series"] = AnyOf(Kind.Series);
        defs["axis"] = AnyOf(Kind.Axis);
        defs["polarAxis"] = AnyOf(Kind.PolarAxis);
        defs["section"] = AnyOf(Kind.Section);
        defs["visualElement"] = AnyOf(Kind.VisualElement);
        defs["drawnElement"] = AnyOf(Kind.DrawnElement);
        defs["legend"] = AnyOf(Kind.Legend);
        defs["tooltip"] = AnyOf(Kind.Tooltip);
        defs["frame"] = AnyOf(Kind.Frame);
        defs["shadow"] = AnyOf(Kind.Shadow);
        defs["pathEffect"] = AnyOf(Kind.PathEffect);
        defs["geoJson"] = AnyOf(Kind.GeoJson);
        defs["chartElement"] = S("""{"anyOf": [{"$ref": "#/$defs/section"}, {"$ref": "#/$defs/visualElement"}, {"$ref": "#/$defs/frame"}]}""");

        foreach (var (k, v) in Values()) defs[k] = v;
        defs["defaults"] = new JsonObject
        {
            ["type"] = "object", ["additionalProperties"] = false, ["properties"] = defaults,
            ["description"] = "shared settings per type name (or \"series\" for every series), applied before an object's own keys",
        };
        foreach (var (k, v) in s_enums) defs[k] = v;

        var charts = Catalog.All.Where(t => t.Kind == Kind.Chart).ToList();
        return new JsonObject
        {
            ["$schema"] = "https://json-schema.org/draft/2020-12/schema",
            ["$id"] = "https://livecharts.dev/schema/livecharts.schema.json",
            ["title"] = "LiveCharts chart spec",
            ["description"] = "A chart, or several charts in a layout. Keys mirror the LiveCharts object model (C# property names in camelCase); \"type\" picks the class. See spec/SPEC.md.",
            ["anyOf"] = new JsonArray(R("chart"), R("layout")),
            ["$defs"] = Merge(defs, new JsonObject
            {
                ["chart"] = new JsonObject { ["anyOf"] = new JsonArray([.. charts.Select(c => R($"chart.{c.Name}"))]) },
                ["layout"] = S("""
                {"type": "object", "additionalProperties": false, "required": ["charts"], "properties": {
                  "$schema": {"type": "string"}, "$comment": {"type": "string"},
                  "layout": {"type": "object", "additionalProperties": false, "properties": {
                    "rows": {"type": "array", "items": {"type": ["string", "number"]}},
                    "columns": {"type": "array", "items": {"type": ["string", "number"]}}}},
                  "charts": {"type": "array", "items": {"$ref": "#/$defs/chart"}},
                  "sharedAxes": {"type": "array", "items": {"type": "array", "items": {"type": "string"}}},
                  "resources": {"type": "object"}, "defaults": {"$ref": "#/$defs/defaults"}, "test": {"$ref": "#/$defs/test"},
                  "watch": {"$ref": "#/$defs/watch"}, "on": {"$ref": "#/$defs/behaviors"}, "state": {"$ref": "#/$defs/state"}}}
                """),
            }),
        };
    }

    private static JsonObject Merge(JsonObject a, JsonObject b)
    {
        foreach (var (k, v) in b.ToList()) { b.Remove(k); a[k] = v; }
        return a;
    }

    private static JsonObject TypeObject(TypeInfo t)
    {
        var props = new JsonObject
        {
            ["$comment"] = S("""{"type": "string"}"""),
            ["id"] = S("""{"type": "string", "description": "names the object for updates, events and links"}"""),
        };
        if (t.Kind == Kind.Chart)
        {
            props["chart"] = new JsonObject { ["const"] = t.Name };
            foreach (var k in new[] { "row", "column", "rowSpan", "columnSpan" }) props[k] = S("""{"type": "integer"}""");
            props["background"] = R("color");
            props["margin"] = R("padding");
            props["resources"] = S("""{"type": "object", "description": "named values, used as \"$name\""}""");
            props["defaults"] = R("defaults");
            props["test"] = R("test");
            props["watch"] = R("watch");
            props["on"] = R("behaviors");
            props["state"] = R("state");
            props["$schema"] = S("""{"type": "string"}""");
        }
        else props["type"] = new JsonObject { ["const"] = t.Name };

        if (t.Clr is not null)
            foreach (var p in Settable(t.Clr))
            {
                if (s_never.Contains(p.Name) || (t.Hide?.Contains(p.Name) ?? false)) continue;
                var schema = PropertySchema(p.PropertyType);
                if (schema is null) { Skipped.Add($"{t.Name}.{Camel(p.Name)} ({Pretty(p.PropertyType)})"); continue; }
                props[Camel(p.Name)] = schema;
            }
        foreach (var (k, v) in t.Extra ?? []) props[k] = v.DeepClone();
        if (t.Kind == Kind.DrawnElement) props["animation"] = R("animation");

        var obj = new JsonObject { ["type"] = "object", ["additionalProperties"] = false, ["properties"] = props };
        if (t.Kind != Kind.Chart) obj["required"] = new JsonArray("type");
        if (t.Doc is not null) obj["description"] = t.Doc;
        return obj;
    }

    /// <summary>Public settable properties, most derived first (as Spec.FindProperty resolves them); interfaces include their bases.</summary>
    public static IEnumerable<PropertyInfo> Settable(Type type)
    {
        var seen = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        var types = type.IsInterface ? new[] { type }.Concat(type.GetInterfaces()) : Ancestors(type);
        foreach (var t in types)
            foreach (var p in t.GetProperties(BindingFlags.Public | BindingFlags.Instance | BindingFlags.DeclaredOnly))
                if (p.CanWrite && p.SetMethod!.IsPublic && p.GetIndexParameters().Length == 0 && seen.Add(p.Name)) yield return p;
    }

    private static IEnumerable<Type> Ancestors(Type t) { for (var x = t; x is not null && x != typeof(object); x = x.BaseType) yield return x; }

    private static string Pretty(Type t) => t.IsGenericType ? $"{t.Name.Split('`')[0]}<{string.Join(", ", t.GetGenericArguments().Select(Pretty))}>" : t.Name;

    /// <summary>The JSON shape a property of type <paramref name="t"/> takes in a spec (null = no spec form).</summary>
    public static JsonNode? PropertySchema(Type t)
    {
        var u = System.Nullable.GetUnderlyingType(t);
        if (u is not null) return Nullable(PropertySchema(u));
        if (t == typeof(string)) return S("""{"type": ["string", "null"]}""");
        if (t == typeof(bool)) return S("""{"type": "boolean"}""");
        if (t == typeof(int) || t == typeof(long) || t == typeof(short) || t == typeof(byte)) return S("""{"type": "integer"}""");
        if (t == typeof(double) || t == typeof(float) || t == typeof(decimal)) return R("number");
        if (t == typeof(DateTime)) return R("date");
        if (t == typeof(TimeSpan)) return R("timeSpan");
        if (t.IsEnum) return Enum(t);
        if (typeof(Paint).IsAssignableFrom(t)) return R("paint");
        if (t == typeof(SKColor) || t == typeof(LvcColor)) return R("color");
        if (t == typeof(LvcColor[])) return S("""{"type": "array", "items": {"$ref": "#/$defs/color"}}""");
        if (t == typeof(Padding) || t == typeof(LiveChartsCore.Measure.Margin)) return R("padding");
        if (t == typeof(LvcPoint) || t == typeof(LvcPointD) || t == typeof(SKPoint) || t == typeof(LvcSize)) return R("point");
        if (t == typeof(LvcDropShadow)) return Nullable(R("shadow"));
        if (typeof(LiveChartsCore.SkiaSharpView.Painting.Effects.PathEffect).IsAssignableFrom(t)) return Nullable(R("pathEffect"));
        if (typeof(Delegate).IsAssignableFrom(t))
        {
            var invoke = t.GetMethod("Invoke")!;
            if (invoke.ReturnType == typeof(float) && invoke.GetParameters() is [{ ParameterType: var pt }] && pt == typeof(float)) return Nullable(R("easing"));
            return Nullable(invoke.ReturnType == typeof(string) ? R("template") : R("expression"));
        }
        if (typeof(ISeries).IsAssignableFrom(t) || typeof(LiveChartsCore.Geo.IGeoSeries).IsAssignableFrom(t)) return R("series");
        if (typeof(ICartesianAxis).IsAssignableFrom(t)) return R("axis");
        if (typeof(IPolarAxis).IsAssignableFrom(t)) return R("polarAxis");
        if (typeof(IChartLegend).IsAssignableFrom(t)) return Nullable(R("legend"));
        if (typeof(IChartTooltip).IsAssignableFrom(t)) return Nullable(R("tooltip"));
        if (t == typeof(LiveChartsCore.Kernel.IChartElement) || typeof(LiveChartsCore.Kernel.ChartElement).IsAssignableFrom(t) && !typeof(ISeries).IsAssignableFrom(t))
            return t.Name.Contains("Frame") ? Nullable(R("frame")) : Nullable(R("chartElement"));
        if (typeof(IDrawnElement).IsAssignableFrom(t)) return Nullable(R("drawnElement"));
        if (t.Name == "CoreMap" || t.Name.Contains("DrawnMap")) return R("geoJson");
        if (t != typeof(string) && (t.IsArray || (t.IsGenericType && typeof(System.Collections.IEnumerable).IsAssignableFrom(t))))
        {
            var e = Reflect.Reflected.ElementType(t);
            var item = e is null ? null : PropertySchema(e);
            return item is null ? null : Nullable(new JsonObject { ["type"] = "array", ["items"] = item });
        }
        return null;
    }

    private static JsonNode Nullable(JsonNode? s) => s is null ? S("""{"type": "null"}""") : new JsonObject { ["anyOf"] = new JsonArray(s, S("""{"type": "null"}""")) };

    private static JsonNode Enum(Type t)
    {
        var name = $"enum.{t.Name}";
        if (!s_enums.ContainsKey(name))
            s_enums[name] = new JsonObject { ["enum"] = new JsonArray([.. System.Enum.GetNames(t).Select(n => (JsonNode)Camel(n))]), ["description"] = $"{t.FullName} (names are case-insensitive)" };
        return R(name);
    }

    // ------------------------------------------------------------------ value shapes

    private static Dictionary<string, JsonNode> Values() => new()
    {
        ["number"] = S("""
{"anyOf": [{"type": "number"}, {"$ref": "#/$defs/expression", "description": "per item, inside tooltip/legend templates and pointStyle"},
            {"enum": ["tangent", "cotangent"], "description": "rotation sentinels (labelsRotation, dataLabelsRotation)"},
            {"type": "string", "pattern": "^\\d{4}-\\d{2}-\\d{2}", "description": "an ISO date where a number is expected: its ticks (the LiveCharts date convention)"}]}
"""),
        ["date"] = S("""{"type": "string", "description": "ISO-8601 date/time"}"""),
        ["timeSpan"] = S("""{"anyOf": [{"type": "number", "description": "milliseconds"}, {"type": "string", "description": "d.hh:mm:ss.fff"}]}"""),
        ["color"] = S("""{"anyOf": [{"type": "string", "pattern": "^#?([0-9a-fA-F]{3}|[0-9a-fA-F]{4}|[0-9a-fA-F]{6}|[0-9a-fA-F]{8})$", "description": "#rgb, #argb, #rrggbb or #aarrggbb (alpha first)"}, {"$ref": "#/$defs/resourceRef"}]}"""),
        ["paint"] = S("""
{"anyOf": [{"type": "null"}, {"$ref": "#/$defs/color"}, {"$ref": "#/$defs/resourceRef"},
            {"$ref": "#/$defs/type.solid"}, {"$ref": "#/$defs/type.linearGradient"}, {"$ref": "#/$defs/type.radialGradient"}]}
"""),
        ["resourceRef"] = S("""{"type": "string", "pattern": "^\\$", "description": "\"$name\" = a value of \"resources\"; \"$theme.<property>\" = a theme value (templates)"}"""),
        ["padding"] = S("""
{"anyOf": [{"type": "number"},
            {"type": "array", "minItems": 2, "maxItems": 2, "items": {"type": ["number", "null"]}},
            {"type": "array", "minItems": 4, "maxItems": 4, "items": {"type": ["number", "null"], "description": "null = Auto"}}]}
"""),
        ["point"] = S("""{"type": "array", "minItems": 2, "maxItems": 2, "items": {"type": "number"}}"""),
        ["template"] = S("""{"type": "string", "description": "text with {expression} or {expression:format} parts, or \"=expression\" (SPEC.md section 4)"}"""),
        ["expression"] = S("""{"type": "string", "pattern": "^=", "description": "an expression (SPEC.md section 4)"}"""),
        ["easing"] = S("""{"type": "string", "description": "an EasingFunctions name in camelCase (\"bounceOut\"), a builder with arguments (\"customElasticOut(1.5, 0.6)\") or \"=expression\" of the time (value)"}"""),
        ["align"] = S("""{"enum": ["start", "middle", "end"]}"""),
        ["dataItem"] = S("""
{"anyOf": [{"type": "number"}, {"type": "null"}, {"type": "string", "description": "an ISO date (ticks)"},
            {"type": "array", "minItems": 2, "maxItems": 3, "items": {"type": ["number", "string", "null"]}, "description": "[x, y] or [x, y, weight]"},
            {"type": "object", "description": "named fields: a built-in model (x, y, weight, dateTime, value, high/open/close/low, low/high, max/thirdQuartile/firstQuartile/min/median, yError...) or any fields (custom data, read by mapping and templates)"}]}
"""),
        ["modelType"] = new JsonObject { ["enum"] = new JsonArray([.. Data.Models.Keys.Order().Select(k => (JsonNode)k)]) },
        ["mapping"] = S("""
{"type": "object", "additionalProperties": false, "description": "how an item becomes a coordinate; expressions see model and index",
            "properties": {"x": {"type": "string"}, "y": {"type": "string"}, "weight": {"type": "string"}, "high": {"type": "string"}, "open": {"type": "string"},
              "close": {"type": "string"}, "low": {"type": "string"}, "primary": {"type": "string"}, "secondary": {"type": "string"}, "tertiary": {"type": "string"},
              "quaternary": {"type": "string"}, "quinary": {"type": "string"}, "senary": {"type": "string"}}}
"""),
        ["pointStyle"] = S("""{"type": "object", "description": "per-point visual properties: property -> template/expression evaluated for every measured point", "additionalProperties": {"type": ["string", "number", "null"]}}"""),
        ["pointAnimation"] = S("""
{"type": "object", "additionalProperties": false, "required": ["duration"],
            "properties": {"duration": {"$ref": "#/$defs/timeSpan"}, "easing": {"$ref": "#/$defs/easing"}, "delay": {"$ref": "#/$defs/expression"}}}
"""),
        ["visualStates"] = S("""
{"type": "object", "additionalProperties": {"type": "object", "additionalProperties": false, "required": ["set"],
            "properties": {"when": {"$ref": "#/$defs/expression"}, "element": {"enum": ["visual", "label"]}, "set": {"type": "object"}}}}
"""),
        ["dataLabel"] = S("""
{"type": "object", "description": "data labels drawn by commands; other keys are LabelGeometry properties",
            "properties": {"draw": {"$ref": "#/$defs/drawCommands"}}, "required": ["draw"]}
"""),
        ["seriesGeometry"] = new JsonObject
        {
            ["anyOf"] = new JsonArray(
                new JsonObject { ["enum"] = new JsonArray([.. Catalog.GeometryNames.Select(n => (JsonNode)Camel(n))]) },
                S("""{"type": "object", "additionalProperties": false, "required": ["draw"], "properties": {"draw": {"$ref": "#/$defs/drawCommands"}}}""")),
        },
        ["drawCommands"] = S("""{"type": "array", "items": {"$ref": "#/$defs/drawCommand"}}"""),
        ["drawCommand"] = S("""
{"type": "object", "description": "one of rect/line/circle/oval/path/text/for; arguments are numbers or expressions over x y width height (+ loop variables)",
            "properties": {
              "rect": {"$ref": "#/$defs/args4"}, "line": {"$ref": "#/$defs/args4"}, "circle": {"$ref": "#/$defs/args3"}, "oval": {"$ref": "#/$defs/args4"},
              "path": {"type": "string"}, "bounds": {"$ref": "#/$defs/args4"}, "fit": {"type": "boolean"},
              "text": {"type": "string"}, "at": {"$ref": "#/$defs/args2"}, "size": {"type": "number"}, "bold": {"type": "boolean"},
              "for": {"type": "string"}, "from": {"$ref": "#/$defs/arg"}, "to": {"$ref": "#/$defs/arg"}, "step": {"$ref": "#/$defs/arg"}, "draw": {"$ref": "#/$defs/drawCommands"},
              "paint": {"anyOf": [{"$ref": "#/$defs/color"}, {"type": "object", "additionalProperties": false,
                "properties": {"color": {"$ref": "#/$defs/color"}, "style": {"enum": ["fill", "stroke"]}, "strokeThickness": {"type": "number"}}}]}},
            "additionalProperties": false}
"""),
        ["arg"] = S("""{"type": ["number", "string"]}"""),
        ["args2"] = S("""{"type": "array", "minItems": 2, "maxItems": 2, "items": {"$ref": "#/$defs/arg"}}"""),
        ["args3"] = S("""{"type": "array", "minItems": 3, "maxItems": 3, "items": {"$ref": "#/$defs/arg"}}"""),
        ["args4"] = S("""{"type": "array", "minItems": 4, "maxItems": 4, "items": {"$ref": "#/$defs/arg"}}"""),
        ["watch"] = S("""
{"type": "array", "items": {"type": "object", "additionalProperties": false, "required": ["target", "properties"],
            "properties": {"target": {"type": "string"}, "properties": {"type": "array", "items": {"type": "string"}}}}}
"""),
        ["behaviors"] = S("""
{"type": "object", "description": "event (or event@chartId) -> operations the engine runs when it is emitted; \"=expr\" values see event, ids, state and (with forEach) item (SPEC.md section 5d)",
            "propertyNames": {"pattern": "^(pointerDown|pointerMove|pointerUp|dataPointerDown|hoveredPointsChanged|updateStarted|propertyChanged)(@.+)?$"},
            "additionalProperties": {"type": "array", "items": {"type": "object", "required": ["op"], "properties": {"op": {"type": "string"}, "forEach": {"$ref": "#/$defs/expression"}}}}}
"""),
        ["state"] = S("""{"type": "object", "description": "named values behaviors read (state.name) and change ({\"op\": \"state\", \"set\": {...}})"}"""),
        ["animation"] = S("""
{"type": "object", "additionalProperties": false, "required": ["duration"], "description": "the element's transition (Animate): its animatable properties and vars move with it",
            "properties": {"duration": {"$ref": "#/$defs/timeSpan"}, "easing": {"$ref": "#/$defs/easing"}}}
"""),
        ["test"] = S("""{"type": "object", "description": "test-only settings (ignored by hosts): inject, pointer, crop, steps, on, animation"}"""),
    };

    // ------------------------------------------------------------------ operations and events

    private static JsonObject Ops() => (JsonObject)S("""
    {
      "$schema": "https://json-schema.org/draft/2020-12/schema",
      "$id": "https://livecharts.dev/schema/livecharts.ops.schema.json",
      "title": "LiveCharts update operations",
      "description": "Operations a host sends after the first render (SPEC.md section 5a). A JSON array applies several in order.",
      "anyOf": [{"$ref": "#/$defs/op"}, {"type": "array", "items": {"$ref": "#/$defs/op"}}],
      "$defs": {
        "target": {"type": "string", "description": "the \"id\" of a chart, series, axis, section or visual"},
        "if": {"type": ["boolean", "null"], "description": "false skips the operation (host-evaluated condition)"},
        "op": {"oneOf": [
          {"type": "object", "additionalProperties": false, "required": ["op", "target", "path", "value"],
           "properties": {"op": {"const": "set"}, "target": {"$ref": "#/$defs/target"}, "if": {"$ref": "#/$defs/if"},
             "path": {"type": "string", "description": "property path: \"values\", \"fill\", \"xAxes.0.minLimit\""}, "value": {}}},
          {"type": "object", "additionalProperties": false, "required": ["op", "target", "values"],
           "properties": {"op": {"const": "append"}, "target": {"$ref": "#/$defs/target"}, "if": {"$ref": "#/$defs/if"}, "values": {"type": "array"}}},
          {"type": "object", "additionalProperties": false, "required": ["op", "target", "index", "values"],
           "properties": {"op": {"const": "insert"}, "target": {"$ref": "#/$defs/target"}, "if": {"$ref": "#/$defs/if"}, "index": {"type": "integer"}, "values": {"type": "array"}}},
          {"type": "object", "additionalProperties": false, "required": ["op", "target"],
           "properties": {"op": {"const": "remove"}, "target": {"$ref": "#/$defs/target"}, "if": {"$ref": "#/$defs/if"}, "index": {"type": "integer", "description": "negative = from the end"}, "count": {"type": "integer"}}},
          {"type": "object", "additionalProperties": false, "required": ["op", "target", "index", "value"],
           "properties": {"op": {"const": "replace"}, "target": {"$ref": "#/$defs/target"}, "if": {"$ref": "#/$defs/if"}, "index": {"type": "integer"}, "value": {}}},
          {"type": "object", "additionalProperties": false, "required": ["op", "target", "fields"],
           "properties": {"op": {"const": "update"}, "target": {"$ref": "#/$defs/target"}, "if": {"$ref": "#/$defs/if"}, "index": {"type": "integer"}, "key": {}, "fields": {"type": "object"}}},
          {"type": "object", "additionalProperties": false, "required": ["op", "target"],
           "properties": {"op": {"const": "clear"}, "target": {"$ref": "#/$defs/target"}, "if": {"$ref": "#/$defs/if"}}},
          {"type": "object", "additionalProperties": false, "required": ["op", "target", "value"],
           "properties": {"op": {"const": "addSeries"}, "target": {"$ref": "#/$defs/target"}, "if": {"$ref": "#/$defs/if"}, "value": {"$ref": "livecharts.schema.json#/$defs/series"}, "index": {"type": "integer"}}},
          {"type": "object", "additionalProperties": false, "required": ["op", "target", "series"],
           "properties": {"op": {"const": "removeSeries"}, "target": {"$ref": "#/$defs/target"}, "if": {"$ref": "#/$defs/if"}, "series": {"type": ["string", "integer"]}}},
          {"type": "object", "additionalProperties": false, "required": ["op", "target", "index", "set"],
           "properties": {"op": {"const": "style"}, "target": {"$ref": "#/$defs/target"}, "if": {"$ref": "#/$defs/if"}, "index": {"type": "integer"},
             "set": {"type": "object", "description": "visual properties of one point (fill, stroke...); null restores the series paint"}}},
          {"type": "object", "additionalProperties": false, "required": ["op", "set"],
           "properties": {"op": {"const": "state"}, "if": {"$ref": "#/$defs/if"}, "set": {"type": "object", "description": "state values to change"}}},
          {"type": "object", "additionalProperties": false, "required": ["op", "target", "name"],
           "properties": {"op": {"const": "command"}, "target": {"$ref": "#/$defs/target"}, "if": {"$ref": "#/$defs/if"},
             "name": {"enum": ["rotateTo", "pixelsToData", "dataToPixels"]},
             "args": {"type": "object", "properties": {"longitude": {"type": "number"}, "latitude": {"type": "number"}, "durationMs": {"type": "integer"},
               "point": {"type": "array", "minItems": 2, "maxItems": 2, "items": {"type": "number"}}, "xAxis": {"type": "integer"}, "yAxis": {"type": "integer"}}, "additionalProperties": false}}}
        ]}
      }
    }
    """);

    private static JsonObject Events() => (JsonObject)S("""
    {
      "$schema": "https://json-schema.org/draft/2020-12/schema",
      "$id": "https://livecharts.dev/schema/livecharts.events.schema.json",
      "title": "LiveCharts events",
      "description": "Messages the engine emits (SPEC.md section 5b).",
      "$defs": {
        "point": {"type": "object", "additionalProperties": false, "required": ["index", "value"],
          "properties": {"series": {"type": ["string", "null"]}, "seriesName": {"type": ["string", "null"]}, "index": {"type": "integer"},
            "value": {"type": ["number", "null"]}, "secondary": {"type": ["number", "null"]}, "model": {}}},
        "points": {"type": "array", "items": {"$ref": "#/$defs/point"}},
        "xy": {"type": "array", "minItems": 2, "maxItems": 2, "items": {"type": "number"}}
      },
      "oneOf": [
        {"type": "object", "additionalProperties": false, "required": ["event", "chart", "pointer", "pressed", "points"],
         "properties": {"event": {"enum": ["pointerDown", "pointerMove", "pointerUp"]}, "chart": {"type": ["string", "null"]},
           "pointer": {"$ref": "#/$defs/xy"}, "pressed": {"type": "boolean"}, "data": {"$ref": "#/$defs/xy"}, "points": {"$ref": "#/$defs/points"}}},
        {"type": "object", "additionalProperties": false, "required": ["event", "chart", "points"],
         "properties": {"event": {"const": "dataPointerDown"}, "chart": {"type": ["string", "null"]}, "points": {"$ref": "#/$defs/points"}}},
        {"type": "object", "additionalProperties": false, "required": ["event", "chart", "points", "previous"],
         "properties": {"event": {"const": "hoveredPointsChanged"}, "chart": {"type": ["string", "null"]}, "points": {"$ref": "#/$defs/points"}, "previous": {"$ref": "#/$defs/points"}}},
        {"type": "object", "additionalProperties": false, "required": ["event", "chart"],
         "properties": {"event": {"const": "updateStarted"}, "chart": {"type": ["string", "null"]}}},
        {"type": "object", "additionalProperties": false, "required": ["event", "target", "property"],
         "properties": {"event": {"const": "propertyChanged"}, "target": {"type": "string"}, "property": {"type": "string"}, "value": {}}}
      ]
    }
    """);
}
