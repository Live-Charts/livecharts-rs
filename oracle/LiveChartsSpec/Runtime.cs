using System.Collections;
using System.Collections.ObjectModel;
using System.ComponentModel;
using System.Globalization;
using System.Text.Json;
using System.Text.Json.Nodes;
using LiveChartsCore;
using LiveChartsCore.Drawing;
using LiveChartsCore.Kernel;
using LiveChartsCore.Kernel.Sketches;

namespace LiveChartsSpec;

/// <summary>
/// The live half of the spec: an update API (JSON operations addressed by id) and an event channel
/// (JSON messages the engine emits). Backend-agnostic: it works on the LiveCharts objects the loader
/// built and the chart views (IChartView) that host them.
///
/// Operations ({"op": ..., "target": "id", ...}; a JSON array applies several in order; "if": false skips one):
///   set       {"path": "values" | "xAxes.0.minLimit" | "fill", "value": json}   any property, any depth
///   append    {"values": [...]}                    add items at the end of a series' values
///   insert    {"index": i, "values": [...]}        add items at i
///   remove    {"index": i, "count": n}             remove n items from i (negative index counts from the end)
///   replace   {"index": i, "value": item}          put a new item at i
///   update    {"index": i | "key": k, "fields": {"value": 5}}   change fields of an item in place (animates)
///   clear     {}                                   remove every item
///   addSeries {"value": {series}, "index"?: i}     target = chart id
///   removeSeries {"series": "id" | index}          target = chart id
///   style     {"index": i, "set": {"fill": "#ff0", "stroke": null}}   one point's visual (null = series default)
///   state     {"set": {"name": value}}             changes the spec's "state" (read by behaviors as state.name)
///   command   {"name": "rotateTo" | "pixelsToData" | "dataToPixels", "args": {...}}   engine commands (a
///             fixed list, see Command); the result is returned
/// Keyed series ("key": "name" on the series): "set" of values reuses the existing item with the same key
/// (fields updated), so points keep their identity and animate to their new place, as reordering the
/// same objects does in C#.
///
/// Events ({"event": ..., "chart": id, ...}):
///   pointerDown | pointerMove | pointerUp   from <see cref="Pointer"/>, when the host forwards input:
///                                           pointer [x,y], pressed, data [x,y] (cartesian), points under it
///   dataPointerDown, hoveredPointsChanged   the core chart events, with their points
///   updateStarted                           the chart is measuring (after data/limit changes, zoom, pan)
///   propertyChanged                         objects listed in the spec's "watch": [{"target": id, "properties": [...]}]
/// A point is {"series": id-or-index, "index", "value", "secondary", "model"}.
/// </summary>
/// <summary>An object with named animatable numbers behaviors can set ("vars" of a drawnGeometry).</summary>
public interface ISpecVariables
{
    bool HasVariable(string name);
    void SetVariable(string name, float value);
}

public sealed class Runtime
{
    // behaviors: "on": {"event" or "event@chartId": [ops]} on the root (or per chart in a layout), and "state"
    private readonly Dictionary<string, JsonElement> _handlers = [];
    private readonly Dictionary<string, object?> _state = [];
    private int _handling;
    private readonly SpecContext _ctx;
    private readonly Dictionary<object, string> _idOf = new(ReferenceEqualityComparer.Instance);
    private readonly Dictionary<object, string> _keys = new(ReferenceEqualityComparer.Instance);

    public event Action<JsonObject>? Emitted;

