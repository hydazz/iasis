using System.Collections.ObjectModel;
using Iasis.Agent;
using Iasis.Devices;
using Microsoft.UI.Dispatching;
using Microsoft.UI.Windowing;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Controls.Primitives;
using Microsoft.UI.Xaml.Data;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using Windows.Foundation;

namespace Iasis;

/// Every hub's ports in one list, with an inspector for the selected device.
public sealed partial class MainWindow : Window
{
    private static readonly Dictionary<DeviceId, PowerTimeline> Timelines = [];
    private readonly App app;
    private readonly AgentModel model;
    private readonly ObservableCollection<HubGroup> groups = [];
    private readonly DispatcherQueueTimer clock;
    private DeviceActions actions = new([]);
    private string? selectedHub;
    private CancellationTokenSource? prompting;
    private bool? appleDevicesInstalled;
    private string missing = "";
    private AppleDevicesNotice? appleDevicesNotice;

    public MainWindow(App app, AgentModel model, bool primary = true)
    {
        this.app = app;
        this.model = model;
        InitializeComponent();
        Inspector.TurnOn.Click += PowerOn_Click;
        Inspector.PowerOn.Click += PowerOn_Click;
        Inspector.PowerOff.Click += PowerOff_Click;
        Inspector.Policy.Apply = model.SetPowerPolicy;
        Inspector.Policy.ConfirmSupply = async () => await Dialogs.Show(new ContentDialog
        {
            Title = "Switch to Power Supply?",
            Content = "The wrong voltage can damage connected equipment.",
            PrimaryButtonText = "Apply",
            CloseButtonText = "Cancel",
            DefaultButton = ContentDialogButton.Close,
        }, this) == ContentDialogResult.Primary;
        Inspector.Timeline.Click += (_, _) => ShowTimeline();
        Mode.SelectionChanged += (_, _) => Render();
        ExtendsContentIntoTitleBar = true;
        SetTitleBar(AppTitleBar);
        Chrome.Decorate(this);
        WindowLayout.Place(this, 1024, 600, 920, 320);
        Ports.ItemsSource = new CollectionViewSource { IsSourceGrouped = true, Source = groups }.View;
        Make.BindDetails(Split, InspectorToggle, Ports);
        Split.RegisterPropertyChangedCallback(SplitView.IsPaneOpenProperty, (_, _) => FollowVoltage());
        var settings = new KeyboardAccelerator { Modifiers = Windows.System.VirtualKeyModifiers.Control, Key = (Windows.System.VirtualKey)188 };
        settings.Invoked += SettingsAccelerator;
        Root.KeyboardAccelerators.Add(settings);
        AppWindow.Closing += (_, args) =>
        {
            prompting?.Cancel();
            if (primary && !app.Quitting)
            {
                args.Cancel = true;
                HideWindow();
            }
        };
        Activated += (_, args) =>
        {
            if (args.WindowActivationState != WindowActivationState.Deactivated)
            {
                app.Front = this;
                appleDevicesInstalled = null;
                RenderAppleDevices();
            }
        };
        clock = DispatcherQueue.CreateTimer();
        clock.Interval = TimeSpan.FromSeconds(1);
        clock.Tick += (_, _) => Inspector.Tick(DateTimeOffset.Now);
        clock.Start();
        model.Changed += Render;
        Closed += (_, _) =>
        {
            prompting?.Cancel();
            clock.Stop();
            model.Changed -= Render;
            Inspector.Voltage.Follow(model, null);
            if (app.Front == this)
            {
                app.Front = null;
            }
        };
        Render();
    }

    public nint Handle => WinRT.Interop.WindowNative.GetWindowHandle(this);

    public bool IsShown => AppWindow.IsVisible;

    public void ShowWindow()
    {
        if (AppWindow.Presenter is OverlappedPresenter { State: OverlappedPresenterState.Minimized } presenter)
        {
            presenter.Restore();
        }
        AppWindow.Show();
        Render();
        Activate();
        Native.SetForegroundWindow(Handle);
        Native.RestartHidden(false);
    }

    public void HideWindow()
    {
        prompting?.Cancel();
        AppWindow.Hide();
        Render();
        Native.RestartHidden(true);
    }

