using System.Net.Sockets;
using System.Text;
using System.Text.Json.Nodes;
using Iasis.Agent;
using Xunit;

namespace Iasis.Tests;

/// The client against a stand-in agent on a real socket.
public sealed class AgentClientTests : IDisposable
{
    private readonly string path = Path.Combine(Path.GetTempPath(), $"ia{Guid.NewGuid():N}"[..14] + ".sock");
    private readonly Socket listener = new(AddressFamily.Unix, SocketType.Stream, ProtocolType.Unspecified);
    private readonly CancellationToken token = TestContext.Current.CancellationToken;

    public AgentClientTests()
    {
        listener.Bind(new UnixDomainSocketEndPoint(path));
        listener.Listen(4);
    }

    public void Dispose()
    {
        listener.Dispose();
        File.Delete(path);
    }

    [Fact]
    public async Task CancellingWhileWaitingForTrustClosesThePlan()
    {
        const string instruction = "Pairing requested";
        using var cancel = CancellationTokenSource.CreateLinkedTokenSource(token);
        var serving = Serve(async (reader, writer) =>
        {
            Assert.Equal("revive", (string?)JsonNode.Parse((await reader.ReadLineAsync(token))!)!["operation"]);
            await writer.WriteLineAsync(new JsonObject { ["preparing"] = instruction }.ToJsonString());
            Assert.Null(await reader.ReadLineAsync(token));
        });
        await Assert.ThrowsAnyAsync<OperationCanceledException>(() =>
            new AgentClient(path).Ask(new PlanRequest([], Operation.Revive), cancel.Token, message =>
            {
                Assert.Equal(instruction, message);
                cancel.Cancel();
            }));
        await serving;
    }

    [Fact]
    public async Task ARefusedRestoreSaysNothingStarted()
    {
        var serving = Serve(async (reader, writer) =>
        {
            await reader.ReadLineAsync(token);
            await writer.WriteLineAsync("""{"submission":{"jobs":{},"skipped":{"00100000a5150007":"The device is busy."}}}""");
        });
        var error = await Assert.ThrowsAsync<SkippedDevicesException>(() =>
            new AgentClient(path).Send(new RestoreRequest([new("00100000a5150007", "26B131")], false, new()), token));
        Assert.Contains("The device is busy.", error.Message);
        await serving;
    }

    [Fact]
    public async Task ARefusedUploadReportsTheAgentsReason()
    {
        var file = Path.GetTempFileName();
        await File.WriteAllBytesAsync(file, new byte[8 << 20], token);
        try
        {
            var serving = Serve(async (reader, writer) =>
            {
                var request = JsonNode.Parse((await reader.ReadLineAsync(token))!)!;
                Assert.Equal(8 << 20, (long?)request["bytes"]);
                await writer.WriteLineAsync("""{"error":"The file isn't an IPSW."}""");
            });
            var refused = await Assert.ThrowsAsync<AgentRefusedException>(() => new AgentClient(path).Import(file, _ => { }, token));
            await serving;
            Assert.Equal("The file isn't an IPSW.", refused.Message);
        }
        finally
        {
            File.Delete(file);
        }
    }

    [Fact]
    public async Task AnUploadSendsEveryByteBeforeTheReply()
    {
        var file = Path.GetTempFileName();
        await File.WriteAllBytesAsync(file, new byte[70 << 20], token);
        long reported = 0;
        try
        {
            var serving = Serve(async (reader, writer) =>
            {
                await reader.ReadLineAsync(token);
                var received = 0L;
                var buffer = new char[1 << 16];
                // The stand-in reads the payload as Latin-1 so each char is one byte.
                int count;
                while ((count = await reader.ReadAsync(buffer, token)) > 0)
                {
                    received += count;
                }
                Assert.Equal(70 << 20, received);
                await writer.WriteLineAsync("\"ok\"");
            }, Encoding.Latin1);
            await new AgentClient(path).Import(file, sent => reported = sent, token);
            await serving;
            Assert.Equal(70 << 20, reported);
        }
        finally
        {
            File.Delete(file);
        }
    }

    private async Task Serve(Func<StreamReader, StreamWriter, Task> conversation, Encoding? encoding = null)
    {
        using var connection = await listener.AcceptAsync(token);
        await using var stream = new NetworkStream(connection);
        using var reader = new StreamReader(stream, encoding ?? Encoding.UTF8, leaveOpen: true);
        await using var writer = new StreamWriter(stream, new UTF8Encoding(false), leaveOpen: true) { AutoFlush = true, NewLine = "\n" };
        await conversation(reader, writer);
    }
}