    public Runtime(SpecContext ctx, JsonElement root)
    {
        _ctx = ctx;
        foreach (var (id, o) in ctx.Ids) _idOf[o] = id;
        foreach (var s in AllSeriesSpecs(root))
            if (s.TryGetProperty("key", out var k) && s.TryGetProperty("id", out var id) && ctx.Ids.TryGetValue(id.GetString()!, out var series))
                _keys[series] = k.GetString()!;

        if (root.TryGetProperty("on", out var on)) foreach (var h in on.EnumerateObject()) _handlers[h.Name] = h.Value;
        if (root.TryGetProperty("charts", out var layout))
            foreach (var c in layout.EnumerateArray())
                if (c.TryGetProperty("on", out var con))
                {
                    var cid = c.TryGetProperty("id", out var ci) ? ci.GetString() : null;
                    foreach (var h in con.EnumerateObject()) _handlers[cid is null || h.Name.Contains('@') ? h.Name : $"{h.Name}@{cid}"] = h.Value;
                }
        if (root.TryGetProperty("state", out var state)) foreach (var p in state.EnumerateObject()) _state[p.Name] = SpecModel.Read(p.Value);

        foreach (var chart in ctx.Ids.Values.OfType<IChartView>().Distinct())
        {
            var c = chart;
            c.DataPointerDown += (_, points) => Emit("dataPointerDown", c, new JsonObject { ["points"] = Points(points) });
            c.HoveredPointsChanged += (_, n, o) => Emit("hoveredPointsChanged", c, new JsonObject { ["points"] = Points(n), ["previous"] = Points(o) });
            c.UpdateStarted += _ => Emit("updateStarted", c, []);
        }

        if (root.TryGetProperty("watch", out var watch))
            foreach (var w in watch.EnumerateArray())
            {
                var id = w.GetProperty("target").GetString()!;
                var props = w.GetProperty("properties").EnumerateArray().Select(p => p.GetString()!).ToHashSet(StringComparer.OrdinalIgnoreCase);
                if (Resolve(id) is INotifyPropertyChanged npc)
                    npc.PropertyChanged += (o, e) =>
                    {
                        if (e.PropertyName is null || !props.Contains(e.PropertyName)) return;
                        var value = Reflect.TryGet(o!, e.PropertyName, out var v) ? v : null;
                        var message = new JsonObject { ["event"] = "propertyChanged", ["target"] = id, ["property"] = Camel(e.PropertyName), ["value"] = ToJson(value) };
                        Emitted?.Invoke(message);
                        Handle(message);
                    };
            }
    }

    private static IEnumerable<JsonElement> AllSeriesSpecs(JsonElement root)
    {
        var charts = root.TryGetProperty("charts", out var cs) ? cs.EnumerateArray().ToList() : [root];
        foreach (var c in charts)
            if (c.TryGetProperty("series", out var series) && series.ValueKind == JsonValueKind.Array)
                foreach (var s in series.EnumerateArray()) yield return s;
    }

    // ---------------------------------------------------------------- operations

    public JsonNode? Apply(JsonElement op)
    {
        if (op.ValueKind == JsonValueKind.Array) { JsonNode? last = null; foreach (var o in op.EnumerateArray()) last = Apply(o); return last; }

        // "if": a host-evaluated condition; false skips the operation
        if (op.TryGetProperty("if", out var cond) && cond.ValueKind is JsonValueKind.False or JsonValueKind.Null) return null;
        var name = op.GetProperty("op").GetString()!;
        var target = op.TryGetProperty("target", out var t) ? Resolve(t.GetString()!) : null;
        if (name == "state")
        {
            foreach (var p in op.GetProperty("set").EnumerateObject()) _state[p.Name] = SpecModel.Read(p.Value);
            return null;
        }
        var result = ApplyOne(name, target, op);
        if (target is ISeries) SpecModel.BindAll(target); // new items take the series' mapping
        if (target is not null and not IChartView and not ISeries) // a visual, an axis...: the charts redraw
            foreach (var c in _ctx.Ids.Values.OfType<IChartView>().Distinct()) c.CoreCanvas.Invalidate();
        return result;
    }