    /// Selects one port alone and shows it.
    public void OpenDevice(DeviceId id)
    {
        ShowWindow();
        if (groups.SelectMany(group => group).FirstOrDefault(row => row.Id == id) is { } row)
        {
            Ports.SelectedItem = row;
            Ports.ScrollIntoView(row);
            Split.IsPaneOpen = true;
        }
    }

    /// Prepares the selection and asks for confirmation before erasing.
    public async void Begin(Operation operation, List<Selection>? hubs)
    {
        if (hubs is null || model.State is null || prompting is not null)
        {
            return;
        }
        ShowWindow();
        using var owner = prompting = new CancellationTokenSource();
        try
        {
            var prepared = await Prepare(hubs, operation, owner.Token);
            owner.Token.ThrowIfCancellationRequested();
            if (prepared is PreparedReply ready && operation == Operation.Revive)
            {
                await model.Send(new ReviveRequest(ready.Hubs, false));
            }
            else if (prepared is PlanReply plan && operation == Operation.Restore)
            {
                await ConfirmRestore(plan.Plan, owner.Token);
            }
        }
        catch (OperationCanceledException) when (owner.IsCancellationRequested) { }
        catch (Exception error)
        {
            if (!owner.IsCancellationRequested)
            {
                await model.Alert("Preparation Failed", error.Message);
            }
        }
        finally
        {
            prompting = null;
        }
    }

    private async Task ConfirmRestore(RestorePlan plan, CancellationToken token)
    {
        var confirmation = new RestoreConfirmation(plan);
        var latest = false;
        if (plan.Software is { } software)
        {
            var choice = await Dialogs.Show(new ContentDialog
            {
                Title = "Which software do you want to use?",
                Content = software.Message,
                PrimaryButtonText = software.Local,
                SecondaryButtonText = software.Latest,
                CloseButtonText = "Cancel",
                PrimaryButtonStyle = Theme.Style("WrappingDialogButton"),
                SecondaryButtonStyle = Theme.Style("WrappingDialogButton"),
            }, this, token);
            token.ThrowIfCancellationRequested();
            if (choice == ContentDialogResult.None)
            {
                return;
            }
            latest = choice == ContentDialogResult.Secondary;
        }
        var answer = await Dialogs.Show(new ContentDialog
        {
            Title = confirmation.Title,
            Content = RestoreConfirmation.Message,
            PrimaryButtonText = "Restore",
            CloseButtonText = "Cancel",
            DefaultButton = ContentDialogButton.Close,
        }, this, token);
        token.ThrowIfCancellationRequested();
        if (answer == ContentDialogResult.Primary)
        {
            await model.Send(confirmation.Request(latest));
        }
    }

    private async Task<Reply?> Prepare(List<Selection> hubs, Operation operation, CancellationToken owner)
    {
        using var cancel = CancellationTokenSource.CreateLinkedTokenSource(owner);
        var instruction = Message("");
        var dialog = new ContentDialog
        {
            Title = "Preparing Devices…",
            Content = new StackPanel
            {
                Spacing = 12,
                Children = { new ProgressBar { IsIndeterminate = true }, instruction },
            },
            CloseButtonText = "Cancel",
        };
        var complete = false;
        Task<Reply>? preparation = null;
        dialog.Closing += (_, _) =>
        {
            if (!complete)
            {
                cancel.Cancel();
            }
        };
        // The dialog must hold the slot and offer Cancel before Plan can move a device to recovery.
        dialog.Opened += (_, _) =>
        {
            if (!cancel.IsCancellationRequested)
            {
                preparation = Plan();
            }
        };
        await Dialogs.Show(dialog, this, owner);
        if (!complete)
        {
            cancel.Cancel();
        }
        try
        {
            var reply = preparation is null ? null : await preparation;
            return cancel.IsCancellationRequested ? null : reply;
        }
        catch (OperationCanceledException) when (cancel.IsCancellationRequested)
        {
            return null;
        }

        async Task<Reply> Plan()
        {
            try
            {
                return await model.Plan(hubs, operation, message => instruction.Text = message, cancel.Token);
            }
            finally
            {
                complete = true;
                if (!cancel.IsCancellationRequested)
                {
                    dialog.Hide();
                }
            }
        }
    }

