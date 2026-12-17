
namespace LiveChartsRs.Native;

/// <summary>A chart's native painting (lvc_pixels): premultiplied BGRA or RGBA rows, valid until the next paint.</summary>
public readonly unsafe struct LvcPixels
{
    internal LvcPixels(NativeMethods.Pixels p) => (Data, Width, Height, Stride, Format) = ((nint)p.Data, p.Width, p.Height, p.Stride, p.Format);

    public nint Data { get; }
    public int Width { get; }
    public int Height { get; }
    public int Stride { get; }

    /// <summary>1 = BGRA, 2 = RGBA.</summary>
    public int Format { get; }

    public ReadOnlySpan<byte> Bytes => Data == 0 ? default : new ReadOnlySpan<byte>((void*)Data, Stride * Height);
}

/// <summary>Engine counters of a chart (lvc_debug_chart_stats; debug API, may change).</summary>
public readonly record struct LvcStats(int MeasureCount, int MeasuresStarted, double MeasureMs, int Frames, int Paints, double FrameMs, double PaintMs);

/// <summary>
/// A chart of an <see cref="LvcDocument"/> (lvc_chart). It lives as long as its document; a call after the document
/// is disposed throws <see cref="ObjectDisposedException"/>.
/// </summary>
public sealed unsafe class LvcChart
{
    private string? _id;

    internal LvcChart(LvcDocument document, nint pointer)
    {
        Document = document;
        Native = pointer;
    }

    public LvcDocument Document { get; }

    internal nint Native { get; }

    private nint Use()
    {
        Document.Use();
        return Native;
    }

    /// <summary>The chart's spec id ("id", or "chart{index}"), the "chart" field of its events.</summary>
    public string Id
    {
        get
        {
            if (_id is not null) return _id;
            byte* p;
            nuint n;
            LvcException.Check(NativeMethods.ChartSpecId(Use(), &p, &n), "lvc_chart_spec_id");
            return _id = NativeMethods.Utf8(p, n);
        }
    }

    /// <summary>lvc_chart_resize: the size in logical pixels and the scale (device pixels per logical pixel).</summary>
    public void Resize(float width, float height, float scale = 1) =>
        LvcException.Check(NativeMethods.ChartResize(Use(), width, height, scale), "lvc_chart_resize");

    /// <summary>lvc_chart_measure: lays the chart out now, at the current clock.</summary>
    public void Measure() => LvcException.Check(NativeMethods.ChartMeasure(Use()), "lvc_chart_measure");

    /// <summary>Whether the chart has been laid out at least once (lvc_chart_is_measured).</summary>
    public bool IsMeasured
    {
        get
        {
            int m;
            LvcException.Check(NativeMethods.ChartIsMeasured(Use(), &m), "lvc_chart_is_measured");
            return m != 0;
        }
    }

    /// <summary>What the chart waits for (lvc_chart_pending): an update, a forced update, the zoom's fit.</summary>
    public LvcPending Pending
    {
        get
        {
            uint flags;
            LvcException.Check(NativeMethods.ChartPending(Use(), &flags), "lvc_chart_pending");
            return (LvcPending)flags;
        }
    }

    /// <summary>lvc_chart_zoom_fit: runs the zoom's fit now (a host on a frozen clock runs it 300 ms after the last wheel or pinch).</summary>
    public void ZoomFit() => LvcException.Check(NativeMethods.ChartZoomFit(Use()), "lvc_chart_zoom_fit");

    /// <summary>lvc_chart_attach: detaches (false) or attaches (true) the chart, as a view leaving and entering the tree.</summary>
    public void Attach(bool attached) => LvcException.Check(NativeMethods.ChartAttach(Use(), attached ? 1 : 0), "lvc_chart_attach");

    /// <summary>lvc_chart_frame: records the frame for the current clock; true when it changed (see <see cref="Buffer"/>).</summary>
    public bool Frame()
    {
        int changed;
        LvcException.Check(NativeMethods.ChartFrame(Use(), &changed), "lvc_chart_frame");
        return changed != 0;
    }

