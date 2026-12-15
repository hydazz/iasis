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
    public string? Usb
    {
        get
        {
            if (Port.Link?.Title(Port.LinkMbps) is not { } link)
            {
                return Port.DebugUsb ? "Debug USB" : null;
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
        PortStatus.Empty or PortStatus.Identifying => null,
        PortStatus.Working => Run?.Steps.FirstOrDefault(step => step.Prompt is not null)?.Prompt is { } prompt ? new Note(prompt.Title(), prompt.Instruction()) : null,
        PortStatus.WaitingForImage or PortStatus.Restarting or PortStatus.EnteringDfu => null,
        PortStatus.Finished(var kind, var outcome) => new Note(outcome.FollowUp(Run) is { } step
            ? $"{outcome.Title(kind, Run)} · {step}"
            : outcome.Title(kind, Run)),
        PortStatus.Dfu or PortStatus.Recovery or PortStatus.Idle =>
            Attention ?? (Port.Mode == DeviceMode.Booted || State is not { } state ? null : new Note(state)),
        _ => Attention,
    };

    /// What the inspector calls out. It shows a fault even on a port that's off.
    public Note? Attention => Port.Fault is { } fault ? new Note(fault, Alert: true) : Port.Status switch
    {
        PortStatus.WaitingForImage => new("Waiting for Image"),
        PortStatus.Restarting => new("Restarting"),
        PortStatus.EnteringDfu => new("Entering DFU"),
        PortStatus.DfuUnconfirmed => new("DFU Unconfirmed"),
        PortStatus.ContinueOnDevice => new(Run?.Steps.FirstOrDefault() is { Kind: StepKind.Restore, State: StepState.Complete } ? "Restored · Continue on Device" : "Continue on Device", Run?.Steps.FirstOrDefault(step => step.State == StepState.OnDevice)?.Error),
        PortStatus.WaitingForPower => new("Waiting for Power"),
        PortStatus.NotDfuPort => new("Not the DFU Port", "Move the cable to the Mac's DFU port."),
        PortStatus.WaitingForUsb or PortStatus.WaitingForDevice => new(
            Port.Status is PortStatus.WaitingForUsb ? "Waiting for USB" : "Waiting for Device",
            "Turn on or unlock the device so it can be identified."),
        _ when Port.Usb == Agent.Usb.InterfaceUnavailable => Note.WaitingForDriver,
        _ => null,
    };

    public Mark Mark => Port.Status switch
    {
        PortStatus.Working(_, var percent, _) => Note is null ? Mark.Progress(percent / 100.0) : Mark.None,
        PortStatus.WaitingForImage or PortStatus.Restarting or PortStatus.EnteringDfu => Mark.Progress(null),
        PortStatus.Finished(_, Outcome.Failed) => Mark.Failed,
        PortStatus.Finished(_, Outcome.Unconfirmed) => Mark.Unconfirmed,
        _ => Mark.None,
    };

    /// What the mark stands for: the step under way, such as "Restoring 43%", or the result it flags.
    public string? Activity => Port.Status switch
    {
        PortStatus.Working(var step, var percent, _) => Note is null ? step.Working(percent) : null,
        PortStatus.WaitingForImage or PortStatus.Restarting or PortStatus.EnteringDfu => Attention?.Text,
        _ => Mark == Mark.None ? null : Note?.Text,
    };

    public Target Target => new(Port.Number, Port.Generation, Port.Ecid);

    public bool HasIdentity => Port.Mode is not null || Port.System is not null || Port.Serial is not null || Ecid is not null;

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
    /// Windows sees the device but hasn't bound a driver to its USB interface. The inspector
    /// offers Windows Update, which supplies Apple's driver.
    public static Note WaitingForDriver { get; } = new("Waiting for USB Driver");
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

    /// Which selected hubs have reached their host power limit, warned before a restore or
    /// revive. Names each hub only when there's more than one.
    public static string? PowerWarning(this AgentState state, IEnumerable<Selection> selections)
    {
        const string warning = "Power limit reached.";
        var warnings = state.Hubs
            .Where(hub => hub.Shortage == Shortage.Limit && selections.Any(selection => selection.Hub == hub.Serial))
            .Select(hub => state.Hubs.Count > 1 ? $"{hub.Title}\n{warning}" : warning)
            .ToList();
        return warnings.Count == 0 ? null : string.Join("\n\n", warnings);
    }
}

/// The requests a selection supports. Restore can plan a subset and explain the rest.
public sealed class DeviceActions
{
    public DfuRequest? Dfu { get; }
    public RebootRequest? Restart { get; }
    public AdvanceSetupRequest? AdvanceSetup { get; }
    public List<Selection>? Revive { get; }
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
            if (devices.Any(device => device.Port.Restore))
            {
                Restore = hubs;
            }
            if (devices.All(device => device.Port.Restore))
            {
                Revive = hubs;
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
            && devices.Where(device => device.Port.AdvanceSetup != SetupAction.Complete).Selections() is { Count: > 0 } setup)
        {
            AdvanceSetup = new AdvanceSetupRequest(setup);
        }
    }

    public bool IsEmpty => Dfu is null && Restart is null && AdvanceSetup is null && Restore is null;
}

public sealed record RestoreChoice(string Title, bool Latest);

public sealed record RestoreConfirmation(List<Planned> Planned, List<string> Skipped)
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

    public string Message
    {
        get
        {
            static string Describe(Release release) => $"{release.Os} {release.Version} ({release.Build})";
            var several = Planned.Select(device => device.Hub).Distinct().Count() > 1;
            var lines = new List<string> { "This erases all data and can't be undone." };
            foreach (var device in Planned)
            {
                var hub = several ? $"{device.Hub} · " : "";
                var model = device.Device is { } name ? $"{name} · " : "";
                var image = device.Offer switch
                {
                    { Newer: true, Held: { } local, Latest: { } latest } => $"Local {Describe(local)} · Latest {Describe(latest)}",
                    { } offer when offer.Chosen(false) is { } release => Describe(release),
                    _ => "Release to be determined",
                };
                lines.Add($"{hub}Port {device.Port} · {model}{device.Ecid}\n{image}");
            }
            if (Skipped.Count > 0)
            {
                lines.Add(string.Join("\n", Skipped));
            }
            return string.Join("\n\n", lines);
        }
    }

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
