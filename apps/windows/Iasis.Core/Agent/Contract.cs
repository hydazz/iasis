using System.Globalization;
using System.Text.Json;
using System.Text.Json.Serialization;

namespace Iasis.Agent;

// The agent's messages as `crates/api/src/lib.rs` defines them. The contract tests read and
// write back every example in `crates/api/fixtures`.

public sealed class AgentState
{
    public string Version { get; set; } = "";
    public List<Hub> Hubs { get; set; } = [];
    /// Serials of hubs being flashed, including while they are in the bootloader.
    public List<string> UpdatingHubs { get; set; } = [];
    public List<JobRecord> Jobs { get; set; } = [];
    public ImageStore Images { get; set; } = new();
    /// Absent where the host can't share its internet connection over USB, as on Windows.
    public Sharing? Sharing { get; set; }
    public RestoreSettings RestoreSettings { get; set; } = new();
    public Confirmations Confirmations { get; set; } = new();
    public Supervision Supervision { get; set; } = new();
    public List<Prerequisite> Missing { get; set; } = [];
    public Overall Overall { get; set; }
}

/// One active or recent operation. Its ID survives agent restarts.
public sealed class JobRecord
{
    public ulong Id { get; set; }
    public bool CanCancel { get; set; }
    public JobKind Kind { get; set; }
    public string Hub { get; set; } = "";
    public int Port { get; set; }
    public string? Device { get; set; }
    public string? Serial { get; set; }
    public DeviceKind? DeviceKind { get; set; }
    public DateTimeOffset StartedAt { get; set; }
    public DateTimeOffset? FinishedAt { get; set; }
    public required List<OperationSummary> Operations { get; set; }
    public OperationRun Run { get; set; } = new();
}

public sealed class Hub
{
    public string Serial { get; set; } = "";
    /// Empty for an unnamed hub. Only renaming uses it: `Title` names the hub.
    public string Name { get; set; } = "";
    /// `Name`, or Iasis for an unnamed hub, with enough of the serial to tell apart connected
    /// hubs that share it.
    public string Title { get; set; } = "";
    public uint? Session { get; set; }
    public string? Hardware { get; set; }
    /// Empty when the agent cannot read the firmware version.
    public string Firmware { get; set; } = "";
    /// Bundled update, present when it differs from the installed firmware.
    public FirmwareUpdate? Update { get; set; }
    public int? UpstreamMbps { get; set; }
    public Supply Supply { get; set; }
    /// Fixed profiles the external supply offers.
    public List<SupplyProfile> SupplyProfiles { get; set; } = [];
    /// The profile in use, at the current the supply's cable can carry.
    public SupplyProfile? SupplyProfile { get; set; }
    /// Current the host's port advertises. Null for default USB power.
    public int? HostAllowanceMa { get; set; }
    /// Current the ports share on host power.
    public int? HostLimitMa { get; set; }
    /// Power at the external input.
    public int? MeasuredInputMw { get; set; }
    /// Power at the 5 connectors together.
    public int? MeasuredOutputMw { get; set; }
    /// Why attached devices go without power. Null while the hub powers them all.
    public Shortage? Shortage { get; set; }
    public Pool? Pool { get; set; }
    /// Current monitors are fitted, even when a reading is unavailable.
    public bool HasPowerMonitors { get; set; }
    public bool Host { get; set; }
    public bool Restores { get; set; }
    public int Brightness { get; set; }
    public List<Preset> Presets { get; set; } = [];
    /// No slot is free for another preset.
    public bool PresetsFull { get; set; }
    public List<Port> Ports { get; set; } = [];
    public string? Notice { get; set; }
    public HubDisplay Display { get; set; } = new();
}

/// A required update means the agent can't use the ports until the hub installs it.
public sealed record FirmwareUpdate(string Version, bool Required);

[JsonConverter(typeof(SnakeCaseEnum<PolicyMode>))]
public enum PolicyMode { Automatic, Limit, Priority, Supply }

/// `Watts` goes with a limit or priority, and the other values with a supply.
public sealed record PowerPolicy(PolicyMode Mode, int? Watts = null, int? Millivolts = null, int? Milliamps = null);

public sealed record SupplyProfile(int Millivolts, int Milliamps);

/// Every port's power policy under a name.
public sealed class Preset
{
    public string Name { get; set; } = "";
    /// In port order.
    public List<PowerPolicy> Policies { get; set; } = [];
    /// The hub starts with these policies, before any host connects.
    public bool Boot { get; set; }
    /// The ports have these policies now.
    public bool Active { get; set; }
    /// Each port's policy as the apps show it, in port order.
    public List<string> Display { get; set; } = [];

    /// Applying it, or starting the hub with it, drives a port at a set voltage.
    public bool Supplies() => Policies.Any(policy => policy.Mode == PolicyMode.Supply);
}

/// An action that can damage what's connected.
[JsonConverter(typeof(SnakeCaseEnum<Hazard>))]
public enum Hazard
{
    /// Setting a supply voltage, or applying a preset that has one.
    PowerSupply,
    /// Starting the hub with a preset that has a supply.
    BootPreset,
}

/// What the CLI and apps say before each hazard, and whether they still ask. The agent never
/// asks. It carries out what it's sent.
public sealed class Confirmations
{
    public Confirmation PowerSupply { get; set; } = new();
    public Confirmation BootPreset { get; set; } = new();

