using System.Globalization;
using System.Net.Sockets;
using System.Runtime.CompilerServices;
using System.Text;
using System.Text.Json;

namespace Iasis.Agent;

public interface IAgent
{
    /// Yields the current state immediately, then each change until the connection closes.
    IAsyncEnumerable<AgentState> States(CancellationToken token);

    IAsyncEnumerable<Timeline> Timeline(string hub, int port, bool samples, CancellationToken token);

    Task<Reply> Ask(Request request, CancellationToken token = default, Action<string>? instruction = null);

    /// Reports cumulative bytes sent. The agent verifies the archive before it replies.
    Task Import(string file, Action<long> progress, CancellationToken token = default);
}

public static class AgentRequests
{
    public static async Task Send(this IAgent agent, Request request, CancellationToken token = default)
    {
        switch (await agent.Ask(request, token))
        {
            case SubmissionReply(var result) when request is RestoreRequest:
                if (result.Skipped.Count != 0)
                {
                    throw new SkippedDevicesException(result);
                }
                return;
            case JobsReply when request is ReviveRequest or AdvanceSetupRequest:
            case FirmwareCurrentReply when request is UpdateRequest:
            case OkReply:
                return;
            default:
                throw new AgentRefusedException("The agent sent an unexpected command reply.");
        }
    }

    public static async Task<List<CatalogModel>> Catalog(this IAgent agent, CancellationToken token = default) =>
        await agent.Ask(new CatalogRequest(), token) is CatalogReply reply ? reply.Models : throw Unexpected();

    public static async Task<List<Release>> Releases(this IAgent agent, string model, CancellationToken token = default) =>
        await agent.Ask(new ReleasesRequest(model), token) is ReleasesReply reply ? reply.Releases : throw Unexpected();

    public static async Task<string> Report(this IAgent agent, CancellationToken token = default) =>
        await agent.Ask(new ReportRequest(), token) is ReportReply reply ? reply.Text : throw Unexpected();

    private static AgentRefusedException Unexpected() => new("The agent sent an unexpected reply.");
}

