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
    public Supervision Supervision { get; set; } = new();
    public List<Prerequisite> Missing { get; set; } = [];
}

/// One operation retained by the running agent, including after its device disconnects.
public sealed class JobRecord
{
    public ulong Id { get; set; }
    public string Hub { get; set; } = "";
    public int Port { get; set; }
    public string? Device { get; set; }
    public string? Serial { get; set; }
    public OperationRun Run { get; set; } = new();
}

public sealed class Hub
{
    public string Serial { get; set; } = "";
    /// Empty for an unnamed hub.
    public string Name { get; set; } = "";
    public uint? Session { get; set; }
    /// Empty when the agent cannot read the firmware version.
    public string Firmware { get; set; } = "";
    /// Bundled update, present when it differs from the installed firmware.
    public FirmwareUpdate? Update { get; set; }
    public int? UpstreamMbps { get; set; }
    public Supply Supply { get; set; }
    public string? RestorePowerWarning { get; set; }
    public Pool? Pool { get; set; }
    public bool Host { get; set; }
    public bool Restores { get; set; }
    public int Brightness { get; set; }
    public List<Port> Ports { get; set; } = [];
    public string? Notice { get; set; }

    [JsonIgnore]
    public string DisplayName => Name.Length == 0 ? "Iasis" : Name;
}

/// A required update means the agent can't use the ports until the hub installs it.
public sealed record FirmwareUpdate(string Version, bool Required);

public sealed record Pool(uint BudgetMw, uint AllocatedMw);

public sealed class Port
{
    public int Number { get; set; }
    public uint Generation { get; set; }
    public bool Occupied { get; set; }
    /// The agent retains the name and identifiers across a device restart.
    public string? Device { get; set; }
    public string? Model { get; set; }
    public string? Serial { get; set; }
    public SystemVersion? System { get; set; }
    public string? Ecid { get; set; }
    public Usb? Usb { get; set; }
    public AppleMode? Mode { get; set; }
    public Light Light { get; set; } = new(Hue.Off, false, false);
    public Hint? Hint { get; set; }
    public UsbLink? Link { get; set; }
    /// The link's signalling rate, when the host enumerated the device on it.
    public int? LinkMbps { get; set; }
    public PortPower? Power { get; set; }
    public uint AllocatedMw { get; set; }
    public string? Fault { get; set; }
    public bool Dfu { get; set; }
    /// Setup steps left, or null when the device can't take Advance Setup.
    public List<StepKind>? AdvanceSetup { get; set; }
    public bool Reboot { get; set; }
    /// Enables both restore and revive.
    public bool Restore { get; set; }
    public bool Enabled { get; set; }
    public Job? Job { get; set; }
    /// Image ID for a restore waiting on a download.
    public string? Awaiting { get; set; }
    public OperationRun? Run { get; set; }
    /// ID of the missing host prerequisite blocking this restore.
    public string? Needs { get; set; }
}

public sealed record Light(Hue Hue, bool Pulse, bool Dim);

public sealed record PortPower(PowerSource Source, int Millivolts, int Milliamps);

public sealed record Job(Operation Operation, RestorePhase Phase);

public sealed class Progress
{
    public string Name { get; set; } = "";
    public int Percent { get; set; }
}

public sealed class OperationRun
{
    public string? Ecid { get; set; }
    public List<OperationStep> Steps { get; set; } = [];
}

public sealed class OperationStep
{
    public StepKind Kind { get; set; }
    public StepState State { get; set; }
    public EraseVerdict? Erase { get; set; }
    public SystemVersion? System { get; set; }
    public SetupLanguage? Language { get; set; }
    public Progress? Progress { get; set; }
    [JsonConverter(typeof(UtcTimestamp))]
    public DateTimeOffset? EstimatedCompletionAt { get; set; }
    public string? Error { get; set; }
}

public sealed record EraseVerdict(EraseStatus Status, string? Evidence = null);

public sealed record SystemVersion(string Os, string Version, string Build);

public sealed record SetupLanguage(string Language, string Locale);

public sealed class ImageStore
{
    public List<Image> Images { get; set; } = [];
    public Fetch? Fetch { get; set; }
}

public sealed class Image
{
    /// Archive name used in agent requests.
    public string Id { get; set; } = "";
    public string Os { get; set; } = "";
    public string Version { get; set; } = "";
    public string Build { get; set; } = "";
    public long Bytes { get; set; }
    public List<string> Models { get; set; } = [];
    public bool Ready { get; set; }
    public string? Error { get; set; }
    public string? Path { get; set; }
    /// Removal is deferred while a restore is reading the archive.
    public bool InUse { get; set; }
}