    public Confirmation Of(Hazard hazard) => hazard == Hazard.PowerSupply ? PowerSupply : BootPreset;
}

public sealed class Confirmation
{
    public bool Ask { get; set; }
    public string Message { get; set; } = "";
}

public sealed record Pool(uint BudgetMw, uint ReservedMw);

public sealed class Port
{
    public int Number { get; set; }
    /// Saved on the hub, whatever is connected.
    public string? Label { get; set; }
    public uint Generation { get; set; }
    public bool Enabled { get; set; }
    public bool Occupied { get; set; }
    /// One summary of the port for lists and icons. The members below keep their own facts,
    /// since several can hold at once.
    public PortStatus Status { get; set; } = new PortStatus.Empty();
    /// The agent retains the name and identifiers across a device restart.
    public string? Device { get; set; }
    public DeviceKind? Kind { get; set; }
    public string? DownstreamHub { get; set; }
    public UsbIdentity? UsbDevice { get; set; }
    /// Behind a third-party USB hub.
    public List<UsbIdentity> ConnectedDevices { get; set; } = [];
    public UsbIdentity? PdPartner { get; set; }
    public string? Orientation { get; set; }
    public Cable? Cable { get; set; }
    /// Microamps, positive toward the device.
    public int? MeasuredUa { get; set; }
    public string? Model { get; set; }
    public string? Serial { get; set; }
    public SystemVersion? System { get; set; }
    public string? Ecid { get; set; }
    public Usb? Usb { get; set; }
    public DeviceMode? Mode { get; set; }
    public Light Light { get; set; } = new(Hue.Off, false, false);
    public UsbLink? Link { get; set; }
    /// The link's signalling rate, when the host enumerated the device on it.
    public int? LinkMbps { get; set; }
    /// The host sees Apple Debug USB on this port. It can sit beside a direct link, so it
    /// doesn't say how `Link` is carried.
    public bool DebugUsb { get; set; }
    public Supply Feed { get; set; } = Supply.Off;
    public PortPower? Power { get; set; }
    public uint ReservedMw { get; set; }
    public int? MeasuredMw { get; set; }
    public bool Switchable { get; set; }
    public bool PowerCycle { get; set; }
    public required PowerPolicy PowerPolicy { get; set; }
    public string? Fault { get; set; }
    public DfuAction? Dfu { get; set; }
    public SetupAction? AdvanceSetup { get; set; }
    public bool Restart { get; set; }
    /// Enables both restore and revive.
    public bool Restore { get; set; }
    public ulong? Job { get; set; }
    /// Image ID for a restore waiting on a download.
    public string? Awaiting { get; set; }
    public required List<OperationSummary> Operations { get; set; }
    public Hint? Hint { get; set; }
    /// ID of the missing host prerequisite blocking this restore.
    public string? Needs { get; set; }
    public PortDisplay Display { get; set; } = new();
}

public sealed record Hint(string Title, string Detail);

// The agent settles the words, their order and what takes precedence, as
// `crates/api/src/display.rs` defines. The app chooses icons, colours and layout.

public sealed class PortDisplay
{
    /// What's attached. Absent for an empty port or one that's off.
    public DisplayName? Name { get; set; }
    /// Follows the name in a list of devices, for what the marks can't say.
    public Remark? Status { get; set; }
    /// Follows the name in a list of power outputs.
    public Remark? PowerStatus { get; set; }
    /// A limit or priority.
    public string? Policy { get; set; }
    /// What the port supplies.
    public string? Rating { get; set; }
    public Indicator<PowerMark>? Power { get; set; }
    public Indicator<UsbLink>? Link { get; set; }
    public Indicator<SharingMark>? Sharing { get; set; }
    public PortActivity? Activity { get; set; }
    /// The fault, or how to resolve a limitation of the connection.
    public Remark? Note { get; set; }
    public PortDetails Details { get; set; } = new();
}

/// `Placeholder` stands in for a device nothing has named.
public sealed record DisplayName(string Text, bool Placeholder);

/// `Alert` when something failed.
public sealed record Remark(string Text, bool Alert);

/// An icon's meaning and its tooltip.
public sealed record Indicator<TKind>(TKind Kind, string Help) where TKind : struct, Enum;

[JsonConverter(typeof(SnakeCaseEnum<PowerMark>))]
public enum PowerMark { On, Supply, Off, Waiting, Fault }

[JsonConverter(typeof(SnakeCaseEnum<SharingMark>))]
public enum SharingMark { Active, Problem }

/// The port's one mark for an operation. `Percent` is absent while it runs without a figure.
public sealed record PortActivity(ActivityMark Kind, int? Percent, string Help, bool Standalone = true);

[JsonConverter(typeof(SnakeCaseEnum<ActivityMark>))]
public enum ActivityMark { Progress, Complete, Intervention, Failed, Unconfirmed }

/// One labelled value in a details pane. A live reading replaces `Value` while it's shown.
public sealed record Fact(string Label, string Value, string? Help, string? Info, bool Alert, Reading? Live);

[JsonConverter(typeof(SnakeCaseEnum<Reading>))]
public enum Reading
{
    /// The timeline's `AverageMv`.
    Voltage,
}

