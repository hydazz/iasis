using System.Text.Json;
using System.Text.Json.Nodes;
using System.Text.Json.Serialization.Metadata;
using Iasis.Agent;
using Iasis.Devices;
using Xunit;

namespace Iasis.Tests;

/// The app reads every example in `crates/api/fixtures` without losing a member and writes each
/// request as the agent reads it.
public class ContractTests
{
    [Fact]
    public void TheStateReadsWhole() =>
        RoundTrip(File.ReadAllText(Fixtures.Path("state.json")), AgentJson.Default.AgentState);

    [Fact]
    public void EveryReplyReadsWhole() =>
        RoundTrip(File.ReadAllText(Fixtures.Path("replies.json")), AgentJson.Default.ListReply);

    [Fact]
    public void TheDiagnosticsReadWhole() =>
        RoundTrip(File.ReadAllText(Fixtures.Path("diagnostics.json")), AgentJson.Default.Reply);

    [Fact]
    public void EveryRequestIsWrittenAsTheAgentReadsIt()
    {
        const string hub = "80000000A515000F";
        const string identity = "MIIJ4QIBAzCCCZcGCSqGSIb3DQEHAaCCCYgEggmEMIIJgDCCBDcGCSqGSIb3DQEH";
        List<Selection> selection = [new(hub, 3, [new(2, 7, "00020000a5150009")])];
        var replies = JsonSerializer.Deserialize(File.ReadAllText(Fixtures.Path("replies.json")), AgentJson.Default.ListReply)!;
        var confirmation = new RestoreConfirmation(replies.OfType<PlanReply>().Single().Plan);
        List<Request> requests =
        [
            new StateRequest(),
            new WatchRequest(),
            new PlanRequest(selection, Operation.Restore),
            confirmation.Request(latest: true),
            new ReviveRequest(selection, false),
            new DfuRequest(selection),
            new RestartRequest(selection),
            new AdvanceSetupRequest(selection),
            new PowerRequest(hub, 2, true, new(9000, 1500)),
            new SetPowerPolicyRequest(hub, [2, 3], new PowerPolicy(PolicyMode.Limit, 10)),
            new SetPowerPolicyRequest(hub, [2], new PowerPolicy(PolicyMode.Supply, Millivolts: 12000, Milliamps: 1500)),
            new SetPortLabelRequest(hub, 2, "Meters"),
            new PowerCycleRequest(selection),
            new DebugUsbRequest(hub, 1, true),
            new RenameRequest(hub, "Bench A"),
            new BrightnessRequest(hub, 50),
            new UpdateRequest(hub, 518_144),
            new SavePresetRequest(hub, "Meters"),
            new RenamePresetRequest(hub, "Meters", "Bench"),
            new ApplyPresetRequest(hub, "Meters"),
            new RemovePresetRequest(hub, "Meters"),
            new SetBootPresetRequest(hub, "Meters"),
            new SetBootPresetRequest(hub, null),
            new SharingRequest(true),
            new SetConfirmationRequest(Hazard.PowerSupply, false),
            new RestoreSettingsRequest(AdvanceSetup: true, Setup: new SetupChange("en-AU", "en_AU")),
            new CreateSupervisionRequest(),
            new CheckSupervisionAccessRequest(),
            new ImportSupervisionRequest(identity, "correct horse"),
            new ExportSupervisionRequest("correct horse"),
            new DownloadRequest("MacBookAir10,1", "26B131"),
            new ReleasesRequest("MacBookAir10,1"),
            new ImportRequest("UniversalMac_27.2.1_26B131_Restore.ipsw", 19_000_000_000),
            new CancelDownloadRequest(new string('b', 64)),
            new RetryDownloadRequest(new string('c', 64)),
            new RemoveRequest("233e85a09887579d47d0b195e7db72be7f204261059c6946f719acf6b300814f"),
            new CatalogRequest(),
            new DiagnosticsRequest(hub),
            new TimelineRequest(hub, 1, true),
            new TimelineRequest(hub, 1, false),
            new ReportRequest(),
            new CancelJobRequest(7),
        ];
        var written = JsonSerializer.SerializeToNode(requests, AgentJson.Default.ListRequest);
        Assert.True(JsonNode.DeepEquals(JsonNode.Parse(File.ReadAllText(Fixtures.Path("requests.json"))), written), written!.ToJsonString());
    }

    [Fact]
    public void ASettingsChangeNamesOnlyWhatItChanges()
    {
        Assert.Equal("""{"op":"restore_settings","shutdown_macs":true}""", Fixtures.Wire(new RestoreSettingsRequest(ShutdownMacs: true)));
        Assert.Equal("""{"op":"restore_settings","setup":{"enroll":false}}""",
            Fixtures.Wire(new RestoreSettingsRequest(Setup: new SetupChange(Enroll: false))));
    }

    [Fact]
    public void AnUnknownReplyIsRejected()
    {
        Assert.Throws<JsonException>(() => Fixtures.Decode("\"unknown\""));
        Assert.Throws<JsonException>(() => Fixtures.Decode("""{"surprise":1}"""));
    }

    private static T RoundTrip<T>(string json, JsonTypeInfo<T> info)
    {
        var decoded = JsonSerializer.Deserialize(json, info)!;
        var encoded = JsonSerializer.SerializeToNode(decoded, info);
        Assert.True(
            JsonNode.DeepEquals(WithoutNulls(JsonNode.Parse(json)), WithoutNulls(encoded)),
            $"The example changed on the way through:\n{encoded}");
        return decoded;
    }

    /// The agent reads an absent member as null.
    private static JsonNode? WithoutNulls(JsonNode? node)
    {
        switch (node)
        {
            case JsonObject members:
                foreach (var key in members.Where(member => member.Value is null).Select(member => member.Key).ToList())
                {
                    members.Remove(key);
                }
                foreach (var member in members)
                {
                    WithoutNulls(member.Value);
                }
                break;
            case JsonArray items:
                foreach (var item in items)
                {
                    WithoutNulls(item);
                }
                break;
        }
        return node;
    }
}
