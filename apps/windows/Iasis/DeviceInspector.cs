using Iasis.Agent;
using Iasis.Devices;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;

namespace Iasis;

/// The selected device: what it is, what is happening to it and how it is connected.
public sealed partial class DeviceInspector : UserControl
{
    private readonly ScrollViewer scroller = new() { HorizontalScrollMode = ScrollMode.Disabled };
    private readonly StackPanel device = new() { Spacing = 12, Padding = new Thickness(16, 12, 16, 16) };
    private readonly StackPanel empty = new()
    {
        HorizontalAlignment = HorizontalAlignment.Center,
        VerticalAlignment = VerticalAlignment.Center,
        Spacing = 4,
        Padding = new Thickness(16),
    };
    private readonly TextBlock emptyTitle = Make.Text("No Selection", "Secondary");
    private readonly TextBlock emptyTime = Make.Text("", "Secondary");

    private readonly KindIcon kind = new() { Glyph = Glyphs.Unknown, Size = 28 };
    private readonly TextBlock name = Make.Text("", "BodyStrongTextBlockStyle");
    private readonly TextBlock model = Make.Text("", "Secondary");

    private readonly Border statusCard = Card();
    private readonly TextBlock attention = new() { TextWrapping = TextWrapping.Wrap, IsTextSelectionEnabled = true };
    private readonly TextBlock attentionDetail = new()
    {
        TextWrapping = TextWrapping.Wrap,
        IsTextSelectionEnabled = true,
        Style = Theme.Style("CaptionSecondary"),
    };
    private readonly Button windowsUpdate = new() { Content = "Check Windows Update" };
    private readonly StepList steps = new();
    private readonly MarkView activityMark = new();
    private readonly TextBlock activity = Make.Text();
    private readonly StackPanel activityRow;
    private readonly TextBlock needs = new() { TextWrapping = TextWrapping.Wrap };
    private readonly StackPanel needsRow;
    private readonly Button appleDevices = new();
    private readonly HyperlinkButton getPrerequisite = new() { Padding = new Thickness(0) };

    private readonly Border identityCard = Card();
    private readonly FactRow state = new("State");
    private readonly FactRow system = new("");
    private readonly FactRow serial = new("Serial Number");
    private readonly FactRow ecid = new("ECID");

    private readonly FactRow port = new("Port");
    private readonly FactRow usb = new("USB");
    private readonly FactRow power = new("Power");

    private DeviceId? shown;
    private AppleDevicesNotice? appleDevicesNotice;