/// The port's facts by group, in order. An empty group isn't shown.
public sealed class PortDetails
{
    public List<Fact> Identity { get; set; } = [];
    public List<Fact> Connection { get; set; } = [];
    public List<Fact> Cable { get; set; } = [];
    /// Devices behind a third-party USB hub, by name and USB ID.
    public List<Fact> Connected { get; set; } = [];
    public List<Fact> Power { get; set; } = [];
}

public sealed class HubDisplay
{
    /// What the hub's header calls out: an access error, else a power shortage.
    public string? Message { get; set; }
    /// The link to the host.
    public Indicator<UsbLink>? Link { get; set; }
    public Budget? Budget { get; set; }
    /// Each port's policy now in port order, as a new preset would store it.
    public List<string> Policies { get; set; } = [];
    public List<Fact> Power { get; set; } = [];
    public List<Fact> About { get; set; } = [];
}

/// Power against the budget in whole watts, with the exact figures as the tooltip.
public sealed record Budget(string Text, string Help);

[JsonConverter(typeof(SnakeCaseEnum<OperationState>))]
public enum OperationState { Running, Complete, Intervention, Failed, Unconfirmed }

public sealed record OperationSummary(JobKind Kind, OperationState State, string Status, string? Detail = null);

public sealed record Light(Hue Hue, bool Pulse, bool Dim);

/// One summary of a port for lists and icons.
[JsonPolymorphic(TypeDiscriminatorPropertyName = "state")]
[JsonDerivedType(typeof(PortStatus.Off), "off")]
[JsonDerivedType(typeof(PortStatus.Fault), "fault")]
[JsonDerivedType(typeof(PortStatus.WaitingForImage), "waiting_for_image")]
[JsonDerivedType(typeof(PortStatus.Working), "working")]
[JsonDerivedType(typeof(PortStatus.Restarting), "restarting")]
[JsonDerivedType(typeof(PortStatus.EnteringDfu), "entering_dfu")]
[JsonDerivedType(typeof(PortStatus.DfuUnconfirmed), "dfu_unconfirmed")]
[JsonDerivedType(typeof(PortStatus.Finished), "finished")]
[JsonDerivedType(typeof(PortStatus.Empty), "empty")]
[JsonDerivedType(typeof(PortStatus.WaitingForPower), "waiting_for_power")]
[JsonDerivedType(typeof(PortStatus.Supplying), "supplying")]
[JsonDerivedType(typeof(PortStatus.NotDfuPort), "not_dfu_port")]
[JsonDerivedType(typeof(PortStatus.Identifying), "identifying")]
[JsonDerivedType(typeof(PortStatus.WaitingForUsb), "waiting_for_usb")]
[JsonDerivedType(typeof(PortStatus.WaitingForDevice), "waiting_for_device")]
[JsonDerivedType(typeof(PortStatus.Dfu), "dfu")]
[JsonDerivedType(typeof(PortStatus.Recovery), "recovery")]
[JsonDerivedType(typeof(PortStatus.Idle), "idle")]
public abstract record PortStatus
{
    /// The port is switched off.
    public sealed record Off : PortStatus;

    /// `Port.Fault` says what.
    public sealed record Fault : PortStatus;

    /// A restore waits for the image `Port.Awaiting` names.
    public sealed record WaitingForImage : PortStatus;

    public sealed record Working(JobKind Kind, int? Percent = null, DateTimeOffset? FinishAt = null) : PortStatus;

    public sealed record Restarting : PortStatus;

    public sealed record EnteringDfu : PortStatus;

    /// The hub signalled DFU, but the host hasn't seen the device enter it.
    public sealed record DfuUnconfirmed : PortStatus;


    public sealed record Finished(JobKind Kind) : PortStatus;

    /// Nothing is attached.
    public sealed record Empty : PortStatus;

    /// The hub needs more power before it can supply the device.
    public sealed record WaitingForPower : PortStatus;

    /// The measured voltage relative to the live supply setpoint.
    public sealed record Supplying(SupplyVoltage Voltage = SupplyVoltage.Unavailable) : PortStatus;

    /// The Mac reports that this connector can't take it into DFU.
    public sealed record NotDfuPort : PortStatus;

    /// The host is still identifying a new attachment.
    public sealed record Identifying : PortStatus;

    /// An unidentified Apple device answers the hub but shows nothing on USB.
    public sealed record WaitingForUsb : PortStatus;

    /// Only Debug USB has appeared and the device hasn't identified itself.
    public sealed record WaitingForDevice : PortStatus;

    /// An idle device in DFU.
    public sealed record Dfu : PortStatus;

    /// An idle device in recovery.
    public sealed record Recovery : PortStatus;

    /// A device or charger is attached and nothing is pending.
    public sealed record Idle : PortStatus;
}

[JsonConverter(typeof(SnakeCaseEnum<SupplyVoltage>))]
public enum SupplyVoltage { AtSetpoint, Below, Above, Unavailable }

/// The power agreement with the attached device.
public sealed record PortPower(PowerAgreement Agreement, int Millivolts, int Milliamps);

public sealed record Progress
{
    public string Name { get; set; } = "";
    public int Percent { get; set; }
}

public sealed class OperationRun
{
    public string? Ecid { get; set; }
    public List<OperationStep> Steps { get; set; } = [];
}

