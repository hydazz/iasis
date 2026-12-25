using System.Collections.ObjectModel;
using System.ComponentModel;
using Iasis.Agent;
using Iasis.Devices;
using Microsoft.UI.Xaml;

namespace Iasis;

/// One port's row. Rows and groups update in place so the list keeps its selection and scroll.
public sealed partial class PortRow(Device device) : INotifyPropertyChanged
{
    private static readonly PropertyChangedEventArgs All = new(string.Empty);

    public event PropertyChangedEventHandler? PropertyChanged;

    public Device Device { get; private set; } = device;

    public DeviceId Id => Device.Id;

    public string Number => Device.Port.Number.ToString(System.Globalization.CultureInfo.CurrentCulture);

    /// A present device the agent hasn't identified shows a question mark.
    public string KindGlyph => Device.IsSupply ? Glyphs.Bolt : Device.IsPresent ? Glyphs.Kind(Device.Port.Kind) : "";

    public string Name => Device.Name ?? "";

    public string Label => Device.Port.Label ?? "";

    /// The name reads secondary until the agent identifies a device.
    public Style? NameStyle => Device.Port.Device is null ? Theme.Style("Secondary") : null;

    public string NoteText => Device.Note?.Text ?? "";

    public Style NoteStyle => Theme.Style(Device.Note?.Alert == true ? "Critical" : "Secondary");

    private UsbLink? Link => Device.Port.Enabled ? Device.Port.Link : null;

    public Visibility Usb2Visibility => Visible(Link is UsbLink.Usb or UsbLink.Usb2);

    public Visibility Usb3Visibility => Visible(Link == UsbLink.Usb3);

    public string LinkHelp => Link?.Title(Device.Port.LinkMbps) ?? "";

    public Visibility PowerVisibility => Visible(Device.Port.Enabled && Device.Port.Power is { Agreement: not PowerAgreement.TypeC, Milliamps: > 0 });

    public Style PowerStyle => Theme.Style(Device.Port.Power?.Agreement == PowerAgreement.Supply ? "IconSupply" : "IconSecondary");

    public Visibility PowerOffVisibility => Visible(!Device.Port.Enabled);

    public string PowerHelp => !Device.Port.Enabled ? "Port Off" : Device.Port.Power is { } power ? $"Powered, {power.Reading()}" : "";

    /// The Power view replaces the connection marks with the policy and allocation.
    public Visibility AllocationVisibility { get; private set; } = Visibility.Collapsed;

    public Visibility MarksVisibility => Visible(AllocationVisibility == Visibility.Collapsed);

    public string Policy => Device.Port.PowerPolicy is { Mode: not PolicyMode.Automatic } policy ? policy.Title() : "";

    public string Rating => !Device.Port.Enabled ? "Off"
        : Device.Port.Power is { } power ? PowerReadings.Watts((long)power.Millivolts * power.Milliamps / 1000) : "";

    public Mark Mark => Device.Mark;

    public string Activity => Device.Activity ?? "";

    public void Update(Device device, bool power)
    {
        Device = device;
        AllocationVisibility = Visible(power);
        PropertyChanged?.Invoke(this, All);
    }

    /// Names the list item for screen readers.
    public override string ToString()
    {
        var label = Device.Port.Label is { } text ? $", {text}" : "";
        var port = $"Port {Number}{label}, {Device.Name ?? (Device.Port.Enabled ? "not connected" : "off")}";
        return Device.Summary is { } status ? $"{port}, {status}" : port;
    }

    private static Visibility Visible(bool visible) => visible ? Visibility.Visible : Visibility.Collapsed;
}

/// One hub's rows under its header.
public sealed partial class HubGroup(string serial) : ObservableCollection<PortRow>
{
    private static readonly PropertyChangedEventArgs All = new(string.Empty);

    public string Serial { get; } = serial;

    public string Title { get; private set; } = "";

    private UsbLink? upstream;

    public string UpstreamDetail { get; private set; } = "";

    public Visibility Usb2Visibility => upstream == UsbLink.Usb2 ? Visibility.Visible : Visibility.Collapsed;

    public Visibility Usb3Visibility => upstream == UsbLink.Usb3 ? Visibility.Visible : Visibility.Collapsed;

    public string PoolText { get; private set; } = "";

    public string PoolDetail { get; private set; } = "";

    public Visibility PoolVisibility => PoolText.Length > 0 ? Visibility.Visible : Visibility.Collapsed;

    public string Notice { get; private set; } = "";

    public Visibility NoticeVisibility => Notice.Length > 0 ? Visibility.Visible : Visibility.Collapsed;

    public Visibility UpdateVisibility { get; private set; } = Visibility.Collapsed;

    public Visibility RequiredVisibility { get; private set; } = Visibility.Collapsed;

    public string UpdateHelp { get; private set; } = "";

    public Action<string>? UpdateFirmware { get; set; }

    public Action<string>? OpenDetails { get; set; }

    public void InstallUpdate() => UpdateFirmware?.Invoke(Serial);

    public void ShowDetails() => OpenDetails?.Invoke(Serial);

    public override string ToString() => Title;

    public void Update(HubDevices hub, bool updating, bool power)
    {
        Title = hub.Hub.Title;
        upstream = hub.Hub.Upstream();
        UpstreamDetail = hub.Hub.UpstreamDetail() ?? "";
        PoolText = hub.Hub.PoolText() ?? "";
        PoolDetail = hub.Hub.PoolDetail() ?? "";
        Notice = hub.Hub.Message() ?? "";
        var update = hub.Hub.Update;
        UpdateVisibility = update is not null && !updating ? Visibility.Visible : Visibility.Collapsed;
        RequiredVisibility = update?.Required == true ? Visibility.Visible : Visibility.Collapsed;
        UpdateHelp = update is null ? "" : $"Installed: IasisOS {hub.Hub.Firmware}\nAvailable: IasisOS {update.Version}";
        OnPropertyChanged(All);
        var index = 0;
        foreach (var device in hub.Devices)
        {
            var existing = this.Skip(index).FirstOrDefault(row => row.Id == device.Id);
            if (existing is null)
            {
                existing = new PortRow(device);
                Insert(index, existing);
            }
            else
            {
                var at = IndexOf(existing);
                if (at != index)
                {
                    Move(at, index);
                }
            }
            existing.Update(device, power);
            index++;
        }
        while (Count > index)
        {
            RemoveAt(Count - 1);
        }
    }
}
