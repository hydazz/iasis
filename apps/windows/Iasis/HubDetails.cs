using CommunityToolkit.WinUI.Controls;
using Iasis.Agent;
using Iasis.Devices;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Controls.Primitives;
using Microsoft.UI.Xaml.Input;
using Hub = Iasis.Agent.Hub;

namespace Iasis;

/// The hub's settings, power input and identity.
public sealed partial class HubDetails : SettingsPage
{
    internal const string UpdateWarning = "Disconnects all devices. All ports restart on Automatic.";
    private readonly AgentModel model;
    private readonly string serial;
    private readonly TextBox name = new()
    {
        PlaceholderText = "Iasis",
        MinWidth = 180,
    };
    private readonly SettingsCard nameCard;
    private readonly Slider brightness = new() { Minimum = 10, Maximum = 100, MinWidth = 180, StepFrequency = 1 };
    private readonly SettingsCard brightnessCard;
    private readonly TextBlock powerHeader;
    private readonly FactRow source = new("Source");
    private readonly FactRow input = new("Input");
    private readonly FactRow profiles = new("Supply Profiles");
    private readonly FactRow reserved = new("Reserved");
    private readonly FactRow hostCurrent = new("Host Current");
    private readonly FactRow hostLimit = new("Shared by Ports");
    private readonly FactRow hardware = new("Hardware Version");
    private readonly FactRow firmware = new("IasisOS");
    private readonly Button update = new() { HorizontalAlignment = HorizontalAlignment.Right };
    private readonly TextBlock updateWarning = Make.Text(UpdateWarning, "CaptionSecondary", wrap: true);
    private readonly ProgressRing updating = new() { IsActive = true, Width = 16, Height = 16, MinWidth = 16, MinHeight = 16, HorizontalAlignment = HorizontalAlignment.Right };
    private readonly LightLevelEdit level = new();
    private string? editingName;
    private Task writing = Task.CompletedTask;
    private bool placing;
    private Hub? hub;

    public HubDetails(AgentModel model, string serial)
    {
        this.model = model;
        this.serial = serial;
        nameCard = Card("Name", name);
        Make.LimitToHubText(name);
        brightnessCard = Card("Light Brightness", brightness);
        powerHeader = Section("Power");
        Facts(source, input, profiles, reserved, hostCurrent, hostLimit);
        Section("About");
        Facts(new FactRow("Serial Number") { Value = serial }, hardware, firmware, updating, updateWarning, update);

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
        update.Click += (_, _) => model.UpdateFirmware(serial);
        Loaded += (_, _) => model.Changed += Render;
        Unloaded += (_, _) =>
        {
            model.Changed -= Render;
            SaveName();
        };
        Render();
    }

    /// The hub was unplugged.
    public event Action? Gone;

    public override void Render()
    {
        hub = model.State?.Hubs.FirstOrDefault(hub => hub.Serial == serial);
        if (hub is not { } current)
        {
            Gone?.Invoke();
            return;
        }
        var usable = current.Ports.Count > 0;
        foreach (var part in new UIElement[] { nameCard, brightnessCard, powerHeader, source })
        {
            Make.Collapse(part, !usable);
        }
        placing = true;
        if (editingName is null && name.FocusState == FocusState.Unfocused)
        {
            name.Text = current.Name;
        }
        level.Reconcile(current.Brightness);
        brightness.Value = level.Value(current.Brightness);
        placing = false;

        source.Value = current.Supply switch
        {
            Supply.External => "PD IN",
            Supply.Host => "Host",
            _ => "None",
        };
        Show(input, current.SupplyProfile?.Reading());
        Show(profiles, current.SupplyProfiles.Count > 0 ? string.Join('\n', current.SupplyProfiles.Select(profile => profile.Reading())) : null);
        Show(reserved, current.Pool is { } pool ? $"{PowerReadings.Watts(pool.ReservedMw)} of {PowerReadings.Watts(pool.BudgetMw)}" : null);
        var onHost = usable && (current.Supply == Supply.Host || current.Ports.Any(port => port.Feed == Supply.Host));
        Show(hostCurrent, onHost && current.HostAllowanceMa is { } allowance ? PowerReadings.Amps(allowance) : null);
        Show(hostLimit, onHost && current.HostLimitMa is { } limit ? PowerReadings.Amps(limit) : null);

        hardware.Value = current.Hardware ?? "Unknown";
        Show(firmware, current.Firmware.Length > 0 ? current.Firmware : null);
        var installing = model.Updating.Contains(serial);
        Make.Collapse(update, current.Update is null || installing);
        Make.Collapse(updateWarning, current.Update is null || installing);
        update.Content = current.Update is { } offered ? $"Update to {offered.Version}" : "";
        Make.Collapse(updating, !installing);
    }

    private static void Show(FactRow row, string? value)
    {
        Make.Collapse(row, value is null);
        row.Value = value ?? "";
    }

    private void Facts(params UIElement[] rows)
    {
        var facts = new StackPanel { Spacing = 8 };
        foreach (var row in rows)
        {
            facts.Children.Add(row);
        }
        Children.Add(facts);
    }

    private void SaveName()
    {
        var draft = editingName;
        editingName = null;
        if (hub is { } current && draft is not null && draft != current.Name)
        {
            model.Perform(new RenameRequest(serial, draft));
        }
    }

    private void ReleaseLevel()
    {
        if (hub is not { } current || level.Release(current.Brightness) is not { } percent)
        {
            return;
        }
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