    /// <summary>
    /// The latest frame, drawing-command buffer v2 (spec/BUFFER.md), in the library's memory: valid until the next
    /// <see cref="Frame"/>, <see cref="Paint"/> or <see cref="Settle"/> of this chart, or the document's disposal.
    /// Empty before the first frame. Copy it (<see cref="CopyBuffer"/>) to keep it.
    /// </summary>
    public ReadOnlySpan<float> Buffer
    {
        get
        {
            float* data;
            nuint count;
            LvcException.Check(NativeMethods.ChartBuffer(Use(), &data, &count), "lvc_chart_buffer");
            return data is null ? default : new ReadOnlySpan<float>(data, checked((int)count));
        }
    }

    /// <summary>A copy of <see cref="Buffer"/>.</summary>
    public float[] CopyBuffer() => Buffer.ToArray();

    /// <summary>lvc_chart_settle: records frames until the chart is idle (real clock), blocking.</summary>
    public void Settle(uint quietMs = 0, uint timeoutMs = 0) =>
        LvcException.Check(NativeMethods.ChartSettle(Use(), quietMs, timeoutMs), "lvc_chart_settle");

    /// <summary>lvc_chart_paint (builds with the Skia painter): paints the frame; <see cref="LvcStatus.Unsupported"/> otherwise.</summary>
    public bool Paint()
    {
        int changed;
        LvcException.Check(NativeMethods.ChartPaint(Use(), &changed), "lvc_chart_paint");
        return changed != 0;
    }

    /// <summary>The native painting's pixels (lvc_chart_pixels).</summary>
    public LvcPixels Pixels
    {
        get
        {
            NativeMethods.Pixels p;
            LvcException.Check(NativeMethods.ChartPixels(Use(), &p), "lvc_chart_pixels");
            return new LvcPixels(p);
        }
    }

    /// <summary>lvc_chart_pointer: input at (x, y) in logical pixels; see lvc.h for what each kind does.</summary>
    public void Pointer(LvcPointerKind kind, float x, float y, LvcButton button = LvcButton.Primary, float delta = 0) =>
        LvcException.Check(NativeMethods.ChartPointer(Use(), (int)kind, x, y, (int)button, delta), "lvc_chart_pointer");

    /// <summary>Engine counters (lvc_debug_chart_stats).</summary>
    public LvcStats Stats
    {
        get
        {
            NativeMethods.DebugStats s;
            LvcException.Check(NativeMethods.DebugChartStats(Use(), &s), "lvc_debug_chart_stats");
            return new LvcStats(s.MeasureCount, s.MeasuresStarted, s.MeasureMs, s.Frames, s.Paints, s.FrameMs, s.PaintMs);
        }
    }

    /// <summary>lvc_debug_hover: the hover pipeline at (x, y) without the chart's pointer handler (conformance driver).</summary>
    public void DebugHover(float x, float y) => LvcException.Check(NativeMethods.DebugHover(Use(), x, y), "lvc_debug_hover");

    /// <summary>lvc_debug_pointer_event: the spec's pointer event alone (conformance driver).</summary>
    public void DebugPointerEvent(LvcPointerKind kind, float x, float y, bool pressed) =>
        LvcException.Check(NativeMethods.DebugPointerEvent(Use(), (int)kind, x, y, pressed ? 1 : 0), "lvc_debug_pointer_event");

    /// <summary>lvc_debug_update_requests: how many updates were requested for the chart so far (conformance driver).</summary>
    public ulong DebugUpdateRequests
    {
        get
        {
            ulong n;
            LvcException.Check(NativeMethods.DebugUpdateRequests(Use(), &n), "lvc_debug_update_requests");
            return n;
        }
    }

    public override string ToString() => $"LvcChart({Id})";
}
