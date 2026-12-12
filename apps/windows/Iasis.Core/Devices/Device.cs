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

    public string Name => Port.Status switch
    {
        PortStatus.Off => "Off",
        _ when Port.Device is { } device => device,
        PortStatus.Empty => "Empty",
        PortStatus.Identifying => "Identifying…",
        _ => "Unknown Device",
    };

    public static string ShortName(string name) => name.Split(" (")[0];

    public string? State => Port.Mode switch
    {
        DeviceMode.Dfu => "DFU",
        DeviceMode.PortDfu => "Port DFU",
        DeviceMode.Recovery => "Recovery",
        DeviceMode.Restore => "Restore",
        DeviceMode.Booted => "Booted",
        _ => null,
    };

    /// The link, such as "USB 2 (480 Mb/s)", and Apple Debug USB when the host sees it too.
    public string Usb
    {
        get
        {
            if (Port.Link?.Title(Port.LinkMbps) is not { } link)
            {
                return Port.DebugUsb ? "Debug USB" : "None";
            }
            return Port.DebugUsb ? $"{link} · Debug USB" : link;
        }
    }

    /// Matches the hexadecimal ECID shown in Apple Configurator.
    public string? Ecid => Port.Ecid is { } hex && ulong.TryParse(hex, NumberStyles.HexNumber, CultureInfo.InvariantCulture, out var value)
        ? "0x" + value.ToString("X", CultureInfo.InvariantCulture)
        : null;

    /// What the row says after the name. An idle device names its Apple mode, unless it's booted.
    public Note? Note => Port.Status switch
    {
        PortStatus.Off or PortStatus.Empty or PortStatus.Identifying or PortStatus.Working => null,
        PortStatus.Finished(var kind, var outcome) => new Note(outcome.Title(kind, Run), outcome.FollowUp(Run)),
        PortStatus.Dfu or PortStatus.Recovery or PortStatus.Idle =>
            Attention ?? (Port.Mode == DeviceMode.Booted || State is not { } state ? null : new Note(state)),
        _ => Attention,
    };

    /// What the inspector calls out. It shows a fault even on a port that's off.
    public Note? Attention => Port.Fault is { } fault ? new Note(fault, Alert: true) : Port.Status switch
    {
        PortStatus.WaitingForImage => new("Waiting for Image", "Installation starts when the image finishes downloading."),
        PortStatus.Restarting => new("Restarting"),
        PortStatus.EnteringDfu => new("Entering DFU"),
        PortStatus.DfuUnconfirmed => new(
            "DFU Not Confirmed",
            "The host hasn't detected the device in DFU. Check the data cable and DFU port, or put the device in DFU manually."),
        PortStatus.ContinueOnDevice => new("Continue on Device", Run?.Steps.FirstOrDefault(step => step.State == StepState.OnDevice)?.Error),
        PortStatus.WaitingForPower => new(
            "Waiting for Power",
            "Disconnect some devices or give the hub more power. If a supply is already connected, use one with a higher power rating."),
        PortStatus.NotDfuPort => new("Not the DFU Port", "Connect the cable to the Mac's DFU port to enter DFU or restore."),
        PortStatus.WaitingForUsb => new(Port.Kind switch
        {
            { } kind when kind.IsMac() => "Wake or Unlock the Mac",
            DeviceKind.IPhone or DeviceKind.IPad or DeviceKind.IPod => "Unlock to Identify Device",
            _ => "Waiting for USB",
        }),
        _ when Port.Usb == Agent.Usb.InterfaceUnavailable => Note.WaitingForDriver,
        _ => null,
    };

    public Mark Mark => Port.Status switch
    {
        PortStatus.Working(_, var percent, _) => Mark.Progress(percent / 100.0),
        PortStatus.WaitingForImage or PortStatus.Restarting or PortStatus.EnteringDfu => Mark.Progress(null),
        PortStatus.Finished(_, Outcome.Failed) => Mark.Failed,
        PortStatus.Finished(_, Outcome.Unconfirmed) => Mark.Unconfirmed,
        _ => Mark.None,
    };

    /// What the mark stands for: the step under way, such as "Restoring 43%", or the result it flags.
    public string? Activity => Port.Status switch
    {
        PortStatus.Working(var step, var percent, _) => step.Working(percent),
        _ => Mark == Mark.None ? null : Note?.Text,
    };

    public Target Target => new(Port.Number, Port.Generation, Port.Ecid);

    /// Without USB, the agent names only Apple devices.
    public bool IsApple =>
        Port.Usb == Agent.Usb.Apple || Port.Ecid is not null || Port.Model is not null || (Port.Usb == Agent.Usb.Absent && Port.Device is not null);

    public bool AppearsInTrayMenu => IsPresent || Port.Status is PortStatus.Off or PortStatus.Working;

    public string? TraySubtitle => Activity ?? Note?.Text;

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