public sealed record OperationStep
{
    public StepKind Kind { get; set; }
    public StepState State { get; set; }
    public DateTimeOffset? InstalledAt { get; set; }
    public EraseVerdict? Erase { get; set; }
    public SystemVersion? System { get; set; }
    public SetupLanguage? Language { get; set; }
    public Progress? Progress { get; set; }
    public PairingPrompt? Prompt { get; set; }
    public DateTimeOffset? EstimatedCompletionAt { get; set; }
    public string? Error { get; set; }
}

public sealed record EraseVerdict(EraseStatus Status, string? Evidence = null);

public sealed record SystemVersion(string Os, string Version, string Build);

public sealed record SetupLanguage(string Language, string Locale);

public sealed class ImageStore
{
    public string? Error { get; set; }
    public List<Image> Images { get; set; } = [];
    public Fetch? Fetch { get; set; }
}

public sealed class Image
{
    /// Content digest used in agent requests.
    public string Id { get; set; } = "";
    public string Os { get; set; } = "";
    public string Version { get; set; } = "";
    public string Build { get; set; } = "";
    public long Bytes { get; set; }
    public string? Summary { get; set; }
    public List<CatalogModel> Models { get; set; } = [];
    public bool Ready { get; set; }
    public string? Error { get; set; }
    public string? Path { get; set; }
    /// Removal is deferred while a restore is reading the archive.
    public bool InUse { get; set; }
}

public sealed record Fetch
{
    public string Id { get; set; } = "";
    public string Version { get; set; } = "";
    public string Build { get; set; } = "";
    public long Bytes { get; set; }
    public long Done { get; set; }
    /// When the download should finish at its average rate so far.
    public DateTimeOffset? EstimatedCompletionAt { get; set; }
}

public sealed class Sharing
{
    public bool Enabled { get; set; }
    public bool Ready { get; set; }
    public string? Problem { get; set; }
    public List<SharingPort> Ports { get; set; } = [];
}

public sealed record SharingPort(string Hub, int Port, bool Active, string? Problem = null);

/// Devices enrolled with this supervision certificate can pair without a Trust prompt. The
/// fingerprint is the certificate's SHA-256 digest in colon-separated hex.
public sealed record Supervision(string? Name = null, string? Certificate = null, string? Fingerprint = null, string? Problem = null);

/// Missing host dependency or service needed by a device.
public sealed record Prerequisite(string Id, string Name, string? Url, string Reason);

/// The agent checks the hub session and each attachment before acting on a selection.
public sealed record Selection(string Hub, uint Session, List<Target> Targets);

public sealed record Target(int Port, uint Generation, string? Ecid = null);

/// What the agent does after each erase, for every client and the hubs' Restore actions.
public sealed record RestoreSettings
{
    public bool ShutdownMacs { get; set; }
    public bool AdvanceSetup { get; set; }
    public SetupOptions Setup { get; set; } = new("", "", false);
}

public sealed record SetupOptions(string Language, string Locale, bool Enroll);

public sealed record Submission(Dictionary<string, ulong> Jobs, Dictionary<string, string> Skipped);

public sealed record RestoreOptions(bool? ShutdownMacs = null, bool? AdvanceSetup = null, SetupChange? Setup = null);

public sealed record RestorePlan(List<Planned> Devices, RestoreOptions Options, SoftwareChoice? Software = null);

public sealed record SoftwareChoice(string Message, string Local, string Latest);

/// Device is the model's catalog name, absent when the catalog doesn't list the model.
public sealed record Planned(string Ecid, string Hub, int Port, string? Device = null, Offer? Offer = null);

public sealed record Offer(Release? Latest = null, Release? Held = null, string? Problem = null)
{
    public Release? Chosen(bool latest) => latest ? Latest ?? Held : Held ?? Latest;
}

public sealed record Release(string Os, string Version, string Build, long Bytes, string? Image = null);

public sealed record CatalogModel(string Identifier, string Name, DeviceKind? Kind, bool Ambiguous)
{
    // ListView uses the item's string as its accessible name.
    public override string ToString() => Ambiguous ? $"{Name} ({Identifier})" : Name;

    public bool Matches(string text) => Name.Contains(text, StringComparison.CurrentCultureIgnoreCase)
        || Identifier.Contains(text, StringComparison.OrdinalIgnoreCase);
}

public sealed class Diagnostics
{
    /// Raw IasisOS status follows the firmware's protocol version.
    public JsonElement Status { get; set; }
    public Topology Hub { get; set; } = new("", []);
    public int? UpstreamMbps { get; set; }
    /// Why the host can't match USB devices to ports, if it can't.
    public string? Unmapped { get; set; }
    public List<PortUsb> Ports { get; set; } = [];
}

public sealed record Cable(bool Active, bool Supported, int? Milliamps, string? Usb);

public sealed record Topology(string Bus, List<int> PortChain);

public sealed record PortUsb(int Number, Topology Usb2, Companion Superspeed, List<UsbDevice> Devices, string? DfuRefusal = null);

public sealed record Companion(CompanionState State, Topology? Topology = null);

public sealed record UsbDevice(
    Topology Topology,
    int VendorId,
    int ProductId,
    string? SerialNumber,
    string? Product,
    Speed Speed,
    AppleUsb? Apple);

public sealed record UsbIdentity(string? Vendor, int VendorId, int ProductId, string? Product)
{
    public string UsbId() => $"{VendorId:x4}:{ProductId:x4}";
}

