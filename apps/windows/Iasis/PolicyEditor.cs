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
    /// The selection and the policy its ports share. A change replaces an unfinished edit.
    private List<DeviceId> ports = [];
    private PowerPolicy? policy;
    private bool placing;

    public Action<PowerPolicy>? Apply { get; set; }
    public Func<Task<bool>>? ConfirmSupply { get; set; }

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
        Children.Add(Make.Text("Policies last until the hub restarts.", "CaptionSecondary"));
        mode.SelectionChanged += async (_, _) =>
        {
            if (placing)
            {
                return;
            }
            if (Mode != PolicyMode.Supply)
            {
                ShowFields();
                Commit();
            }
            else if (ConfirmSupply is { } confirm && await confirm())
            {
                ShowFields();
            }
            else
            {
                Reset();
            }
        };
        watts.ValueChanged += (_, _) => Commit();
        volts.TextChanged += (_, _) => apply.IsEnabled = Edited is not null;
        amps.TextChanged += (_, _) => apply.IsEnabled = Edited is not null;
        apply.Click += (_, _) => Commit();
    }

    public void Show(IReadOnlyList<Device> devices)
    {
        var ids = devices.Select(device => device.Id).ToList();
        var policies = devices.Select(device => device.Port.PowerPolicy).Distinct().ToList();
        var shared = policies is [var single] ? single : null;
        if (ids.SequenceEqual(ports) && shared == policy)
        {
            return;
        }
        ports = ids;
        policy = shared;
        Reset();
    }

    private void Reset()
    {
        placing = true;
        mode.SelectedItem = mode.Items.Cast<ComboBoxItem>().FirstOrDefault(item => item.Tag is PolicyMode choice && choice == policy?.Mode);
        watts.Value = policy?.Watts ?? double.NaN;
        volts.Text = PowerReadings.Thousandths(policy?.Millivolts);
        amps.Text = PowerReadings.Thousandths(policy?.Milliamps);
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

    private void Commit()
    {
        if (!placing && Edited is { } next)
        {
            Apply?.Invoke(next);
        }
    }

    private void ShowFields()
    {
        Make.Collapse(watts, Mode is not (PolicyMode.Limit or PolicyMode.Priority));
        watts.Header = Mode == PolicyMode.Limit ? "Maximum (W)" : "Target (W)";
        Make.Collapse(supply, Mode != PolicyMode.Supply);
        apply.IsEnabled = Edited is not null;
    }

    private static TextBox Setting(string header, string range, string help)
    {
        var field = new TextBox { Header = header, PlaceholderText = range };
        ToolTipService.SetToolTip(field, help);
        return field;
    }
}
