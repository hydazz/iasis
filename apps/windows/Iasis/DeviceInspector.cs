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
    public Button TurnOn { get; } = new()
    {
        HorizontalAlignment = HorizontalAlignment.Center,
        Margin = new Thickness(0, 6, 0, 0),
    };
    public Button PowerOn { get; } = new();
    public Button PowerOff { get; } = new();

    private readonly Grid header = new() { ColumnSpacing = 10, Margin = new Thickness(0, 4, 0, 4) };
    private readonly KindIcon kind = new() { Glyph = Glyphs.Unknown, Size = 28 };
    private readonly TextBlock name = Make.Text("", "BodyStrongTextBlockStyle");
    private readonly TextBlock model = Make.Text("", "Secondary");
    private readonly TextBlock selectionSummary = Make.Text("", "BodyStrongTextBlockStyle", wrap: true);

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
    private readonly FactList identity = new();

    public VoltageRow Voltage { get; } = new();
    /// Whether the facts shown include the live voltage.
    public bool ShowsVoltage { get; private set; }
    /// The connection, or the port's power while the window shows power.
    private readonly FactList connection;
    private readonly Border connectionCard = Card();

    private readonly FactList cable = new();
    private readonly Expander cableCard = new()
    {
        Header = "Cable Details",
        HorizontalAlignment = HorizontalAlignment.Stretch,
        HorizontalContentAlignment = HorizontalAlignment.Stretch,
    };

    private readonly Border policyCard = Card();
    public PolicyEditor Policy { get; } = new();
    public Button Timeline { get; } = new() { Content = "Power Timeline" };

    private readonly Border connectedCard = Card();
    private readonly FactList connected = new();

    private DeviceId? shown;
    private AppleDevicesNotice? appleDevicesNotice;

    public DeviceInspector()
    {
        connection = new FactList(Voltage);
        empty.Children.Add(emptyTitle);
        empty.Children.Add(TurnOn);
        emptyTitle.HorizontalAlignment = HorizontalAlignment.Center;

        header.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(36) });
        header.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        name.TextWrapping = TextWrapping.Wrap;
        var titles = new StackPanel { VerticalAlignment = VerticalAlignment.Center, Children = { name, model } };
        Grid.SetColumn(titles, 1);
        header.Children.Add(kind);
        header.Children.Add(titles);
        device.Children.Add(selectionSummary);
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

        identityCard.Child = identity;
        device.Children.Add(identityCard);

        device.Children.Add(PowerOn);
        device.Children.Add(PowerOff);
        policyCard.Child = Policy;
        device.Children.Add(policyCard);
        device.Children.Add(Timeline);

        connectionCard.Child = connection;
        device.Children.Add(connectionCard);

        cableCard.Content = cable;
        device.Children.Add(cableCard);

        connectedCard.Child = new StackPanel { Spacing = 8, Children = { Make.Text("Connected Devices", "BodyStrongTextBlockStyle"), connected } };
        device.Children.Add(connectedCard);

        scroller.Content = device;
        Content = new Grid { Children = { scroller, empty } };
        Show([], null, false);
    }

    public void Show(IReadOnlyList<Device> selected, AppleDevicesNotice? notice, bool showsPower)
    {
        Make.Collapse(policyCard, !showsPower);
        Make.Collapse(Timeline, !showsPower || selected.Count != 1);
        ShowsVoltage = false;
        Policy.Show(showsPower ? selected : []);
        Make.Collapse(selectionSummary, selected.Count < 2);
        if (selected.Count > 1)
        {
            ShowSelection(selected.Count);
            return;
        }
        Make.Collapse(connectionCard, false);
        var off = !showsPower && selected is [{ Port: { Enabled: false, Fault: null } }];
        var device = !off && selected is [var single] && (showsPower || single.Port.Status is not PortStatus.Empty) ? single : null;
        Make.Collapse(TurnOn, !off);
        Make.Collapse(scroller, device is null);
        Make.Collapse(empty, device is not null);
        if (device is null)
        {
            shown = null;
            emptyTitle.Text = off ? "Power Off" : selected.Count == 0 ? "No Selection" : "No Device Connected";
            return;
        }
        if (shown != device.Id)
        {
            shown = device.Id;
            scroller.ChangeView(null, 0, null, true);
        }
        appleDevicesNotice = notice;

        Make.Collapse(header, showsPower || !device.IsPresent);
        kind.Glyph = Glyphs.Kind(device.Port.Kind);
        name.Text = device.Name ?? "";
        ToolTipService.SetToolTip(name, device.Name);
        model.Text = device.Port.Model ?? "";
        Make.Collapse(model, device.Port.Model is null);

        var display = device.Display;
        var note = display.Note;
        Make.Collapse(attentionRow, note is null);
        hint.Glyph = note?.Alert == true ? Glyphs.Warning : Glyphs.Info;
        hint.Style = Theme.Style(note?.Alert == true ? "IconCritical" : "IconSecondary");
        attention.Text = note?.Text ?? "";
        Make.Collapse(windowsUpdate, !device.NeedsDriver);

        var results = device.Port.Operations;
        Make.Collapse(operations, showsPower || results.Count == 0);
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
        var working = display.Activity is { Standalone: true } mark ? mark.Help : null;
        Make.Collapse(activityRow, showsPower || working is null);
        activityMark.Mark = device.Mark;
        activityMark.Activity = working ?? "";
        activity.Text = working ?? "";

        Make.Collapse(needsRow, showsPower || device.Needs is null);
        needs.Text = device.Needs is { } prerequisite ? AppleDevicesNotice.Reason(prerequisite, notice) : "";
        var apple = device.Needs?.Id == AppleDevicesNotice.PrerequisiteId && notice is not null;
        Make.Collapse(appleDevices, !apple);
        appleDevices.Content = notice?.Action ?? "";
        var link = device.Needs?.Url is { } url && Uri.TryCreate(url, UriKind.Absolute, out var parsed) ? parsed : null;
        Make.Collapse(getPrerequisite, apple || link is null);
        getPrerequisite.Content = $"Get {device.Needs?.Name}";
        getPrerequisite.Tag = link;

        Make.Collapse(statusCard, note is null && (showsPower || (results.Count == 0 && working is null && device.Needs is null)));

        // USB discovery doesn't change which port the power controls operate.
        var details = display.Details;
        void Show(UIElement card, FactList list, List<Fact> facts)
        {
            Make.Collapse(card, showsPower || facts.Count == 0);
            list.Show(showsPower ? [] : facts);
        }
        Show(identityCard, identity, details.Identity);
        var port = showsPower ? details.Power : details.Connection;
        connection.Show(port);
        ShowsVoltage = port.Any(fact => fact.Live is not null);
        Show(cableCard, cable, details.Cable);
        Show(connectedCard, connected, details.Connected);
    }

    private void ShowSelection(int count)
    {
        if (shown is not null)
        {
            scroller.ChangeView(null, 0, null, true);
        }
        shown = null;
        Make.Collapse(empty, true);
        Make.Collapse(scroller, false);
        foreach (var card in new UIElement[] { header, statusCard, identityCard, connectionCard, cableCard, connectedCard })
        {
            Make.Collapse(card, true);
        }
        selectionSummary.Text = $"{count} Ports Selected";
    }

    public void Tick(DateTimeOffset now)
    {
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
