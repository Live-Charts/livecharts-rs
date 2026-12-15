using System.Diagnostics;
using LiveChartsRs.Native;
using Microsoft.Graphics.Canvas.UI.Xaml;
using Microsoft.UI.Input;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;

namespace LiveChartsRs.Win2D;

/// <summary>
/// A WinUI control that shows one chart of the native engine (liblvc) and paints it with Win2D: a
/// <see cref="CanvasControl"/> painted by <see cref="Win2DBufferPainter"/>, text measured by
/// <see cref="DWriteTextHost"/>. It drives the engine on the real clock: while the chart changes (animations, the
/// 50 ms update throttle, the 300 ms zoom fit, a pending update), it records a frame on every composition frame and
/// repaints when the frame changed; idle, it stops ticking until the next input, resize or update. Pointer input
/// (move, press, release, leave, wheel, pinch) goes to the engine in logical pixels; the rasterization scale is the
/// chart's scale (HiDPI).
/// </summary>
public sealed partial class ChartView : UserControl
{
    private const int IdleTicks = 30; // composition frames without a change before the loop stops

    private readonly CanvasControl _canvas = new();
    private readonly Win2DBufferPainter _painter = new();
    private LvcDocument? _document;
    private LvcChart? _chart;
    private bool _ownsDocument, _ticking, _detached, _pressed;
    private int _idle;
    private float[] _frame = [];
    private int _frameLength;

    public ChartView()
    {
        Content = _canvas;
        _canvas.Draw += OnDraw;
        _canvas.PointerMoved += OnPointerMoved;
        _canvas.PointerPressed += OnPointerPressed;
        _canvas.PointerReleased += OnPointerReleased;
        _canvas.PointerExited += OnPointerExited;
        _canvas.PointerCaptureLost += OnPointerCaptureLost;
        _canvas.PointerWheelChanged += OnPointerWheelChanged;
        _canvas.ManipulationMode = ManipulationModes.Scale;
        _canvas.ManipulationDelta += OnManipulationDelta;
        Loaded += OnLoaded;
        Unloaded += OnUnloaded;
        SizeChanged += (_, _) => Resize();
    }

    /// <summary>Every event of the shown chart's document (spec/SPEC.md 5b), on the UI thread.</summary>
    public event EventHandler<LvcEvent>? ChartEvent;

    /// <summary>A frame could not be painted (a malformed buffer, a device error); the control keeps running.</summary>
    public event EventHandler<Exception>? PaintFailed;

    /// <summary>The chart shown, or null.</summary>
    public LvcChart? Chart => _chart;

    /// <summary>The document of the chart shown, or null.</summary>
    public LvcDocument? Document => _document;

    /// <summary>Frames painted since the control was created.</summary>
    public int FramesPainted { get; private set; }

    /// <summary>
    /// Initializes the engine for WinUI hosts once per process, with the DirectWrite text host; logs go to the debug
    /// output. Call it before any document is loaded (<see cref="Load"/> calls it).
    /// </summary>
    public static void EnsureEngine()
    {
        if (Lvc.IsInitialized) return;
        Lvc.Initialize(new LvcOptions
        {
            TextHost = new DWriteTextHost(),
            OnLog = (level, message) => Debug.WriteLine($"liblvc {level}: {message}"),
        });
    }

    /// <summary>Registers a GeoJSON map under <paramref name="name"/> ("world": LiveCharts' world map, which map specs use by default).</summary>
    public static void RegisterMap(string name, ReadOnlySpan<byte> geoJson)
    {
        EnsureEngine();
        Lvc.RegisterResource(name, geoJson);
    }