    private JsonNode? ApplyOne(string name, object? target, JsonElement op)
    {
        switch (name)
        {
            case "set": Set(target!, op.GetProperty("path").GetString()!, op.GetProperty("value")); return null;
            case "append": { var l = Values(target!); foreach (var v in op.GetProperty("values").EnumerateArray()) l.Add(Item(target!, v)); return null; }
            case "insert": { var l = Values(target!); var i = Index(l, op); foreach (var v in op.GetProperty("values").EnumerateArray()) l.Insert(i++, Item(target!, v)); return null; }
            case "remove": { var l = Values(target!); var i = Index(l, op); var n = op.TryGetProperty("count", out var c) ? c.GetInt32() : 1; for (var k = 0; k < n; k++) l.RemoveAt(i); return null; }
            case "replace": { var l = Values(target!); l[Index(l, op)] = Item(target!, op.GetProperty("value")); return null; }
            case "clear": Values(target!).Clear(); return null;
            case "update": Update(target!, op); return null;
            case "addSeries":
            {
                var list = SeriesList(target!);
                var s = (ISeries)Spec.Convert(op.GetProperty("value"), typeof(ISeries), _ctx)!;
                if (op.TryGetProperty("value", out var sv) && sv.TryGetProperty("key", out var key)) _keys[s] = key.GetString()!;
                foreach (var (id, o) in _ctx.Ids) _idOf[o] = id;
                if (op.TryGetProperty("index", out var at)) list.Insert(at.GetInt32(), s); else list.Add(s);
                foreach (var after in Spec.AfterApply) after(target!, _ctx); // e.g. gauge rings re-slot
                return null;
            }
            case "removeSeries":
            {
                var list = SeriesList(target!);
                var which = op.GetProperty("series");
                if (which.ValueKind == JsonValueKind.Number) list.RemoveAt(which.GetInt32() < 0 ? list.Count + which.GetInt32() : which.GetInt32());
                else list.Remove(Resolve(which.GetString()!));
                foreach (var after in Spec.AfterApply) after(target!, _ctx);
                return null;
            }
            case "style": Style(target!, op.GetProperty("index").GetInt32(), op.GetProperty("set")); return null;
            case "command": return Command(target!, op.GetProperty("name").GetString()!, op.TryGetProperty("args", out var args) ? args : default);
            default: throw new SpecException($"unknown op '{name}'");
        }
    }

    /// <summary>Applies an operation to an object the host already holds (no "target" id needed).</summary>
    public JsonNode? ApplyOn(object target, JsonElement op)
    {
        var name = op.GetProperty("op").GetString()!;
        var result = ApplyOne(name, target, op);
        if (target is ISeries) SpecModel.BindAll(target);
        return result;
    }

    private object Resolve(string id) => _ctx.Ids.TryGetValue(id, out var o) ? o : throw new SpecException($"no object with id '{id}'");

    /// <summary>Walks "a.b.0.c" (properties case-insensitive, numbers index lists) and sets the last one.</summary>
    private void Set(object target, string path, JsonElement value)
    {
        var parts = path.Split('.');
        for (var i = 0; i < parts.Length - 1; i++) target = Step(target, parts[i]) ?? throw new SpecException($"'{path}': '{parts[i]}' is null");
        var last = parts[^1];
#if !LVC_NO_PIE
        if (last.Equals("gaugeValue", StringComparison.OrdinalIgnoreCase) && GaugeTypes.TrySetGaugeValue(target, value.GetDouble()))
            return;
#endif
        if (target is ISpecVariables vars && vars.HasVariable(last))
        {
            vars.SetVariable(last, value.GetSingle());
            return;
        }
        if (last.Equals("values", StringComparison.OrdinalIgnoreCase) && target is ISeries series && _keys.TryGetValue(series, out var key))
        {
            SetKeyed(series, key, value);
            return;
        }
        var prop = Spec.FindProperty(target.GetType(), last) ?? throw new SpecException($"'{target.GetType().Name}' has no settable property '{last}'");
        prop.SetValue(target, last.Equals("values", StringComparison.OrdinalIgnoreCase) && target is ISeries s
            ? Data.Values(value, ModelType(s), _ctx)
            : Spec.Convert(value, prop.PropertyType, _ctx));
    }

    private static object? Step(object o, string part) =>
        int.TryParse(part, out var i) && o is IEnumerable e
            ? e.Cast<object?>().ElementAt(i)
            : (Reflect.FindGetter(o.GetType(), part) ?? throw new SpecException($"'{o.GetType().Name}' has no property '{part}'")).GetValue(o);

