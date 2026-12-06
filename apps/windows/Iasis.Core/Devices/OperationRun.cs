using System.Globalization;
using Iasis.Agent;

namespace Iasis.Devices;

public static class OperationRuns
{
    public static bool InProgress(this OperationRun run) =>
        run.Steps.Any(step => step.State is StepState.Active or StepState.Pending);

    public static string? Activity(this OperationRun run)
    {
        if (run.Steps.Any(step => step.Erase?.Status == EraseStatus.Failed))
        {
            return "Erase Failed";
        }
        if (run.Steps.FirstOrDefault(step => step.State == StepState.Active) is { } active)
        {
            if (active.ActiveRestoreProgress() is { } progress)
            {
                return $"{active.Kind.ActiveTitle()} {progress.Percent}%";
            }
            return active.IsActiveRestore() ? $"Preparing to {active.Kind.Title()}" : active.Kind.ActiveTitle();
        }
        if (run.Steps.FirstOrDefault(step => step.State is StepState.Failed or StepState.NotStarted or StepState.Unconfirmed) is { } problem)
        {
            return problem.StateTitle();
        }
        return run.Steps.FirstOrDefault(step => step.State == StepState.Pending)?.StateTitle();
    }

    public static Mark Mark(this OperationRun run, bool waitingForImage)
    {
        if (!waitingForImage && run.Steps.Select(step => step.ActiveRestoreProgress()).FirstOrDefault(progress => progress is not null) is { } progress)
        {
            return Devices.Mark.Progress(progress.Percent / 100.0);
        }
        if (run.InProgress())
        {
            return Devices.Mark.Progress(null);
        }
        if (run.Steps.Any(step => step.State is StepState.Failed or StepState.NotStarted || step.Erase?.Status == EraseStatus.Failed))
        {
            return Devices.Mark.Failed;
        }
        return run.Steps.Any(step => step.State == StepState.Unconfirmed) ? Devices.Mark.Unconfirmed : Devices.Mark.None;
    }

    public static string? Detail(this OperationStep step)
    {
        if (step.System is { } system)
        {
            return $"{system.Os} {system.Version} ({system.Build})";
        }
        if (step.Language is { } language)
        {
            return $"{SetupChoices.RegionName(SetupChoices.Region(language.Locale)) ?? language.Locale} · {language.Language}";
        }
        return null;
    }

    public static string StateTitle(this OperationStep step) => step.State switch
    {
        StepState.Pending => $"{step.Kind.Title()} Pending",
        StepState.Active => step.Kind.ActiveTitle(),
        StepState.Complete => step.Kind.CompletedTitle(),
        StepState.OnDevice => "Continue on Device",
        StepState.NotStarted => $"{step.Kind.Title()} Did Not Start",
        StepState.Failed => $"{step.Kind.Title()} Failed",
        StepState.Unconfirmed => $"{step.Kind.Title()} Unconfirmed",
        _ => $"{step.Kind.Title()} Skipped",
    };

    public static Progress? ActiveRestoreProgress(this OperationStep step) => step.IsActiveRestore() ? step.Progress : null;

    public static bool IsActiveRestore(this OperationStep step) =>
        step.State == StepState.Active && step.Kind is StepKind.Restore or StepKind.Revive;

    /// The phase name in sentence case, as the progress detail shows it.
    public static string? Caption(this Progress progress) => progress.Name.Length == 0
        ? null
        : char.ToUpper(progress.Name[0], CultureInfo.CurrentCulture) + progress.Name[1..].ToLower(CultureInfo.CurrentCulture);

    public static string Title(this StepKind kind) => kind switch
    {
        StepKind.Identify => "Identify Device",
        StepKind.Restore => "Restore",
        StepKind.Revive => "Revive",
        StepKind.SetRegion => "Set Region",
        StepKind.Activate => "Activate",
        _ => "Request Enrollment",
    };

    public static string ActiveTitle(this StepKind kind) => kind switch
    {
        StepKind.Identify => "Identifying Device",
        StepKind.Restore => "Restoring",
        StepKind.Revive => "Reviving",
        StepKind.SetRegion => "Setting Language and Region",
        StepKind.Activate => "Activating",
        _ => "Requesting Enrollment",
    };

    private static string CompletedTitle(this StepKind kind) => kind switch
    {
        StepKind.Identify => "Device Identified",
        StepKind.Restore => "Restore Complete",
        StepKind.Revive => "Revive Complete",
        StepKind.SetRegion => "Language and Region Set",
        StepKind.Activate => "Activated",
        _ => "Enrollment Requested",
    };

    public static string Title(this StepState state) => state switch
    {
        StepState.Pending => "Pending",
        StepState.Active => "In Progress",
        StepState.Complete => "Complete",
        StepState.OnDevice => "Continue on Device",
        StepState.NotStarted => "Did Not Start",
        StepState.Failed => "Failed",
        StepState.Unconfirmed => "Unconfirmed",
        _ => "Skipped",
    };

    public static string Title(this EraseVerdict erase) => erase.Status switch
    {
        EraseStatus.Confirmed => "Erase Confirmed",
        EraseStatus.Failed => erase.Evidence is { } evidence ? $"Erase Failed: {evidence}" : "Erase Failed",
        _ => "No Erase Checkpoint Reported",
    };
}

/// The restores and revives running on a set of devices, and when the last one should finish.
public sealed class ActiveRestores
{
    public int Count { get; }
    public RestoreEstimate? Estimate { get; }

    public ActiveRestores(IEnumerable<Device> devices)
    {
        var finishes = new List<DateTimeOffset?>();
        foreach (var device in devices)
        {
            if (device.Run?.Steps.FirstOrDefault(step => step.IsActiveRestore()) is { } step)
            {
                finishes.Add(device.Port.Awaiting is null ? step.EstimatedCompletionAt : null);
            }
            else if (device.Run is null && device.Port.Job is { Phase: RestorePhase.Running or RestorePhase.Preparing })
            {
                finishes.Add(null);
            }
        }
        Count = finishes.Count;
        var known = finishes.OfType<DateTimeOffset>().ToList();
        if (known.Count > 0 && known.Count == Count)
        {
            Estimate = new RestoreEstimate(known.Max(), known.Min());
        }
    }
}

public sealed class RestoreEstimate(DateTimeOffset finish, DateTimeOffset? validUntil = null)
{
    private readonly DateTimeOffset firstFinish = validUntil ?? finish;

    /// Null once the first restore passes its estimate. Zero means less than a minute.
    public int? MinutesRemaining(DateTimeOffset now)
    {
        if (now >= firstFinish)
        {
            return null;
        }
        var seconds = (finish - now).TotalSeconds;
        return seconds < 60 ? 0 : (int)Math.Round(seconds / 60, MidpointRounding.AwayFromZero);
    }

    public string? Remaining(DateTimeOffset now) => MinutesRemaining(now) switch
    {
        null => null,
        0 => "Less than a minute remaining",
        var minutes => $"About {minutes} min remaining",
    };

    /// The time left after a phase name, as a step's progress detail shows it.
    public static string? Detail(string? caption, DateTimeOffset? finish, DateTimeOffset now)
    {
        var minutes = finish is { } end ? new RestoreEstimate(end).MinutesRemaining(now) : null;
        var time = minutes switch
        {
            null => null,
            0 => "Less than a minute",
            _ => $"About {minutes} min",
        };
        return (caption, time) switch
        {
            (null, null) => null,
            (_, null) => caption,
            (null, _) => time,
            _ => $"{caption} — {time}",
        };
    }
}
