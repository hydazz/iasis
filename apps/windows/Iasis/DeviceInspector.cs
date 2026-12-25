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
    public Button TurnOn { get; } = new()
    {
        HorizontalAlignment = HorizontalAlignment.Center,
        Margin = new Thickness(0, 6, 0, 0),
    };
    public Button PowerOn { get; } = new();
    public Button PowerOff { get; } = new();
    public Button CyclePower { get; } = new() { Content = "Cycle Power" };

    private readonly Grid header = new() { ColumnSpacing = 10, Margin = new Thickness(0, 4, 0, 4) };
    private readonly KindIcon kind = new() { Glyph = Glyphs.Unknown, Size = 28 };
    private readonly TextBlock name = Make.Text("", "BodyStrongTextBlockStyle");
    private readonly TextBlock model = Make.Text("", "Secondary");

    private readonly Border statusCard = Card();
    private readonly FontIcon hint = Make.Icon(Glyphs.Info);
    private readonly TextBlock attention = new() { TextWrapping = TextWrapping.Wrap, IsTextSelectionEnabled = true };
    private readonly Grid attentionRow;
    private readonly Button windowsUpdate = new() { Content = "Check Windows Update" };
    private readonly StackPanel operations = new() { Spacing = 8 };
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
    private readonly FactRow usbId = new("USB ID");
    private readonly FactRow serial = new("Serial Number");
    private readonly FactRow ecid = new("ECID");

    private readonly FactRow port = new("Port");
    private readonly FactRow label = new("Label");
    private readonly FactRow usb = new("USB");
    private readonly FactRow partner = new("PD Partner");
    private readonly FactRow orientation = new("Orientation");
    public VoltageRow Voltage { get; } = new();
    private readonly FactRow feed = new("Feed");
    private readonly FactRow power = new("Power");
    private readonly FactRow output = new("Output");
    private readonly FactRow reserved = new("Reserved");
    private readonly Border connectionCard = Card();

    private readonly FactRow cableType = new("Type");
    private readonly FactRow cableCurrent = new("Current");
    private readonly FactRow cableUsb = new("USB");
    private readonly Border cableCard = Card();

    private readonly Border policyCard = Card();
    public PolicyEditor Policy { get; } = new();
    public Button Timeline { get; } = new() { Content = "Power Timeline" };

    private readonly Border connectedCard = Card();
    private readonly StackPanel connected = new() { Spacing = 8 };

    private DeviceId? shown;
    private AppleDevicesNotice? appleDevicesNotice;

    public DeviceInspector()
    {
        empty.Children.Add(emptyTitle);
        empty.Children.Add(TurnOn);
        empty.Children.Add(emptyTime);
        emptyTitle.HorizontalAlignment = HorizontalAlignment.Center;
        emptyTime.HorizontalAlignment = HorizontalAlignment.Center;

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
        hint.VerticalAlignment = VerticalAlignment.Top;
        hint.Margin = new Thickness(0, 2, 0, 0);
        attentionRow = new Grid
        {
            ColumnSpacing = 8,
            ColumnDefinitions = { new ColumnDefinition { Width = GridLength.Auto }, new ColumnDefinition() },
            Children = { hint, Column(new StackPanel { Spacing = 4, Children = { attention, windowsUpdate } }, 1) },
        };
        statusCard.Child = new StackPanel
        {
            Spacing = 12,
            Children =
            {
                attentionRow,
                operations,
                activityRow,
                needsRow,
            },
        };
        windowsUpdate.Margin = new Thickness(0, 6, 0, 0);
        device.Children.Add(statusCard);

        identityCard.Child = new StackPanel { Spacing = 8, Children = { state, system, usbId, serial, ecid } };
        device.Children.Add(identityCard);

        connectionCard.Child = new StackPanel { Spacing = 8, Children = { port, label, usb, partner, orientation, feed, Voltage, power, output, reserved } };
        device.Children.Add(connectionCard);
        device.Children.Add(PowerOn);
        device.Children.Add(PowerOff);
        device.Children.Add(CyclePower);

        cableCard.Child = new StackPanel { Spacing = 8, Children = { Make.Text("Cable Details", "BodyStrongTextBlockStyle"), cableType, cableCurrent, cableUsb } };
        device.Children.Add(cableCard);

        policyCard.Child = Policy;
        device.Children.Add(policyCard);
        device.Children.Add(Timeline);

        connectedCard.Child = new StackPanel { Spacing = 8, Children = { Make.Text("Connected Devices", "BodyStrongTextBlockStyle"), connected } };
        device.Children.Add(connectedCard);

        scroller.Content = device;
        Content = new Grid { Children = { scroller, empty } };
        Show([], null, false);
    }

    public void Show(IReadOnlyList<Device> selected, AppleDevicesNotice? notice, bool showsPower)
    {
        Make.Collapse(policyCard, !showsPower);
        Make.Collapse(Voltage, !showsPower);
        Make.Collapse(Timeline, !showsPower || selected.Count != 1);
        Policy.Show(showsPower ? selected : []);
        if (showsPower && selected.Count > 1)
        {
            ShowSelection(selected.Count);
            return;
        }
        Make.Collapse(connectionCard, false);
        Make.Collapse(kind, false);
        var off = !showsPower && selected is [{ Port: { Enabled: false, Fault: null } }];
        var device = !off && selected is [var single] && (showsPower || single.Port.Status is not PortStatus.Empty) ? single : null;
        Make.Collapse(emptyTitle, off);
        Make.Collapse(TurnOn, !off);
        Make.Collapse(scroller, device is null);
        Make.Collapse(empty, device is not null);
        if (device is null)
        {
            shown = null;
            emptyTitle.Text = selected.Count switch
            {
                0 => "No Selection",
                1 => "No Device Connected",
                _ => $"{selected.Count} Ports Selected",
            };
            emptyTime.Tag = selected.Count > 1 ? new ActiveRestores(selected).Estimate : null;
            Tick(DateTimeOffset.Now);
            return;
        }
        if (shown != device.Id)
        {
            shown = device.Id;
            scroller.ChangeView(null, 0, null, true);
        }
        appleDevicesNotice = notice;

        Make.Collapse(header, device.Name is null);
        kind.Glyph = Glyphs.Kind(device.Port.Kind);
        name.Text = device.Name ?? "";
        ToolTipService.SetToolTip(name, device.Name);
        model.Text = device.Port.Model ?? "";
        Make.Collapse(model, device.Port.Model is null);

        var note = device.Note;
        Make.Collapse(attentionRow, note is null);
        hint.Glyph = note?.Alert == true ? Glyphs.Warning : Glyphs.Info;
        hint.Style = Theme.Style(note?.Alert == true ? "IconCritical" : "IconSecondary");
        attention.Text = note?.Detail ?? note?.Text ?? "";
        Make.Collapse(windowsUpdate, note != Note.WaitingForDriver);

        var results = device.Port.Operations;
        Make.Collapse(operations, results.Count == 0);
        while (operations.Children.Count > results.Count)
        {
            operations.Children.RemoveAt(operations.Children.Count - 1);
        }
        for (var i = 0; i < results.Count; i++)
        {
            if (i == operations.Children.Count)
            {
                operations.Children.Add(new InspectorOperation());
            }
            ((InspectorOperation)operations.Children[i]).Show(results[i], device);
        }
        // A running operation shows its own restart.
        var showsActivity = device.Activity is not null && (results.Count == 0 ||
            device.Port.Status is PortStatus.EnteringDfu or PortStatus.DfuUnconfirmed ||
            (device.Port.Status is PortStatus.Restarting && results.All(result => result.State != OperationState.Running)));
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

        Make.Collapse(statusCard, note is null && results.Count == 0 && device.Activity is null && device.Needs is null);

        Make.Collapse(identityCard, showsPower || !device.HasIdentity);
        Make.Collapse(state, device.State is null);
        state.Value = device.State ?? "";
        Make.Collapse(system, device.Port.System is null);
        if (device.Port.System is { } version)
        {
            system.Label.Text = version.Os;
            system.Value = $"{version.Version} ({version.Build})";
        }
        Make.Collapse(usbId, device.Port.UsbDevice is null);
        usbId.Value = device.Port.UsbDevice?.UsbId() ?? "";
        ToolTipService.SetToolTip(usbId, device.Port.UsbDevice?.Vendor);
        Make.Collapse(serial, device.Port.Serial is null);
        serial.Value = device.Port.Serial ?? "";
        Make.Collapse(ecid, device.Ecid is null);
        ecid.Value = device.Ecid ?? "";

        port.Value = $"{device.HubTitle} · {device.Port.Number}";
        var connection = device.Usb;
        Make.Collapse(label, device.Port.Label is null);
        label.Value = device.Port.Label ?? "";
        Make.Collapse(usb, showsPower || connection is null);
        usb.Value = connection ?? "";
        var identity = device.Port.PdPartner;
        Make.Collapse(partner, showsPower || identity is null);
        partner.Value = identity?.Vendor is { } vendor ? $"{vendor} ({identity.UsbId()})" : identity?.UsbId() ?? "";
        Make.Collapse(orientation, showsPower || device.Port.Orientation is null);
        orientation.Value = device.Port.Orientation ?? "";
        var agreement = device.Port.Power;
        Make.Collapse(feed, !showsPower && device.Port.Feed != Supply.Host);
        feed.Value = device.Feed;
        Make.Collapse(power, agreement is null || device.Port.Feed == Supply.Host);
        power.Label.Text = agreement?.Agreement == PowerAgreement.Supply ? "Setpoint" : "Agreement";
        power.Value = agreement is { Agreement: PowerAgreement.Supply } supply
            ? $"{PowerReadings.Thousandths(supply.Millivolts)} V · {PowerReadings.Amps(supply.Milliamps)} limit"
            : agreement?.Reading() ?? "";
        Make.Collapse(output, !showsPower || device.Output is null);
        output.Value = device.Output ?? "";
        Make.Collapse(reserved, !showsPower || device.Port.Feed != Supply.External);
        reserved.Value = PowerReadings.Watts(device.Port.ReservedMw);

        var cable = device.Port.Cable;
        Make.Collapse(cableCard, showsPower || cable is null);
        var cableKind = cable is { Active: true } ? "Active" : "Passive";
        cableType.Value = cable is { Supported: false } ? $"{cableKind} (unsupported)" : cableKind;
        Make.Collapse(cableCurrent, cable?.Milliamps is null);
        cableCurrent.Value = cable?.Milliamps is int and > 0 and var current ? PowerReadings.Amps(current) : "None";
        Make.Collapse(cableUsb, cable?.Usb is null);
        cableUsb.Value = cable?.Usb ?? "";

        var devices = device.Port.ConnectedDevices;
        Make.Collapse(connectedCard, showsPower || devices.Count == 0);
        while (connected.Children.Count > devices.Count)
        {
            connected.Children.RemoveAt(connected.Children.Count - 1);
        }
        for (var i = 0; i < devices.Count; i++)
        {
            if (i == connected.Children.Count)
            {
                connected.Children.Add(new FactRow(""));
            }
            var row = (FactRow)connected.Children[i];
            row.Label.Text = devices[i].Product ?? "Unknown Device";
            row.Value = devices[i].UsbId();
            ToolTipService.SetToolTip(row, devices[i].Vendor);
        }
    }

    /// Several ports share only their policy.
    private void ShowSelection(int count)
    {
        shown = null;
        emptyTime.Tag = null;
        Make.Collapse(empty, true);
        Make.Collapse(scroller, false);
        Make.Collapse(header, false);
        Make.Collapse(kind, true);
        name.Text = $"{count} Ports Selected";
        ToolTipService.SetToolTip(name, null);
        foreach (var card in new UIElement[] { model, statusCard, identityCard, connectionCard, cableCard, connectedCard })
        {
            Make.Collapse(card, true);
        }
    }

    public void Tick(DateTimeOffset now)
    {
        if (shown is null)
        {
            var remaining = (emptyTime.Tag as TimeEstimate)?.Remaining(now);
            emptyTime.Text = remaining ?? "";
            Make.Collapse(emptyTime, remaining is null);
            return;
        }
        foreach (var operation in operations.Children.OfType<InspectorOperation>())
        {
            operation.Tick(now);
        }
    }

    private static Border Card() => new() { Style = Theme.Style("Card") };

    private static FrameworkElement Column(FrameworkElement element, int column)
    {
        Grid.SetColumn(element, column);
        return element;
    }
}

public sealed partial class InspectorOperation : StackPanel
{
    private readonly OperationLine line = new();
    private readonly InstallationProgress progress = new();
    private readonly TextBlock detail = new()
    {
        TextWrapping = TextWrapping.Wrap,
        IsTextSelectionEnabled = true,
        Style = Theme.Style("CaptionTextBlockStyle"),
        Margin = new Thickness(26, 0, 0, 0),
    };

    public InspectorOperation()
    {
        Spacing = 4;
        Children.Add(line);
        Children.Add(progress);
        Children.Add(detail);
    }

    public void Show(OperationSummary operation, Device device)
    {
        var installing = operation.State == OperationState.Running && operation.Kind != JobKind.AdvanceSetup;
        line.Show(operation, installing ? Mark.None : Mark.For(operation.State), operation.InspectorValue(device.Job));
        Make.Collapse(progress, !installing);
        if (installing)
        {
            var finish = (device.Port.Status as PortStatus.Working)?.FinishAt;
            progress.Show(device.Mark.Fraction, operation.Detail, finish);
        }
        Make.Collapse(detail, installing || operation.Detail is null);
        detail.Text = operation.Detail ?? "";
    }

    public void Tick(DateTimeOffset now) => progress.Tick(now);
}