    private void SetKeyed(ISeries series, string key, JsonElement value)
    {
        var current = Values(series);
        var byKey = current.Cast<object?>().OfType<SpecModel>().Where(m => m.ContainsKey(key)).ToDictionary(m => m[key]?.ToString() ?? "");
        var next = Reflect.CreateValues(ModelType(series)); // a new collection of the same kind (ObservableCollection<SpecModel>)
        foreach (var v in value.EnumerateArray())
        {
            var k = v.TryGetProperty(key, out var kv) ? SpecModel.Read(kv)?.ToString() ?? "" : "";
            if (byKey.TryGetValue(k, out var existing))
            {
                foreach (var f in v.EnumerateObject()) if (!Equals(existing.GetValueOrDefault(f.Name), SpecModel.Read(f.Value))) existing.Set(f.Name, SpecModel.Read(f.Value));
                next.Add(existing);
            }
            else next.Add(SpecModel.From(v));
        }
        series.Values = next;
    }

    private void Update(object target, JsonElement op)
    {
        var l = Values(target);
        object item;
        if (op.TryGetProperty("key", out var k))
        {
            var key = _keys.TryGetValue(target, out var kf) ? kf : throw new SpecException("update by key needs a series with \"key\"");
            item = l.Cast<object?>().OfType<SpecModel>().FirstOrDefault(m => m[key]?.ToString() == SpecModel.Read(k)?.ToString())
                ?? throw new SpecException($"no item with {key} = {k}");
        }
        else item = l[Index(l, op)] ?? throw new SpecException("cannot update a null item");

        foreach (var f in op.GetProperty("fields").EnumerateObject())
        {
            if (item is SpecModel m) { m.Set(f.Name, SpecModel.Read(f.Value)); continue; }
            var prop = Spec.FindProperty(item.GetType(), f.Name) ?? throw new SpecException($"'{item.GetType().Name}' has no settable property '{f.Name}'");
            prop.SetValue(item, Spec.Convert(f.Value, prop.PropertyType, _ctx));
        }
    }

    /// <summary>
    /// Sets properties on the drawn visual of one point (fill, stroke...), null restores the series'
    /// paint: the spec form of code that styles point.Context.Visual from an event handler.
    /// </summary>
    private void Style(object series, int index, JsonElement set)
    {
        var s = (ISeries)series;
        var chart = _ctx.Ids.Values.OfType<IChartView>().FirstOrDefault(c => SeriesOf(c).Contains(s))
            ?? throw new SpecException("the series is not in a chart");
        var point = s.Fetch(chart.CoreChart).FirstOrDefault(p => p.Index == index)
            ?? throw new SpecException($"the series has no point {index}");
        var visual = point.Context.Visual ?? throw new SpecException($"point {index} has no visual yet");
        foreach (var p in set.EnumerateObject())
        {
            var prop = Spec.FindProperty(visual.GetType(), p.Name) ?? throw new SpecException($"'{visual.GetType().Name}' has no settable property '{p.Name}'");
            prop.SetValue(visual, Spec.Convert(p.Value, prop.PropertyType, _ctx));
        }
        chart.CoreCanvas.Invalidate();
    }

    private static IEnumerable<ISeries> SeriesOf(IChartView c) => c switch
    {
        ICartesianChartView x => x.Series ?? [],
#if !LVC_NO_PIE
        IPieChartView x => x.Series ?? [],
#endif
#if !LVC_NO_POLAR
        IPolarChartView x => x.Series ?? [],
#endif
        _ => []
    };

    /// <summary>
    /// Engine commands, a fixed list (no arbitrary method calls):
    ///   rotateTo      map: {"longitude", "latitude", "durationMs"?}  animated globe rotation (GeoMapChart.RotateTo)
    ///   pixelsToData  cartesian chart: {"point": [x, y], "xAxis"?: 0, "yAxis"?: 0} -> [x, y]
    ///   dataToPixels  cartesian chart: {"point": [x, y], "xAxis"?: 0, "yAxis"?: 0} -> [x, y]
    /// </summary>
    private static JsonNode? Command(object target, string name, JsonElement args)
    {
        double Arg(string key, double? d = null) => args.ValueKind == JsonValueKind.Object && args.TryGetProperty(key, out var v)
            ? v.GetDouble() : d ?? throw new SpecException($"command '{name}' needs '{key}'");
        switch (name)
        {
#if !LVC_NO_MAP
            case "rotateTo":
            {
                var core = (target as IChartView)?.CoreChart as LiveChartsCore.GeoMapChart ?? throw new SpecException("rotateTo: the target is not a map");
                core.RotateTo(Arg("longitude"), Arg("latitude"), (int)Arg("durationMs", 800));
                return null;
            }
#endif
            case "pixelsToData" or "dataToPixels":
            {
                var chart = target as ICartesianChartView ?? throw new SpecException($"{name}: the target is not a cartesian chart");
                var p = args.GetProperty("point");
                var at = new LvcPointD(p[0].GetDouble(), p[1].GetDouble());
                var (xi, yi) = ((int)Arg("xAxis", 0), (int)Arg("yAxis", 0));
                var r = name == "pixelsToData" ? chart.ScalePixelsToData(at, xi, yi) : chart.ScaleDataToPixels(at, xi, yi);
                return new JsonArray(r.X, r.Y);
            }
            default: throw new SpecException($"unknown command '{name}' (rotateTo, pixelsToData, dataToPixels)");
        }
    }

