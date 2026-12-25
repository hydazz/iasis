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
    private ActiveRestores restores = new([]);
    private readonly Dictionary<string, ImageCard> downloads = [];
    private readonly DetailsPane details;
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
        Inspector.Policy.Apply = SetPolicy;
        Inspector.Policy.ConfirmSupply = ConfirmSupply;
        Inspector.Timeline.Click += (_, _) => ShowTimeline();
        Mode.SelectionChanged += (_, _) => Render();
        ExtendsContentIntoTitleBar = true;
        SetTitleBar(AppTitleBar);
        Chrome.Decorate(this);
        WindowLayout.Place(this, 960, 600, 420, 300);
        Ports.ItemsSource = new CollectionViewSource { IsSourceGrouped = true, Source = groups }.View;
        details = new DetailsPane(Root, Split, InspectorToggle, OverlayBase, Ports, 640, true);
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
        clock.Tick += (_, _) => Tick(DateTimeOffset.Now);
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
            details.Open();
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

    private async void ShowHubDetails(string serial)
    {
        var details = new HubDetails(model, serial);
        var dialog = new ContentDialog
        {
            Title = groups.First(group => group.Serial == serial).Title,
            Content = new ScrollViewer { Content = details },
            CloseButtonText = "Close",
        };
        details.Gone += dialog.Hide;
        await Dialogs.Show(dialog, this);
    }

    private List<Device> Selected => Ports.SelectedItems.OfType<PortRow>().Select(row => row.Device).ToList();

    private bool ShowsPower => Mode.SelectedIndex == 1;

    private DeviceActions Actions => new(Selected);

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
                group = new HubGroup(hub.Hub.Serial) { UpdateFirmware = model.UpdateFirmware, OpenDetails = ShowHubDetails };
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

        Make.Collapse(EmptyState, state is not null && hubs.Count > 0);
        if (state is null)
        {
            EmptyIcon.Glyph = Glyphs.Agent;
            EmptyTitle.Text = "Agent Unavailable";
            EmptyMessage.Text = model.ConnectionProblem ?? "Connecting to the Iasis agent…";
        }
        else if (hubs.Count == 0)
        {
            EmptyIcon.Glyph = Glyphs.Usb;
            EmptyTitle.Text = "No Hubs Connected";
            EmptyMessage.Text = "";
        }

        RenderAppleDevices();
        RenderStatus(state);
        RenderSelection();
    }

    private void RenderStatus(AgentState? state)
    {
        restores = new ActiveRestores(state?.Devices() ?? []);
        var store = state?.Images;
        var pending = store?.Images.Where(i => !i.Ready).ToList() ?? [];
        Make.Collapse(DownloadsButton, pending.Count == 0);
        DownloadIcon.Data = ProgressGeometry(store?.Fetch?.Fraction() ?? 0);
        foreach (var gone in downloads.Keys.Except(pending.Select(i => i.Id)).ToList())
        {
            Downloads.Children.Remove(downloads[gone].Card);
            downloads.Remove(gone);
        }
        foreach (var image in pending)
        {
            if (!downloads.TryGetValue(image.Id, out var card))
            {
                downloads[image.Id] = card = new ImageCard(model);
                Downloads.Children.Add(card.Card);
            }
            card.Show(image, store?.Fetch);
        }
        Tick(DateTimeOffset.Now);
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
        var actions = new DeviceActions(selected);
        RestoreItem.IsEnabled = actions.Restore is not null;
        ReviveItem.IsEnabled = actions.Revive is not null;
        DfuItem.IsEnabled = actions.Dfu is not null;
        RestartItem.IsEnabled = actions.Restart is not null;
        AdvanceSetupItem.IsEnabled = actions.AdvanceSetup is not null;
        var on = selected.PowerRequests(true).Count;
        var off = selected.PowerRequests(false).Count;
        PowerOnItem.Text = selected.RetriesPower() ? "Retry Power" : on == 1 ? "Turn Port On" : "Turn Ports On";
        PowerOffItem.Text = off == 1 ? "Turn Port Off" : "Turn Ports Off";
        Make.Collapse(PowerOnItem, on == 0);
        Make.Collapse(PowerOffItem, off == 0);
        Make.Collapse(PowerCycleItem, actions.PowerCycle is null);
        Make.Collapse(PowerSeparator, on == 0 && off == 0);
        Inspector.TurnOn.IsEnabled = on > 0;
        LabelItem.IsEnabled = selected.Count == 1;
        ShowJobItem.IsEnabled = selected is [{ Job: not null }];
        Inspector.Show(selected, appleDevicesNotice, ShowsPower);
        Inspector.Voltage.Follow(model, IsShown && ShowsPower && selected is [var device] ? device : null);
    }

    private void Tick(DateTimeOffset now)
    {
        AppTitleBar.Subtitle = restores.Subtitle(now);
        if (model.State?.Images.Fetch is { } fetch && downloads.TryGetValue(fetch.Id, out var card))
        {
            card.Tick(fetch, now);
        }
        Inspector.Tick(now);
    }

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

    private void Ports_SelectionChanged(object sender, SelectionChangedEventArgs args) => RenderSelection();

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
        var actions = Actions;
        var menu = new MenuFlyout();
        var restores = new List<MenuFlyoutItemBase>();
        if (actions.Restore is { } hubs)
        {
            restores.Add(Item("Restore…", Glyphs.Restore, () => Begin(Operation.Restore, hubs)));
        }
        if (actions.Revive is { } revive)
        {
            restores.Add(Item("Revive", Glyphs.Revive, () => Begin(Operation.Revive, revive)));
        }
        var devices = new List<MenuFlyoutItemBase>();
        if (actions.Dfu is { } dfu)
        {
            devices.Add(Item("Enter DFU", Glyphs.Dfu, () => model.Perform(dfu)));
        }
        if (actions.Restart is { } restart)
        {
            devices.Add(Item("Restart", Glyphs.Restart, () => model.Perform(restart)));
        }
        var setups = new List<MenuFlyoutItemBase>();
        if (actions.AdvanceSetup is { } setup)
        {
            setups.Add(Item("Advance Setup", Glyphs.AdvanceSetup, () => model.Perform(setup)));
        }
        var power = new List<MenuFlyoutItemBase>();
        if (PowerOnItem.Visibility == Visibility.Visible)
        {
            power.Add(Item(PowerOnItem.Text, Glyphs.Bolt, () => SwitchPower(true)));
        }
        if (actions.PowerCycle is { } powerCycle)
        {
            power.Add(Item("Cycle Power", Glyphs.Restart, () => model.Perform(powerCycle)));
        }
        if (PowerOffItem.Visibility == Visibility.Visible)
        {
            power.Add(Item(PowerOffItem.Text, Glyphs.Bolt, () => SwitchPower(false)));
        }
        var labels = new List<MenuFlyoutItemBase>();
        if (Selected is [var labelled])
        {
            labels.Add(Item("Edit Port Label…", Glyphs.Label, () => EditLabel(labelled)));
        }
        var history = new List<MenuFlyoutItemBase>();
        if (Selected is [{ Job: { } job }])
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

    private static MenuFlyoutItem Item(string text, string glyph, Action action)
    {
        var item = new MenuFlyoutItem { Text = text, Icon = new FontIcon { Glyph = glyph } };
        item.Click += (_, _) => action();
        return item;
    }

    private static TextBlock Message(string text) =>
        new() { Text = text, TextWrapping = TextWrapping.Wrap, IsTextSelectionEnabled = true };

    private void Restore_Click(object sender, RoutedEventArgs args) => Begin(Operation.Restore, Actions.Restore);

    private void Revive_Click(object sender, RoutedEventArgs args) => Begin(Operation.Revive, Actions.Revive);

    private void Dfu_Click(object sender, RoutedEventArgs args) => model.Perform(Actions.Dfu);

    private void Restart_Click(object sender, RoutedEventArgs args) => model.Perform(Actions.Restart);

    private void AdvanceSetup_Click(object sender, RoutedEventArgs args) => model.Perform(Actions.AdvanceSetup);

    private void PowerOn_Click(object sender, RoutedEventArgs args) => SwitchPower(true);

    private void PowerCycle_Click(object sender, RoutedEventArgs args) => model.Perform(Actions.PowerCycle);

    private void PowerOff_Click(object sender, RoutedEventArgs args) => SwitchPower(false);

    private void Label_Click(object sender, RoutedEventArgs args)
    {
        if (Selected is [var device])
        {
            EditLabel(device);
        }
    }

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

    private async Task<bool> ConfirmSupply() => await Dialogs.Show(new ContentDialog
    {
        Title = "Switch to Power Supply?",
        Content = Message("The wrong voltage can damage connected equipment."),
        PrimaryButtonText = "Switch",
        CloseButtonText = "Cancel",
        DefaultButton = ContentDialogButton.Close,
    }, this) == ContentDialogResult.Primary;

    private async void SetPolicy(PowerPolicy policy)
    {
        foreach (var hub in Selected.GroupBy(device => device.Id.Hub).ToList())
        {
            if (!await model.Send(new SetPowerPolicyRequest(hub.Key, hub.Select(device => device.Port.Number).ToList(), policy)))
            {
                return;
            }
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

    private async void SwitchPower(bool on)
    {
        foreach (var request in Selected.PowerRequests(on))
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
        if (Actions.Restore is { } hubs)
        {
            Begin(Operation.Restore, hubs);
        }
    }

    private void DfuAccelerator(KeyboardAccelerator sender, KeyboardAcceleratorInvokedEventArgs args)
    {
        args.Handled = true;
        model.Perform(Actions.Dfu);
    }

    private void RestartAccelerator(KeyboardAccelerator sender, KeyboardAcceleratorInvokedEventArgs args)
    {
        args.Handled = true;
        model.Perform(Actions.Restart);
    }

    private void SettingsAccelerator(KeyboardAccelerator sender, KeyboardAcceleratorInvokedEventArgs args)
    {
        args.Handled = true;
        app.ShowSettings();
    }

    private void ShowJob_Click(object sender, RoutedEventArgs args)
    {
        if (Selected is [{ Job: { } job }])
        {
            app.ShowJob(job);
        }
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

    private async void AddImage_Click(object sender, RoutedEventArgs args)
    {
        if (await Pickers.OpenImage(this) is { } file)
        {
            await model.ImportImage(file);
        }
    }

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
