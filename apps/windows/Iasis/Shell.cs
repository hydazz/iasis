using System.Diagnostics;
using Iasis.Agent;
using Iasis.Devices;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.Win32;
using Windows.Management.Deployment;

namespace Iasis;

internal static class AppleDevices
{
    public static bool Installed()
    {
        try
        {
            return new PackageManager().FindPackagesForUser(string.Empty, AppleDevicesNotice.PackageFamily).Any();
        }
        catch (Exception)
        {
            return false;
        }
    }

    /// Explorer reports an app or link it can't open.
    public static void Open(AppleDevicesNotice notice) =>
        Process.Start("explorer.exe", notice.Installed ? AppleDevicesNotice.App : AppleDevicesNotice.Store);
}

internal static class Elevated
{
    public static async Task RunIasis(params string[] arguments)
    {
        var installed = Path.GetFullPath(Path.Combine(AppContext.BaseDirectory, "..", "bin", "iasis.exe"));
        var start = new ProcessStartInfo(File.Exists(installed) ? installed : "iasis.exe")
        {
            UseShellExecute = true,
            Verb = "runas",
        };
        foreach (var argument in arguments)
        {
            start.ArgumentList.Add(argument);
        }
        try
        {
            using var process = Process.Start(start) ?? throw new InvalidOperationException("Couldn't start iasis.");
            await process.WaitForExitAsync();
            if (process.ExitCode != 0)
            {
                throw new InvalidOperationException("The supervision command failed. Run iasis supervision in an administrator terminal to see the error.");
            }
        }
        catch (System.ComponentModel.Win32Exception error) when (error.NativeErrorCode == 1223)
        {
            // The approval was declined.
        }
    }
}

/// The per-user Run entry that starts Iasis in the notification area at sign-in.
internal static class OpenAtSignIn
{
    private const string Run = @"Software\Microsoft\Windows\CurrentVersion\Run";
    private const string Approved = @"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
    private const string Name = "Iasis";

    /// Task Manager and Settings can turn the entry off without removing it.
    public static bool IsEnabled
    {
        get
        {
            using var run = Registry.CurrentUser.OpenSubKey(Run);
            if (run?.GetValue(Name) is null)
            {
                return false;
            }
            using var approved = Registry.CurrentUser.OpenSubKey(Approved);
            return approved?.GetValue(Name) is not byte[] { Length: > 0 } state || (state[0] & 1) == 0;
        }
    }

    public static void Set(bool enabled)
    {
        using (var approved = Registry.CurrentUser.OpenSubKey(Approved, writable: true))
        {
            approved?.DeleteValue(Name, throwOnMissingValue: false);
        }
        using var run = Registry.CurrentUser.CreateSubKey(Run);
        if (enabled)
        {
            run.SetValue(Name, $"\"{Environment.ProcessPath}\" {Program.Background}");
        }
        else
        {
            run.DeleteValue(Name, throwOnMissingValue: false);
        }
    }
}

/// One dialog at a time, over whichever Iasis window is in front.
internal static class Dialogs
{
    private static readonly SemaphoreSlim Gate = new(1, 1);

    public static async Task<ContentDialogResult> Show(ContentDialog dialog, Window owner, CancellationToken token = default)
    {
        await Gate.WaitAsync(token);
        try
        {
            token.ThrowIfCancellationRequested();
            dialog.XamlRoot = owner.Content.XamlRoot;
            dialog.Style ??= (Style)Application.Current.Resources["DefaultContentDialogStyle"];
            dialog.RequestedTheme = ((FrameworkElement)owner.Content).ActualTheme;
            var shown = dialog.ShowAsync();
            // The owner cancels on the UI thread while the dialog is queued or shown.
            using var dismiss = token.Register(dialog.Hide);
            return await shown;
        }
        finally
        {
            Gate.Release();
        }
    }

