using Iasis.Agent;
using Iasis.Devices;

namespace Iasis;

/// The agent's state and the app's requests to it. Use it from the UI thread only.
public sealed class AgentModel(IAgent agent)
{
    public AgentState? State { get; private set; }

    public IReadOnlyList<HubDevices> Hubs { get; private set; } = [];

    public string? ConnectionProblem { get; private set; }

    public Importing? Importing { get; private set; }

    public event Action? DevicesChanged;
    public event Action? SettingsChanged;
    public event Action? ActivityChanged;
    public event Action? ImagesChanged;

    /// Shows an action's error to the user.
    public Func<string, string, Task> Alert { get; set; } = (_, _) => Task.CompletedTask;

    /// The agent lists a hub once it accepts its update.
    public IReadOnlyList<string> Updating => State?.UpdatingHubs ?? [];

    /// Follows the agent's state, looking for the agent again each second while it is away.
    public async void Start()
    {
        while (true)
        {
            var problem = "The agent closed the connection.";
            var states = agent.States(CancellationToken.None).GetAsyncEnumerator();
            while (true)
            {
                try
                {
                    if (!await states.MoveNextAsync())
                    {
                        break;
                    }
                }
                catch (Exception error)
                {
                    problem = error.Message;
                    break;
                }
                // An error while drawing the state is a fault in the app, not a lost connection.
                Show(states.Current, null);
            }
            await states.DisposeAsync();
            Show(null, problem);
            await Task.Delay(TimeSpan.FromSeconds(1));
        }
    }

    private void Show(AgentState? state, string? problem)
    {
        if (state is null && State is null && problem == ConnectionProblem)
        {
            return;
        }
        var previous = State;
        State = state;
        Hubs = state?.HubDevices() ?? [];
        ConnectionProblem = problem;
        DevicesChanged?.Invoke();
        if (previous?.RestoreSettings != state?.RestoreSettings || previous?.Supervision != state?.Supervision)
        {
            SettingsChanged?.Invoke();
        }
        if (ActivityChanged is not null && (previous is null || state is null || !state.SameActivity(previous)))
        {
            ActivityChanged();
        }
        if (previous is null || state is null || !state.Images.SameImages(previous.Images))
        {
            ImagesChanged?.Invoke();
        }
    }

    public async void Perform(Request? request)
    {
        if (request is not null)
        {
            await Send(request);
        }
    }

    public void UpdateFirmware(string hub)
    {
        if (!Updating.Contains(hub))
        {
            Perform(new UpdateRequest(hub, null));
        }
    }

    public async Task ImportImage(string file)
    {
        if (Importing is not null)
        {
            return;
        }
        Exception? failure = null;
        try
        {
            var importing = new Importing(Path.GetFileName(file), new FileInfo(file).Length);
            Importing = importing;
            ImagesChanged?.Invoke();
            IProgress<long> progress = new Progress<long>(sent =>
            {
                if (Importing == importing)
                {
                    importing.Sent = sent;
                    ImagesChanged?.Invoke();
                }
            });
            await Task.Run(() => agent.Import(file, progress.Report));
        }
        catch (Exception error)
        {
            failure = error;
        }
        finally
        {
            if (Importing is not null)
            {
                Importing = null;
                ImagesChanged?.Invoke();
            }
        }
        if (failure is not null)
        {
            await Alert("Import Failed", failure.Message);
        }
    }

    public IAsyncEnumerable<Timeline> Timeline(string hub, int port, bool samples, CancellationToken token) => agent.Timeline(hub, port, samples, token);

    public Task<List<CatalogModel>> Catalog(CancellationToken token) => agent.Catalog(token);

    public Task<List<Release>> Releases(string model, CancellationToken token) => agent.Releases(model, token);

    public Task<Reply> Plan(List<Selection> hubs, Operation operation, Action<string> instruction, CancellationToken token) =>
        agent.Ask(new PlanRequest(hubs, operation), token, instruction);

    public Task SetPowerPolicy(SetPowerPolicyRequest request) => agent.Send(request);

    public async Task SaveReport(string file)
    {
        try
        {
            await File.WriteAllTextAsync(file, await agent.Report());
        }
        catch (Exception error)
        {
            Report(error);
        }
    }

    public async Task<bool> Send(Request request)
    {
        try
        {
            await agent.Send(request);
            return true;
        }
        catch (Exception error)
        {
            Report(error);
            return false;
        }
    }

    public void Report(Exception error) =>
        _ = Alert(error is SkippedDevicesException skipped ? skipped.Title : "Action Failed", error.Message);
}

public sealed class Importing(string name, long bytes)
{
    public string Name { get; } = name;
    public long Bytes { get; } = bytes;
    public long Sent { get; set; }

    public double Fraction => Bytes > 0 ? (double)Sent / Bytes : 0;
}