/// Each request owns a socket connection, including long-lived watches.
public sealed class AgentClient(string socket) : IAgent
{
    public static string DefaultSocket => Path.Combine(
        Environment.GetEnvironmentVariable("IASIS_HOME") is { Length: > 0 } home
            ? home
            : Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.CommonApplicationData), "Iasis", "cache"),
        "agent.sock");

    public string Socket { get; } = socket;

    public IAsyncEnumerable<AgentState> States(CancellationToken token) =>
        Subscribe(new WatchRequest(), reply => reply is StateReply state ? state.State
            : throw new AgentRefusedException("The agent sent an unexpected state."), token);

    public IAsyncEnumerable<Timeline> Timeline(string hub, int port, bool samples, CancellationToken token) =>
        Subscribe(new TimelineRequest(hub, port, samples), reply => reply is TimelineReply timeline ? timeline.Timeline
            : throw new AgentRefusedException("The agent sent an unexpected timeline."), token);

    private async IAsyncEnumerable<T> Subscribe<T>(Request request, Func<Reply, T> select, [EnumeratorCancellation] CancellationToken token)
    {
        using var connection = await Connect(token);
        await using var stream = new NetworkStream(connection);
        await Write(stream, request, token);
        using var reader = new StreamReader(stream, Encoding.UTF8);
        while (true)
        {
            yield return select(Answer(await reader.ReadLineAsync(token)));
        }
    }

    public async Task<Reply> Ask(Request request, CancellationToken token = default, Action<string>? instruction = null)
    {
        using var connection = await Connect(token);
        await using var stream = new NetworkStream(connection);
        await Write(stream, request, token);
        using var reader = new StreamReader(stream, Encoding.UTF8);
        while (true)
        {
            var reply = Answer(await reader.ReadLineAsync(token));
            if (reply is not PreparingReply prompt || request is not PlanRequest)
            {
                return reply;
            }
            instruction?.Invoke(prompt.Message);
        }
    }

    public async Task Import(string file, Action<long> progress, CancellationToken token = default)
    {
        await using var source = new FileStream(file, FileMode.Open, FileAccess.Read, FileShare.Read, 1 << 20, useAsync: true);
        var request = new ImportRequest(Path.GetFileName(file), source.Length);
        using var connection = await Connect(token);
        await using var stream = new NetworkStream(connection);
        await Write(stream, request, token);
        using var reader = new StreamReader(stream, Encoding.UTF8);
        // The agent can refuse an upload before it has read the whole file.
        var reply = reader.ReadLineAsync(token).AsTask();
        var buffer = new byte[1 << 20];
        long sent = 0;
        IOException? interrupted = null;
        try
        {
            while (sent < request.Bytes && !reply.IsCompleted)
            {
                var count = await source.ReadAsync(buffer.AsMemory(0, (int)Math.Min(buffer.Length, request.Bytes - sent)), token);
                if (count == 0)
                {
                    break;
                }
                await stream.WriteAsync(buffer.AsMemory(0, count), token);
                sent += count;
                if (sent % (32 << 20) == 0 || sent == request.Bytes)
                {
                    progress(sent);
                }
            }
            connection.Shutdown(SocketShutdown.Send);
        }
        catch (Exception error) when (error is IOException or SocketException)
        {
            interrupted = error as IOException ?? new IOException(error.Message, error);
        }
        string? line;
        try
        {
            line = await reply;
        }
        catch (IOException) when (interrupted is not null)
        {
            throw interrupted;
        }
        if (line is null && interrupted is not null)
        {
            throw interrupted;
        }
        Answer(line);
        if (interrupted is not null)
        {
            throw interrupted;
        }
        if (sent != request.Bytes)
        {
            throw new AgentRefusedException("The upload ended before the whole image reached the agent.");
        }
    }

    private static Reply Answer(string? line)
    {
        var reply = Decode(line ?? throw new AgentUnavailableException());
        return reply is ErrorReply error ? throw new AgentRefusedException(error.Message) : reply;
    }

    private static Reply Decode(string line) =>
        JsonSerializer.Deserialize(line, AgentJson.Default.Reply) ?? throw new JsonException("The agent sent an empty reply.");

    private static async Task Write(NetworkStream stream, Request request, CancellationToken token)
    {
        var line = JsonSerializer.SerializeToUtf8Bytes(request, AgentJson.Default.Request);
        await stream.WriteAsync(line, token);
        await stream.WriteAsync("\n"u8.ToArray(), token);
    }

    private async Task<Socket> Connect(CancellationToken token)
    {
        var connection = new Socket(AddressFamily.Unix, SocketType.Stream, ProtocolType.Unspecified);
        try
        {
            using var timeout = CancellationTokenSource.CreateLinkedTokenSource(token);
            timeout.CancelAfter(TimeSpan.FromSeconds(2));
            await connection.ConnectAsync(new UnixDomainSocketEndPoint(Socket), timeout.Token);
            return connection;
        }
        catch (SocketException error)
        {
            connection.Dispose();
            throw error.SocketErrorCode switch
            {
                SocketError.AccessDenied => new AgentRefusedException(
                    "Only Administrators and the person signed in at this computer can use the service."),
                SocketError.ConnectionRefused or SocketError.AddressNotAvailable or SocketError.InvalidArgument
                    or SocketError.HostNotFound => new AgentUnavailableException("The service isn't running."),
                _ when !File.Exists(Socket) => new AgentUnavailableException("The service isn't running."),
                _ => error,
            };
        }
        catch (OperationCanceledException) when (!token.IsCancellationRequested)
        {
            connection.Dispose();
            throw new AgentUnavailableException("The service didn't respond.");
        }
        catch
        {
            connection.Dispose();
            throw;
        }
    }
}

public sealed class AgentUnavailableException(string message = "The agent closed the connection.") : Exception(message);

public sealed class AgentRefusedException(string message) : Exception(message);

public sealed class SkippedDevicesException(Submission result)
    : Exception(string.Join("\n", result.Skipped.Select(pair => $"Skipped {(ulong.TryParse(pair.Key, NumberStyles.HexNumber, CultureInfo.InvariantCulture, out var ecid) ? $"0x{ecid:X}" : pair.Key)}. {pair.Value}")))
{
    public string Title { get; } = result.Jobs.Count == 0 ? "Nothing to Restore" : "Some Devices Skipped";
}