public sealed record AppleUsb(AppleMode Mode, string? Model, string? Ecid);

[JsonConverter(typeof(SnakeCaseEnum<Supply>))]
public enum Supply { External, Host, Off }

/// The hub, not each port, needs the power: none for any port, or the host limit reached.
[JsonConverter(typeof(SnakeCaseEnum<Shortage>))]
public enum Shortage { NoPower, Limit }

[JsonConverter(typeof(SnakeCaseEnum<Usb>))]
public enum Usb
{
    Absent,
    /// Windows sees the device but no driver is bound to its interface.
    InterfaceUnavailable,
    Other,
    /// Several devices share the path, so the host can't select one safely.
    Ambiguous,
    Apple,
}

[JsonConverter(typeof(SnakeCaseEnum<AppleMode>))]
public enum AppleMode { Dfu, PortDfu, Recovery, Kis, KisDfu, Restore, Booted }

/// An Apple device's mode, as a port shows it. Debug USB isn't one: see `Port.DebugUsb`.
[JsonConverter(typeof(SnakeCaseEnum<DeviceMode>))]
public enum DeviceMode
{
    Dfu,
    /// Waiting to switch from Port DFU to DFU.
    PortDfu,
    Recovery,
    Restore,
    Booted,
}

/// The host's state at a glance, as the notification-area icon shows it.
[JsonConverter(typeof(SnakeCaseEnum<Overall>))]
public enum Overall
{
    /// No hub is connected.
    Offline,
    Ready,
    /// A job or image download is under way.
    Busy,
    /// A hub notice, port fault or failed job needs attention.
    Attention,
}

/// The kind of device: an Apple device, from its name or what it reports to the hub, or another
/// Iasis hub.
[JsonConverter(typeof(SnakeCaseEnum<DeviceKind>))]
public enum DeviceKind
{
    /// A Mac whose form isn't known.
    Mac,
    [JsonStringEnumMemberName("macbook")] MacBook,
    MacMini,
    MacStudio,
    MacPro,
    [JsonStringEnumMemberName("imac")] IMac,
    [JsonStringEnumMemberName("ipad")] IPad,
    [JsonStringEnumMemberName("iphone")] IPhone,
    [JsonStringEnumMemberName("ipod")] IPod,
    [JsonStringEnumMemberName("homepod")] HomePod,
    [JsonStringEnumMemberName("homepod_mini")] HomePodMini,
    AppleTv,
    AppleWatch,
    AppleVision,
    UsbHub,
    /// Another hub, wired to this port by its host port.
    Iasis,
    /// A port set to supply a fixed voltage, with or without a USB device.
    PowerSupply,
}

[JsonConverter(typeof(SnakeCaseEnum<Hue>))]
public enum Hue { Off, Red, Green, White, Blue, Cyan, Amber, Purple }

[JsonConverter(typeof(SnakeCaseEnum<UsbLink>))]
public enum UsbLink { Usb, Usb2, Usb3 }

/// A negotiated USB Power Delivery contract, the current the port advertises at 5 V to a
/// device without one, or the voltage and current limit set by the port's policy.
[JsonConverter(typeof(SnakeCaseEnum<PowerAgreement>))]
public enum PowerAgreement { Pd, TypeC, Supply }

[JsonConverter(typeof(SnakeCaseEnum<Operation>))]
public enum Operation { Restore, Revive }

[JsonConverter(typeof(SnakeCaseEnum<DfuAction>))]
public enum DfuAction { Enter, Complete }

[JsonConverter(typeof(SnakeCaseEnum<SetupAction>))]
public enum SetupAction { Check, Advance, Complete }

/// What a job was asked to do.
[JsonConverter(typeof(SnakeCaseEnum<JobKind>))]
public enum JobKind { Restore, Revive, AdvanceSetup }

[JsonConverter(typeof(SnakeCaseEnum<StepKind>))]
public enum StepKind { Restore, Revive, CheckSetup, SetRegion, Activate, RequestEnrollment }

[JsonConverter(typeof(SnakeCaseEnum<PairingPrompt>))]
public enum PairingPrompt { Trust, Unlock }

[JsonConverter(typeof(SnakeCaseEnum<StepState>))]
public enum StepState { Pending, NotStarted, Active, Complete, Failed, Unconfirmed, OnDevice, Skipped }

[JsonConverter(typeof(SnakeCaseEnum<EraseStatus>))]
public enum EraseStatus { Confirmed, Failed, Unconfirmed }

[JsonConverter(typeof(SnakeCaseEnum<CompanionState>))]
public enum CompanionState { Mapped, Unavailable, Ambiguous }

[JsonConverter(typeof(SnakeCaseEnum<Speed>))]
public enum Speed { Unknown, Low, Full, High, Super, SuperPlus }

public sealed class SnakeCaseEnum<T>() : JsonStringEnumConverter<T>(JsonNamingPolicy.SnakeCaseLower)
    where T : struct, Enum;

/// chrono writes UTC timestamps with a `Z` and only the fractional digits it needs.
public sealed class UtcTimestamp : JsonConverter<DateTimeOffset>
{
    public override DateTimeOffset Read(ref Utf8JsonReader reader, Type typeToConvert, JsonSerializerOptions options) =>
        reader.GetDateTimeOffset();

