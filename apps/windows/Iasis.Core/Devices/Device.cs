using System.Globalization;
using Iasis.Agent;

namespace Iasis.Devices;

public readonly record struct DeviceId(string Hub, int Port);

/// One port's row: what is attached and what can be done with it. The agent words it.
public sealed record Device(
    string HubTitle,
    string Serial,
    uint? Session,
    Port Port,
    JobRecord? Job)
{
    public DeviceId Id => new(Serial, Port.Number);

    public PortDisplay Display => Port.Display;

    /// USB can stay connected with power off. A restart can retain a name without USB.
    public bool IsPresent => Port.UsbDevice is not null || Port.Usb == Usb.InterfaceUnavailable
        || (Port.Enabled && (Port.Occupied || Port.Device is not null));

    public string? Name => Display.Name?.Text;

    /// A supply drives the port even without a USB device, and takes no device actions.
    public bool HasDevice => IsPresent && Port.PowerPolicy.Mode != PolicyMode.Supply;

    public static string ShortName(string name) => name.Split(" (")[0];

    /// Windows sees the device but hasn't bound a driver to its USB interface. Windows Update
    /// supplies Apple's driver.
    public bool NeedsDriver => Port is { Enabled: true, Usb: Usb.InterfaceUnavailable };

    public Mark Mark => Display.Activity switch
    {
        null => Mark.None,
        { Kind: ActivityMark.Progress, Percent: var percent } => Mark.Progress(percent / 100.0),
        { Kind: ActivityMark.Complete } => Mark.Complete,
        { Kind: ActivityMark.Intervention } => Mark.Intervention,
        { Kind: ActivityMark.Failed } => Mark.Failed,
        _ => Mark.Unconfirmed,
    };

    public Target Target => new(Port.Number, Port.Generation, Port.Ecid);

    public bool AppearsInTrayMenu => IsPresent || Port.Fault is not null || Port.Status is PortStatus.Working;

    // The native tray popup carries only text for submenus. The tab aligns each status on the right.
    public string TrayLabel
    {
        get
        {
            var title = Name is { } name ? $"{Port.Number}  {ShortName(name)}" : $"Port {Port.Number}";
            var mark = Mark;
            var status = mark.Kind switch
            {
                _ when Display.PowerStatus is { } attention => attention.Text,
                MarkKind.Progress when mark.Fraction is { } fraction => $"{fraction * 100:0}%",
                MarkKind.Progress => "⟳",
                MarkKind.Complete => "✓",
                MarkKind.Intervention => "!",
                MarkKind.Failed => "×",
                MarkKind.Unconfirmed => "?",
                _ => null,
            };
            return status is null ? title : $"{title}\t{status}";
        }
    }

    /// The same attachment as this one, if it is still there. An ECID survives a restart; until
    /// it is known, only the same hub session and port generation match.
    public Device? Follow(Device? current)
    {
        if (current is null || !current.AppearsInTrayMenu || current.Session != Session)
        {
            return null;
        }
        if (Port.Ecid is { } ecid)
        {
            return current.Port.Ecid == ecid ? current : null;
        }
        return current.Port.Generation == Port.Generation ? current : null;
    }
}

/// The one mark at the end of a row.
public sealed record Mark(MarkKind Kind, double? Fraction = null)
{
    public static Mark None { get; } = new(MarkKind.None);
    public static Mark Complete { get; } = new(MarkKind.Complete);
    public static Mark Intervention { get; } = new(MarkKind.Intervention);
    public static Mark For(OperationState state) => state switch
    {
        OperationState.Complete => Complete,
        OperationState.Failed => Failed,
        OperationState.Intervention => Intervention,
        OperationState.Unconfirmed => Unconfirmed,
        _ => Progress(null),
    };

    public static Mark Failed { get; } = new(MarkKind.Failed);
    public static Mark Unconfirmed { get; } = new(MarkKind.Unconfirmed);

    public static Mark Progress(double? fraction) => new(MarkKind.Progress, fraction);
}

public enum MarkKind { None, Progress, Complete, Intervention, Failed, Unconfirmed }

public sealed record HubDevices(Hub Hub, List<Device> Devices, bool UpdateAvailable);

public static class StateDevices
{
    public static List<HubDevices> HubDevices(this AgentState state) => state.Hubs.Select(hub => new HubDevices(
        hub,
        hub.Ports.Select(port => new Device(
            hub.Title,
            hub.Serial,
            hub.Session,
            port,
            port.Job is { } id ? state.Jobs.FindLast(job => job.Id == id) : null)).ToList(),
        hub.Update is not null && !state.UpdatingHubs.Contains(hub.Serial))).ToList();