    /// <summary>
    /// Loads a spec (JSON, spec/SPEC.md) and shows its chart <paramref name="chartId"/> (the first by default); the
    /// control owns the document. Throws <see cref="LvcException"/> when the spec does not load.
    /// </summary>
    public void Load(string specJson, string? baseDirectory = null, string? chartId = null)
    {
        EnsureEngine();
        var (w, h, scale) = Size();
        var document = LvcDocument.Load(specJson, new LvcLoadOptions { BaseDirectory = baseDirectory, Width = w, Height = h, Scale = scale });
        var chart = chartId is null ? document.Charts.FirstOrDefault() : document.FindChart(chartId);
        if (chart is null)
        {
            document.Dispose();
            throw new ArgumentException($"the spec has no chart {chartId ?? "0"}", nameof(chartId));
        }
        Show(chart, ownsDocument: true);
    }

    /// <summary>Shows a chart of a document the caller owns (e.g. one of two charts that share axes).</summary>
    public void Show(LvcChart chart, bool ownsDocument = false)
    {
        Close();
        _chart = chart;
        _document = chart.Document;
        _ownsDocument = ownsDocument;
        _document.EventRaised += OnEvent;
        _frameLength = 0;
        Resize();
        Wake();
    }

    /// <summary>Stops showing the chart; disposes its document when the control owns it.</summary>
    public void Close()
    {
        StopTicking();
        if (_document is not null)
        {
            _document.EventRaised -= OnEvent;
            if (_ownsDocument) _document.Dispose();
        }
        _document = null;
        _chart = null;
        _frameLength = 0;
        _canvas.Invalidate();
    }

    /// <summary>Applies update operations to the document (lvc_document_apply) and returns the last result.</summary>
    public string Apply(string operationsJson)
    {
        var result = _document?.Apply(operationsJson) ?? throw new InvalidOperationException("no chart is shown");
        Lvc.PollEvents();
        Wake();
        return result;
    }

    // ------------------------------------------------------------------------------------------ the loop

    /// <summary>Starts recording frames on composition frames, until the chart is idle again.</summary>
    public void Wake()
    {
        _idle = 0;
        if (_ticking || _chart is null || !IsLoaded) return;
        _ticking = true;
        CompositionTarget.Rendering += OnRendering;
    }

    private void StopTicking()
    {
        if (!_ticking) return;
        _ticking = false;
        CompositionTarget.Rendering -= OnRendering;
    }

    private void OnRendering(object? sender, object e)
    {
        if (_chart is null || _document is null || _document.IsDisposed)
        {
            StopTicking();
            return;
        }
        bool changed;
        LvcPending pending;
        try
        {
            changed = _chart.Frame(); // the library runs the update throttle, the zoom fit and the animations
            pending = _chart.Pending;
            if (changed)
            {
                var buffer = _chart.Buffer;
                if (_frame.Length < buffer.Length) _frame = new float[buffer.Length + buffer.Length / 4];
                buffer.CopyTo(_frame);
                _frameLength = buffer.Length;
            }
        }
        catch (LvcException ex)
        {
            StopTicking();
            PaintFailed?.Invoke(this, ex);
            return;
        }
        Lvc.PollEvents();
        if (changed)
        {
            _idle = 0;
            _canvas.Invalidate();
        }
        else if (pending == LvcPending.None && ++_idle > IdleTicks)
        {
            StopTicking();
        }
    }

    private void OnDraw(CanvasControl sender, CanvasDrawEventArgs args)
    {
        if (_frameLength == 0) return;
        try
        {
            _painter.Paint(args.DrawingSession, _frame.AsSpan(0, _frameLength), sender.Dpi / 96f);
            FramesPainted++;
        }
        catch (Exception ex) when (ex is InvalidDataException or ArgumentException or InvalidOperationException)
        {
            PaintFailed?.Invoke(this, ex);
        }
    }

    private void OnEvent(LvcEvent e) => ChartEvent?.Invoke(this, e);

    // ------------------------------------------------------------------------------------------ size

    private (float Width, float Height, float Scale) Size()
    {
        var scale = (float)(XamlRoot?.RasterizationScale ?? 1);
        return ((float)Math.Max(1, ActualWidth), (float)Math.Max(1, ActualHeight), scale > 0 ? scale : 1);
    }

