using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;
using System.Text;

namespace LiveChartsRs.Native;

/// <summary>Process-wide settings for <see cref="Lvc.Initialize"/> (lvc_init_options).</summary>
public sealed class LvcOptions
{
    /// <summary>The host's text measurement; null = the library's built-in Open Sans (LVC_TEXT_BUILTIN).</summary>
    public ITextHost? TextHost { get; init; }

    /// <summary>
    /// Called with every event, at the end of the library call that raised it (lvc_init_options.on_event). Null =
    /// events are queued and delivered by <see cref="Lvc.PollEvents"/>. Either way they also reach
    /// <see cref="LvcDocument.EventRaised"/>.
    /// </summary>
    public Action<LvcEvent>? OnEvent { get; init; }

    /// <summary>The library's log messages at <see cref="LogLevel"/> and above.</summary>
    public Action<LvcLogLevel, string>? OnLog { get; init; }

    /// <summary>The minimum level passed to <see cref="OnLog"/> (default: warnings).</summary>
    public LvcLogLevel LogLevel { get; init; } = LvcLogLevel.Warn;

    /// <summary>The folder relative resource paths (a GeoJSON map's "source") resolve against; null = the current directory.</summary>
    public string? ResourceDirectory { get; init; }
}

/// <summary>An event a document raised (spec/SPEC.md 5b): one JSON object {"event": name, "chart": id, ...}.</summary>
public sealed record LvcEvent(LvcDocument? Document, string Json);

/// <summary>A host function's result (lvc_value).</summary>
public readonly record struct LvcValue
{
    private LvcValue(int kind, double number, string? text) => (Kind, Number, Text) = (kind, number, text);

    internal int Kind { get; }
    public double Number { get; }
    public string? Text { get; }

    /// <summary>No value: the label shows "".</summary>
    public static LvcValue Null => default;

    /// <summary>A number, formatted as a template's {value} would be.</summary>
    public static LvcValue FromNumber(double number) => new(1, number, null);

    /// <summary>Text, used as it is.</summary>
    public static LvcValue FromText(string text) => new(2, 0, text);
}

/// <summary>
/// A host function ("@name" in a spec): receives the template's arguments as JSON ({"value": 1250}) and returns the
/// label. It runs inside the library call that measures the chart and must not call the library. An exception fails
/// that label (drawn empty) and its message is logged.
/// </summary>
public delegate LvcValue LvcFunction(string argumentsJson);

/// <summary>The engine's process-wide functions (lvc.h): initialization, resources, clock, host functions, events.</summary>
public static unsafe class Lvc
{
    private static readonly object s_lock = new();
    private static readonly Dictionary<nint, WeakReference<LvcDocument>> s_documents = [];
    private static readonly List<LvcFunction> s_functions = [];
    private static Action<LvcEvent>? s_onEvent;
    private static Action<LvcLogLevel, string>? s_onLog;
    private static bool s_initialized;

    [ThreadStatic] private static byte* t_result;
    [ThreadStatic] private static int t_resultCapacity;

    /// <summary>The API version the library implements ((major &lt;&lt; 16) | minor).</summary>
    public static uint ApiVersion => NativeMethods.ApiVersion();

    /// <summary>The API version these bindings were written for (0.2).</summary>
    public const uint BindingApiVersion = (0u << 16) | 2u;

    /// <summary>The engine's version string.</summary>
    public static string EngineVersion => NativeMethods.Utf8(NativeMethods.EngineVersion());

    /// <summary>Whether <see cref="Initialize"/> succeeded in this process.</summary>
    public static bool IsInitialized => s_initialized;

    /// <summary>The first exception a text-host callback threw, if any (it was reported to the engine as a failed answer).</summary>
    public static Exception? TextHostException => TextHostBridge.LastException;

    /// <summary>
    /// lvc_init: once per process, before any document. Throws <see cref="LvcException"/> (AlreadyInitialized on a
    /// second call) or <see cref="InvalidOperationException"/> when the library's API major version differs.
    /// </summary>
    public static void Initialize(LvcOptions? options = null)
    {
        options ??= new LvcOptions();
        lock (s_lock)
        {
            var api = ApiVersion;
            if (api >> 16 != BindingApiVersion >> 16 || (api & 0xffff) < (BindingApiVersion & 0xffff))
                throw new InvalidOperationException(
                    $"liblvc implements API {api >> 16}.{api & 0xffff}; these bindings need {BindingApiVersion >> 16}.{BindingApiVersion & 0xffff}");

            NativeMethods.InitOptions o;
            NativeMethods.InitOptionsDefault(&o);
            if (options.TextHost is { } host)
            {
                o.TextBackend = 1; // LVC_TEXT_HOST
                o.TextHost = TextHostBridge.Create(host);
            }
            s_onEvent = options.OnEvent;
            s_onLog = options.OnLog;
            if (options.OnEvent is not null) o.OnEvent = &OnEvent;
            if (options.OnLog is not null)
            {
                o.OnLog = &OnLog;
                o.LogLevel = (int)options.LogLevel;
            }
            var dir = options.ResourceDirectory is null ? null : Encoding.UTF8.GetBytes(options.ResourceDirectory);
            fixed (byte* d = dir)
            {
                o.ResourceDir = d;
                o.ResourceDirLength = (nuint)(dir?.Length ?? 0);
                LvcException.Check(NativeMethods.Init(&o), "lvc_init");
            }
            s_initialized = true;
        }
    }