    // The menu captures a specific attachment for Cycle Power, even if the
    // replacement would have the same name and status.
    public static bool SameTray(this IReadOnlyList<HubDevices> groups, IReadOnlyList<HubDevices> other)
    {
        static (DeviceId, string, uint?, Target, bool, ulong?) Item(Device device) =>
            (device.Id, device.TrayLabel, device.Session, device.Target, device.Port.PowerCycle, device.Job?.Id);

        return groups.Count == other.Count && groups.Zip(other).All(pair =>
        {
            var (a, b) = pair;
            return a.Hub.Serial == b.Hub.Serial && a.Hub.Title == b.Hub.Title && a.UpdateAvailable == b.UpdateAvailable
                && a.Hub.TrayMessage() == b.Hub.TrayMessage()
                && a.Devices.Where(d => d.AppearsInTrayMenu).Select(Item)
                    .SequenceEqual(b.Devices.Where(d => d.AppearsInTrayMenu).Select(Item));
        });
    }

    public static List<Device> Devices(this AgentState state) => state.HubDevices().SelectMany(hub => hub.Devices).ToList();

    // Each snapshot is decoded afresh. Compare the contents of the collections,
    // including the fields that can change without a new job or image ID.
    public static bool SameActivity(this AgentState state, AgentState other) =>
        state.Hubs.Select(h => (h.Serial, h.Title)).SequenceEqual(other.Hubs.Select(h => (h.Serial, h.Title)))
        && state.Jobs.Count == other.Jobs.Count && state.Jobs.Zip(other.Jobs).All(pair =>
        {
            var (a, b) = pair;
            return a.Id == b.Id && a.CanCancel == b.CanCancel && a.Kind == b.Kind && a.Hub == b.Hub && a.Port == b.Port
                && a.Device == b.Device && a.Serial == b.Serial && a.DeviceKind == b.DeviceKind
                && a.StartedAt == b.StartedAt && a.FinishedAt == b.FinishedAt && a.Operations.SequenceEqual(b.Operations)
                && a.Run.Ecid == b.Run.Ecid && a.Run.Steps.SequenceEqual(b.Run.Steps);
        });

    public static bool SameImages(this ImageStore store, ImageStore other) =>
        store.Fetch == other.Fetch && store.Error == other.Error && store.Images.Count == other.Images.Count
        && store.Images.Zip(other.Images).All(pair =>
        {
            var (a, b) = pair;
            return a.Id == b.Id && a.Os == b.Os && a.Version == b.Version && a.Build == b.Build && a.Bytes == b.Bytes
                && a.Summary == b.Summary && a.Ready == b.Ready && a.Error == b.Error && a.Path == b.Path
                && a.InUse == b.InUse && a.Models.SequenceEqual(b.Models);
        });

    public static Image? Fetching(this ImageStore store) => store.Images.FirstOrDefault(image => image.Id == store.Fetch?.Id);

    /// Only retry a fault on its own. A group power-on skips enabled ports.
    public static bool RetriesPower(this IReadOnlyList<Device> devices) =>
        devices is [{ Port: { Enabled: true, Fault: not null } }];

    public static List<PowerRequest> PowerRequests(this IReadOnlyList<Device> devices, bool on)
    {
        var requests = new List<PowerRequest>();
        foreach (var device in devices.Where(d => d.Port.Enabled != on || (on && devices.RetriesPower())))
        {
            if (!device.Port.Switchable)
            {
                return [];
            }
            var supply = on && device.Port.PowerPolicy is { Mode: PolicyMode.Supply, Millivolts: int mv, Milliamps: int ma }
                ? new SupplyProfile(mv, ma)
                : null;
            requests.Add(new PowerRequest(device.Serial, device.Port.Number, on, supply));
        }
        return requests;
    }

    /// Capture the hub session and port generation so replacements can't inherit pending actions.
    public static List<Selection>? Selections(this IEnumerable<Device> devices)
    {
        var hubs = new List<Selection>();
        foreach (var device in devices)
        {
            if (device.Session is not { } session)
            {
                return null;
            }
            if (hubs.FirstOrDefault(hub => hub.Hub == device.Serial) is { } hub)
            {
                hub.Targets.Add(device.Target);
            }
            else
            {
                hubs.Add(new Selection(device.Serial, session, [device.Target]));
            }
        }
        return hubs;
    }
}

/// The requests a selection supports.
public sealed class DeviceActions
{
    public DfuRequest? Dfu { get; }
    public RestartRequest? Restart { get; }
    public PowerCycleRequest? PowerCycle { get; }
    public AdvanceSetupRequest? AdvanceSetup { get; }
    public List<Selection>? Revive { get; }
    public List<Selection>? Restore { get; }
    public List<PowerRequest> PowerOn { get; }
    public List<PowerRequest> PowerOff { get; }
    public string PowerOnTitle { get; }
    public string PowerOffTitle { get; }