    private static IList Values(object series) =>
        ((Reflect.TryGet(series, "Values", out var v) ? v : null) ?? (Reflect.TryGet(series, "Lands", out var l) ? l : null)) as IList
        ?? throw new SpecException($"'{series.GetType().Name}' has no editable values (set them with \"set\" first)");

    private static IList SeriesList(object chart) =>
        (Reflect.TryGet(chart, "Series", out var s) ? s : null) as IList
        ?? throw new SpecException("the chart's series collection is not editable");

    private static int Index(IList l, JsonElement op) =>
        op.TryGetProperty("index", out var i) ? (i.GetInt32() < 0 ? l.Count + i.GetInt32() : i.GetInt32()) : 0;

    private object? Item(object series, JsonElement v) => Data.Item(v, ModelType(series), _ctx);

    private static Type ModelType(object series) =>
        Registry.ModelOf(series) ?? throw new SpecException($"cannot find the model type of {series.GetType().Name}");

    // ---------------------------------------------------------------- events

    /// <summary>
    /// The host forwards a pointer event (kind "down" | "move" | "up", position in chart pixels); the
    /// runtime emits it with what a handler usually needs: data coordinates and the points under it.
    /// </summary>
    public JsonObject Pointer(string chartId, string kind, double x, double y, bool pressed = false)
    {
        var chart = (IChartView)Resolve(chartId);
        var payload = new JsonObject { ["pointer"] = new JsonArray(x, y), ["pressed"] = pressed };
        if (chart is ICartesianChartView cartesian)
        {
            var d = cartesian.ScalePixelsToData(new LvcPointD(x, y));
            payload["data"] = new JsonArray(d.X, d.Y);
        }
        payload["points"] = Points(chart.GetPointsAt(new LvcPointD(x, y)));
        return Emit("pointer" + char.ToUpperInvariant(kind[0]) + kind[1..], chart, payload);
    }

    private JsonObject Emit(string name, IChartView chart, JsonObject payload)
    {
        var e = new JsonObject { ["event"] = name, ["chart"] = _idOf.GetValueOrDefault(chart) };
        foreach (var (k, v) in payload.ToList()) { payload.Remove(k); e[k] = v; }
        Emitted?.Invoke(e);
        Handle(e);
        return e;
    }

