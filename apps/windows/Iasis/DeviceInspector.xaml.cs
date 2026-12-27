using Iasis.Agent;
using Iasis.Devices;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;

namespace Iasis;

/// The selected device: what it is, what is happening to it and how it is connected.
public sealed partial class DeviceInspector : UserControl
{
    private DeviceId? shown;
    public VoltageRow Voltage { get; } = new();
    public bool ShowsVoltage { get; private set; }

    public DeviceInspector()
    {
        InitializeComponent();
        if (new Windows.UI.ViewManagement.UISettings().TextScaleFactor > 1)
        {
            powerActions.Orientation = Orientation.Vertical;
        }
        windowsUpdate.Click += async (_, _) => await Windows.System.Launcher.LaunchUriAsync(new Uri("ms-settings:windowsupdate"));
        Show([], false, new([]));
    }

    public void Show(IReadOnlyList<Device> selected, bool showsPower, DeviceActions actions)
    {
        Make.Collapse(policyCard, !showsPower);
        Make.Collapse(Timeline, !showsPower || selected.Count != 1);
        var recover = selected is [{ Port.Fault: not null } or { Port.Enabled: false, IsPresent: true }];
        Make.Collapse(powerActions, !showsPower && !recover);
        Make.Collapse(PowerOn, !recover && selected.All(d => d.Port.Enabled));
        Make.Collapse(PowerCycle, actions.PowerCycle is null);
        Make.Collapse(PowerOff, selected.All(d => !d.Port.Enabled));
        TurnOn.IsEnabled = PowerOn.IsEnabled = actions.PowerOn.Count > 0;
        TurnOn.Content = PowerOn.Content = actions.PowerOnTitle;
        PowerOff.IsEnabled = actions.PowerOff.Count > 0;
        PowerOff.Content = actions.PowerOffTitle;
        ShowsVoltage = false;
        Policy.Show(showsPower ? selected : []);
        Make.Collapse(selectionSummary, showsPower || selected.Count < 2);
        if (selected.Count > 1)
        {
            ShowSelection(selected.Count);
            return;
        }
        Make.Collapse(connectionCard, false);
        var off = !showsPower && selected is [{ IsPresent: false, Port: { Enabled: false, Fault: null } }];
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

        Make.Collapse(header, device.Name is null);
        kind.Glyph = Glyphs.Kind(device.Port.Kind);
        name.Text = device.Name ?? "";
        ToolTipService.SetToolTip(name, device.Name);
        model.Text = device.Port.Model ?? "";
        Make.Collapse(model, device.Port.Model is null);

        var display = device.Display;
        var note = display.Note;
        Make.Collapse(attentionRow, note is null);
        Make.Collapse(warning, note?.Alert != true);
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

        Make.Collapse(statusCard, note is null && (showsPower || (results.Count == 0 && working is null)));

        var details = display.Details;
        void Show(UIElement card, FactList list, List<Fact> facts)
        {
            Make.Collapse(card, showsPower || facts.Count == 0);
            list.Show(showsPower ? [] : facts);
        }
        Show(identityCard, identity, details.Identity);
        var port = showsPower ? details.Power : details.Connection;
        connection.Show(port, Voltage);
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