    public DeviceInspector()
    {
        empty.Children.Add(emptyTitle);
        empty.Children.Add(emptyTime);
        emptyTitle.HorizontalAlignment = HorizontalAlignment.Center;
        emptyTime.HorizontalAlignment = HorizontalAlignment.Center;

        var header = new Grid { ColumnSpacing = 10, Margin = new Thickness(0, 4, 0, 4) };
        header.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(36) });
        header.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        var titles = new StackPanel { VerticalAlignment = VerticalAlignment.Center, Children = { name, model } };
        Grid.SetColumn(titles, 1);
        header.Children.Add(kind);
        header.Children.Add(titles);
        device.Children.Add(header);

        activityRow = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 8, Children = { activityMark, activity } };
        needsRow = new StackPanel
        {
            Spacing = 6,
            Children =
            {
                new Grid
                {
                    ColumnSpacing = 8,
                    ColumnDefinitions = { new ColumnDefinition { Width = GridLength.Auto }, new ColumnDefinition() },
                    Children = { Make.Icon(Glyphs.Warning, 14, "IconCaution"), Column(needs, 1) },
                },
                appleDevices,
                getPrerequisite,
            },
        };
        windowsUpdate.Click += async (_, _) => await Windows.System.Launcher.LaunchUriAsync(new Uri("ms-settings:windowsupdate"));
        appleDevices.Click += (_, _) =>
        {
            if (appleDevicesNotice is { } notice)
            {
                AppleDevices.Open(notice);
            }
        };
        getPrerequisite.Click += async (_, _) =>
        {
            if (getPrerequisite.Tag is Uri link)
            {
                await Windows.System.Launcher.LaunchUriAsync(link);
            }
        };
        statusCard.Child = new StackPanel
        {
            Spacing = 12,
            Children =
            {
                new StackPanel { Spacing = 4, Children = { attention, attentionDetail, windowsUpdate } },
                steps,
                activityRow,
                needsRow,
            },
        };
        windowsUpdate.Margin = new Thickness(0, 6, 0, 0);
        device.Children.Add(statusCard);

        identityCard.Child = new StackPanel { Spacing = 8, Children = { state, system, serial, ecid } };
        device.Children.Add(identityCard);

        var connection = Card();
        connection.Child = new StackPanel { Spacing = 8, Children = { port, usb, power } };
        device.Children.Add(connection);

        scroller.Content = device;
        Content = new Grid { Children = { scroller, empty } };
        Show(null, 0, null, null);
    }

    /// Shows one device, or the selection count with the batch's time remaining.
    public void Show(Device? selected, int count, ActiveRestores? restores, AppleDevicesNotice? notice)
    {
        Make.Collapse(scroller, selected is null);
        Make.Collapse(empty, selected is not null);
        if (selected is not { } device)
        {
            shown = null;
            emptyTitle.Text = count > 1 ? $"{count} Ports Selected" : "No Selection";
            emptyTime.Tag = count > 1 ? restores?.Estimate : null;
            Tick(DateTimeOffset.Now);
            return;
        }
        if (shown != device.Id)
        {
            shown = device.Id;
            scroller.ChangeView(null, 0, null, true);
        }
        appleDevicesNotice = notice;

        kind.Glyph = Glyphs.Kind(device.Port.Kind);
        name.Text = device.Name;
        ToolTipService.SetToolTip(name, device.Name);
        model.Text = device.Port.Model ?? "";
        Make.Collapse(model, device.Port.Model is null);

        var note = device.Attention;
        if (device.Port.Status is PortStatus.Finished(_, Outcome.Succeeded) && device.Run?.NoChanges() == true)
        {
            note = new Note("No changes were needed.");
        }
        Make.Collapse(attention, note is null);
        attention.Text = note?.Text ?? "";
        attention.Style = note?.Alert == true ? Theme.Style("Critical") : null;
        Make.Collapse(attentionDetail, note?.Detail is null);
        attentionDetail.Text = note?.Detail ?? "";
        Make.Collapse(windowsUpdate, note != Note.WaitingForDriver);

        Make.Collapse(steps, device.Run is null);
        if (device.Run is { } run)
        {
            steps.Show(run.Steps, device.Port.Awaiting is not null);
        }
        var showsActivity = device.Run is null && device.Activity is not null;
        Make.Collapse(activityRow, !showsActivity);
        activityMark.Mark = device.Mark;
        activityMark.Activity = device.Activity ?? "";
        activity.Text = device.Activity ?? "";

        Make.Collapse(needsRow, device.Needs is null);
        needs.Text = device.Needs is { } prerequisite ? AppleDevicesNotice.Reason(prerequisite, notice) : "";
        var apple = device.Needs?.Id == AppleDevicesNotice.PrerequisiteId && notice is not null;
        Make.Collapse(appleDevices, !apple);
        appleDevices.Content = notice?.Action ?? "";
        var link = device.Needs?.Url is { } url && Uri.TryCreate(url, UriKind.Absolute, out var parsed) ? parsed : null;
        Make.Collapse(getPrerequisite, apple || link is null);
        getPrerequisite.Content = $"Get {device.Needs?.Name}";
        getPrerequisite.Tag = link;

        Make.Collapse(statusCard, note is null && device.Run is null && device.Activity is null && device.Needs is null);

        Make.Collapse(identityCard, !device.HasIdentity);
        Make.Collapse(state, device.State is null);
        state.Value = device.State ?? "";
        Make.Collapse(system, device.Port.System is null);
        if (device.Port.System is { } version)
        {
            system.Label.Text = version.Os;
            system.Value = $"{version.Version} ({version.Build})";
        }
        Make.Collapse(serial, device.Port.Serial is null);
        serial.Value = device.Port.Serial ?? "";
        Make.Collapse(ecid, device.Ecid is null);
        ecid.Value = device.Ecid ?? "";

        port.Value = $"{device.HubTitle} · {device.Port.Number}";
        var connection = device.Usb;
        Make.Collapse(usb, connection is null);
        usb.Value = connection ?? "";
        Make.Collapse(power, device.Port.Power is null);
        power.Value = device.Port.Power?.Reading() ?? "";
    }

    public void Tick(DateTimeOffset now)
    {
        steps.Tick(now);
        var remaining = (emptyTime.Tag as TimeEstimate)?.Remaining(now);
        emptyTime.Text = remaining ?? "";
        Make.Collapse(emptyTime, remaining is null);
    }

    private static Border Card() => new() { Style = Theme.Style("Card") };

    private static FrameworkElement Column(FrameworkElement element, int column)
    {
        Grid.SetColumn(element, column);
        return element;
    }
}