    public void OpenHub(string serial)
    {
        ShowWindow();
        if (groups.Any(group => group.Serial == serial))
        {
            SelectHub(serial);
        }
    }

    private void SelectHub(string? serial)
    {
        selectedHub = serial;
        if (serial is not null)
        {
            Ports.SelectedItems.Clear();
            if (HubInspector.Tag as string != serial)
            {
                HubInspector.Tag = serial;
                HubInspector.Content = new HubDetails(this, model, serial);
                HubInspector.ChangeView(null, 0, null, true);
            }
            Split.IsPaneOpen = true;
        }
        else
        {
            HubInspector.Content = null;
            HubInspector.Tag = null;
        }
        foreach (var group in groups)
        {
            group.Select(group.Serial == serial);
        }
        RenderSelection();
    }

    private List<Device> Selected => groups.SelectMany(group => group)
        .Where(row => Ports.SelectedItems.Contains(row)).Select(row => row.Device).ToList();

    private bool ShowsPower => Mode.SelectedIndex == 1;

    private void NewWindow() => new MainWindow(app, model, primary: false).ShowWindow();

    private void NewWindow_Click(object sender, RoutedEventArgs args) => NewWindow();

    private void NewWindowAccelerator(KeyboardAccelerator sender, KeyboardAcceleratorInvokedEventArgs args)
    {
        args.Handled = true;
        NewWindow();
    }

    private void Render()
    {
        var state = model.State;
        var hubs = state?.HubDevices() ?? [];
        var updating = model.Updating;
        for (var index = 0; index < hubs.Count; index++)
        {
            var hub = hubs[index];
            var group = groups.Skip(index).FirstOrDefault(group => group.Serial == hub.Hub.Serial);
            if (group is null)
            {
                group = new HubGroup(hub.Hub.Serial) { OpenDetails = SelectHub };
                groups.Insert(index, group);
            }
            else if (groups.IndexOf(group) is var at && at != index)
            {
                groups.Move(at, index);
            }
            group.Update(hub, updating.Contains(hub.Hub.Serial), ShowsPower);
        }
        while (groups.Count > hubs.Count)
        {
            groups.RemoveAt(groups.Count - 1);
        }

        if (selectedHub is { } serial && groups.All(group => group.Serial != serial))
        {
            SelectHub(null);
        }

        Make.Collapse(EmptyState, state is not null && hubs.Count > 0);
        if (state is null)
        {
            Glyphs.Set(EmptyIcon, Glyphs.PowerOff);
            EmptyTitle.Text = "Agent Unavailable";
            EmptyMessage.Text = model.ConnectionProblem ?? "Connecting to the agent…";
        }
        else if (hubs.Count == 0)
        {
            Glyphs.Set(EmptyIcon, Glyphs.Unplugged);
            EmptyTitle.Text = "No Hubs Connected";
            EmptyMessage.Text = "";
        }

        RenderAppleDevices();
        RenderStatus(state);
        RenderSelection();
    }

    private void RenderStatus(AgentState? state)
    {
        var store = state?.Images;
        Make.Collapse(DownloadsButton, store?.Images.Any(image => !image.Ready) != true && model.Importing is null);
        var fraction = store?.Fetch?.Fraction() ?? model.Importing?.Fraction ?? 0;
        DownloadIcon.Data = ProgressGeometry(fraction);
        var transfer = store?.Fetch is { } fetch ? $"Downloading · {fetch.Percent()}%"
            : model.Importing is not null ? "Importing" : "Transfers";
        AutomationProperties.SetName(DownloadsButton, $"Restore Images, {transfer}");
        ToolTipService.SetToolTip(DownloadsButton, $"{transfer} · Open Restore Images");
    }

