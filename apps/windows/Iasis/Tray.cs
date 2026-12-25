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
        model.Changed += Render;
        Render();
    }

    public void Dispose()
    {
        model.Changed -= Render;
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
        icon.ContextFlyout = Menu(state);
    }

    private MenuFlyout Menu(AgentState? state)
    {
        var menu = new MenuFlyout();
        var hubs = state?.HubDevices() ?? [];
        if (hubs.Count == 0)
        {
            menu.Items.Add(Disabled(state is null ? "Agent Not Running" : "No Hubs Connected"));
            menu.Items.Add(new MenuFlyoutSeparator());
        }
        var updating = model.Updating;
        foreach (var hub in hubs)
        {
            menu.Items.Add(Disabled(hub.Hub.Title));
            var devices = hub.Devices.Where(device => device.AppearsInTrayMenu).ToList();
            if (hub.Hub.TrayMessage() is { } notice)
            {
                menu.Items.Add(Disabled(notice));
            }
            else if (hub.Hub.Update?.Required == true)
            {
                var serial = hub.Hub.Serial;
                menu.Items.Add(new MenuFlyoutItem
                {
                    Text = "Update IasisOS",
                    IsEnabled = !updating.Contains(serial),
                    Command = new Command(() => model.UpdateFirmware(serial)),
                });
                if (!updating.Contains(serial))
                {
                    menu.Items.Add(Disabled(HubDetails.UpdateWarning));
                }
            }
            else if (devices.Count == 0)
            {
                menu.Items.Add(Disabled("No Devices"));
            }
            foreach (var device in devices)
            {
                menu.Items.Add(DeviceMenu(device));
            }
            menu.Items.Add(new MenuFlyoutSeparator());
        }
        if (state?.Images.Fetch is { } fetch)
        {
            menu.Items.Add(Disabled($"Downloading {state.Images.Fetching()?.Title() ?? fetch.Version}\t{fetch.Percent()}%"));
            menu.Items.Add(new MenuFlyoutSeparator());
        }
        menu.Items.Add(new MenuFlyoutItem { Text = "Open Iasis", Command = new Command(main.ShowWindow) });
        menu.Items.Add(new MenuFlyoutItem { Text = "Activity", Command = new Command(app.ShowActivity) });
        menu.Items.Add(new MenuFlyoutItem { Text = "Settings", Command = new Command(app.ShowSettings) });
        menu.Items.Add(new MenuFlyoutSeparator());
        menu.Items.Add(new MenuFlyoutItem { Text = "Quit", Command = new Command(app.Quit) });
        return menu;
    }

    private MenuFlyoutSubItem DeviceMenu(Device device)
    {
        var item = new MenuFlyoutSubItem { Text = device.TrayLabel };
        var actions = new DeviceActions([device]);
        item.Items.Add(new MenuFlyoutItem { Text = "Open Device", Command = new Command(() => main.OpenDevice(device.Id)) });
        item.Items.Add(new MenuFlyoutSeparator());
        item.Items.Add(Action("Restore…", actions.Restore is not null, device, live => main.Begin(Operation.Restore, live.Restore)));
        item.Items.Add(Action("Revive", actions.Revive is not null, device, live => main.Begin(Operation.Revive, live.Revive)));
        item.Items.Add(new MenuFlyoutSeparator());
        item.Items.Add(Action("Enter DFU", actions.Dfu is not null, device, live => model.Perform(live.Dfu)));
        item.Items.Add(Action("Restart", actions.Restart is not null, device, live => model.Perform(live.Restart)));
        item.Items.Add(new MenuFlyoutSeparator());
        item.Items.Add(Action("Advance Setup", actions.AdvanceSetup is not null, device, live => model.Perform(live.AdvanceSetup)));
        return item;
    }

    /// Acts on the attachment the menu showed, if it is still there.
    private MenuFlyoutItem Action(string text, bool enabled, Device device, Action<DeviceActions> act) => new()
    {
        Text = text,
        IsEnabled = enabled,
        Command = new Command(() =>
        {
            if (device.Follow(model.State?.Devices().FirstOrDefault(current => current.Id == device.Id)) is { } live)
            {
                act(new DeviceActions([live]));
            }
        }),
    };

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
