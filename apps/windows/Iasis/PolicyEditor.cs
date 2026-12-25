using Iasis.Agent;
using Iasis.Devices;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;

namespace Iasis;

/// Sets the policy for every selected port. A mode takes effect as soon as it has a wattage,
/// and a new wattage on Enter or when the field loses focus.
public sealed partial class PolicyEditor : StackPanel
{
    private readonly ComboBox mode = new()
    {
        Header = "Power Policy",
        PlaceholderText = "Mixed",
        ItemsSource = Enum.GetNames<PolicyMode>(),
        HorizontalAlignment = HorizontalAlignment.Stretch,
    };
    private readonly NumberBox watts = new() { PlaceholderText = "5-80", ValidationMode = NumberBoxValidationMode.Disabled };
    /// The selection and the policy its ports share. A change replaces an unfinished edit.
    private List<DeviceId> ports = [];
    private PowerPolicy? policy;
    private bool placing;

    public Action<PowerPolicy>? Apply { get; set; }

    public PolicyEditor()
    {
        Spacing = 8;
        Children.Add(mode);
        Children.Add(watts);
        Children.Add(Make.Text("Policies last until the hub restarts.", "CaptionSecondary"));
        mode.SelectionChanged += (_, _) => Commit();
        watts.ValueChanged += (_, _) => Commit();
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
        placing = true;
        mode.SelectedIndex = shared is null ? -1 : (int)shared.Mode;
        watts.Value = shared?.Watts ?? double.NaN;
        ShowWatts();
        placing = false;
    }

    private void Commit()
    {
        if (placing)
        {
            return;
        }
        ShowWatts();
        if (mode.SelectedIndex < 0)
        {
            return;
        }
        var chosen = (PolicyMode)mode.SelectedIndex;
        var next = chosen == PolicyMode.Automatic
            ? new PowerPolicy(chosen)
            : watts.Value is >= 5 and <= 80 ? new PowerPolicy(chosen, (int)watts.Value) : null;
        if (next is not null && next != policy)
        {
            Apply?.Invoke(next);
        }
    }

    private void ShowWatts()
    {
        Make.Collapse(watts, mode.SelectedIndex < 1);
        watts.Header = mode.SelectedIndex == (int)PolicyMode.Limit ? "Maximum (W)" : "Target (W)";
    }
}
