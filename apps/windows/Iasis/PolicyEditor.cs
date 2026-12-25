using Iasis.Agent;
using Iasis.Devices;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;

namespace Iasis;

/// Sets the policy for every selected port. A mode takes effect as soon as it has a wattage,
/// and a new wattage on Enter or when the field loses focus. A supply waits for Apply.
public sealed partial class PolicyEditor : StackPanel
{
    private readonly ComboBox mode = new()
    {
        Header = "Power Policy",
        PlaceholderText = "Mixed",
        HorizontalAlignment = HorizontalAlignment.Stretch,
    };
    private readonly NumberBox watts = new() { PlaceholderText = "5-80", ValidationMode = NumberBoxValidationMode.Disabled };
    // A NumberBox reports its value only once it loses focus, which would leave Apply behind.
    private readonly TextBox volts = Setting("Voltage (V)", "4.2-20", "4.2-20 V in 0.02 V steps");
    private readonly TextBox amps = Setting("Current Limit (A)", "0.05-4", "0.05-4 A in 0.05 A steps");
    private readonly Button apply = new() { Content = "Apply" };
    private readonly StackPanel supply;
    private readonly TextBlock pdIn = Make.Text("Applies on PD IN", "CaptionSecondary");
    private readonly TextBlock supplyNote = Make.Text(style: "CaptionSecondary", wrap: true);
    private readonly TextBlock error = Make.Text(style: "Critical", wrap: true);
    /// The selection and the policy its ports share. A change replaces an unfinished edit.
    private List<(DeviceId Id, uint? Session)> ports = [];
    private PowerPolicy? policy;
    private bool allOff;
    private bool placing;
    private bool applying;

    public Func<SetPowerPolicyRequest, Task>? Apply { get; set; }

    public PolicyEditor()
    {
        Spacing = 8;
        supply = new StackPanel
        {
            Spacing = 8,
            Children = { volts, amps, supplyNote, apply },
        };
        foreach (var choice in Enum.GetValues<PolicyMode>())
        {
            if (choice == PolicyMode.Supply)
            {
                mode.Items.Add(new ComboBoxItem { Content = new MenuFlyoutSeparator(), IsEnabled = false, MinHeight = 0, Padding = new() });
            }
            mode.Items.Add(new ComboBoxItem { Content = choice == PolicyMode.Supply ? "Power Supply" : choice.ToString(), Tag = choice });
        }
        Children.Add(mode);
        Children.Add(watts);
        Children.Add(pdIn);
        Children.Add(supply);
        Children.Add(error);
        Children.Add(Make.Text("Policies last until the hub restarts.", "CaptionSecondary"));
        mode.SelectionChanged += async (_, _) =>
        {
            if (placing)
            {
                return;
            }
            SetError("");
            ShowFields();
            if (Mode != PolicyMode.Supply)
            {
                await Commit();
            }
        };
        watts.ValueChanged += async (_, _) => await Commit();
        volts.TextChanged += (_, _) => RefreshApply();
        amps.TextChanged += (_, _) => RefreshApply();
        apply.Click += async (_, _) => await Commit();
        Reset();
    }

    public void Show(IReadOnlyList<Device> devices)
    {
        var ids = devices.Select(device => (device.Id, device.Session)).ToList();
        var policies = devices.Select(device => device.Port.PowerPolicy).Distinct().ToList();
        var shared = policies is [var single] ? single : null;
        allOff = devices.All(device => !device.Port.Enabled);
        var sameSelection = ids.SequenceEqual(ports);
        if (!sameSelection)
        {
            ports = ids;
        }
        if (!sameSelection || shared != policy)
        {
            policy = shared;
            Reset();
        }
        else
        {
            RefreshApply();
        }
    }

    private void Reset()
    {
        placing = true;
        mode.SelectedItem = mode.Items.Cast<ComboBoxItem>().FirstOrDefault(item => item.Tag is PolicyMode choice && choice == policy?.Mode);
        watts.Value = policy?.Watts ?? double.NaN;
        volts.Text = PowerReadings.Thousandths(policy?.Millivolts);
        amps.Text = PowerReadings.Thousandths(policy?.Milliamps);
        SetError("");
        ShowFields();
        placing = false;
    }

    private PolicyMode? Mode => (mode.SelectedItem as ComboBoxItem)?.Tag as PolicyMode?;

    /// The policy as entered, once it's complete and new.
    private PowerPolicy? Edited
    {
        get
        {
            var next = Mode switch
            {
                PolicyMode.Automatic => new PowerPolicy(PolicyMode.Automatic),
                PolicyMode.Supply => PowerReadings.Supply(volts.Text, amps.Text),
                { } chosen when watts.Value is >= 5 and <= 80 => new PowerPolicy(chosen, (int)watts.Value),
                _ => null,
            };
            return next == policy ? null : next;
        }
    }

    private async Task Commit()
    {
        if (placing || applying || Edited is not { } next || Apply is not { } send || ports.Count == 0)
        {
            return;
        }
        var targets = ports;
        SetError("");
        SetApplying(true);
        try
        {
            foreach (var hub in targets.GroupBy(port => port.Id.Hub))
            {
                await send(new SetPowerPolicyRequest(hub.Key, hub.Select(port => port.Id.Port).ToList(), next));
            }
        }
        catch (Exception refusal)
        {
            if (ports == targets)
            {
                Reset();
                SetError(refusal.Message);
            }
        }
        finally
        {
            SetApplying(false);
        }
    }

    private void SetApplying(bool saving)
    {
        applying = saving;
        mode.IsEnabled = watts.IsEnabled = volts.IsEnabled = amps.IsEnabled = !saving;
        RefreshApply();
    }

    private void SetError(string message)
    {
        error.Text = message;
        Make.Collapse(error, message.Length == 0);
    }

    private void ShowFields()
    {
        var sharesPower = Mode is PolicyMode.Limit or PolicyMode.Priority;
        Make.Collapse(watts, !sharesPower);
        Make.Collapse(pdIn, !sharesPower);
        watts.Header = Mode == PolicyMode.Limit ? "Maximum (W)" : "Target (W)";
        Make.Collapse(supply, Mode != PolicyMode.Supply);
        RefreshApply();
    }

    private void RefreshApply()
    {
        var setting = PowerReadings.Supply(volts.Text, amps.Text);
        var voltage = setting is null ? "" : $" {PowerReadings.Thousandths(setting.Millivolts)} V";
        var target = ports is [var port] ? $"Port {port.Id.Port}" : $"{ports.Count} Ports";
        apply.Content = allOff ? $"Save{voltage} for {target}" : $"Apply{voltage} to {target}";
        apply.IsEnabled = !applying && setting is not null && setting != policy;
        supplyNote.Text = setting is null && volts.Text.Length > 0 && amps.Text.Length > 0
            ? "Enter 4.2-20 V in 0.02 V steps and 0.05-4 A in 0.05 A steps."
            : "The wrong voltage can damage connected equipment. Off ports save the setting until turned on.";
    }

    private static TextBox Setting(string header, string range, string help)
    {
        var field = new TextBox { Header = header, PlaceholderText = range };
        ToolTipService.SetToolTip(field, help);
        return field;
    }
}