    /// Asks before an action that can damage what's connected, unless the user chose not to be
    /// asked. The CLI shares that choice.
    public static async Task<bool> Confirm(Window owner, AgentModel model, Hazard hazard, string title, string action)
    {
        if (model.State?.Confirmations.Of(hazard) is not { } confirmation)
        {
            return false;
        }
        if (!confirmation.Ask)
        {
            return true;
        }
        var remember = new CheckBox { Content = "Remember this choice" };
        var answer = await Show(new ContentDialog
        {
            Title = title,
            Content = new StackPanel { Spacing = 12, Children = { Make.Text(confirmation.Message, wrap: true), remember } },
            PrimaryButtonText = action,
            CloseButtonText = "Cancel",
            DefaultButton = ContentDialogButton.Close,
        }, owner);
        if (answer != ContentDialogResult.Primary)
        {
            return false;
        }
        if (remember.IsChecked == true)
        {
            await model.Send(new SetConfirmationRequest(hazard, false));
        }
        return true;
    }

    public static Task<ContentDialogResult> Alert(Window owner, string title, string message) => Show(new ContentDialog
    {
        Title = title,
        Content = new TextBlock { Text = message, TextWrapping = TextWrapping.Wrap, IsTextSelectionEnabled = true },
        CloseButtonText = "OK",
        DefaultButton = ContentDialogButton.Close,
    }, owner);
}

internal static class WindowLayout
{
    /// Sizes and centres a window in device-independent pixels on its display.
    public static void Place(Window window, int width, int height, int minWidth, int minHeight)
    {
        var scale = Native.GetDpiForWindow(WinRT.Interop.WindowNative.GetWindowHandle(window)) / 96.0;
        var area = Microsoft.UI.Windowing.DisplayArea.GetFromWindowId(window.AppWindow.Id, Microsoft.UI.Windowing.DisplayAreaFallback.Primary).WorkArea;
        var size = new Windows.Graphics.SizeInt32((int)(width * scale), (int)(height * scale));
        window.AppWindow.MoveAndResize(new Windows.Graphics.RectInt32(
            area.X + Math.Max(0, (area.Width - size.Width) / 2),
            area.Y + Math.Max(0, (area.Height - size.Height) / 2),
            Math.Min(size.Width, area.Width),
            Math.Min(size.Height, area.Height)));
        if (window.AppWindow.Presenter is Microsoft.UI.Windowing.OverlappedPresenter presenter)
        {
            presenter.PreferredMinimumWidth = (int)(minWidth * scale);
            presenter.PreferredMinimumHeight = (int)(minHeight * scale);
        }
    }
}

/// File pickers parented to an Iasis window, as an unpackaged app needs.
internal static class Pickers
{
    public static async Task<string?> Open(Window owner, params string[] types)
    {
        var picker = new Windows.Storage.Pickers.FileOpenPicker();
        foreach (var type in types)
        {
            picker.FileTypeFilter.Add(type);
        }
        WinRT.Interop.InitializeWithWindow.Initialize(picker, WinRT.Interop.WindowNative.GetWindowHandle(owner));
        return (await picker.PickSingleFileAsync())?.Path;
    }

    public static Task<string?> OpenImage(Window owner) => Open(owner, ".ipsw");

    public static async Task<string?> Save(Window owner, string name, string kind, string extension)
    {
        var picker = new Windows.Storage.Pickers.FileSavePicker { SuggestedFileName = name };
        picker.FileTypeChoices.Add(kind, [extension]);
        WinRT.Interop.InitializeWithWindow.Initialize(picker, WinRT.Interop.WindowNative.GetWindowHandle(owner));
        return (await picker.PickSaveFileAsync())?.Path;
    }
}

internal static class Chrome
{
    /// Puts the content under an Iasis title bar on a Mica window.
    public static void Frame(Window window, string title, FrameworkElement content)
    {
        var bar = new TitleBar
        {
            Title = title,
            IconSource = new ImageIconSource { ImageSource = new Microsoft.UI.Xaml.Media.Imaging.BitmapImage(new Uri("ms-appx:///Assets/Iasis.ico")) },
        };
        var frame = new Grid();
        frame.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        frame.RowDefinitions.Add(new RowDefinition());
        Grid.SetRow(content, 1);
        frame.Children.Add(bar);
        frame.Children.Add(content);
        window.Content = frame;
        window.ExtendsContentIntoTitleBar = true;
        window.SetTitleBar(bar);
        Decorate(window);
    }

    public static void Decorate(Window window)
    {
        window.SystemBackdrop = new Microsoft.UI.Xaml.Media.MicaBackdrop();
        window.AppWindow.SetIcon(Path.Combine(AppContext.BaseDirectory, "Assets", "Iasis.ico"));
    }
}
