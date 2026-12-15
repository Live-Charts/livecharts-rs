namespace LiveChartsRs.Native;

/// <summary>The library's status codes (lvc_status).</summary>
public enum LvcStatus
{
    Ok = 0,
    InvalidArgument = 1,
    InvalidHandle = 2,
    NotInitialized = 3,
    AlreadyInitialized = 4,
    Spec = 5,
    Update = 6,
    NotFound = 7,
    NotReady = 8,
    Io = 9,
    Unsupported = 10,
    Timeout = 11,
    Busy = 12,
    Internal = 99,
}

/// <summary>A call into the library that did not return <see cref="LvcStatus.Ok"/>.</summary>
public sealed class LvcException : Exception
{
    public LvcException(LvcStatus status, string function, string message)
        : base($"{function}: {StatusName(status)}: {message}")
    {
        Status = status;
        Function = function;
        Detail = message;
    }

    /// <summary>The status the library returned.</summary>
    public LvcStatus Status { get; }

    /// <summary>The lvc.h function that failed.</summary>
    public string Function { get; }

    /// <summary>lvc_last_error's text.</summary>
    public string Detail { get; }

    /// <summary>The status' name in lvc.h ("LVC_ERR_SPEC").</summary>
    public static unsafe string StatusName(LvcStatus status) => NativeMethods.Utf8(NativeMethods.StatusName((int)status));

    /// <summary>Throws an <see cref="LvcException"/> unless <paramref name="status"/> is LVC_OK.</summary>
    internal static void Check(int status, string function)
    {
        if (status != 0) throw Create(status, function);
    }

    internal static unsafe LvcException Create(int status, string function)
    {
        nuint length;
        var text = NativeMethods.LastError(&length);
        return new LvcException((LvcStatus)status, function, NativeMethods.Utf8(text, length));
    }
}

/// <summary>Pointer input kinds (LVC_POINTER_*).</summary>
public enum LvcPointerKind
{
    Move = 0,
    Down = 1,
    Up = 2,
    Leave = 3,
    Wheel = 4,
    Pinch = 5,
}

/// <summary>Buttons of a pointer down or up (LVC_BUTTON_*).</summary>
public enum LvcButton
{
    Primary = 0,
    Middle = 1,
    Secondary = 2,
}

/// <summary>What a chart is waiting for (lvc_chart_pending).</summary>
[Flags]
public enum LvcPending : uint
{
    None = 0,
    Update = 1,
    Forced = 2,
    ZoomFit = 4,
}

/// <summary>Log levels (LVC_LOG_*).</summary>
public enum LvcLogLevel
{
    Debug = 0,
    Info = 1,
    Warn = 2,
    Error = 3,
}