    public override void Write(Utf8JsonWriter writer, DateTimeOffset time, JsonSerializerOptions options)
    {
        var utc = time.UtcDateTime;
        var fraction = utc.Ticks % TimeSpan.TicksPerSecond;
        var text = utc.ToString("yyyy-MM-dd'T'HH:mm:ss", CultureInfo.InvariantCulture);
        if (fraction != 0)
        {
            text += "." + fraction.ToString("D7", CultureInfo.InvariantCulture).TrimEnd('0');
        }
        writer.WriteStringValue(text + "Z");
    }
}

[JsonPolymorphic(TypeDiscriminatorPropertyName = "op")]
[JsonDerivedType(typeof(StateRequest), "state")]
[JsonDerivedType(typeof(WatchRequest), "watch")]
[JsonDerivedType(typeof(PlanRequest), "plan")]
[JsonDerivedType(typeof(RestoreRequest), "restore")]
[JsonDerivedType(typeof(ReviveRequest), "revive")]
[JsonDerivedType(typeof(CancelJobRequest), "cancel_job")]
[JsonDerivedType(typeof(DfuRequest), "dfu")]
[JsonDerivedType(typeof(RestartRequest), "restart")]
[JsonDerivedType(typeof(AdvanceSetupRequest), "advance_setup")]
[JsonDerivedType(typeof(PowerRequest), "power")]
[JsonDerivedType(typeof(PowerCycleRequest), "power_cycle")]
[JsonDerivedType(typeof(SetPowerPolicyRequest), "set_power_policy")]
[JsonDerivedType(typeof(SetPortLabelRequest), "set_port_label")]
[JsonDerivedType(typeof(DebugUsbRequest), "debug_usb")]
[JsonDerivedType(typeof(RenameRequest), "rename")]
[JsonDerivedType(typeof(BrightnessRequest), "brightness")]
[JsonDerivedType(typeof(UpdateRequest), "update")]
[JsonDerivedType(typeof(SavePresetRequest), "save_preset")]
[JsonDerivedType(typeof(RenamePresetRequest), "rename_preset")]
[JsonDerivedType(typeof(ApplyPresetRequest), "apply_preset")]
[JsonDerivedType(typeof(RemovePresetRequest), "remove_preset")]
[JsonDerivedType(typeof(SetBootPresetRequest), "set_boot_preset")]
[JsonDerivedType(typeof(SharingRequest), "sharing")]
[JsonDerivedType(typeof(SetConfirmationRequest), "set_confirmation")]
[JsonDerivedType(typeof(RestoreSettingsRequest), "restore_settings")]
[JsonDerivedType(typeof(CreateSupervisionRequest), "create_supervision")]
[JsonDerivedType(typeof(CheckSupervisionAccessRequest), "check_supervision_access")]
[JsonDerivedType(typeof(ImportSupervisionRequest), "import_supervision")]
[JsonDerivedType(typeof(ExportSupervisionRequest), "export_supervision")]
[JsonDerivedType(typeof(DownloadRequest), "download")]
[JsonDerivedType(typeof(ReleasesRequest), "releases")]
[JsonDerivedType(typeof(ImportRequest), "import")]
[JsonDerivedType(typeof(CancelDownloadRequest), "cancel_download")]
[JsonDerivedType(typeof(RetryDownloadRequest), "retry_download")]
[JsonDerivedType(typeof(RemoveRequest), "remove")]
[JsonDerivedType(typeof(CatalogRequest), "catalog")]
[JsonDerivedType(typeof(DiagnosticsRequest), "diagnostics")]
[JsonDerivedType(typeof(TimelineRequest), "timeline")]
[JsonDerivedType(typeof(ReportRequest), "report")]
public abstract record Request;

public sealed record StateRequest : Request;

public sealed record WatchRequest : Request;

/// Identify the selected devices for restore confirmation. This may enter DFU or recovery.
public sealed record PlanRequest(List<Selection> Hubs, Operation Operation, RestoreOptions? Options = null) : Request;

/// Confirm erasure before sending this request. Latest applies only to devices without a build.
public sealed record RestoreRequest(List<Confirmed> Devices, bool Latest, RestoreOptions Options) : Request;

/// Build is the release selected from the device's offer, if known.
public sealed record Confirmed(string Ecid, string? Build = null);

public sealed record ReviveRequest(List<Selection> Hubs, bool Latest) : Request;

public sealed record CancelJobRequest(ulong Id) : Request;

public sealed record DfuRequest(List<Selection> Hubs) : Request;

public sealed record RestartRequest(List<Selection> Hubs) : Request;

public sealed record AdvanceSetupRequest(List<Selection> Hubs) : Request;

public sealed record PowerRequest(string Hub, int Port, bool On, SupplyProfile? Supply = null) : Request;

public sealed record SetPowerPolicyRequest(string Hub, List<int> Ports, PowerPolicy Policy) : Request;

/// An empty label clears it.
public sealed record SetPortLabelRequest(string Hub, int Port, string Label) : Request;

public sealed record PowerCycleRequest(List<Selection> Hubs) : Request;

/// Map Apple Debug USB to the primary USB 2 pair when enabled.
public sealed record DebugUsbRequest(string Hub, int Port, bool On) : Request;