    /// <summary>
    /// Runs the spec's behavior for an event: "on": {"pointerMove@scroll": [ops]} (event@chartId) or {"pointerDown": [ops]}.
    /// Every "=expr" of the handler is evaluated first, against the state before the ops run; expressions see
    /// `event` (the payload), `ids` (objects by id), `state` (the spec's "state", changed by {"op": "state",
    /// "set": {...}}) and, in an op with "forEach": "=event.points", `item`.
    /// </summary>
    private void Handle(JsonObject e)
    {
        if (_handlers.Count == 0 || _handling > 4) return; // a handler's ops can raise events; no runaway loops
        var name = e["event"]!.GetValue<string>();
        var chart = e["chart"]?.GetValue<string>();
        if (!_handlers.TryGetValue($"{name}@{chart}", out var ops) && !_handlers.TryGetValue(name, out ops)) return;
        var ev = SpecModel.From(JsonDocument.Parse(e.ToJsonString()).RootElement);
        var ids = _ctx.Ids.ToDictionary(kv => kv.Key, kv => (object?)kv.Value);
        var state = new Dictionary<string, object?>(_state);
        object? Names(string n, object? item) => n switch
        {
            "event" => ev, "ids" => ids, "state" => state, "item" => item,
            _ => throw new SpecException($"unknown name '{n}' in a behavior (event, ids, state, item)")
        };
        var resolved = new JsonArray();
        foreach (var op in ops.ValueKind == JsonValueKind.Array ? ops.EnumerateArray() : new[] { ops }.AsEnumerable())
        {
            JsonNode? Eval(object? item) => MapStrings(JsonNode.Parse(op.GetRawText()), s => s.StartsWith('=')
                ? ToJson(Templates.Evaluate(s, n => Names(n, item)))
                : JsonValue.Create(s));
            if (op.TryGetProperty("forEach", out var fe))
            {
                var items = Templates.Evaluate(fe.GetString()!, n => Names(n, null)) as IEnumerable;
                foreach (var item in items?.Cast<object?>() ?? []) { var o = Eval(item)!.AsObject(); o.Remove("forEach"); resolved.Add((JsonNode)o); }
            }
            else resolved.Add(Eval(null));
        }
        _handling++;
        try { Apply(JsonDocument.Parse(resolved.ToJsonString()).RootElement); }
        finally { _handling--; }
    }

    private static JsonNode? MapStrings(JsonNode? n, Func<string, JsonNode?> f) => n switch
    {
        JsonObject o => new JsonObject(o.Select(kv => KeyValuePair.Create(kv.Key, MapStrings(kv.Value, f)))),
        JsonArray a => new JsonArray([.. a.Select(x => MapStrings(x, f))]),
        JsonValue v when v.GetValueKind() == JsonValueKind.String => f(v.GetValue<string>()),
        _ => n?.DeepClone()
    };

    private JsonArray Points(IEnumerable<ChartPoint>? points)
    {
        var a = new JsonArray();
        foreach (var p in points ?? [])
        {
            // map hit points (lands) and the empty points of null values have no series
            var series = (ISeries?)p.Context.Series;
            JsonNode? sid = series is not null && _idOf.TryGetValue(series, out var id) ? id : null;
            a.Add((JsonNode)new JsonObject // the JsonNode overload (Add<T> is not trim-safe)
            {
                ["series"] = sid,
                ["seriesName"] = series?.Name,
                ["index"] = p.Index,
                ["value"] = p.Coordinate.PrimaryValue,
                ["secondary"] = p.Coordinate.SecondaryValue,
                ["model"] = ToJson(p.Context.DataSource),
            });
        }
        return a;
    }

    private static string Camel(string s) => char.ToLowerInvariant(s[0]) + s[1..];

    public static JsonNode? ToJson(object? v) => v switch
    {
        null => null,
        JsonNode n => n,
        double d => double.IsNaN(d) || double.IsInfinity(d) ? null : JsonValue.Create(d),
        float f => JsonValue.Create((double)f),
        int i => JsonValue.Create(i),
        long l => JsonValue.Create(l),
        bool b => JsonValue.Create(b),
        string s => JsonValue.Create(s),
        DateTime dt => JsonValue.Create(dt.ToString("o", CultureInfo.InvariantCulture)),
        TimeSpan ts => JsonValue.Create(ts.ToString("c", CultureInfo.InvariantCulture)),
        Enum e => JsonValue.Create(Camel(Reflect.EnumName(e))),
        LvcPointD p => new JsonArray(p.X, p.Y),
        LvcPoint p => new JsonArray((double)p.X, (double)p.Y),
        SpecModel m => new JsonObject(m.Select(kv => KeyValuePair.Create(kv.Key, ToJson(kv.Value)))),
        IEnumerable e => new JsonArray([.. e.Cast<object?>().Select(ToJson)]),
        _ when v.GetType().IsPrimitive => JsonValue.Create(Convert.ToDouble(v, CultureInfo.InvariantCulture)),
        // other objects: their primitive-typed properties (the generated table lists them per type, reflection order)
        _ => new JsonObject(Reflect.ScalarProperties(v.GetType())
            .Select(name => KeyValuePair.Create(Camel(name), ToJson(Reflect.Get(v, name)))))
    };
}
