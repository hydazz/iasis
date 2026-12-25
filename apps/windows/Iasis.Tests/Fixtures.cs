using System.Runtime.CompilerServices;
using System.Text.Json;
using Iasis.Agent;

namespace Iasis.Tests;

/// A bench of five ports, each in a different situation.
public static class Fixtures
{
    public const string StateLine = """
        {"state":{"version":"0.1.0",
        "hubs":[{"serial":"A0000000A5150010","name":"Repair Bench","title":"Repair Bench","session":77,"firmware":"0.1.0","upstream_mbps":10000,"supply":"external","pool":{"budget_mw":70443,"reserved_mw":69662},"host":true,"restores":true,"brightness":50,"notice":null,"ports":[
        {"number":1,"power_cycle":false,"power_policy":{"mode":"automatic"},"switchable":true,"generation":1,"enabled":true,"occupied":false,"status":{"state":"empty"},"light":{"hue":"off","pulse":false,"dim":false},"usb":null,"link":null,"debug_usb":false,"feed":"off","power":null,"reserved_mw":0,"fault":null,"dfu":false,"restart":false,"advance_setup":null,"restore":false,"job":null,"operations":[]},
        {"number":2,"power_cycle":true,"power_policy":{"mode":"automatic"},"switchable":true,"generation":2,"enabled":true,"occupied":true,"status":{"state":"dfu"},"device":"MacBook Air (13-inch, M5)","kind":"macbook","model":"Mac17,3","serial":"TESTDEVICE23","mode":"dfu","ecid":"00100000a5150007","light":{"hue":"green","pulse":false,"dim":false},"usb":"apple","link":"usb2","debug_usb":true,"feed":"external","power":{"agreement":"pd","millivolts":9000,"milliamps":3000},"reserved_mw":28440,"fault":null,"dfu":false,"restart":true,"advance_setup":null,"restore":false,"job":null,"operations":[]},
        {"number":3,"power_cycle":false,"power_policy":{"mode":"automatic"},"switchable":false,"generation":3,"enabled":true,"occupied":true,"status":{"state":"working","kind":"restore","percent":43},"device":"iPad","kind":"ipad","mode":"restore","light":{"hue":"purple","pulse":true,"dim":false},"usb":"apple","link":"usb2","debug_usb":false,"feed":"external","power":{"agreement":"pd","millivolts":5000,"milliamps":3000},"reserved_mw":16740,"fault":null,"dfu":false,"restart":false,"advance_setup":null,"restore":false,"job":null,"operations":[{"kind":"restore","state":"running","status":"43%"}]},
        {"number":4,"power_cycle":true,"power_policy":{"mode":"automatic"},"switchable":true,"generation":4,"enabled":true,"occupied":true,"status":{"state":"finished","kind":"restore"},"ecid":"00020000a5150009","light":{"hue":"green","pulse":false,"dim":false},"usb":"apple","link":"usb3","debug_usb":false,"feed":"external","power":{"agreement":"pd","millivolts":9000,"milliamps":2600},"reserved_mw":24482,"fault":null,"dfu":true,"restart":true,"advance_setup":null,"restore":true,"job":null,"operations":[{"kind":"restore","state":"complete","status":"Complete"}]},
        {"number":5,"power_cycle":false,"power_policy":{"mode":"automatic"},"switchable":true,"generation":5,"enabled":true,"occupied":true,"status":{"state":"fault"},"light":{"hue":"red","pulse":false,"dim":false},"usb":null,"link":null,"debug_usb":false,"feed":"off","power":null,"reserved_mw":0,"fault":"Protection tripped","dfu":false,"restart":false,"advance_setup":null,"restore":false,"job":null,"operations":[]}]}],
        "updating_hubs":[],"jobs":[{"id":2,"kind":"restore","hub":"A0000000A5150010","port":3,"device":"iPad","started_at":"2027-01-15T05:14:20Z","operations":[{"kind":"restore","state":"running","status":"43%"}],"run":{"ecid":null,"steps":[{"kind":"restore","state":"active","system":{"os":"iPadOS","version":"27.2.1","build":"24B156"},"progress":{"name":"Sending filesystem","percent":43}},{"kind":"set_region","state":"pending","language":{"language":"en-AU","locale":"en_AU"}},{"kind":"activate","state":"pending"},{"kind":"request_enrollment","state":"pending"}]}}],
        "images":{"images":[
        {"id":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","os":"macOS","version":"27.2.1","build":"26B131","bytes":25595954706,"models":[{"identifier":"MacBookAir10,1","name":"MacBook Air (M1, Late 2020)","ambiguous":false,"kind":"macbook"},{"identifier":"Macmini9,1","name":"Mac mini (M1, Late 2020)","ambiguous":false,"kind":"mac_mini"}],"ready":true,"error":null,"path":"C:\\ProgramData\\Iasis\\cache\\images\\UniversalMac_27.2.1_26B131_Restore.ipsw","in_use":false},
        {"id":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","os":"iPadOS","version":"27.2.1","build":"24B156","bytes":10941876409,"models":[],"ready":false,"error":null,"path":null,"in_use":false}],
        "fetch":{"id":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","version":"27.2.1","build":"24B156","bytes":10941876409,"done":4704986855}},
        "sharing":null,
        "restore_settings":{"shutdown_macs":false,"advance_setup":false,"setup":{"language":"en-AU","locale":"en_AU","enroll":false}},
        "supervision":{"name":"Iasis on bench","certificate":"MIIBszCCAVmgAwIBAgIIb3Vy","fingerprint":"3F:2A:9C:00:5B:E1:47:D8:6C:21:A0:9E:44:B7:13:C5:8D:F2:06:7A:19:E4:BB:30:52:C8:0D:6F:A1:93:27:E5","problem":null},
        "missing":[],"overall":"attention"}}
        """;

    public static AgentState State => Decode(StateLine) is StateReply reply ? reply.State : throw new InvalidDataException();

    public static Reply Decode(string line) => JsonSerializer.Deserialize(line, AgentJson.Default.Reply)!;

    /// Requests compare by what goes on the wire.
    public static string Wire(Request? request) =>
        request is null ? "null" : JsonSerializer.Serialize(request, AgentJson.Default.Request);

    public static string Path(string name, [CallerFilePath] string here = "") =>
        System.IO.Path.Combine(System.IO.Path.GetDirectoryName(here)!, "..", "..", "..", "crates", "api", "fixtures", name);
}
