using System.Reflection;
using Iasis.Agent;
using Iasis.Devices;
using Microsoft.UI.Xaml;
using Microsoft.Windows.AppLifecycle;
using Windows.ApplicationModel.Activation;

namespace Iasis;

public partial class App : Application
{
    private readonly bool background;
    private readonly AgentModel model = new(new AgentClient(AgentClient.DefaultSocket));
    private MainWindow? main;
    private Tray? tray;
    private SettingsWindow? settings;
    private ImagesWindow? images;
    private ActivityWindow? activity;
    private LightsWindow? lights;

    public App(bool background)
    {
        this.background = background;
        InitializeComponent();
        UnhandledException += (_, args) => Native.LogError($"Iasis app: {args.Exception}");
    }

    public static string Version =>
        typeof(App).Assembly.GetCustomAttribute<AssemblyInformationalVersionAttribute>()?.InformationalVersion.Split('+')[0] ?? "";

    public bool Quitting { get; private set; }

    /// Whether Activity shows its details pane, kept while the window is closed.
    public bool ActivityDetails { get; set; } = true;

    /// The Iasis window most recently in front, which hosts alerts.
    public Window? Front { get; set; }

    protected override void OnLaunched(Microsoft.UI.Xaml.LaunchActivatedEventArgs args)
    {
        main = new MainWindow(this, model);
        model.Alert = Alert;
        tray = new Tray(this, model, main);
        Native.CloseForInstaller(main.Handle, Quit);
        AppInstance.GetCurrent().Activated += (_, activation) => main.DispatcherQueue.TryEnqueue(() =>
        {
            if (!(activation.Data is ILaunchActivatedEventArgs launch && launch.Arguments.Contains(Program.Background)))
            {
                main.ShowWindow();
            }
        });
        model.Start();
        if (background)
        {
            Native.RestartHidden(true);
        }
        else
        {
            main.ShowWindow();
        }
    }

    public void ShowMain() => main?.ShowWindow();

    public void ShowSettings() => Show(ref settings, () => new SettingsWindow(model));

    public void ShowImages() => Show(ref images, () => new ImagesWindow(model));

    public void ShowActivity() => Show(ref activity, () => new ActivityWindow(this, model));

    public void ShowJob(JobRecord job) => Show(ref activity, () => new ActivityWindow(this, model)).Reveal(job);

    public void ShowLights() => Show(ref lights, () => new LightsWindow());

    public void Quit()
    {
        Quitting = true;
        tray?.Dispose();
        Exit();
    }

    /// One alert at a time over the window in front, opening the main window if none is.
    private async Task Alert(string title, string message)
    {
        var owner = Front is { AppWindow.IsVisible: true } front ? front : main!;
        if (owner == main)
        {
            main.ShowWindow();
        }
        await Dialogs.Alert(owner, title, message);
    }

    private T Show<T>(ref T? window, Func<T> make)
        where T : Window
    {
        if (window is null)
        {
            var made = make();
            window = made;
            made.Activated += (_, args) =>
            {
                if (args.WindowActivationState != WindowActivationState.Deactivated)
                {
                    Front = made;
                }
            };
            made.Closed += (_, _) =>
            {
                if (Front == made)
                {
                    Front = null;
                }
                Forget(made);
            };
        }
        window.Activate();
        Native.SetForegroundWindow(WinRT.Interop.WindowNative.GetWindowHandle(window));
        return window;
    }

    private void Forget(Window window)
    {
        if (settings == window)
        {
            settings = null;
        }
        if (images == window)
        {
            images = null;
        }
        if (activity == window)
        {
            activity = null;
        }
        if (lights == window)
        {
            lights = null;
        }
    }
}