    /// <summary>lvc_register_resource: a GeoJSON map that specs name by <paramref name="name"/> ("world" is LiveCharts' world map).</summary>
    public static void RegisterResource(string name, ReadOnlySpan<byte> geoJson)
    {
        var n = Encoding.UTF8.GetBytes(name);
        fixed (byte* p = n)
        fixed (byte* c = geoJson)
            LvcException.Check(NativeMethods.RegisterResource(p, (nuint)n.Length, c, (nuint)geoJson.Length), "lvc_register_resource");
    }

    /// <summary>lvc_set_clock: freezes the animation clock at <paramref name="ms"/>; the host then runs the timers.</summary>
    public static void SetClock(double ms) => LvcException.Check(NativeMethods.SetClock(ms), "lvc_set_clock");

    /// <summary>Returns to the real clock (the default).</summary>
    public static void UseRealClock() => SetClock(-1);

    /// <summary>lvc_register_function: registers "@<paramref name="name"/>" for the documents loaded from now on (null removes it).</summary>
    public static void RegisterFunction(string name, LvcFunction? function)
    {
        var n = Encoding.UTF8.GetBytes(name);
        nint id = 0;
        if (function is not null)
            lock (s_lock)
            {
                s_functions.Add(function); // documents keep the functions they bound: never released
                id = s_functions.Count;
            }
        fixed (byte* p = n)
            LvcException.Check(NativeMethods.RegisterFunction(p, (nuint)n.Length, function is null ? null : &CallFunction, id),
                "lvc_register_function");
    }

    /// <summary>
    /// Drains the event queue (lvc_poll_event): every queued event goes to its document's
    /// <see cref="LvcDocument.EventRaised"/> and, when given, to <paramref name="each"/>. Returns how many there were.
    /// With <see cref="LvcOptions.OnEvent"/> the queue stays empty and this returns 0.
    /// </summary>
    public static int PollEvents(Action<LvcEvent>? each = null)
    {
        var n = 0;
        while (true)
        {
            NativeMethods.Event e;
            int has;
            LvcException.Check(NativeMethods.PollEvent(&e, &has), "lvc_poll_event");
            if (has == 0) return n;
            n++;
            var ev = new LvcEvent(Find(e.Document), NativeMethods.Utf8(e.Json, e.Length));
            ev.Document?.Raise(ev);
            each?.Invoke(ev);
        }
    }

    internal static void Register(nint handle, LvcDocument document)
    {
        lock (s_lock) s_documents[handle] = new WeakReference<LvcDocument>(document);
    }

    internal static void Unregister(nint handle)
    {
        lock (s_lock) s_documents.Remove(handle);
    }

    private static LvcDocument? Find(nint handle)
    {
        lock (s_lock) return s_documents.TryGetValue(handle, out var w) && w.TryGetTarget(out var d) ? d : null;
    }

    [UnmanagedCallersOnly(CallConvs = [typeof(CallConvCdecl)])]
    private static void OnEvent(nint userData, nint document, byte* json, nuint length)
    {
        try
        {
            var ev = new LvcEvent(Find(document), NativeMethods.Utf8(json, length));
            ev.Document?.Raise(ev);
            s_onEvent?.Invoke(ev);
        }
        catch
        {
            // an exception must not unwind into the library
        }
    }

    [UnmanagedCallersOnly(CallConvs = [typeof(CallConvCdecl)])]
    private static void OnLog(nint userData, int level, byte* message, nuint length)
    {
        try
        {
            s_onLog?.Invoke((LvcLogLevel)level, NativeMethods.Utf8(message, length));
        }
        catch
        {
            // as above
        }
    }

    [UnmanagedCallersOnly(CallConvs = [typeof(CallConvCdecl)])]
    private static int CallFunction(nint userData, byte* args, nuint argsLength, NativeMethods.Value* result)
    {
        LvcFunction fn;
        lock (s_lock) fn = s_functions[(int)userData - 1];
        LvcValue value;
        try
        {
            value = fn(NativeMethods.Utf8(args, argsLength));
        }
        catch (Exception e)
        {
            SetText(result, e.Message);
            result->Kind = 0;
            return (int)LvcStatus.Internal;
        }
        result->Kind = value.Kind;
        result->Number = value.Number;
        if (value.Kind == 2) SetText(result, value.Text ?? string.Empty);
        return 0;
    }

    /// <summary>Text for an lvc_value: a per-thread buffer, valid until the library copies it after the callback.</summary>
    private static void SetText(NativeMethods.Value* result, string text)
    {
        var n = Encoding.UTF8.GetByteCount(text);
        if (t_resultCapacity < n + 1)
        {
            t_resultCapacity = Math.Max(n + 1, 256);
            t_result = (byte*)NativeMemory.Realloc(t_result, (nuint)t_resultCapacity);
        }
        Encoding.UTF8.GetBytes(text, new Span<byte>(t_result, n));
        result->Text = t_result;
        result->TextLength = (nuint)n;
    }
}