public sealed record HubDevices(Hub Hub, List<Device> Devices);

public static class StateDevices
{
    public static List<HubDevices> HubDevices(this AgentState state) => state.Hubs.Select(hub => new HubDevices(
        hub,
        hub.Ports.Select(port => new Device(
            hub.Title,
            hub.Serial,
            hub.Session,
            port,
            state.Missing.FirstOrDefault(missing => missing.Id == port.Needs))).ToList())).ToList();

    public static List<Device> Devices(this AgentState state) => state.HubDevices().SelectMany(hub => hub.Devices).ToList();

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
            .Select(hub => state.Hubs.Count > 1 ? $"{hub.Title}\n{hub.RestorePowerWarning}" : hub.RestorePowerWarning!)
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
        var entering = devices.Where(device => device.Port.Mode != DeviceMode.Dfu).ToList();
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

public sealed record RestoreConfirmation(List<Planned> Planned)
{
    /// Each device with the release the choice gives it, so the agent installs what was offered.
    public List<Confirmed> Devices(bool latest) =>
        Planned.Select(planned => new Confirmed(planned.Ecid, planned.Offer?.Chosen(latest)?.Build)).ToList();

    /// Names the model only when one device is planned.
    public string Title => $"Restore {Planned switch
    {
        [{ Device: { } device }] => $"“{Device.ShortName(device)}”",
        [_] => "this device",
        _ => $"{Planned.Count} devices",
    }} to factory settings?";

    public string Message => "This erases all data and can't be undone.";

    public List<RestoreChoice> Choices =>
        Planned.Any(planned => planned.Offer?.Newer == true)
            ? [new("Restore with Latest Signed Releases", true), new("Prefer Local Images and Restore", false)]
            : [new("Restore", false)];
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
        return $"{(power.Agreement == PowerAgreement.Pd ? "" : "USB-C ")}{volts} V {current} ({watts} W)";
    }

    public static int WholeWatts(uint milliwatts) => (int)((milliwatts + 500) / 1000);

    private static string Scaled(long value, long divisor) =>
        ((decimal)value / divisor).ToString("0.######", CultureInfo.CurrentCulture);
}

public static class DeviceKinds
{
    /// The agent sends the kind of each device, but catalog models carry only a name. These
    /// prefixes follow the agent's.
    private static readonly (string Prefix, DeviceKind Kind)[] Prefixes =
    [
        ("macbook", DeviceKind.MacBook),
        ("mac mini", DeviceKind.MacMini),
        ("mac studio", DeviceKind.MacStudio),
        ("mac pro", DeviceKind.MacPro),
        ("imac", DeviceKind.IMac),
        ("mac", DeviceKind.Mac),
        ("ipad", DeviceKind.IPad),
        ("iphone", DeviceKind.IPhone),
        ("ipod", DeviceKind.IPod),
        ("homepod mini", DeviceKind.HomePodMini),
        ("homepod", DeviceKind.HomePod),
        ("audioaccessory", DeviceKind.HomePod),
        ("apple tv", DeviceKind.AppleTv),
        ("appletv", DeviceKind.AppleTv),
        ("apple watch", DeviceKind.AppleWatch),
        ("apple vision", DeviceKind.AppleVision),
    ];

    public static DeviceKind? Of(string name)
    {
        var lower = name.ToLowerInvariant();
        foreach (var (prefix, kind) in Prefixes)
        {
            if (lower.StartsWith(prefix, StringComparison.Ordinal))
            {
                return kind;
            }
        }
        return null;
    }

    public static bool IsMac(this DeviceKind kind) =>
        kind is DeviceKind.Mac or DeviceKind.MacBook or DeviceKind.MacMini or DeviceKind.MacStudio or DeviceKind.MacPro or DeviceKind.IMac;

    /// Null for an archive whose system Iasis doesn't recognise.
    public static DeviceKind? OfSystem(string os) => os switch
    {
        "macOS" => DeviceKind.MacBook,
        "iPadOS" => DeviceKind.IPad,
        "iOS" => DeviceKind.IPhone,
        "tvOS" => DeviceKind.AppleTv,
        "watchOS" => DeviceKind.AppleWatch,
        "visionOS" => DeviceKind.AppleVision,
        "HomePod Software" => DeviceKind.HomePod,
        _ => null,
    };
}