public sealed record RenameRequest(string Hub, string Name) : Request;

public sealed record BrightnessRequest(string Hub, int Percent) : Request;

/// A null byte count selects the bundled firmware. Otherwise the UF2 follows the request.
public sealed record UpdateRequest(string Hub, long? Bytes) : Request;

/// Stores the ports' power policies under a name, replacing a preset of that name.
public sealed record SavePresetRequest(string Hub, string Name) : Request;

/// Keeps the preset's policies and its place as the boot preset.
public sealed record RenamePresetRequest(string Hub, string Name, string To) : Request;

/// Gives every port its policy from a preset.
public sealed record ApplyPresetRequest(string Hub, string Name) : Request;

public sealed record RemovePresetRequest(string Hub, string Name) : Request;

/// The preset whose policies the hub starts with, before any host connects. Without one every
/// port starts on Automatic.
public sealed record SetBootPresetRequest(
    string Hub, [property: JsonIgnore(Condition = JsonIgnoreCondition.Never)] string? Name) : Request;

/// The agent refuses sharing on Windows.
public sealed record SharingRequest(bool Enabled) : Request;

/// Whether the CLI and apps ask before an action that can damage equipment.
public sealed record SetConfirmationRequest(Hazard Hazard, bool Ask) : Request;

/// Changes the restore settings it names and keeps the rest.
public sealed record RestoreSettingsRequest(bool? ShutdownMacs = null, bool? AdvanceSetup = null, SetupChange? Setup = null) : Request;

public sealed record SetupChange(string? Language = null, string? Locale = null, bool? Enroll = null);

/// Generate an identity when the agent has none.
public sealed record CreateSupervisionRequest : Request;

public sealed record CheckSupervisionAccessRequest : Request;

/// Replace the identity with a password-protected, base64-encoded PKCS #12 archive.
public sealed record ImportSupervisionRequest(string Pkcs12, string Password) : Request;

public sealed record ExportSupervisionRequest(string Password) : Request;

/// A null build selects the newest signed release for the model.
public sealed record DownloadRequest(string Model, string? Build) : Request;

/// Signed releases, newest first.
public sealed record ReleasesRequest(string Model) : Request;

public sealed record ImportRequest(string Name, long Bytes) : Request;

public sealed record CancelDownloadRequest(string Image) : Request;

public sealed record RetryDownloadRequest(string Image) : Request;

public sealed record RemoveRequest(string Image) : Request;

public sealed record CatalogRequest : Request;

public sealed record DiagnosticsRequest(string Hub) : Request;

public sealed record TimelineRequest(string Hub, int Port) : Request;

public sealed record ReportRequest : Request;

/// `"ok"`, `"firmware_current"`, or an object whose one member names what it carries.
[JsonConverter(typeof(ReplyConverter))]
public abstract record Reply;

public sealed record OkReply : Reply;

public sealed record FirmwareCurrentReply : Reply;

public sealed record ErrorReply(string Message) : Reply;

public sealed record StateReply(AgentState State) : Reply;

public sealed record CatalogReply(List<CatalogModel> Models) : Reply;

public sealed record ReleasesReply(List<Release> Releases) : Reply;

public sealed record PreparingReply(string Message) : Reply;
public sealed record PreparedReply(List<Selection> Hubs) : Reply;
public sealed record PlanReply(RestorePlan Plan) : Reply;

public sealed record SubmissionReply(Submission Result) : Reply;

public sealed record JobsReply(List<ulong> Ids) : Reply;

/// The supervision identity as a PKCS #12 archive in base64.
public sealed record SupervisionReply(string Pkcs12) : Reply;

public sealed record DiagnosticsReply(Diagnostics Diagnostics) : Reply;

public sealed record TimelineEvent(string Label, bool Fault, bool Observed, int? ContractMv = null);

/// A current scan with its own start time. Microamps, positive toward the device.
public sealed record CurrentSample(long Ms, int? Ua);

public sealed record TimelineSample(long Ms, int? Mv, List<TimelineEvent>? Events = null, CurrentSample? Current = null);

/// A port's voltage and events since the previous batch.
public sealed record Timeline(int? AverageMv, List<TimelineSample> Samples);

public sealed record TimelineReply(Timeline Timeline) : Reply;

/// The report's text, which can be more than 10 MB.
public sealed record ReportReply(string Text) : Reply;

