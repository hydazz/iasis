using System.Runtime.CompilerServices;
using System.Text.Json;
using Iasis.Agent;

namespace Iasis.Tests;

/// A bench of five ports, each in a different situation.
public static class Fixtures
{
    public static AgentState State => Decode(File.ReadAllText(Path("bench.json"))) is StateReply reply ? reply.State : throw new InvalidDataException();

    public static Reply Decode(string line) => JsonSerializer.Deserialize(line, AgentJson.Default.Reply)!;

    /// Requests compare by what goes on the wire.
    public static string Wire(Request? request) =>
        request is null ? "null" : JsonSerializer.Serialize(request, AgentJson.Default.Request);

    public static string Path(string name, [CallerFilePath] string here = "") =>
        System.IO.Path.Combine(System.IO.Path.GetDirectoryName(here)!, "..", "..", "..", "crates", "api", "fixtures", name);
}
