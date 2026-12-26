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

    private PortDisplay Display => Device.Display;

    /// A present device the agent hasn't identified shows a question mark.
    public string KindGlyph => Device.Name is null ? "" : Glyphs.Kind(Device.Port.Kind);

    public string Name => Device.Name ?? "";

    public string Label => Device.Port.Label ?? "";

    /// The name reads secondary until the agent identifies a device.
    public Style? NameStyle => Display.Name?.Placeholder == true ? Theme.Style("Secondary") : null;

    private Remark? Status => power ? Display.PowerStatus : Display.Status;

    public string StatusText => Status?.Text ?? "";

    public Style StatusStyle => Theme.Style(Status?.Alert == true ? "Critical" : "Secondary");

    private Indicator<UsbLink>? Link => power ? null : Display.Link;

    public Visibility Usb2Visibility => Visible(Link?.Kind is UsbLink.Usb or UsbLink.Usb2);

    public Visibility Usb3Visibility => Visible(Link?.Kind == UsbLink.Usb3);

    private PowerMark? Power => Display.Power?.Kind;

    public string PowerGlyph => Power switch
    {
        PowerMark.Waiting => "\uE823",
        PowerMark.Fault => Glyphs.Warning,
        null => "",
        _ => Glyphs.Bolt,
    };

    public Style PowerStyle => Theme.Style(Power switch
    {
        PowerMark.Supply => "IconSupply",
        PowerMark.Waiting => "IconCaution",
        PowerMark.Fault => "IconCritical",
        _ => "IconSecondary",
    });

    public Visibility Circle => Visible(Power == PowerMark.Supply);

    public Visibility Slash => Visible(Power == PowerMark.Off);

    public double PowerSize => Power == PowerMark.Supply ? 11 : 16;

    public string ConnectionHelp => string.Join(", ", new[] { Link?.Help, PowerHelp }
        .Where(text => !string.IsNullOrEmpty(text)));

    public string PowerHelp => Display.Power?.Help ?? "";

    public string Reading => power ? Display.Rating ?? "" : "";

    public string Policy => power ? Display.Policy ?? "" : "";

    public Mark Mark => Device.Mark;

    public string Activity => Display.Activity?.Help ?? "";

    private bool power;

    public void Update(Device device, bool showsPower)
    {
        var old = Device;
        var reading = Reading;
        Device = device;
        var changed = power != showsPower || old.Port.Label != device.Port.Label || old.Port.Kind != device.Port.Kind
            || old.IsPresent != device.IsPresent || old.Display.Name != Display.Name || old.Display.Status != Display.Status
            || old.Display.PowerStatus != Display.PowerStatus || old.Display.Power != Display.Power
            || old.Display.Link != Display.Link || old.Display.Activity != Display.Activity || old.Display.Policy != Display.Policy;
        power = showsPower;
        if (changed)
        {
            PropertyChanged?.Invoke(this, All);
        }
        else if (reading != Reading)
        {
            PropertyChanged?.Invoke(this, new PropertyChangedEventArgs(nameof(Reading)));
        }
    }

    /// Names the list item for screen readers.
    public override string ToString() => Description;

    public string Description
    {
        get
        {
            var label = Device.Port.Label is { } text ? $", {text}" : "";
            var port = $"Port {Number}{label}";
            // A supply drives its port without knowing what's there.
            var name = Device.Name ?? (Device.IsPresent ? null : "not connected");
            var status = Display.Status?.Text ?? Display.Activity?.Help;
            return string.Join(", ", new[] { port, name, status, PowerHelp, Policy }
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

    public void Update(HubDevices hub, bool power)
    {
        Title = hub.Hub.Title;
        var display = hub.Hub.Display;
        upstream = display.Link?.Kind;
        UpstreamDetail = display.Link?.Help ?? "";
        PoolText = display.Budget?.Text ?? "";
        PoolDetail = display.Budget?.Help ?? "";
        Notice = display.Message ?? "";
        var update = hub.Hub.Update;
        UpdateVisibility = hub.UpdateAvailable ? Visibility.Visible : Visibility.Collapsed;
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