    public DeviceActions(IReadOnlyList<Device> selected)
    {
        PowerOn = selected.PowerRequests(true);
        PowerOff = selected.PowerRequests(false);
        var retry = selected.RetriesPower();
        string Turn(List<PowerRequest> requests, string direction) => selected.Count > 1 && requests.Count > 0
            ? $"Turn {requests.Count} {(requests.Count == 1 ? "Port" : "Ports")} {direction}" : $"Turn Power {direction}";
        PowerOffTitle = Turn(PowerOff, "Off");
        PowerOnTitle = retry ? "Retry Power" : Turn(PowerOn, "On");

        if (selected is [var single] && single.Port.PowerCycle && selected.Selections() is { } cycle)
        {
            PowerCycle = new PowerCycleRequest(cycle);
        }

        var devices = selected.Where(device => device.HasDevice).ToList();
        if (devices.Any(device => !device.Port.Occupied || device.Session is null))
        {
            return;
        }

        List<Selection>? Targets(Func<Port, bool> accepts, Func<Port, bool>? skip = null)
        {
            var targets = devices.Where(device => skip?.Invoke(device.Port) != true).ToList();
            return targets.Count > 0 && targets.All(device => accepts(device.Port)) ? targets.Selections() : null;
        }

        // A missing prerequisite is asked for when the restore starts.
        Restore = Revive = Targets(p => p.Restore || p.Needs is not null);
        if (Targets(p => p.Restart) is { } restart)
        {
            Restart = new RestartRequest(restart);
        }
        if (Targets(p => p.Dfu == DfuAction.Enter, p => p.Dfu == DfuAction.Complete) is { } dfu)
        {
            Dfu = new DfuRequest(dfu);
        }
        if (Targets(p => p.AdvanceSetup is not null, p => p.AdvanceSetup == SetupAction.Complete) is { } setup)
        {
            AdvanceSetup = new AdvanceSetupRequest(setup);
        }
    }

    public static int Count(IReadOnlyList<Selection> hubs) => hubs.Sum(hub => hub.Targets.Count);
}

public sealed record RestoreConfirmation(RestorePlan Plan)
{
    /// Pin each known build so a catalog refresh cannot change the selection.
    public RestoreRequest Request(bool latest) => new(
        Plan.Devices.Select(planned => new Confirmed(planned.Ecid, planned.Offer?.Chosen(latest)?.Build)).ToList(),
        latest, Plan.Options);

    /// Names the model only when one device is planned.
    public string Title => $"Restore {Plan.Devices switch
    {
        [{ Device: { } device }] => $"“{Device.ShortName(device)}”",
        [_] => "this device",
        _ => $"{Plan.Devices.Count} devices",
    }} to factory settings?";

    public const string Message = "This erases all data and can't be undone.";
}

/// Compares strings as Finder does, with digit runs as numbers.
public static class Numeric
{
    public static int Compare(string left, string right)
    {
        int i = 0, j = 0;
        while (i < left.Length && j < right.Length)
        {
            if (char.IsAsciiDigit(left[i]) && char.IsAsciiDigit(right[j]))
            {
                var start = i;
                while (i < left.Length && char.IsAsciiDigit(left[i]))
                {
                    i++;
                }
                var other = j;
                while (j < right.Length && char.IsAsciiDigit(right[j]))
                {
                    j++;
                }
                var a = left[start..i].TrimStart('0');
                var b = right[other..j].TrimStart('0');
                var order = a.Length != b.Length ? a.Length.CompareTo(b.Length) : string.CompareOrdinal(a, b);
                if (order != 0)
                {
                    return order;
                }
            }
            else
            {
                var order = char.ToUpperInvariant(left[i]).CompareTo(char.ToUpperInvariant(right[j]));
                if (order != 0)
                {
                    return order;
                }
                i++;
                j++;
            }
        }
        return (left.Length - i).CompareTo(right.Length - j);
    }
}

public static class PowerReadings
{
    /// Volts or amps, or nothing without a value.
    public static string Thousandths(int? value) => value is int thousandths
        ? ((decimal)thousandths / 1000).ToString("0.######", CultureInfo.CurrentCulture) : "";

    /// The supply as entered, if the hub can set it: 0.02 V and 0.05 A steps.
    public static PowerPolicy? Supply(string volts, string amps) =>
        Setting(volts, 4.2m, 20, 0.02m) is int millivolts && Setting(amps, 0.05m, 4, 0.05m) is int milliamps
            ? new(PolicyMode.Supply, Millivolts: millivolts, Milliamps: milliamps) : null;

    private static int? Setting(string text, decimal low, decimal high, decimal step) =>
        decimal.TryParse(text, NumberStyles.Float, CultureInfo.CurrentCulture, out var value)
            && value >= low && value <= high && value % step == 0 ? (int)(value * 1000) : null;

    /// A measured voltage, such as "15.02 V".
    public static string Volts(int? millivolts) =>
        millivolts is int mv ? $"{((decimal)mv / 1000).ToString("0.00", CultureInfo.CurrentCulture)} V" : "—";

    /// A measured current, such as "2.643 A".
    public static string Amps(int? microamps) =>
        microamps is int ua ? $"{((decimal)ua / 1_000_000).ToString("0.000", CultureInfo.CurrentCulture)} A" : "—";
}

public static class DeviceKinds
{
    /// Null for an archive whose system Iasis doesn't recognise.
    public static DeviceKind? OfSystem(string os) => os switch
    {
        "macOS" => DeviceKind.Mac,
        "iPadOS" => DeviceKind.IPad,
        "iOS" => DeviceKind.IPhone,
        "tvOS" => DeviceKind.AppleTv,
        "watchOS" => DeviceKind.AppleWatch,
        "visionOS" => DeviceKind.AppleVision,
        "HomePod Software" => DeviceKind.HomePod,
        _ => null,
    };
}
