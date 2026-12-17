// The C API (spec/include/lvc.h, API 0.2) as P/Invoke declarations: blittable signatures only (pointers, integers,
// floats), so LibraryImport generates no marshalling code and the assembly is trimming- and NativeAOT-safe.
// "lvc" resolves to lvc.dll on Windows, liblvc.so on Linux and liblvc.dylib on macOS.
using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;

namespace LiveChartsRs.Native;

internal static unsafe partial class NativeMethods
{
    public const string Library = "lvc";

    // ----------------------------------------------------------------------------------------------- structs

    [StructLayout(LayoutKind.Sequential)]
    public struct TextHost
    {
        public uint StructSize;
        public nint UserData;
        public delegate* unmanaged[Cdecl]<nint, byte**, nuint*, int> DefaultFamily;
        public delegate* unmanaged[Cdecl]<nint, byte*, nuint, int*, int> HasFamily;
        public delegate* unmanaged[Cdecl]<nint, byte*, nuint, int, int, float*, int> FontMetrics;
        public delegate* unmanaged[Cdecl]<nint, byte*, nuint, int, int, byte*, nuint, int*, nuint, int> Shape;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct InitOptions
    {
        public uint StructSize;
        public int TextBackend;
        public int PixelFormat;
        public byte* ResourceDir;
        public nuint ResourceDirLength;
        public delegate* unmanaged[Cdecl]<nint, nint, byte*, nuint, void> OnEvent;
        public nint EventUserData;
        public delegate* unmanaged[Cdecl]<nint, int, byte*, nuint, void> OnLog;
        public nint LogUserData;
        public int LogLevel;
        public TextHost* TextHost;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct LoadOptions
    {
        public uint StructSize;
        public uint Flags;
        public byte* BaseDir;
        public nuint BaseDirLength;
        public float Width;
        public float Height;
        public float Scale;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct Pixels
    {
        public byte* Data;
        public int Width;
        public int Height;
        public int Stride;
        public int Format;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct Event
    {
        public nint Document;
        public byte* Json;
        public nuint Length;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct Value
    {
        public int Kind;
        public double Number;
        public byte* Text;
        public nuint TextLength;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct DebugStats
    {
        public int MeasureCount;
        public int MeasuresStarted;
        public double MeasureMs;
        public int Frames;
        public int Paints;
        public double FrameMs;
        public double PaintMs;
    }

    // ----------------------------------------------------------------------------------------------- functions

    [LibraryImport(Library, EntryPoint = "lvc_api_version")]
    public static partial uint ApiVersion();

    [LibraryImport(Library, EntryPoint = "lvc_engine_version")]
    public static partial byte* EngineVersion();

    [LibraryImport(Library, EntryPoint = "lvc_status_name")]
    public static partial byte* StatusName(int status);

    [LibraryImport(Library, EntryPoint = "lvc_last_error")]
    public static partial byte* LastError(nuint* length);

    [LibraryImport(Library, EntryPoint = "lvc_init_options_default")]
    public static partial void InitOptionsDefault(InitOptions* options);

    [LibraryImport(Library, EntryPoint = "lvc_init")]
    public static partial int Init(InitOptions* options);

    [LibraryImport(Library, EntryPoint = "lvc_register_resource")]
    public static partial int RegisterResource(byte* path, nuint pathLength, byte* content, nuint contentLength);

    [LibraryImport(Library, EntryPoint = "lvc_load_options_default")]
    public static partial void LoadOptionsDefault(LoadOptions* options);

    [LibraryImport(Library, EntryPoint = "lvc_document_load")]
    public static partial int DocumentLoad(byte* json, nuint length, LoadOptions* options, nint* document);

    [LibraryImport(Library, EntryPoint = "lvc_document_destroy")]
    public static partial int DocumentDestroy(nint document);

    [LibraryImport(Library, EntryPoint = "lvc_document_chart_count")]
    public static partial int DocumentChartCount(nint document, nuint* count);

    [LibraryImport(Library, EntryPoint = "lvc_document_chart")]
    public static partial int DocumentChart(nint document, nuint index, nint* chart);

    [LibraryImport(Library, EntryPoint = "lvc_document_find_chart")]
    public static partial int DocumentFindChart(nint document, byte* id, nuint idLength, nint* chart);

    [LibraryImport(Library, EntryPoint = "lvc_chart_spec_id")]
    public static partial int ChartSpecId(nint chart, byte** id, nuint* length);

    [LibraryImport(Library, EntryPoint = "lvc_document_apply")]
    public static partial int DocumentApply(nint document, byte* ops, nuint length, byte** result, nuint* resultLength);

    [LibraryImport(Library, EntryPoint = "lvc_chart_resize")]
    public static partial int ChartResize(nint chart, float width, float height, float scale);

    [LibraryImport(Library, EntryPoint = "lvc_set_clock")]
    public static partial int SetClock(double ms);

    [LibraryImport(Library, EntryPoint = "lvc_chart_measure")]
    public static partial int ChartMeasure(nint chart);

    [LibraryImport(Library, EntryPoint = "lvc_chart_is_measured")]
    public static partial int ChartIsMeasured(nint chart, int* measured);

    [LibraryImport(Library, EntryPoint = "lvc_chart_pending")]
    public static partial int ChartPending(nint chart, uint* flags);

    [LibraryImport(Library, EntryPoint = "lvc_chart_zoom_fit")]
    public static partial int ChartZoomFit(nint chart);

    [LibraryImport(Library, EntryPoint = "lvc_chart_attach")]
    public static partial int ChartAttach(nint chart, int attached);

    [LibraryImport(Library, EntryPoint = "lvc_chart_frame")]
    public static partial int ChartFrame(nint chart, int* changed);

    [LibraryImport(Library, EntryPoint = "lvc_chart_buffer")]
    public static partial int ChartBuffer(nint chart, float** data, nuint* count);

    [LibraryImport(Library, EntryPoint = "lvc_chart_settle")]
    public static partial int ChartSettle(nint chart, uint quietMs, uint timeoutMs);

    [LibraryImport(Library, EntryPoint = "lvc_chart_paint")]
    public static partial int ChartPaint(nint chart, int* changed);

    [LibraryImport(Library, EntryPoint = "lvc_chart_pixels")]
    public static partial int ChartPixels(nint chart, Pixels* pixels);

    [LibraryImport(Library, EntryPoint = "lvc_chart_pointer")]
    public static partial int ChartPointer(nint chart, int kind, float x, float y, int button, float wheelDelta);

    [LibraryImport(Library, EntryPoint = "lvc_dispatch_events")]
    public static partial int DispatchEvents(nuint* delivered);

    [LibraryImport(Library, EntryPoint = "lvc_poll_event")]
    public static partial int PollEvent(Event* e, int* hasEvent);

    [LibraryImport(Library, EntryPoint = "lvc_register_function")]
    public static partial int RegisterFunction(byte* name, nuint nameLength,
        delegate* unmanaged[Cdecl]<nint, byte*, nuint, Value*, int> fn, nint userData);

    [LibraryImport(Library, EntryPoint = "lvc_debug_chart_stats")]
    public static partial int DebugChartStats(nint chart, DebugStats* stats);

    [LibraryImport(Library, EntryPoint = "lvc_debug_hover")]
    public static partial int DebugHover(nint chart, float x, float y);

    [LibraryImport(Library, EntryPoint = "lvc_debug_pointer_event")]
    public static partial int DebugPointerEvent(nint chart, int kind, float x, float y, int pressed);

    [LibraryImport(Library, EntryPoint = "lvc_debug_update_requests")]
    public static partial int DebugUpdateRequests(nint chart, ulong* count);

    // ----------------------------------------------------------------------------------------------- strings

    /// <summary>A UTF-8 string of the library (pointer + length), decoded.</summary>
    public static string Utf8(byte* data, nuint length) =>
        data is null || length == 0 ? string.Empty : System.Text.Encoding.UTF8.GetString(data, checked((int)length));

    /// <summary>A NUL-terminated UTF-8 string of the library, decoded.</summary>
    public static string Utf8(byte* data) => data is null ? string.Empty : Marshal.PtrToStringUTF8((nint)data) ?? string.Empty;

    [SkipLocalsInit]
    public static int SizeOf<T>() where T : unmanaged => sizeof(T);
}
