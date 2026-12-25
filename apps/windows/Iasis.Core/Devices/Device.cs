using System.Globalization;
using Iasis.Agent;

namespace Iasis.Devices;

public readonly record struct DeviceId(string Hub, int Port);

public enum PowerMark { None, On, Supply, Off, Waiting, Fault }

/// One port's row: what is attached and what can be done with it.
public sealed record Device(
    string HubTitle,
    string Serial,
    uint? Session,
    Port Port,
    Supply HubSupply,
    Prerequisite? Needs,
    JobRecord? Job)
{
    public DeviceId Id => new(Serial, Port.Number);

    /// During a restart the agent retains the identity while the port is unoccupied.
    public bool IsPresent => Port.Enabled && (Port.Occupied || Port.Device is not null);

    public string? Name => Port switch
    {
        { Enabled: false } => null,
        { Device: { } device } => device,
        _ when IsSupply => "Power Supply",
        { Status: PortStatus.Identifying } => "Identifying…",
        _ => Port.Occupied ? "Unknown Device" : null,
    };

    /// A supply drives the port even without a USB device.
    public bool IsSupply => Port.Occupied && Port.PowerPolicy.Mode == PolicyMode.Supply;

    public bool HasDevice => IsPresent && !IsSupply;

    /// What a supply is doing.
    public string? Output => Port.Status switch
    {
        PortStatus.Supplying(SupplyVoltage.Below) => "Below setpoint",
        PortStatus.Supplying(SupplyVoltage.Above) => "Above setpoint",
        PortStatus.Supplying(SupplyVoltage.Unavailable) => "Voltage unavailable",
        _ => null,
    };

    public PowerMark Indicator => Port switch
    {
        { Fault: not null } => PowerMark.Fault,
        { Enabled: false } => PowerMark.Off,
        { Status: PortStatus.WaitingForPower } => PowerMark.Waiting,
        { Feed: Supply.Off } => PowerMark.None,
        { Power.Agreement: PowerAgreement.Supply } => PowerMark.Supply,
        _ => PowerMark.On,
    };

    public string? AlternateSource => Port.Enabled && Port.Feed != Supply.Off && Port.Feed != HubSupply ? Port.Feed.ToString() : null;

    public string PowerRating => AlternateSource ?? Port switch
    {
        { PowerPolicy.Mode: PolicyMode.Supply } => Port.PowerPolicy.Title(),
        { Enabled: false } => "",
        { Power: { } output } => PowerReadings.VoltageAndCurrent(output.Millivolts, output.Milliamps),
        _ => "",
    };

    public string PowerLabel => Port.Power?.Agreement switch
    {
        PowerAgreement.TypeC => "Advertised Power",
        PowerAgreement.Pd => "PD Contract",
        PowerAgreement.Supply => "Setpoint",
        _ => "Port Power",
    };

    public string? PowerValue => Port.Power?.Reading();

    public string? PowerHelp => Indicator switch
    {
        PowerMark.Fault => Port.Fault,
        PowerMark.Waiting => Port.Hint is { } hint ? $"Waiting for power. {hint.Detail}" : "Waiting for power",
        PowerMark.Off => "Power off",
        _ when PowerValue is { } value => $"{PowerLabel} {value}",
        PowerMark.On => $"{Port.Feed} power",
        _ => null,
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
            return Port.DebugUsb ? $"{link}\nDebug USB" : link;
        }
    }

    /// Matches the hexadecimal ECID shown in Apple Configurator.
    public string? Ecid => Port.Ecid is { } hex && ulong.TryParse(hex, NumberStyles.HexNumber, CultureInfo.InvariantCulture, out var value)
        ? "0x" + value.ToString("X", CultureInfo.InvariantCulture)
        : null;

    public Note? Note => Port.Fault is { } fault ? new Note(fault, Alert: true)
        : Port.Hint is { } hint ? new Note(hint.Title, hint.Detail)
        : Port.Enabled && Port.Usb == Agent.Usb.InterfaceUnavailable ? Note.WaitingForDriver : null;

    private OperationSummary? Operation => Port.Status switch
    {
        PortStatus.Working work => Port.Operations.Find(op => op.Kind == work.Kind),
        PortStatus.Finished result => Port.Operations.Find(op => op.Kind == result.Kind),
        _ => null,
    };

    public Mark Mark => Port.Status switch
    {
        PortStatus.Working when Operation?.State == OperationState.Intervention => Mark.Intervention,
        PortStatus.Working(_, var percent, _) => Mark.Progress(percent > 0 ? percent / 100.0 : null),
        PortStatus.WaitingForImage or PortStatus.Restarting or PortStatus.EnteringDfu => Mark.Progress(null),
        PortStatus.DfuUnconfirmed => Mark.Unconfirmed,
        PortStatus.Finished when Operation is { } operation => Mark.For(operation.State),
        _ => Mark.None,
    };

    public string? Activity => Port.Status switch
    {
        PortStatus.Working when Operation is { State: OperationState.Intervention } op => op.Detail ?? op.Status,
        PortStatus.Working(JobKind.Restore, var percent, _) => StepKind.Restore.Working(percent),
        PortStatus.Working(JobKind.Revive, var percent, _) => StepKind.Revive.Working(percent),
        PortStatus.Working => "Advancing Setup",
        PortStatus.WaitingForImage => "Waiting for Image",
        PortStatus.Restarting => "Restarting",
        PortStatus.EnteringDfu => "Entering DFU",
        PortStatus.DfuUnconfirmed => "DFU Unconfirmed",
        PortStatus.Finished when Operation is { } op => $"{op.Kind.Title()} {op.Status.ToLowerInvariant()}",
        _ => null,
    };

    /// The row reserves this space for actionable states. Ongoing work uses the ring.
    public string? RowStatus => Port.Status switch
    {
        PortStatus.Working or PortStatus.Finished when Operation is { State: OperationState.Intervention } op => op.Status,
        PortStatus.Finished when Operation is { State: OperationState.Failed or OperationState.Unconfirmed } op =>
            $"{(op.Kind == JobKind.AdvanceSetup ? "Setup" : op.Kind.Title())} {op.Status}",
        PortStatus.DfuUnconfirmed => "DFU Unconfirmed",
        PortStatus.WaitingForImage => Activity,
        PortStatus.Supplying => Output,
        _ when Indicator is PowerMark.Fault or PowerMark.Waiting => null,
        _ => Note?.Text,
    };

    public string? PowerIssue => Indicator switch
    {
        PowerMark.Fault => Port.Fault,
        PowerMark.Waiting => "Waiting for power",
        _ => null,
    };

    public Target Target => new(Port.Number, Port.Generation, Port.Ecid);

    public bool HasIdentity => Port.Mode is not null || Port.System is not null || Port.UsbDevice is not null || Port.Serial is not null || Ecid is not null;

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
                _ when (PowerIssue ?? RowStatus) is { } attention => attention,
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
            hub.Supply,
            state.Missing.FirstOrDefault(missing => missing.Id == port.Needs),
            port.Job is { } id ? state.Jobs.FindLast(job => job.Id == id) : null)).ToList())).ToList();

    public static List<Device> Devices(this AgentState state) => state.HubDevices().SelectMany(hub => hub.Devices).ToList();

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

        Restore = Revive = Targets(p => p.Restore);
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
    public static string VoltageAndCurrent(int millivolts, int milliamps) =>
        $"{Thousandths(millivolts)} V {Amps(milliamps)}";

    public static string Reading(this PortPower power) => power.Agreement == PowerAgreement.Supply
        ? VoltageAndCurrent(power.Millivolts, power.Milliamps)
        : Profile(power.Millivolts, power.Milliamps);

    public static string Reading(this SupplyProfile profile) => Profile(profile.Millivolts, profile.Milliamps);

    /// For a list, which names the mode only when the value doesn't say it.
    public static string Title(this PowerPolicy policy) => policy switch
    {
        { Watts: int watts } => $"{policy.Mode} {watts} W",
        { Millivolts: int millivolts, Milliamps: int milliamps } => VoltageAndCurrent(millivolts, milliamps),
        _ => policy.Mode.ToString(),
    };

    /// Volts or amps, or nothing without a value.
    public static string Thousandths(int? value) => value is int thousandths ? Scaled(thousandths, 1000) : "";

    /// The supply as entered, if the hub can set it: 0.02 V and 0.05 A steps.
    public static PowerPolicy? Supply(string volts, string amps) =>
        Setting(volts, 4.2m, 20, 0.02m) is int millivolts && Setting(amps, 0.05m, 4, 0.05m) is int milliamps
            ? new(PolicyMode.Supply, Millivolts: millivolts, Milliamps: milliamps) : null;

    private static int? Setting(string text, decimal low, decimal high, decimal step) =>
        decimal.TryParse(text, NumberStyles.Float, CultureInfo.CurrentCulture, out var value)
            && value >= low && value <= high && value % step == 0 ? (int)(value * 1000) : null;

    public static string Amps(int milliamps) =>
        milliamps is > 0 and < 1000 ? $"{milliamps} mA" : $"{Scaled(milliamps, 1000)} A";

    /// Such as "15 V 3 A (45 W)".
    private static string Profile(int millivolts, int milliamps) =>
        $"{VoltageAndCurrent(millivolts, milliamps)} ({Scaled((long)millivolts * milliamps, 1_000_000)} W)";

    /// A measured voltage, such as "15.02 V".
    public static string Volts(int? millivolts) =>
        millivolts is int mv ? $"{((decimal)mv / 1000).ToString("0.00", CultureInfo.CurrentCulture)} V" : "—";

    /// Rounded for a list, where <see cref="Reading(PortPower)"/> gives the exact agreement.
    public static string Watts(long milliwatts) => $"{((decimal)milliwatts / 1000).ToString("0.#", CultureInfo.CurrentCulture)} W";

    public static int WholeWatts(uint milliwatts) => (int)((milliwatts + 500) / 1000);

    private static string Scaled(long value, long divisor) =>
        ((decimal)value / divisor).ToString("0.######", CultureInfo.CurrentCulture);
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