    /// A ring around a pie that fills as the download progresses.
    private static Geometry ProgressGeometry(double fraction)
    {
        var center = new Point(8, 8);
        var group = new GeometryGroup { FillRule = FillRule.EvenOdd };
        group.Children.Add(new EllipseGeometry { Center = center, RadiusX = 8, RadiusY = 8 });
        group.Children.Add(new EllipseGeometry { Center = center, RadiusX = 6.5, RadiusY = 6.5 });
        if (fraction >= 1)
        {
            group.Children.Add(new EllipseGeometry { Center = center, RadiusX = 5, RadiusY = 5 });
        }
        else if (fraction > 0)
        {
            var angle = fraction * 2 * Math.PI;
            var figure = new PathFigure { StartPoint = center, IsClosed = true, IsFilled = true };
            figure.Segments.Add(new LineSegment { Point = new Point(8, 3) });
            figure.Segments.Add(new ArcSegment
            {
                Point = new Point(8 + 5 * Math.Sin(angle), 8 - 5 * Math.Cos(angle)),
                Size = new Size(5, 5),
                SweepDirection = SweepDirection.Clockwise,
                IsLargeArc = fraction > 0.5,
            });
            var wedge = new PathGeometry();
            wedge.Figures.Add(figure);
            group.Children.Add(wedge);
        }
        return group;
    }

    private void RenderSelection()
    {
        var selected = Selected;
        actions = new DeviceActions(selected);
        var on = actions.PowerOn.Count > 0;
        var off = actions.PowerOff.Count > 0;
        Inspector.TurnOn.IsEnabled = on;
        Inspector.TurnOn.Content = actions.PowerOnTitle;
        Inspector.PowerOn.Content = actions.PowerOnTitle;
        Inspector.PowerOff.Content = actions.PowerOffTitle;
        Inspector.PowerOn.IsEnabled = on;
        Inspector.PowerOff.IsEnabled = off;
        var fault = selected is [{ Port.Fault: not null }];
        Make.Collapse(Inspector.PowerOn, !fault && (!ShowsPower || selected.All(d => d.Port.Enabled)));
        Make.Collapse(Inspector.PowerOff, !ShowsPower || selected.All(d => !d.Port.Enabled));
        Make.Collapse(Inspector, selectedHub is not null);
        Make.Collapse(HubInspector, selectedHub is null);
        Inspector.Show(selected, appleDevicesNotice, ShowsPower);
        FollowVoltage();
    }

    private void FollowVoltage() => Inspector.Voltage.Follow(model,
        IsShown && selectedHub is null && Split.IsPaneOpen && Selected is [var port] &&
        (ShowsPower || port.Indicator == PowerMark.Supply) ? port : null);

    private void RenderAppleDevices()
    {
        var state = model.State;
        var key = string.Join(",", state?.Missing.Select(prerequisite => prerequisite.Id) ?? []);
        if (key != missing)
        {
            missing = key;
            appleDevicesInstalled = null;
        }
        var needed = state?.Missing.Any(prerequisite => prerequisite.Id == AppleDevicesNotice.PrerequisiteId) == true;
        if (needed && appleDevicesInstalled is null)
        {
            appleDevicesInstalled = AppleDevices.Installed();
        }
        appleDevicesNotice = AppleDevicesNotice.For(state, appleDevicesInstalled == true);
        AppleDevicesBar.IsOpen = appleDevicesNotice is not null;
        if (appleDevicesNotice is { } notice)
        {
            AppleDevicesBar.Title = notice.Title;
            AppleDevicesBar.Message = notice.Message;
            AppleDevicesBar.Severity = notice.Warning ? InfoBarSeverity.Warning : InfoBarSeverity.Informational;
            AppleDevicesButton.Content = notice.Action;
        }
    }

    private void Ports_SelectionChanged(object sender, SelectionChangedEventArgs args)
    {
        if (selectedHub is not null && args.AddedItems.Count > 0)
        {
            SelectHub(null);
        }
        else
        {
            RenderSelection();
        }
    }

    private void ActionsMenu_Opening(object sender, object args)
    {
        ActionsMenu.Items.Clear();
        FillActions(ActionsMenu);
        if (ActionsMenu.Items.Count == 0)
        {
            ActionsMenu.Items.Add(new MenuFlyoutItem { Text = "No Actions Available", IsEnabled = false });
        }
    }

