using Microsoft.UI.Dispatching;
using Microsoft.UI.Xaml;
using Microsoft.Windows.AppLifecycle;

namespace Iasis;

public static class Program
{
    /// The AppUserModelID of the Start menu shortcut and the single-instance key.
    public const string Id = "tools.iasis";

    public const string Background = "--background";

    [STAThread]
    private static void Main()
    {
        WinRT.ComWrappersSupport.InitializeComWrappers();
        var instance = AppInstance.FindOrRegisterForKey(Id);
        if (!instance.IsCurrent)
        {
            var activation = AppInstance.GetCurrent().GetActivatedEventArgs();
            Native.AllowSetForegroundWindow(instance.ProcessId);
            // Redirecting from the STA thread would block the COM call it waits on.
            Task.Run(() => instance.RedirectActivationToAsync(activation).AsTask()).Wait();
            return;
        }
        Native.SetCurrentProcessExplicitAppUserModelID(Id);
        Application.Start(_ =>
        {
            SynchronizationContext.SetSynchronizationContext(new DispatcherQueueSynchronizationContext(DispatcherQueue.GetForCurrentThread()));
            new App(Environment.GetCommandLineArgs().Contains(Background));
        });
    }
}
