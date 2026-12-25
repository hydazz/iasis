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
        Header = "Policy",
        PlaceholderText = "Mixed",
        HorizontalAlignment = HorizontalAlignment.Stretch,
    };
    private readonly NumberBox watts = new() { PlaceholderText = "5-80", ValidationMode = NumberBoxValidationMode.Disabled };
    private readonly NumberBox volts = Setting("Voltage (V)", 4.2, 20, 0.1, "4.2-20 V in 0.02 V steps");
    private readonly NumberBox amps = Setting("Current Limit (A)", 0.05, 4, 0.05, "0.05-4 A in 0.05 A steps");
    private readonly Button apply = new() { Content = "Apply" };
    private readonly StackPanel supply;
    private readonly TextBlock error = Make.Text(style: "Critical", wrap: true);
    /// The selection and the policy its ports share. A change replaces an unfinished edit.
    private List<(DeviceId Id, uint? Session)> ports = [];
    private PowerPolicy? policy;
    private bool alreadySupply;
    private bool placing;
    private bool applying;

    public Func<Task<bool>>? ConfirmSupply { get; set; }
    public Func<SetPowerPolicyRequest, Task>? Apply { get; set; }

    public PolicyEditor()
    {
        Spacing = 8;
        supply = new StackPanel
        {
            Spacing = 8,
            Children = { volts, amps, apply },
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
        Children.Add(supply);
        Children.Add(error);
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
        apply.Click += async (_, _) => await Commit();
        Reset();
    }

    public void Show(IReadOnlyList<Device> devices)
    {
        var ids = devices.Select(device => (device.Id, device.Session)).ToList();
        var policies = devices.Select(device => device.Port.PowerPolicy).Distinct().ToList();
        var shared = policies is [var single] ? single : null;
        alreadySupply = policies.All(p => p.Mode == PolicyMode.Supply);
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
    }

    private void Reset()
    {
        placing = true;
        mode.SelectedItem = mode.Items.Cast<ComboBoxItem>().FirstOrDefault(item => item.Tag is PolicyMode choice && choice == policy?.Mode);
        watts.Value = policy?.Watts ?? double.NaN;
        volts.Value = (policy?.Millivolts ?? 5000) / 1000.0;
        amps.Value = (policy?.Milliamps ?? 1000) / 1000.0;
        SetError("");
        ShowFields();
        placing = false;
    }

    private PolicyMode? Mode => (mode.SelectedItem as ComboBoxItem)?.Tag as PolicyMode?;

    private async Task Commit()
    {
        if (placing || applying || Apply is not { } send || ports.Count == 0)
        {
            return;
        }
        // NumberBox commits typing on focus loss. Validate on Apply so the first click counts.
        var next = Mode switch
        {
            PolicyMode.Automatic => new PowerPolicy(PolicyMode.Automatic),
            PolicyMode.Supply => PowerReadings.Supply(volts.Text, amps.Text),
            { } chosen when watts.Value is >= 5 and <= 80 && watts.Value % 1 == 0 => new PowerPolicy(chosen, (int)watts.Value),
            _ => null,
        };
        if (next is null)
        {
            SetError(Mode == PolicyMode.Supply
                ? "Enter 4.2-20 V in 0.02 V steps and 0.05-4 A in 0.05 A steps."
                : double.IsNaN(watts.Value) ? "" : "Enter a whole number from 5 to 80 W.");
            return;
        }
        SetError("");
        if (next == policy)
        {
            return;
        }
        var targets = ports;
        SetApplying(true);
        try
        {
            if (next.Mode == PolicyMode.Supply && !alreadySupply &&
                (ConfirmSupply is not { } confirm || !await confirm() || ports != targets))
            {
                return;
            }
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
        mode.IsEnabled = watts.IsEnabled = volts.IsEnabled = amps.IsEnabled = apply.IsEnabled = !saving;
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
        watts.Header = Mode == PolicyMode.Limit ? "Maximum (W)" : "Target (W)";
        Make.Collapse(supply, Mode != PolicyMode.Supply);
    }

    private static NumberBox Setting(string header, double min, double max, double step, string help)
    {
        var field = new NumberBox
        {
            Header = header,
            Minimum = min,
            Maximum = max,
            SmallChange = step,
            LargeChange = step * 10,
            SpinButtonPlacementMode = NumberBoxSpinButtonPlacementMode.Inline,
            ValidationMode = NumberBoxValidationMode.Disabled,
        };
        ToolTipService.SetToolTip(field, help);
        return field;
    }
}