    /// Right-clicking an unselected row selects it alone. The menu lists only what the selection supports.
    private void Ports_ContextRequested(UIElement sender, ContextRequestedEventArgs args)
    {
        if ((args.OriginalSource as FrameworkElement)?.DataContext is not PortRow row)
        {
            return;
        }
        args.Handled = true;
        if (!Ports.SelectedItems.Contains(row))
        {
            Ports.SelectedItem = row;
        }
        var menu = new MenuFlyout();
        FillActions(menu);
        if (menu.Items.Count == 0)
        {
            return;
        }
        var target = Ports.ContainerFromItem(row) as FrameworkElement ?? Ports;
        if (args.TryGetPosition(target, out var point))
        {
            menu.ShowAt(target, new FlyoutShowOptions { Position = point });
        }
        else
        {
            menu.ShowAt(target);
        }
    }

    private void FillActions(MenuFlyout menu)
    {
        // Menu items capture the same requests used to name them. A watch update can arrive while the menu is open.
        var scope = actions;
        var selected = Selected;
        var restores = new List<MenuFlyoutItemBase>();
        if (scope.Restore is { } hubs)
        {
            restores.Add(Item(Counted(hubs, "Restore", "…"), Glyphs.Restore, () => Begin(Operation.Restore, hubs), "Ctrl+R"));
        }
        if (scope.Revive is { } revive)
        {
            restores.Add(Item(Counted(revive, "Revive"), Glyphs.Revive, () => Begin(Operation.Revive, revive)));
        }
        var devices = new List<MenuFlyoutItemBase>();
        if (scope.Dfu is { } dfu)
        {
            devices.Add(Item(Counted(dfu.Hubs, "Enter DFU", connector: " on"), Glyphs.Dfu, () => model.Perform(dfu), "Ctrl+Shift+D"));
        }
        if (scope.Restart is { } restart)
        {
            devices.Add(Item(Counted(restart.Hubs, "Restart"), Glyphs.Restart, () => model.Perform(restart), "Ctrl+Shift+R"));
        }
        var setups = new List<MenuFlyoutItemBase>();
        if (scope.AdvanceSetup is { } setup)
        {
            setups.Add(Item(Counted(setup.Hubs, "Advance Setup", connector: " on"), Glyphs.AdvanceSetup, () => model.Perform(setup)));
        }
        var power = new List<MenuFlyoutItemBase>();
        if (scope.PowerOn is { Count: > 0 } on)
        {
            power.Add(Item(scope.PowerOnTitle, Glyphs.Bolt, () => SwitchPower(on)));
        }
        if (scope.PowerCycle is { } powerCycle)
        {
            power.Add(Item("Cycle Power", Glyphs.Restart, () => model.Perform(powerCycle)));
        }
        if (scope.PowerOff is { Count: > 0 } off)
        {
            power.Add(Item(scope.PowerOffTitle, Glyphs.PowerOff, () => SwitchPower(off)));
        }
        var labels = new List<MenuFlyoutItemBase>();
        if (selected is [var labelled])
        {
            labels.Add(Item("Edit Port Label…", Glyphs.Label, () => EditLabel(labelled)));
        }
        var history = new List<MenuFlyoutItemBase>();
        if (selected is [{ Job: { } job }])
        {
            history.Add(Item("Show in Activity", Glyphs.Activity, () => app.ShowJob(job)));
        }
        foreach (var section in new[] { restores, devices, setups, power, labels, history }.Where(section => section.Count > 0))
        {
            if (menu.Items.Count > 0)
            {
                menu.Items.Add(new MenuFlyoutSeparator());
            }
            foreach (var item in section)
            {
                menu.Items.Add(item);
            }
        }

        string Counted(List<Selection> hubs, string command, string suffix = "", string connector = "")
        {
            var count = DeviceActions.Count(hubs);
            return count == 1 && selected.Count == 1 ? $"{command}{suffix}"
                : $"{command}{connector} {count} {(count == 1 ? "Device" : "Devices")}{suffix}";
        }
    }

    private static MenuFlyoutItem Item(string text, string glyph, Action action, string? shortcut = null)
    {
        var item = new MenuFlyoutItem { Text = text, Icon = Make.Icon(glyph, 16, null), KeyboardAcceleratorTextOverride = shortcut ?? "" };
        item.Click += (_, _) => action();
        return item;
    }

