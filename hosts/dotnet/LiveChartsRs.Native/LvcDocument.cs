using System.Runtime.InteropServices;
using System.Text;

namespace LiveChartsRs.Native;

/// <summary>Load settings (lvc_load_options).</summary>
public sealed class LvcLoadOptions
{
    /// <summary>Every frame is the final state (LVC_LOAD_NO_ANIMATIONS): headless exports and tests.</summary>
    public bool NoAnimations { get; init; }

    /// <summary>The folder the spec's relative resource paths resolve against (usually the spec file's folder).</summary>
    public string? BaseDirectory { get; init; }

    /// <summary>Every chart's initial size in logical pixels and scale (device pixels per logical pixel).</summary>
    public float Width { get; init; } = 900;

    public float Height { get; init; } = 600;

    public float Scale { get; init; } = 1;
}

/// <summary>An lvc_document handle, destroyed (lvc_document_destroy) when released.</summary>
public sealed class LvcDocumentHandle : SafeHandle
{
    public LvcDocumentHandle() : base(0, ownsHandle: true)
    {
    }

    public override bool IsInvalid => handle == 0;

    internal nint Value => handle;

    internal void Set(nint value) => SetHandle(value);

    protected override bool ReleaseHandle()
    {
        Lvc.Unregister(handle);
        // LVC_ERR_INVALID_HANDLE after a panic (the library already dropped every document) is not a failure here
        var status = NativeMethods.DocumentDestroy(handle);
        return status is 0 or (int)LvcStatus.InvalidHandle;
    }
}

/// <summary>
/// A loaded spec (lvc_document) and its charts. Not thread-safe: use a document from one thread at a time (THREADS 2
/// in lvc.h). Dispose destroys it; its charts and their buffers become invalid.
/// </summary>
public sealed unsafe class LvcDocument : IDisposable
{
    private readonly LvcDocumentHandle _handle;
    private LvcChart[]? _charts;

    private LvcDocument(LvcDocumentHandle handle) => _handle = handle;

    /// <summary>Raised for every event of this document (see <see cref="Lvc.PollEvents"/> and <see cref="LvcOptions.OnEvent"/>).</summary>
    public event Action<LvcEvent>? EventRaised;

    /// <summary>The safe handle (for interop with other lvc.h callers).</summary>
    public LvcDocumentHandle Handle => _handle;

    public bool IsDisposed => _handle.IsClosed;

    /// <summary>lvc_document_load: throws <see cref="LvcException"/> (<see cref="LvcStatus.Spec"/>) for an invalid spec.</summary>
    public static LvcDocument Load(string json, LvcLoadOptions? options = null) => Load(Encoding.UTF8.GetBytes(json), options);

    /// <inheritdoc cref="Load(string, LvcLoadOptions?)"/>
    public static LvcDocument Load(ReadOnlySpan<byte> utf8Json, LvcLoadOptions? options = null)
    {
        options ??= new LvcLoadOptions();
        NativeMethods.LoadOptions o;
        NativeMethods.LoadOptionsDefault(&o);
        o.Flags = options.NoAnimations ? 1u : 0u;
        o.Width = options.Width;
        o.Height = options.Height;
        o.Scale = options.Scale;
        var dir = options.BaseDirectory is null ? null : Encoding.UTF8.GetBytes(options.BaseDirectory);
        var handle = new LvcDocumentHandle();
        nint doc;
        int status;
        fixed (byte* d = dir)
        fixed (byte* j = utf8Json)
        {
            o.BaseDir = d;
            o.BaseDirLength = (nuint)(dir?.Length ?? 0);
            status = NativeMethods.DocumentLoad(j, (nuint)utf8Json.Length, &o, &doc);
        }
        LvcException.Check(status, "lvc_document_load");
        handle.Set(doc);
        var document = new LvcDocument(handle);
        Lvc.Register(doc, document);
        return document;
    }

    /// <summary>The number of charts (lvc_document_chart_count).</summary>
    public int ChartCount => Charts.Count;

    /// <summary>The charts in spec order.</summary>
    public IReadOnlyList<LvcChart> Charts
    {
        get
        {
            if (_charts is not null) return _charts;
            nuint n;
            LvcException.Check(NativeMethods.DocumentChartCount(Use(), &n), "lvc_document_chart_count");
            var charts = new LvcChart[(int)n];
            for (var i = 0; i < charts.Length; i++)
            {
                nint c;
                LvcException.Check(NativeMethods.DocumentChart(Use(), (nuint)i, &c), "lvc_document_chart");
                charts[i] = new LvcChart(this, c);
            }
            return _charts = charts;
        }
    }

    /// <summary>The chart whose spec id is <paramref name="id"/> (lvc_document_find_chart), or null.</summary>
    public LvcChart? FindChart(string id)
    {
        var bytes = Encoding.UTF8.GetBytes(id);
        nint c;
        int status;
        fixed (byte* p = bytes) status = NativeMethods.DocumentFindChart(Use(), p, (nuint)bytes.Length, &c);
        if (status == (int)LvcStatus.NotFound) return null;
        LvcException.Check(status, "lvc_document_find_chart");
        foreach (var chart in Charts)
            if (chart.Native == c) return chart;
        return null;
    }

    /// <summary>
    /// lvc_document_apply: update operations (one JSON object or an array, spec/SPEC.md 5a). Returns the last
    /// operation's result as JSON ("null" when it has none). Throws <see cref="LvcException"/>
    /// (<see cref="LvcStatus.Update"/>) when an operation fails; the ones before it stay applied.
    /// </summary>
    public string Apply(string operationsJson) => Apply(Encoding.UTF8.GetBytes(operationsJson));

    /// <inheritdoc cref="Apply(string)"/>
    public string Apply(ReadOnlySpan<byte> utf8Operations)
    {
        byte* result;
        nuint length;
        int status;
        fixed (byte* p = utf8Operations) status = NativeMethods.DocumentApply(Use(), p, (nuint)utf8Operations.Length, &result, &length);
        LvcException.Check(status, "lvc_document_apply");
        return NativeMethods.Utf8(result, length);
    }

    /// <summary>The live handle, or ObjectDisposedException.</summary>
    internal nint Use()
    {
        ObjectDisposedException.ThrowIf(_handle.IsClosed, this);
        return _handle.Value;
    }

    internal void Raise(LvcEvent e) => EventRaised?.Invoke(e);

    public void Dispose() => _handle.Dispose();
}
