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

    public int Number => Device.Port.Number;

    public Hue Hue => Device.Port.Light.Hue;

    public bool Pulse => Device.Port.Light.Pulse;

    /// A present device the agent hasn't identified shows a question mark.
    public string KindGlyph => Device.IsPresent ? Glyphs.Kind(Device.Port.Kind) : "";

    public string Name => Device.Name;

    /// The name reads secondary until the agent identifies a device.
    public Style? NameStyle => Device.Port.Device is null ? Theme.Style("Secondary") : null;

    public string NoteText => Device.Note?.Text ?? "";

    public Style NoteStyle => Theme.Style(Device.Note?.Alert == true ? "Critical" : "Secondary");

    public string Help => Device.Note is { } note ? $"{Device.Name}\n{note.Detail ?? note.Text}" : Device.Name;

    public Visibility Usb2Visibility => Visible(Device.Port.Link is UsbLink.Usb or UsbLink.Usb2);

    public Visibility Usb3Visibility => Visible(Device.Port.Link == UsbLink.Usb3);

    public string LinkHelp => Device.Port.Link?.Title(Device.Port.LinkMbps) ?? "";

    public Visibility PowerVisibility => Visible(Device.Port.Power is { Agreement: PowerAgreement.Pd, Milliamps: > 0 });

    public string PowerHelp => Device.Port.Power is { } power ? $"Powered, {power.Reading()}" : "";

    public Mark Mark => Device.Mark;

    public string Activity => Device.Activity ?? "";

    public void Update(Device device)
    {
        Device = device;
        PropertyChanged?.Invoke(this, All);
    }

    /// Names the list item for screen readers.
    public override string ToString() =>
        Device.TraySubtitle is { } status ? $"Port {Number}, {Name}, {status}" : $"Port {Number}, {Name}";

    private static Visibility Visible(bool visible) => visible ? Visibility.Visible : Visibility.Collapsed;
}

/// One hub's rows under its header.
public sealed partial class HubGroup(string serial) : ObservableCollection<PortRow>
{
    private static readonly PropertyChangedEventArgs All = new(string.Empty);

    public string Serial { get; } = serial;

    public string Title { get; private set; } = "";

    public string Detail { get; private set; } = "";

    private UsbLink? upstream;

    public string UpstreamDetail { get; private set; } = "";

    public Visibility Usb2Visibility => upstream == UsbLink.Usb2 ? Visibility.Visible : Visibility.Collapsed;

    public Visibility Usb3Visibility => upstream == UsbLink.Usb3 ? Visibility.Visible : Visibility.Collapsed;

    public string PoolText { get; private set; } = "";

    public Visibility PoolVisibility => PoolText.Length > 0 ? Visibility.Visible : Visibility.Collapsed;

    public string Notice { get; private set; } = "";

    public Visibility NoticeVisibility => Notice.Length > 0 ? Visibility.Visible : Visibility.Collapsed;

    public Visibility UpdateVisibility { get; private set; } = Visibility.Collapsed;

    public bool CanUpdate { get; private set; }

    public Action<string>? UpdateFirmware { get; set; }

    public void InstallUpdate() => UpdateFirmware?.Invoke(Serial);

    public override string ToString() => Title;

    public void Update(HubDevices hub, bool updating)
    {
        Title = hub.Hub.Title;
        Detail = hub.Hub.Detail();
        upstream = hub.Hub.Upstream();
        UpstreamDetail = hub.Hub.UpstreamDetail() ?? "";
        PoolText = hub.Hub.PoolText() ?? "";
        Notice = hub.Hub.Message() ?? "";
        UpdateVisibility = hub.Hub.Update?.Required == true ? Visibility.Visible : Visibility.Collapsed;
        CanUpdate = !updating;
        OnPropertyChanged(All);
        var index = 0;
        foreach (var device in hub.Devices)
        {
            var existing = this.Skip(index).FirstOrDefault(row => row.Id == device.Id);
            if (existing is null)
            {
                Insert(index, new PortRow(device));
            }
            else
            {
                var at = IndexOf(existing);
                if (at != index)
                {
                    Move(at, index);
                }
                existing.Update(device);
            }
            index++;
        }
        while (Count > index)
        {
            RemoveAt(Count - 1);
        }
    }
}