    private static TextBlock Message(string text) =>
        new() { Text = text, TextWrapping = TextWrapping.Wrap, IsTextSelectionEnabled = true };

    private void PowerOn_Click(object sender, RoutedEventArgs args) => SwitchPower(actions.PowerOn);

    private void PowerOff_Click(object sender, RoutedEventArgs args) => SwitchPower(actions.PowerOff);

    private async void EditLabel(Device device)
    {
        var label = new TextBox { Text = device.Port.Label ?? "" };
        AutomationProperties.SetName(label, "Label");
        Make.LimitToHubText(label);
        label.SelectAll();
        var answer = await Dialogs.Show(new ContentDialog
        {
            Title = $"Label for Port {device.Port.Number}",
            Content = label,
            PrimaryButtonText = "Save",
            CloseButtonText = "Cancel",
            DefaultButton = ContentDialogButton.Primary,
        }, this);
        if (answer == ContentDialogResult.Primary)
        {
            model.Perform(new SetPortLabelRequest(device.Id.Hub, device.Port.Number, label.Text));
        }
    }

    private void ShowTimeline()
    {
        if (Selected is not [var device])
        {
            return;
        }
        var id = device.Id;
        if (!Timelines.TryGetValue(id, out var window))
        {
            Timelines[id] = window = new PowerTimeline(model, device);
            window.Closed += (_, _) => Timelines.Remove(id);
        }
        window.Activate();
    }

    private async void SwitchPower(List<PowerRequest> requests)
    {
        foreach (var request in requests)
        {
            if (!await model.Send(request))
            {
                return;
            }
        }
    }

    private void RestoreAccelerator(KeyboardAccelerator sender, KeyboardAcceleratorInvokedEventArgs args)
    {
        args.Handled = true;
        if (actions.Restore is { } hubs)
        {
            Begin(Operation.Restore, hubs);
        }
    }

    private void DfuAccelerator(KeyboardAccelerator sender, KeyboardAcceleratorInvokedEventArgs args)
    {
        args.Handled = true;
        model.Perform(actions.Dfu);
    }

    private void RestartAccelerator(KeyboardAccelerator sender, KeyboardAcceleratorInvokedEventArgs args)
    {
        args.Handled = true;
        model.Perform(actions.Restart);
    }

    private void SettingsAccelerator(KeyboardAccelerator sender, KeyboardAcceleratorInvokedEventArgs args)
    {
        args.Handled = true;
        app.ShowSettings();
    }

    private void Activity_Click(object sender, RoutedEventArgs args) => app.ShowActivity();

    private void Settings_Click(object sender, RoutedEventArgs args) => app.ShowSettings();

    private void Lights_Click(object sender, RoutedEventArgs args) => app.ShowLights();

    private void AppleDevices_Click(object sender, RoutedEventArgs args)
    {
        if (appleDevicesNotice is { } notice)
        {
            AppleDevices.Open(notice);
        }
    }

    private void Images_Click(object sender, RoutedEventArgs args) => app.ShowImages();

    private async void Report_Click(object sender, RoutedEventArgs args)
    {
        if (await Pickers.Save(this, $"Iasis Diagnostic Report {DateTime.Now:yyyy-MM-dd}", "Log File", ".log") is { } file)
        {
            await model.SaveReport(file);
        }
    }

    private async void About_Click(object sender, RoutedEventArgs args)
    {
        // Publishing gathers them; a development build has none.
        var notices = Path.Combine(AppContext.BaseDirectory, "Notices");
        var content = new StackPanel { Spacing = 8, Children = { new TextBlock { Text = $"Version {App.Version}" } } };
        if (Directory.Exists(notices))
        {
            var link = new HyperlinkButton { Content = "Third-Party Notices", Padding = new Thickness(0) };
            link.Click += (_, _) => System.Diagnostics.Process.Start("explorer.exe", $"\"{notices}\"");
            content.Children.Add(link);
        }
        await Dialogs.Show(new ContentDialog
        {
            Title = "About Iasis",
            Content = content,
            CloseButtonText = "OK",
            DefaultButton = ContentDialogButton.Close,
        }, this);
    }
}