    private void Resize()
    {
        if (_chart is null || _document is null || _document.IsDisposed || ActualWidth <= 0 || ActualHeight <= 0) return;
        var (w, h, scale) = Size();
        _chart.Resize(w, h, scale);
        Wake();
    }

    private void OnLoaded(object sender, RoutedEventArgs e)
    {
        if (XamlRoot is not null) XamlRoot.Changed += OnXamlRootChanged;
        if (_detached && _chart is not null && _document is { IsDisposed: false })
        {
            _chart.Attach(true);
            _detached = false;
        }
        Resize();
        Wake();
    }

    private void OnUnloaded(object sender, RoutedEventArgs e)
    {
        if (XamlRoot is not null) XamlRoot.Changed -= OnXamlRootChanged;
        StopTicking();
        if (_chart is not null && _document is { IsDisposed: false })
        {
            _chart.Attach(false);
            _detached = true;
        }
    }

    private void OnXamlRootChanged(XamlRoot sender, XamlRootChangedEventArgs args) => Resize();

    // ------------------------------------------------------------------------------------------ input

    private void Pointer(LvcPointerKind kind, PointerPoint p, LvcButton button = LvcButton.Primary, float delta = 0)
    {
        if (_chart is null || _document is null || _document.IsDisposed) return;
        _chart.Pointer(kind, (float)p.Position.X, (float)p.Position.Y, button, delta);
        Lvc.PollEvents();
        Wake();
    }

    private void OnPointerMoved(object sender, PointerRoutedEventArgs e) => Pointer(LvcPointerKind.Move, e.GetCurrentPoint(_canvas));

    private void OnPointerPressed(object sender, PointerRoutedEventArgs e)
    {
        var p = e.GetCurrentPoint(_canvas);
        var button = p.Properties.IsRightButtonPressed ? LvcButton.Secondary
            : p.Properties.IsMiddleButtonPressed ? LvcButton.Middle
            : LvcButton.Primary;
        _pressed = _canvas.CapturePointer(e.Pointer);
        Pointer(LvcPointerKind.Down, p, button);
        e.Handled = true;
    }

    private void OnPointerReleased(object sender, PointerRoutedEventArgs e)
    {
        var p = e.GetCurrentPoint(_canvas);
        var button = p.Properties.PointerUpdateKind switch
        {
            PointerUpdateKind.RightButtonReleased => LvcButton.Secondary,
            PointerUpdateKind.MiddleButtonReleased => LvcButton.Middle,
            _ => LvcButton.Primary,
        };
        Pointer(LvcPointerKind.Up, p, button);
        _pressed = false;
        _canvas.ReleasePointerCapture(e.Pointer);
        e.Handled = true;
    }

    private void OnPointerExited(object sender, PointerRoutedEventArgs e)
    {
        if (!_pressed) Pointer(LvcPointerKind.Leave, e.GetCurrentPoint(_canvas));
    }

    private void OnPointerCaptureLost(object sender, PointerRoutedEventArgs e) => _pressed = false;

    private void OnPointerWheelChanged(object sender, PointerRoutedEventArgs e)
    {
        var p = e.GetCurrentPoint(_canvas);
        var delta = p.Properties.MouseWheelDelta;
        if (delta == 0) return;
        // lvc.h: a browser's deltaY sign (< 0 zooms in); WinUI's wheel delta is > 0 away from the user
        Pointer(LvcPointerKind.Wheel, p, delta: -delta);
        e.Handled = true;
    }

    private void OnManipulationDelta(object sender, ManipulationDeltaRoutedEventArgs e)
    {
        if (_chart is null || _document is null || _document.IsDisposed || e.Delta.Scale == 1 || e.Delta.Scale <= 0) return;
        _chart.Pointer(LvcPointerKind.Pinch, (float)e.Position.X, (float)e.Position.Y, LvcButton.Primary, e.Delta.Scale);
        Lvc.PollEvents();
        Wake();
        e.Handled = true;
    }
}