public sealed class Fetch
{
    public string Id { get; set; } = "";
    public string Version { get; set; } = "";
    public string Build { get; set; } = "";
    public long Bytes { get; set; }
    public long Done { get; set; }
    /// When the download should finish at its average rate so far.
    [JsonConverter(typeof(UtcTimestamp))]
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

/// Devices enrolled with this supervision certificate can pair without a Trust prompt.
public sealed record Supervision(string? Name = null, string? Certificate = null, string? Problem = null);

/// Missing host dependency or service needed by a device.
public sealed record Prerequisite(string Id, string Name, string? Url, string Reason);

/// The agent checks the hub session and each attachment before acting on a selection.
public sealed record Selection(string Hub, uint Session, List<Target> Targets);

public sealed record Target(int Port, uint Generation, string? Ecid = null);

/// What the agent does after each erase, for every client and the hubs' Restore actions.
public sealed class RestoreSettings
{
    public bool ShutdownMacs { get; set; }
    public bool AdvanceSetup { get; set; }
    public SetupOptions Setup { get; set; } = new("", "", false);
}

public sealed record SetupOptions(string Language, string Locale, bool Enroll);

/// Device is the model's catalog name, absent when the catalog doesn't list the model.
public sealed record Planned(string Ecid, string Hub, int Port, string? Device = null, Offer? Offer = null);

public sealed record Offer(Release? Latest = null, Release? Held = null, string? Problem = null);

public sealed record Release(string Os, string Version, string Build, long Bytes);

public sealed record CatalogModel(string Identifier, string Name);

public sealed class Diagnostics
{
    /// Raw IasisOS status follows the firmware's protocol version.
    public JsonElement Status { get; set; }
    public Topology Hub { get; set; } = new("", []);
    public int? UpstreamMbps { get; set; }
    public List<PortUsb> Ports { get; set; } = [];
}

public sealed record Topology(string Bus, List<int> PortChain);

public sealed record PortUsb(int Number, Topology Usb2, Companion Superspeed, List<UsbDevice> Devices, string Assessment);

public sealed record Companion(CompanionState State, Topology? Topology = null);

public sealed record UsbDevice(
    Topology Topology,
    int VendorId,
    int ProductId,
    string? SerialNumber,
    string? Product,
    Speed Speed,
    AppleUsb? Apple);

public sealed record AppleUsb(AppleMode Mode, string? Model, string? Ecid);

[JsonConverter(typeof(SnakeCaseEnum<Supply>))]
public enum Supply { Brick, Host, Off }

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

[JsonConverter(typeof(SnakeCaseEnum<Hint>))]
public enum Hint
{
    Restarting,
    EnteringDfu,
    DfuNotConfirmed,
    WaitingForImage,
    ContinueOnDevice,
    WaitingForPower,
    Unlock,
    NotDfuPort,
    Identifying,
}

[JsonConverter(typeof(SnakeCaseEnum<Hue>))]
public enum Hue { Off, Red, Green, White, Blue, Amber, Purple }

[JsonConverter(typeof(SnakeCaseEnum<UsbLink>))]
public enum UsbLink { Usb, Usb2, Usb3 }

[JsonConverter(typeof(SnakeCaseEnum<PowerSource>))]
public enum PowerSource { Pd, Usb }

[JsonConverter(typeof(SnakeCaseEnum<Operation>))]
public enum Operation { Restore, Revive }

/// The hub's restore phases keep their Rust names on the wire.
[JsonConverter(typeof(JsonStringEnumConverter<RestorePhase>))]
public enum RestorePhase { Preparing, Running, Reported, Unconfirmed, Failed }

[JsonConverter(typeof(SnakeCaseEnum<StepKind>))]
public enum StepKind { Restore, Revive, SetRegion, Activate, RequestEnrollment }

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
public sealed class UtcTimestamp : JsonConverter<DateTimeOffset?>
{
    public override DateTimeOffset? Read(ref Utf8JsonReader reader, Type typeToConvert, JsonSerializerOptions options) =>
        reader.TokenType == JsonTokenType.Null ? null : reader.GetDateTimeOffset();

