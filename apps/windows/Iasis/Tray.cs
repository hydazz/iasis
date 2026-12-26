using System.Windows.Input;
using H.NotifyIcon;
using Iasis.Agent;
using Iasis.Devices;
using Microsoft.UI.Dispatching;
using Microsoft.UI.Xaml.Controls;
using Windows.UI.ViewManagement;

namespace Iasis;

/// The notification-area icon and its menu of hubs, devices and their actions.
internal sealed class Tray : IDisposable
{
    private readonly App app;
    private readonly AgentModel model;
    private readonly MainWindow main;
    private readonly TaskbarIcon icon;
    private readonly UISettings settings = new();
    private (Overall, bool)? shown;
    private IReadOnlyList<HubDevices> groups = [];
    private string? download;
    private bool connected;

    public Tray(App app, AgentModel model, MainWindow main)
    {
        this.app = app;
        this.model = model;
        this.main = main;
        icon = new TaskbarIcon
        {
            NoLeftClickDelay = true,
            ContextMenuMode = ContextMenuMode.PopupMenu,
            LeftClickCommand = new Command(main.ShowWindow),
            // Windows names the icon by its first tooltip followed by the current one, so the
            // status tooltips leave out the app's name.
            ToolTipText = "Iasis",
            Icon = TrayIcons.For(Overall.Offline, TrayIcons.LightTaskbar),
        };
        icon.ForceCreate(enablesEfficiencyMode: false);
        var dispatcher = DispatcherQueue.GetForCurrentThread();
        // The taskbar's theme can change independently of the app's.
        settings.ColorValuesChanged += (_, _) => dispatcher.TryEnqueue(Render);
        model.DevicesChanged += Render;
        Render();
    }

    public void Dispose()
    {
        model.DevicesChanged -= Render;
        icon.Dispose();
    }

    private void Render()
    {
        var state = model.State;
        var overall = state?.Overall ?? Overall.Offline;
        var key = (overall, TrayIcons.LightTaskbar);
        if (shown != key)
        {
            shown = key;
            icon.Icon = TrayIcons.For(overall, key.Item2);
            icon.ToolTipText = overall.Description();
        }
        var transfer = state?.Images.Fetch is { } fetch
            ? $"Downloading {state.Images.Fetching()?.Title() ?? fetch.Version}\t{fetch.Percent()}%" : null;
        if (icon.ContextFlyout is null || connected != (state is not null) || download != transfer
            || !groups.SameTray(model.Hubs))
        {
            connected = state is not null;
            download = transfer;
            groups = model.Hubs;
            icon.ContextFlyout = Menu();
        }
    }

    private MenuFlyout Menu()
    {
        var menu = new MenuFlyout();
        if (groups.Count == 0)
        {
            menu.Items.Add(Disabled(connected ? "No Hubs Connected" : "Agent Not Running"));
            menu.Items.Add(new MenuFlyoutSeparator());
        }
        foreach (var hub in groups)
        {
            var serial = hub.Hub.Serial;
            menu.Items.Add(new MenuFlyoutItem { Text = hub.Hub.Title, Command = new Command(() => main.OpenHub(serial)) });
            var devices = hub.Devices.Where(device => device.AppearsInTrayMenu).ToList();
            if (hub.Hub.TrayMessage() is { } notice)
            {
                menu.Items.Add(Disabled(notice));
            }
            if (hub.UpdateAvailable)
            {
                menu.Items.Add(new MenuFlyoutItem { Text = "Update Available", Command = new Command(() => main.OpenHub(serial)) });
            }
            else if (devices.Count == 0 && hub.Hub.TrayMessage() is null)
            {
                menu.Items.Add(Disabled("No Devices"));
            }
            foreach (var device in devices)
            {
                menu.Items.Add(DeviceMenu(device));
            }
            menu.Items.Add(new MenuFlyoutSeparator());
        }
        if (download is not null)
        {
            menu.Items.Add(new MenuFlyoutItem { Text = download, Command = new Command(app.ShowImages) });
            menu.Items.Add(new MenuFlyoutSeparator());
        }
        menu.Items.Add(new MenuFlyoutItem { Text = "Open Iasis", Command = new Command(main.ShowWindow) });
        menu.Items.Add(new MenuFlyoutItem { Text = "Activity", Command = new Command(app.ShowActivity) });
        menu.Items.Add(new MenuFlyoutItem { Text = "Restore Images", Command = new Command(app.ShowImages) });
        menu.Items.Add(new MenuFlyoutItem { Text = "Settings", Command = new Command(app.ShowSettings) });
        menu.Items.Add(new MenuFlyoutSeparator());
        menu.Items.Add(new MenuFlyoutItem { Text = "Quit", Command = new Command(app.Quit) });
        return menu;
    }

    private MenuFlyoutSubItem DeviceMenu(Device device)
    {
        var item = new MenuFlyoutSubItem { Text = device.TrayLabel };
        item.Items.Add(new MenuFlyoutItem { Text = "Open Port", Command = new Command(() => main.OpenDevice(device.Id)) });
        if (device.Job is { } job)
        {
            item.Items.Add(new MenuFlyoutItem { Text = "Show in Activity", Command = new Command(() => app.ShowJob(job)) });
        }
        if (new DeviceActions([device]).PowerCycle is { } cycle)
        {
            item.Items.Add(new MenuFlyoutItem
            {
                Text = "Cycle Power",
                Command = new Command(() =>
                {
                    var current = model.Hubs.SelectMany(hub => hub.Devices).FirstOrDefault(port => port.Id == device.Id);
                    if (device.Follow(current)?.Port.PowerCycle == true)
                    {
                        model.Perform(cycle);
                    }
                }),
            });
        }
        return item;
    }

    private static MenuFlyoutItem Disabled(string text) => new() { Text = text, IsEnabled = false };
}

internal sealed class Command(Action action) : ICommand
{
    public event EventHandler? CanExecuteChanged
    {
        add { }
        remove { }
    }

    public bool CanExecute(object? parameter) => true;

    public void Execute(object? parameter) => action();
}
