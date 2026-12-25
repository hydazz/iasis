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
    public string KindGlyph => Device.IsPresent ? Glyphs.Port(Device) : "";

    public string Name => Device.Name ?? "";

    public string Label => Device.Port.Label ?? "";

    /// The name reads secondary until the agent identifies a device.
    public Style? NameStyle => Device.Port.Device is null && !Device.IsSupply ? Theme.Style("Secondary") : null;

    public string StatusText => (power ? Device.PowerIssue : null) ?? Device.RowStatus ?? "";

    public Style StatusStyle => Theme.Style(Device.Port.Fault is not null || Device.Mark.Kind == MarkKind.Failed ? "Critical"
        : Device.Indicator == PowerMark.Waiting || Device.Port.Status is PortStatus.Supplying { Voltage: not SupplyVoltage.AtSetpoint } ||
        Device.Mark.Kind is MarkKind.Intervention or MarkKind.Unconfirmed ? "Caution" : "Secondary");

    private UsbLink? Link => !power && Device.Port.Enabled ? Device.Port.Link : null;

    public Visibility Usb2Visibility => Visible(Link is UsbLink.Usb or UsbLink.Usb2);

    public Visibility Usb3Visibility => Visible(Link == UsbLink.Usb3);

    public string PowerGlyph => Device.Indicator switch
    {
        PowerMark.Waiting => "\uE823",
        PowerMark.Fault => Glyphs.Warning,
        PowerMark.None => "",
        _ => Glyphs.Bolt,
    };

    public Style PowerStyle => Theme.Style(Device.Indicator switch
    {
        PowerMark.Supply => "IconSupply",
        PowerMark.Waiting => "IconCaution",
        PowerMark.Fault => "IconCritical",
        _ => "IconSecondary",
    });

    public Visibility Circle => Visible(Device.Indicator == PowerMark.Supply);

    public Visibility Slash => Visible(Device.Indicator == PowerMark.Off);

    public double PowerSize => Device.Indicator == PowerMark.Supply ? 11 : 16;

    public string ConnectionHelp => string.Join(", ", new[] { Link?.Title(Device.Port.LinkMbps), PowerHelp }
        .Where(text => !string.IsNullOrEmpty(text)));

    public string PowerHelp => Device.PowerHelp ?? "";

    public string Reading => power ? Device.PowerRating : "";

    public string Policy => power && Device.Port.PowerPolicy.Mode is PolicyMode.Limit or PolicyMode.Priority
        ? Device.Port.PowerPolicy.Title() : "";

    public Mark Mark => Device.Mark;

    public string Activity => Device.Activity ?? "";

    private bool power;

    public void Update(Device device, bool showsPower)
    {
        Device = device;
        power = showsPower;
        PropertyChanged?.Invoke(this, All);
    }

    /// Names the list item for screen readers.
    public override string ToString() => Description;

    public string Description
    {
        get
        {
            var label = Device.Port.Label is { } text ? $", {text}" : "";
            var port = $"Port {Number}{label}, {Device.Name ?? "not connected"}";
            var status = Device.RowStatus ?? Device.Activity;
            return string.Join(", ", new[] { port, status, PowerHelp, Policy }
                .Where(text => !string.IsNullOrEmpty(text)));
        }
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

    public Visibility IndicatorsVisibility => Visible(PoolText.Length > 0 || upstream is not null);
    public Visibility PoolVisibility => Visible(PoolText.Length > 0);

    public string Notice { get; private set; } = "";

    public Visibility NoticeVisibility => Notice.Length > 0 ? Visibility.Visible : Visibility.Collapsed;

    public Visibility UpdateVisibility { get; private set; } = Visibility.Collapsed;

    public Visibility RequiredVisibility { get; private set; } = Visibility.Collapsed;

    public string UpdateHelp { get; private set; } = "";

    public Action<string>? OpenDetails { get; set; }

    public void ShowDetails() => OpenDetails?.Invoke(Serial);

    public string DetailsName => $"{Title} Hub Details";

    public Style ButtonStyle => Theme.Style(selected ? "AccentButtonStyle" : "HubHeaderButton");

    private bool selected;

    public void Select(bool selected)
    {
        if (this.selected == selected)
        {
            return;
        }
        this.selected = selected;
        OnPropertyChanged(new PropertyChangedEventArgs(nameof(ButtonStyle)));
    }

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

    private static Visibility Visible(bool visible) => visible ? Visibility.Visible : Visibility.Collapsed;
}