    public override void Write(Utf8JsonWriter writer, DateTimeOffset? value, JsonSerializerOptions options)
    {
        if (value is not { } time)
        {
            writer.WriteNullValue();
            return;
        }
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
[JsonDerivedType(typeof(DfuRequest), "dfu")]
[JsonDerivedType(typeof(RebootRequest), "reboot")]
[JsonDerivedType(typeof(AdvanceSetupRequest), "advance_setup")]
[JsonDerivedType(typeof(PowerRequest), "power")]
[JsonDerivedType(typeof(DebugUsbRequest), "debug_usb")]
[JsonDerivedType(typeof(RenameRequest), "rename")]
[JsonDerivedType(typeof(BrightnessRequest), "brightness")]
[JsonDerivedType(typeof(UpdateRequest), "update")]
[JsonDerivedType(typeof(SharingRequest), "sharing")]
[JsonDerivedType(typeof(RestoreSettingsRequest), "restore_settings")]
[JsonDerivedType(typeof(CreateSupervisionRequest), "create_supervision")]
[JsonDerivedType(typeof(ImportSupervisionRequest), "import_supervision")]
[JsonDerivedType(typeof(ExportSupervisionRequest), "export_supervision")]
[JsonDerivedType(typeof(DownloadRequest), "download")]
[JsonDerivedType(typeof(ReleasesRequest), "releases")]
[JsonDerivedType(typeof(ImportRequest), "import")]
[JsonDerivedType(typeof(RemoveRequest), "remove")]
[JsonDerivedType(typeof(CatalogRequest), "catalog")]
[JsonDerivedType(typeof(DiagnosticsRequest), "diagnostics")]
[JsonDerivedType(typeof(ReportRequest), "report")]
public abstract record Request;

public sealed record StateRequest : Request;

public sealed record WatchRequest : Request;

/// Identify the selected devices for restore confirmation. This may enter DFU or recovery.
public sealed record PlanRequest(List<Selection> Hubs) : Request;

/// The caller must confirm the erase before sending this request.
public sealed record RestoreRequest(List<string> Ecids, bool Latest) : Request;

public sealed record ReviveRequest(List<Selection> Hubs, bool Latest) : Request;

public sealed record DfuRequest(List<Selection> Hubs) : Request;

public sealed record RebootRequest(List<Selection> Hubs) : Request;

public sealed record AdvanceSetupRequest(List<Selection> Hubs) : Request;

public sealed record PowerRequest(string Hub, int Port, bool On) : Request;

/// Map Apple Debug USB to the primary USB 2 pair when enabled.
public sealed record DebugUsbRequest(string Hub, int Port, bool On) : Request;

public sealed record RenameRequest(string Hub, string Name) : Request;

public sealed record BrightnessRequest(string Hub, int Percent) : Request;

/// A null byte count selects the bundled firmware. Otherwise the UF2 follows the request.
public sealed record UpdateRequest(string Hub, long? Bytes) : Request;

/// The agent refuses sharing on Windows.
public sealed record SharingRequest(bool Enabled) : Request;

/// Changes the restore settings it names and keeps the rest.
public sealed record RestoreSettingsRequest(bool? ShutdownMacs = null, bool? AdvanceSetup = null, SetupChange? Setup = null) : Request;

public sealed record SetupChange(string? Language = null, string? Locale = null, bool? Enroll = null);

/// Generate an identity when the agent has none.
public sealed record CreateSupervisionRequest : Request;

/// Replace the identity with a password-protected, base64-encoded PKCS #12 archive.
public sealed record ImportSupervisionRequest(string Pkcs12, string Password) : Request;

public sealed record ExportSupervisionRequest(string Password) : Request;

/// A null build selects the newest signed release for the model.
public sealed record DownloadRequest(string Model, string? Build) : Request;

/// Signed releases, newest first.
public sealed record ReleasesRequest(string Model) : Request;

public sealed record ImportRequest(string Name, long Bytes) : Request;

/// Cancel an unfinished download or remove the stored archive.
public sealed record RemoveRequest(string Image) : Request;

public sealed record CatalogRequest : Request;

public sealed record DiagnosticsRequest(string Hub) : Request;

public sealed record ReportRequest : Request;

/// `"ok"`, or an object whose one member names what it carries.
[JsonConverter(typeof(ReplyConverter))]
public abstract record Reply;

public sealed record OkReply : Reply;

public sealed record ErrorReply(string Message) : Reply;

public sealed record StateReply(AgentState State) : Reply;

public sealed record CatalogReply(List<CatalogModel> Models) : Reply;

public sealed record ReleasesReply(List<Release> Releases) : Reply;

public sealed record PlanReply(List<Planned> Planned) : Reply;

public sealed record JobsReply(List<ulong> Ids) : Reply;

/// The supervision identity as a PKCS #12 archive in base64.
public sealed record SupervisionReply(string Pkcs12) : Reply;

public sealed record DiagnosticsReply(Diagnostics Diagnostics) : Reply;

/// The report's text, which can be more than 10 MB.
public sealed record ReportReply(string Text) : Reply;

public sealed class ReplyConverter : JsonConverter<Reply>
{
    public override Reply Read(ref Utf8JsonReader reader, Type typeToConvert, JsonSerializerOptions options)
    {
        if (reader.TokenType == JsonTokenType.String)
        {
            return reader.GetString() == "ok" ? new OkReply() : throw new JsonException("Unknown agent reply.");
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
            "plan" => new PlanReply(Read(ref reader, AgentJson.Default.ListPlanned)),
            "jobs" => new JobsReply(Read(ref reader, AgentJson.Default.ListUInt64)),
            "supervision" => new SupervisionReply(reader.GetString() ?? ""),
            "diagnostics" => new DiagnosticsReply(Read(ref reader, AgentJson.Default.Diagnostics)),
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
            case PlanReply plan:
                writer.WriteStartObject();
                writer.WritePropertyName("plan");
                JsonSerializer.Serialize(writer, plan.Planned, AgentJson.Default.ListPlanned);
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
    AllowOutOfOrderMetadataProperties = true)]
[JsonSerializable(typeof(AgentState))]
[JsonSerializable(typeof(Request))]
[JsonSerializable(typeof(Reply))]
[JsonSerializable(typeof(List<Request>))]
[JsonSerializable(typeof(List<Reply>))]
[JsonSerializable(typeof(List<CatalogModel>))]
[JsonSerializable(typeof(List<Release>))]
[JsonSerializable(typeof(List<Planned>))]
[JsonSerializable(typeof(List<ulong>))]
[JsonSerializable(typeof(Diagnostics))]
public sealed partial class AgentJson : JsonSerializerContext;
