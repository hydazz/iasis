using Iasis.Agent;
using Iasis.Devices;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Controls.Primitives;
using Microsoft.UI.Xaml.Input;
using Hub = Iasis.Agent.Hub;

namespace Iasis;

/// The hub's settings, power input and identity.
public sealed partial class HubDetails : StackPanel
{
    private readonly AgentModel model;
    private readonly Window owner;
    private readonly string serial;
    private readonly TextBox name = new()
    {
        PlaceholderText = "Iasis",
    };
    private readonly TextBlock title = Make.Text("", "BodyStrongTextBlockStyle", wrap: true);
    private readonly StackPanel configuration;
    private readonly Slider brightness = new() { Minimum = 10, Maximum = 100, StepFrequency = 1 };
    private readonly TextBlock presetsHeader;
    private readonly HubPresets presets;
    private readonly TextBlock powerHeader;
    private readonly FactList power = new();
    private readonly FactList about = new();
    private readonly Button update = new() { Content = "Update IasisOS…", HorizontalAlignment = HorizontalAlignment.Right };
    private readonly ProgressRing updating = new() { IsActive = true, Width = 16, Height = 16, MinWidth = 16, MinHeight = 16, HorizontalAlignment = HorizontalAlignment.Right };
    private readonly LightLevelEdit level = new();
    private string? editingName;
    private Task writing = Task.CompletedTask;
    private bool placing;
    private Hub? hub;

    public HubDetails(Window owner, AgentModel model, string serial)
    {
        this.owner = owner;
        this.model = model;
        this.serial = serial;
        Spacing = 8;
        Make.LimitToHubText(name);
        name.Header = "Name";
        brightness.Header = "LED Brightness";
        AutomationProperties.SetName(name, "Hub Name");
        AutomationProperties.SetName(brightness, "LED Brightness");
        Children.Add(title);
        Children.Add(updating);
        Children.Add(update);
        configuration = new StackPanel { Spacing = 8, Children = { name, brightness } };
        Children.Add(configuration);
        presetsHeader = Section("Presets");
        presets = new HubPresets(owner, model, serial);
        Children.Add(presets);
        powerHeader = Section("Power");
        Children.Add(power);
        Section("About");
        Children.Add(about);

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
        update.Click += (_, _) => ConfirmUpdate();
        Loaded += (_, _) => model.DevicesChanged += Render;
        Unloaded += (_, _) =>
        {
            model.DevicesChanged -= Render;
            SaveName();
        };
        Render();
    }

    private void Render()
    {
        hub = model.State?.Hubs.FirstOrDefault(hub => hub.Serial == serial);
        if (hub is not { } current)
        {
            return;
        }
        title.Text = current.Title;
        Make.Collapse(configuration, current.Ports.Count == 0);
        placing = true;
        if (editingName is null && name.FocusState == FocusState.Unfocused)
        {
            name.Text = current.Name;
        }
        level.Reconcile(current.Brightness);
        brightness.Value = level.Value(current.Brightness);
        placing = false;

        Make.Collapse(presetsHeader, current.Ports.Count == 0);
        Make.Collapse(presets, current.Ports.Count == 0);
        presets.Show(current);
        Make.Collapse(powerHeader, current.Display.Power.Count == 0);
        power.Show(current.Display.Power);
        about.Show(current.Display.About);
        var installing = model.Updating.Contains(serial);
        Make.Collapse(update, current.Update is null || installing);
        Make.Collapse(updating, !installing);
    }

    private async void ConfirmUpdate()
    {
        if (hub is not { Update: { } offer } shown || model.Updating.Contains(serial))
        {
            return;
        }
        var answer = await Dialogs.Show(new ContentDialog
        {
            Title = $"Update {shown.Title} to IasisOS {offer.Version}?",
            Content = Make.Text("Updating this hub will disconnect all devices and restart the hub.", wrap: true),
            PrimaryButtonText = "Update",
            CloseButtonText = "Cancel",
            DefaultButton = ContentDialogButton.Close,
        }, owner);
        if (answer != ContentDialogResult.Primary)
        {
            return;
        }
        var current = model.State?.Hubs.FirstOrDefault(item => item.Serial == serial);
        if (current?.Update?.Version == offer.Version && current.Session == shown.Session)
        {
            model.UpdateFirmware(serial);
        }
        else
        {
            await Dialogs.Alert(owner, "Update Changed", "Review the available update in Hub Details.");
        }
    }

    private TextBlock Section(string label)
    {
        var header = Make.Text(label, "BodyStrongTextBlockStyle");
        header.Margin = new Thickness(0, 8, 0, 0);
        Children.Add(header);
        return header;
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
