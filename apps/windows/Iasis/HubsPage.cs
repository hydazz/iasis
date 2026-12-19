using CommunityToolkit.WinUI.Controls;
using Iasis.Agent;
using Iasis.Devices;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Controls.Primitives;
using Microsoft.UI.Xaml.Input;
using Hub = Iasis.Agent.Hub;

namespace Iasis;

/// The chosen hub's name, light brightness and IasisOS.
public sealed partial class HubsPage : SettingsPage
{
    private readonly AgentModel model;
    private readonly ComboBox picker = new() { MinWidth = 220 };
    private readonly SettingsCard pickerCard;
    private readonly SettingsCard unavailable;
    private readonly TextBox name = new()
    {
        PlaceholderText = "Iasis",
        MaxLength = 16,
        MinWidth = 220,
    };
    private readonly SettingsCard nameCard;
    private readonly Slider brightness = new() { Minimum = 10, Maximum = 100, MinWidth = 220, StepFrequency = 1 };
    private readonly SettingsCard brightnessCard;
    private readonly TextBlock aboutHeader = new() { Text = "About", Style = Theme.Style("SectionHeader") };
    private readonly SettingsCard serial;
    private readonly TextBlock serialText = new() { IsTextSelectionEnabled = true };
    private readonly SettingsCard hardware;
    private readonly TextBlock hardwareText = new() { IsTextSelectionEnabled = true };
    private readonly SettingsCard firmware;
    private readonly TextBlock firmwareText = new() { IsTextSelectionEnabled = true, VerticalAlignment = VerticalAlignment.Center };
    private readonly Button update = new();
    private readonly ProgressRing updating = new() { IsActive = true, Width = 16, Height = 16, MinWidth = 16, MinHeight = 16 };
    private readonly SettingsCard empty;
    private readonly LightLevelEdit level = new();
    private List<string> serials = [];
    private string? selected;
    private string? editingName;
    private Task writing = Task.CompletedTask;
    private bool placing;
    private Hub? hub;

    public HubsPage(AgentModel model)
    {
        this.model = model;
        Margin = new Thickness(0, 24, 0, 0);
        empty = Card("");
        pickerCard = Card("Hub", picker);
        unavailable = Card("");
        nameCard = Card("Name", name);
        ToolTipService.SetToolTip(name, "Use up to 16 printable ASCII characters. Leave blank for Iasis.");
        brightnessCard = Card("Light Brightness", brightness);
        Children.Add(aboutHeader);
        serial = Card("Serial Number", serialText);
        hardware = Card("Hardware Version", hardwareText);
        firmware = Card("IasisOS", new StackPanel { Orientation = Orientation.Horizontal, Spacing = 12, Children = { firmwareText, updating, update } });

        picker.SelectionChanged += (_, _) =>
        {
            if (!placing && picker.SelectedIndex >= 0)
            {
                SaveName();
                selected = serials[picker.SelectedIndex];
                editingName = null;
                Render();
            }
        };
        name.TextChanged += (_, _) =>
        {
            if (!placing)
            {
                editingName = name.Text;
            }
        };
        name.LostFocus += (_, _) => SaveName();
        name.KeyDown += (_, args) =>
        {
            if (args.Key == Windows.System.VirtualKey.Enter)
            {
                SaveName();
            }
        };
        brightness.ValueChanged += (_, args) =>
        {
            if (!placing)
            {
                level.Drag(args.NewValue);
            }
        };
        brightness.AddHandler(PointerCaptureLostEvent, new PointerEventHandler((_, _) => ReleaseLevel()), true);
        brightness.AddHandler(KeyUpEvent, new KeyEventHandler((_, _) => ReleaseLevel()), true);
        update.Click += (_, _) =>
        {
            if (hub is { } current)
            {
                model.UpdateFirmware(current.Serial);
            }
        };
        Unloaded += (_, _) => SaveName();
    }

    public override void Render()
    {
        var state = model.State;
        var hubs = state?.Hubs ?? [];
        hub = hubs.FirstOrDefault(hub => hub.Serial == selected) ?? hubs.FirstOrDefault();
        Make.Collapse(empty, hub is not null);
        empty.Header = state is null ? "Agent Not Running" : "No Hubs Connected";
        foreach (var card in new UIElement[] { pickerCard, unavailable, nameCard, brightnessCard, aboutHeader, serial, hardware, firmware })
        {
            Make.Collapse(card, hub is null);
        }
        if (state is null || hub is not { } current)
        {
            return;
        }
        placing = true;
        var fresh = hubs.Select(hub => hub.Serial).ToList();
        if (!fresh.SequenceEqual(serials))
        {
            serials = fresh;
            picker.ItemsSource = hubs.Select(hub => hub.Title).ToList();
        }
        else
        {
            for (var index = 0; index < hubs.Count; index++)
            {
                if (picker.Items[index] as string != hubs[index].Title)
                {
                    picker.ItemsSource = hubs.Select(hub => hub.Title).ToList();
                    break;
                }
            }
        }
        picker.SelectedIndex = serials.IndexOf(current.Serial);
        Make.Collapse(pickerCard, hubs.Count < 2);

        var usable = current.Ports.Count > 0;
        Make.Collapse(unavailable, usable);
        unavailable.Header = current.Notice ?? (current.Update?.Required == true ? "Update IasisOS to use this hub." : "Hub Unavailable");
        Make.Collapse(nameCard, !usable);
        Make.Collapse(brightnessCard, !usable);
        if (editingName == current.Name)
        {
            editingName = null;
        }
        if (editingName is null && name.FocusState == FocusState.Unfocused)
        {
            name.Text = current.Name;
        }
        level.Reconcile(current.Brightness);
        brightness.Value = level.Value(current.Brightness);
        placing = false;

        serialText.Text = current.Serial.ToUpperInvariant();
        hardwareText.Text = current.Hardware ?? "Unknown";
        Make.Collapse(firmware, current.Firmware.Length == 0);
        firmwareText.Text = current.Firmware;
        var installing = model.Updating.Contains(current.Serial);
        Make.Collapse(update, current.Update is null || installing);
        update.Content = current.Update is { } offered ? $"Update to {offered.Version}" : "";
        Make.Collapse(updating, current.Update is null || !installing);
    }

    private void SaveName()
    {
        if (hub is { } current && editingName is { } draft && draft != current.Name)
        {
            model.Perform(new RenameRequest(current.Serial, draft));
        }
    }

    private void ReleaseLevel()
    {
        if (hub is not { } current || level.Release(current.Brightness) is not { } percent)
        {
            return;
        }
        var serial = current.Serial;
        var previous = writing;
        writing = Write();

        async Task Write()
        {
            await previous;
            await model.Send(new BrightnessRequest(serial, percent));
            level.Reconcile(percent);
            Render();
        }
    }
}