public sealed class ReplyConverter : JsonConverter<Reply>
{
    public override Reply Read(ref Utf8JsonReader reader, Type typeToConvert, JsonSerializerOptions options)
    {
        if (reader.TokenType == JsonTokenType.String)
        {
            return reader.GetString() switch
            {
                "ok" => new OkReply(),
                "firmware_current" => new FirmwareCurrentReply(),
                _ => throw new JsonException("Unknown agent reply."),
            };
        }
        if (reader.TokenType != JsonTokenType.StartObject || !reader.Read() || reader.TokenType != JsonTokenType.PropertyName)
        {
            throw new JsonException("An agent reply is a string or an object with one member.");
        }
        var kind = reader.GetString();
        reader.Read();
        Reply reply = kind switch
        {
            "error" => new ErrorReply(reader.GetString() ?? ""),
            "state" => new StateReply(Read(ref reader, AgentJson.Default.AgentState)),
            "catalog" => new CatalogReply(Read(ref reader, AgentJson.Default.ListCatalogModel)),
            "releases" => new ReleasesReply(Read(ref reader, AgentJson.Default.ListRelease)),
            "preparing" => new PreparingReply(reader.GetString() ?? ""),
            "prepared" => new PreparedReply(Read(ref reader, AgentJson.Default.ListSelection)),
            "plan" => new PlanReply(Read(ref reader, AgentJson.Default.RestorePlan)),
            "submission" => new SubmissionReply(Read(ref reader, AgentJson.Default.Submission)),
            "jobs" => new JobsReply(Read(ref reader, AgentJson.Default.ListUInt64)),
            "supervision" => new SupervisionReply(reader.GetString() ?? ""),
            "diagnostics" => new DiagnosticsReply(Read(ref reader, AgentJson.Default.Diagnostics)),
            "timeline" => new TimelineReply(Read(ref reader, AgentJson.Default.Timeline)),
            "report" => new ReportReply(reader.GetString() ?? ""),
            _ => throw new JsonException($"Unknown agent reply \"{kind}\"."),
        };
        reader.Read();
        return reply;
    }

    private static T Read<T>(ref Utf8JsonReader reader, System.Text.Json.Serialization.Metadata.JsonTypeInfo<T> info) =>
        JsonSerializer.Deserialize(ref reader, info) ?? throw new JsonException("An agent reply member is null.");

    public override void Write(Utf8JsonWriter writer, Reply value, JsonSerializerOptions options)
    {
        switch (value)
        {
            case FirmwareCurrentReply:
                writer.WriteStringValue("firmware_current");
                return;
            case OkReply:
                writer.WriteStringValue("ok");
                return;
            case ErrorReply error:
                writer.WriteStartObject();
                writer.WriteString("error", error.Message);
                break;
            case StateReply state:
                writer.WriteStartObject();
                writer.WritePropertyName("state");
                JsonSerializer.Serialize(writer, state.State, AgentJson.Default.AgentState);
                break;
            case CatalogReply catalog:
                writer.WriteStartObject();
                writer.WritePropertyName("catalog");
                JsonSerializer.Serialize(writer, catalog.Models, AgentJson.Default.ListCatalogModel);
                break;
            case ReleasesReply releases:
                writer.WriteStartObject();
                writer.WritePropertyName("releases");
                JsonSerializer.Serialize(writer, releases.Releases, AgentJson.Default.ListRelease);
                break;
            case PreparingReply progress:
                writer.WriteStartObject();
                writer.WriteString("preparing", progress.Message);
                break;
            case PreparedReply prepared:
                writer.WriteStartObject();
                writer.WritePropertyName("prepared");
                JsonSerializer.Serialize(writer, prepared.Hubs, AgentJson.Default.ListSelection);
                break;
            case PlanReply plan:
                writer.WriteStartObject();
                writer.WritePropertyName("plan");
                JsonSerializer.Serialize(writer, plan.Plan, AgentJson.Default.RestorePlan);
                break;
            case SubmissionReply submission:
                writer.WriteStartObject();
                writer.WritePropertyName("submission");
                JsonSerializer.Serialize(writer, submission.Result, AgentJson.Default.Submission);
                break;
            case JobsReply jobs:
                writer.WriteStartObject();
                writer.WritePropertyName("jobs");
                JsonSerializer.Serialize(writer, jobs.Ids, AgentJson.Default.ListUInt64);
                break;
            case SupervisionReply supervision:
                writer.WriteStartObject();
                writer.WriteString("supervision", supervision.Pkcs12);
                break;
            case DiagnosticsReply diagnostics:
                writer.WriteStartObject();
                writer.WritePropertyName("diagnostics");
                JsonSerializer.Serialize(writer, diagnostics.Diagnostics, AgentJson.Default.Diagnostics);
                break;
            case TimelineReply timeline:
                writer.WriteStartObject();
                writer.WritePropertyName("timeline");
                JsonSerializer.Serialize(writer, timeline.Timeline, AgentJson.Default.Timeline);
                break;
            case ReportReply report:
                writer.WriteStartObject();
                writer.WriteString("report", report.Text);
                break;
            default:
                throw new JsonException($"Unknown agent reply {value}.");
        }
        writer.WriteEndObject();
    }
}

[JsonSourceGenerationOptions(
    PropertyNamingPolicy = JsonKnownNamingPolicy.SnakeCaseLower,
    DefaultIgnoreCondition = JsonIgnoreCondition.WhenWritingNull,
    AllowOutOfOrderMetadataProperties = true,
    Converters = [typeof(UtcTimestamp)])]
[JsonSerializable(typeof(AgentState))]
[JsonSerializable(typeof(Request))]
[JsonSerializable(typeof(Reply))]
[JsonSerializable(typeof(List<Request>))]
[JsonSerializable(typeof(List<Reply>))]
[JsonSerializable(typeof(List<CatalogModel>))]
[JsonSerializable(typeof(List<Release>))]
[JsonSerializable(typeof(Submission))]
[JsonSerializable(typeof(List<Selection>))]
[JsonSerializable(typeof(RestorePlan))]
[JsonSerializable(typeof(List<ulong>))]
[JsonSerializable(typeof(Diagnostics))]
[JsonSerializable(typeof(Timeline))]
public sealed partial class AgentJson : JsonSerializerContext;
