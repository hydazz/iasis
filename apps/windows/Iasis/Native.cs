using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;

namespace Iasis;

internal static partial class Native
{
    private const uint WM_QUERYENDSESSION = 0x0011;
    private const uint WM_ENDSESSION = 0x0016;
    private const int RESTART_NO_CRASH = 1;
    private const int RESTART_NO_HANG = 2;
    private const int RESTART_NO_REBOOT = 8;
    private const ushort EVENTLOG_ERROR_TYPE = 1;

    private static Action? endSession;

    [LibraryImport("shell32.dll", StringMarshalling = StringMarshalling.Utf16)]
    public static partial int SetCurrentProcessExplicitAppUserModelID(string id);

    [LibraryImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    public static partial bool AllowSetForegroundWindow(uint processId);

    [LibraryImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    public static partial bool SetForegroundWindow(nint window);

    [LibraryImport("user32.dll")]
    public static partial uint GetDpiForWindow(nint window);

    [LibraryImport("user32.dll")]
    public static partial uint GetDpiForSystem();

    [LibraryImport("kernel32.dll", StringMarshalling = StringMarshalling.Utf16)]
    private static partial int RegisterApplicationRestart(string? commandLine, int flags);

    [LibraryImport("advapi32.dll", EntryPoint = "RegisterEventSourceW", StringMarshalling = StringMarshalling.Utf16)]
    private static partial nint RegisterEventSource(string? server, string source);

    [LibraryImport("advapi32.dll", EntryPoint = "ReportEventW")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static unsafe partial bool ReportEvent(nint log, ushort type, ushort category, uint id, nint user, ushort count, uint size, char** strings, nint data);

    [LibraryImport("advapi32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool DeregisterEventSource(nint log);

    [LibraryImport("comctl32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static unsafe partial bool SetWindowSubclass(
        nint window,
        delegate* unmanaged[Stdcall]<nint, uint, nint, nint, nuint, nuint, nint> procedure,
        nuint id,
        nuint data);

    [LibraryImport("comctl32.dll")]
    private static partial nint DefSubclassProc(nint window, uint message, nint wParam, nint lParam);

    /// Restart Manager asks running apps to close before an installer replaces their files, then
    /// starts them again with the registered command line.
    public static unsafe void CloseForInstaller(nint window, Action close)
    {
        endSession = close;
        SetWindowSubclass(window, &Subclass, 1, 0);
    }

    public static void RestartHidden(bool hidden) =>
        RegisterApplicationRestart(hidden ? Program.Background : null, RESTART_NO_CRASH | RESTART_NO_HANG | RESTART_NO_REBOOT);

    /// Writes an error to the Application log under the agent's Iasis event source.
    public static unsafe void LogError(string message)
    {
        var log = RegisterEventSource(null, "Iasis");
        if (log == 0)
        {
            return;
        }
        fixed (char* text = message)
        {
            var strings = text;
            ReportEvent(log, EVENTLOG_ERROR_TYPE, 0, 0, 0, 1, 0, &strings, 0);
        }
        DeregisterEventSource(log);
    }

    [UnmanagedCallersOnly(CallConvs = [typeof(CallConvStdcall)])]
    private static nint Subclass(nint window, uint message, nint wParam, nint lParam, nuint id, nuint data)
    {
        switch (message)
        {
            case WM_QUERYENDSESSION:
                return 1;
            case WM_ENDSESSION when wParam != 0:
                endSession?.Invoke();
                return 0;
            default:
                return DefSubclassProc(window, message, wParam, lParam);
        }
    }
}
