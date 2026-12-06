using System.Globalization;
using Iasis.Agent;

namespace Iasis.Devices;

public readonly record struct DeviceId(string Hub, int Port);

/// One port's row: what is attached and what can be done with it.
public sealed record Device(
    string HubTitle,
    string Serial,
    uint? Session,
    Port Port,
    Prerequisite? Needs)
{
    public DeviceId Id => new(Serial, Port.Number);

    public OperationRun? Run => Port.Run;

    /// During a restart the agent retains the identity while the port is unoccupied.
    public bool IsPresent => Port.Enabled && (Port.Occupied || Port.Device is not null);

    public string Name =>
        !Port.Enabled ? "Off"
        : Port.Device is { } device ? device
        : !Port.Occupied ? "Empty"
        : Port.Hint == Hint.Identifying ? "Identifying…"
        : "Unknown Device";

    public string ShortName => Name.Split(" (")[0];

    public DeviceKind? Kind => Port.Device is { } device ? DeviceKinds.Of(device) : null;

    public string? State => Port.Mode switch
    {
        AppleMode.Dfu or AppleMode.KisDfu => "DFU",
        AppleMode.PortDfu => "Port DFU",
        AppleMode.Recovery => "Recovery",
        AppleMode.Kis => "Debug USB",
        AppleMode.Restore => "Restore",
        AppleMode.Booted => "Booted",
        _ => null,
    };

    /// Matches the hexadecimal ECID shown in Apple Configurator.
    public string? Ecid => Port.Ecid is { } hex && ulong.TryParse(hex, NumberStyles.HexNumber, CultureInfo.InvariantCulture, out var value)
        ? "0x" + value.ToString("X", CultureInfo.InvariantCulture)
        : null;

    public Note? Note
    {
        get
        {
            if (Attention is { } attention)
            {
                return attention;
            }
            if (Port.Hint is not null || Run?.InProgress() == true || Port.Mode == AppleMode.Booted || State is not { } state)
            {
                return null;
            }
            return new Note(state);
        }
    }

    public Note? Attention =>
        Port.Fault is { } fault ? new Note(fault, Alert: true)
        : Port.Hint is { } hint && Note.For(hint, Run) is { } note ? note
        : Port.Usb == Usb.InterfaceUnavailable ? Note.WaitingForDriver
        : null;

    public Mark Mark
    {
        get
        {
            if (Run is { } run)
            {
                return run.Mark(waitingForImage: Port.Awaiting is not null);
            }
            return Port.Job?.Phase switch
            {
                RestorePhase.Preparing or RestorePhase.Running => Mark.Progress(null),
                RestorePhase.Failed => Mark.Failed,
                RestorePhase.Unconfirmed => Mark.Unconfirmed,
                _ => Mark.None,
            };
        }
    }

    public string? Activity => Run?.Activity() ?? (Port.Job is { } job ? job.Phase.Title(job.Operation) : null);

    public Target Target => new(Port.Number, Port.Generation, Port.Ecid);

    /// Without USB, the agent names only Apple devices.
    public bool IsApple =>
        Port.Usb == Usb.Apple || Port.Ecid is not null || Port.Model is not null || (Port.Usb == Usb.Absent && Port.Device is not null);

    public bool AppearsInTrayMenu => IsPresent || !Port.Enabled || Run?.InProgress() == true;

    public string? TraySubtitle => Mark == Mark.None ? Note?.Text : Activity ?? Note?.Text;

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

public sealed record Note(string Text, string? Detail = null, bool Alert = false)
{
    /// Windows sees the device but hasn't bound a driver to its USB interface.
    public static Note WaitingForDriver { get; } = new(
        "Waiting for USB Driver",
        "Windows found this device but hasn't loaded its USB driver. If it stays unavailable, install Apple's USB drivers from Windows Update.");

    public static Note? For(Hint hint, OperationRun? run) => hint switch
    {
        Hint.Identifying => null,
        Hint.Restarting => new("Restarting"),
        Hint.EnteringDfu => new("Entering DFU"),
        Hint.DfuNotConfirmed => new(
            "DFU Not Confirmed",
            "The host hasn't detected the device in DFU. Check the data cable and DFU port, or put the device in DFU manually."),
        Hint.WaitingForImage => new("Waiting for Image", "Installation starts when the image finishes downloading."),
        Hint.ContinueOnDevice => new("Continue on Device", run?.Steps.FirstOrDefault(step => step.State == StepState.OnDevice)?.Error),
        Hint.WaitingForPower => new(
            "Waiting for Power",
            "Disconnect some devices or give the hub more power. If a supply is already connected, use one with a higher power rating."),
        Hint.Unlock => new("Unlock to Identify Device"),
        Hint.NotDfuPort => new("Not the DFU Port", "Connect the cable to the Mac's DFU port to enter DFU or restore."),
        _ => null,
    };
}

/// The one mark at the end of a row.
public sealed record Mark(MarkKind Kind, double? Fraction = null)
{
    public static Mark None { get; } = new(MarkKind.None);
    public static Mark Failed { get; } = new(MarkKind.Failed);
    public static Mark Unconfirmed { get; } = new(MarkKind.Unconfirmed);

    public static Mark Progress(double? fraction) => new(MarkKind.Progress, fraction);
}

public enum MarkKind { None, Progress, Failed, Unconfirmed }

public static class RestorePhaseTitles
{
    public static string? Title(this RestorePhase phase, Operation operation) => phase switch
    {
        RestorePhase.Preparing => "Preparing",
        RestorePhase.Running => operation.Running(),
        RestorePhase.Failed => $"{operation.Title()} Failed",
        RestorePhase.Unconfirmed => $"{operation.Title()} Outcome Unknown",
        _ => null,
    };

    public static string Title(this Operation operation) => operation == Operation.Restore ? "Restore" : "Revive";

    public static string Running(this Operation operation) => operation == Operation.Restore ? "Restoring" : "Reviving";
}

public sealed record HubDevices(Hub Hub, string Title, List<Device> Devices);

public static class StateDevices
{
    public static string Title(this AgentState state, Hub hub)
    {
        var matches = state.Hubs.Where(other => string.Equals(other.DisplayName, hub.DisplayName, StringComparison.OrdinalIgnoreCase)).ToList();
        if (matches.Count <= 1)
        {
            return hub.DisplayName;
        }
        var suffix = hub.Serial.Length > 4 ? hub.Serial[^4..] : hub.Serial;
        var unique = !matches.Any(other => other.Serial != hub.Serial && other.Serial.EndsWith(suffix, StringComparison.Ordinal));
        return $"{hub.DisplayName} · {(unique ? suffix : hub.Serial)}";
    }

    public static List<HubDevices> HubDevices(this AgentState state) => state.Hubs.Select(hub =>
    {
        var title = state.Title(hub);
        return new HubDevices(hub, title, hub.Ports.Select(port => new Device(
            title,
            hub.Serial,
            hub.Session,
            port,
            state.Missing.FirstOrDefault(missing => missing.Id == port.Needs))).ToList());
    }).ToList();

    public static List<Device> Devices(this AgentState state) => state.HubDevices().SelectMany(hub => hub.Devices).ToList();

    public static int WaitingForDownload(this AgentState state) =>
        state.Images.Fetch is { } fetch ? state.Hubs.SelectMany(hub => hub.Ports).Count(port => port.Awaiting == fetch.Id) : 0;

    public static Image? Fetching(this ImageStore store) => store.Images.FirstOrDefault(image => image.Id == store.Fetch?.Id);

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

    /// The hubs' power warnings for a restore or revive, each under its hub's title.
    /// Names each hub only when there's more than one.
    public static string? PowerWarning(this AgentState state, IEnumerable<Selection> selections)
    {
        var warnings = state.Hubs
            .Where(hub => hub.RestorePowerWarning is not null && selections.Any(selection => selection.Hub == hub.Serial))
            .Select(hub => state.Hubs.Count > 1 ? $"{state.Title(hub)}\n{hub.RestorePowerWarning}" : hub.RestorePowerWarning!)
            .ToList();
        return warnings.Count == 0 ? null : string.Join("\n\n", warnings);
    }
}

/// The requests a selection supports. Each needs every selected device.
public sealed class DeviceActions
{
    public DfuRequest? Dfu { get; }
    public RebootRequest? Restart { get; }
    public AdvanceSetupRequest? AdvanceSetup { get; }
    /// Covers both restore and revive.
    public List<Selection>? Restore { get; }

    public DeviceActions() { }

    public DeviceActions(IEnumerable<Device> rows)
    {
        var devices = rows.Where(device => device.IsPresent).ToList();
        if (devices.Count == 0 || !devices.All(device => device.Port.Occupied))
        {
            return;
        }
        if (devices.Selections() is { } hubs)
        {
            if (devices.All(device => device.Port.Restore))
            {
                Restore = hubs;
            }
            if (devices.All(device => device.Port.Reboot))
            {
                Restart = new RebootRequest(hubs);
            }
        }
        var entering = devices.Where(device => device.Port.Mode is not (AppleMode.Dfu or AppleMode.KisDfu)).ToList();
        if (entering.Count > 0 && entering.All(device => device.Port.Dfu) && entering.Selections() is { } dfu)
        {
            Dfu = new DfuRequest(dfu);
        }
        // Leave out devices that already have everything the restore settings ask for.
        if (devices.All(device => device.Port.AdvanceSetup is not null)
            && devices.Where(device => device.Port.AdvanceSetup!.Count > 0).Selections() is { Count: > 0 } setup)
        {
            AdvanceSetup = new AdvanceSetupRequest(setup);
        }
    }

    public bool IsEmpty => Dfu is null && Restart is null && AdvanceSetup is null && Restore is null;
}

public sealed record RestoreChoice(string Title, bool Latest);

public sealed record RestoreConfirmation(List<Planned> Planned, string? DeviceName = null)
{
    public List<string> Ecids => Planned.Select(planned => planned.Ecid).ToList();

    public string Title => Planned.Count == 0
        ? "No Devices Identified"
        : $"Restore {(Planned.Count == 1 ? $"“{DeviceName ?? Planned[0].Ecid}”" : $"{Planned.Count} devices")} to factory settings?";

    public string Message => Planned.Count == 0
        ? "Check the devices and their connections, then try again."
        : "This erases all data and can't be undone.";

    public List<RestoreChoice> Choices =>
        Planned.Count == 0 ? []
        : Planned.Any(planned => planned.Offer?.Newer() is not null)
            ? [new("Restore with Latest Signed Releases", true), new("Prefer Local Images and Restore", false)]
            : [new("Restore", false)];
}

public static class Offers
{
    /// The latest signed release, when it is newer than the image the store holds.
    public static Release? Newer(this Offer offer)
    {
        if (offer.Held is not { } held || offer.Latest is not { } latest)
        {
            return null;
        }
        var version = Numeric.Compare(held.Version, latest.Version);
        var older = version == 0 ? Numeric.Compare(held.Build, latest.Build) < 0 : version < 0;
        return older ? latest : null;
    }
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
    public static string Reading(this PortPower power)
    {
        var volts = Scaled(power.Millivolts, 1000);
        var current = power.Milliamps is > 0 and < 1000 ? $"{power.Milliamps} mA" : $"{Scaled(power.Milliamps, 1000)} A";
        var watts = Scaled((long)power.Millivolts * power.Milliamps, 1_000_000);
        return $"{(power.Source == PowerSource.Pd ? "" : "USB ")}{volts} V {current} ({watts} W)";
    }

    public static int WholeWatts(uint milliwatts) => (int)((milliwatts + 500) / 1000);

    private static string Scaled(long value, long divisor) =>
        ((decimal)value / divisor).ToString("0.######", CultureInfo.CurrentCulture);
}

public enum DeviceKind { Tablet, Phone, Laptop, MacMini, MacStudio, MacPro, Desktop, HomePodMini, HomePod, AppleTv, Watch, Vision, Unknown }

public static class DeviceKinds
{
    private static readonly (string Prefix, DeviceKind Kind)[] Prefixes =
    [
        ("ipad", DeviceKind.Tablet),
        ("iphone", DeviceKind.Phone),
        ("macbook", DeviceKind.Laptop),
        ("mac mini", DeviceKind.MacMini),
        ("mac studio", DeviceKind.MacStudio),
        ("mac pro", DeviceKind.MacPro),
        ("imac", DeviceKind.Desktop),
        ("mac", DeviceKind.Desktop),
        ("homepod mini", DeviceKind.HomePodMini),
        ("homepod", DeviceKind.HomePod),
        ("audioaccessory", DeviceKind.HomePod),
        ("apple tv", DeviceKind.AppleTv),
        ("appletv", DeviceKind.AppleTv),
        ("apple watch", DeviceKind.Watch),
        ("apple vision", DeviceKind.Vision),
    ];

    public static DeviceKind Of(string name)
    {
        var lower = name.ToLowerInvariant();
        foreach (var (prefix, kind) in Prefixes)
        {
            if (lower.StartsWith(prefix, StringComparison.Ordinal))
            {
                return kind;
            }
        }
        return DeviceKind.Unknown;
    }

    /// Null for an archive whose system Iasis doesn't recognise.
    public static DeviceKind? OfSystem(string os) => os switch
    {
        "macOS" => DeviceKind.Laptop,
        "iPadOS" => DeviceKind.Tablet,
        "iOS" => DeviceKind.Phone,
        "tvOS" => DeviceKind.AppleTv,
        "watchOS" => DeviceKind.Watch,
        "visionOS" => DeviceKind.Vision,
        "HomePod Software" => DeviceKind.HomePod,
        _ => null,
    };
}
