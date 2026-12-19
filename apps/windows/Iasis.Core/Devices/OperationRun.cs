using Iasis.Agent;

namespace Iasis.Devices;

public static class OperationRuns
{
    /// How long the job ran, or has run so far.
    public static TimeSpan Duration(this JobRecord job, DateTimeOffset now)
    {
        var elapsed = (job.FinishedAt ?? now) - job.StartedAt;
        return elapsed > TimeSpan.Zero ? elapsed : TimeSpan.Zero;
    }

    /// A duration in abbreviated units, as macOS writes it: "1 hr, 5 min, 3 sec".
    public static string Abbreviated(this TimeSpan duration)
    {
        var seconds = Math.Max(0, (long)duration.TotalSeconds);
        var parts = new[] { (seconds / 3600, "hr"), (seconds / 60 % 60, "min"), (seconds % 60, "sec") }
            .Where(part => part.Item1 > 0)
            .Select(part => $"{part.Item1} {part.Item2}")
            .ToList();
        return parts.Count == 0 ? "0 sec" : string.Join(", ", parts);
    }

    public static string? InspectorValue(this OperationSummary operation, JobRecord? job) => operation.State switch
    {
        OperationState.Complete when operation.Kind == JobKind.Restore &&
            job?.Run.Steps.FirstOrDefault() is { Kind: StepKind.Restore, State: StepState.Complete, System: { } system }
            => $"{system.Os} {system.Version}",
        OperationState.Complete => null,
        OperationState.Intervention or OperationState.Failed when operation.Detail is not null => null,
        _ => operation.Status,
    };

    public static Mark ActivityMark(this OperationSummary operation, JobRecord job) =>
        operation.State == OperationState.Running && operation.Kind != JobKind.AdvanceSetup &&
        job.Run.Steps.FirstOrDefault()?.ActiveRestoreProgress() is { Percent: > 0 } progress
            ? Mark.Progress(progress.Percent / 100.0)
            : Mark.For(operation.State);

    public static string Instruction(this PairingPrompt prompt, StepKind step) => prompt switch
    {
        PairingPrompt.Trust when step == StepKind.Restore => "Tap Trust or manually enter recovery mode.",
        PairingPrompt.Unlock when step == StepKind.Restore => "Unlock the device or manually enter recovery mode.",
        PairingPrompt.Trust => "Tap Trust on the device.",
        PairingPrompt.Unlock => "Unlock the device.",
        _ => throw new ArgumentOutOfRangeException(nameof(prompt)),
    };

    /// The step under way, such as "Restoring 43%".
    public static string Working(this StepKind kind, int? percent) =>
        percent == 0 ? kind.ActiveTitle() :
        percent is { } value ? $"{kind.ActiveTitle()} {value}%" :
        kind is StepKind.Restore or StepKind.Revive ? $"Preparing {kind.Title()}" : kind.ActiveTitle();

    private static string Subject(this StepKind kind) => kind switch
    {
        StepKind.CheckSetup => "Setup",
        StepKind.SetRegion => "Region",
        StepKind.Activate => "Activation",
        StepKind.RequestEnrollment => "Enrollment Request",
        _ => kind.Title(),
    };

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
        StepState.Active when step.InstalledAt is not null => "Restarting",
        StepState.Active => step.Kind.ActiveTitle(),
        StepState.Complete => step.Kind.CompletedTitle(),
        StepState.OnDevice => "Incomplete",
        StepState.NotStarted => $"{step.Kind.Subject()} didn't start",
        StepState.Failed => $"{step.Kind.Subject()} Failed",
        StepState.Unconfirmed => $"{step.Kind.Subject()} Unconfirmed",
        _ => $"{step.Kind.Title()} Skipped",
    };

    public static Progress? ActiveRestoreProgress(this OperationStep step) => step.IsActiveRestore() ? step.Progress : null;

    public static bool IsActiveRestore(this OperationStep step) =>
        step.State == StepState.Active && step.InstalledAt is null && step.Kind is StepKind.Restore or StepKind.Revive;

    public static string Title(this StepKind kind) => kind switch
    {
        StepKind.Restore => "Restore",
        StepKind.Revive => "Revive",
        StepKind.CheckSetup => "Check Setup",
        StepKind.SetRegion => "Set Region",
        StepKind.Activate => "Activate",
        _ => "Request Enrollment",
    };

    public static string ActiveTitle(this StepKind kind) => kind switch
    {
        StepKind.Restore => "Restoring",
        StepKind.Revive => "Reviving",
        StepKind.CheckSetup => "Checking Setup",
        StepKind.SetRegion => "Setting Language and Region",
        StepKind.Activate => "Activating",
        _ => "Requesting Enrollment",
    };

    private static string CompletedTitle(this StepKind kind) => kind switch
    {
        StepKind.Restore => "Restore Complete",
        StepKind.Revive => "Revive Complete",
        StepKind.CheckSetup => "Setup Checked",
        StepKind.SetRegion => "Language and Region Set",
        StepKind.Activate => "Activated",
        _ => "Enrollment Requested",
    };

    public static string Title(this StepState state) => state switch
    {
        StepState.Pending => "Pending",
        StepState.Active => "In Progress",
        StepState.Complete => "Complete",
        StepState.OnDevice => "Incomplete",
        StepState.NotStarted => "Didn't start",
        StepState.Failed => "Failed",
        StepState.Unconfirmed => "Unconfirmed",
        _ => "Skipped",
    };

    public static string Title(this EraseVerdict erase) => erase.Status switch
    {
        EraseStatus.Confirmed => "Erase confirmed",
        EraseStatus.Failed => erase.Evidence is { } evidence ? $"Erase failed: {evidence}" : "Erase failed",
        _ => "Erase not confirmed",
    };
}

/// The restores and revives running on a set of devices, and when the last one should finish.
public sealed class ActiveRestores
{
    public int Count { get; }
    public TimeEstimate? Estimate { get; }

    /// The window subtitle, such as "3 restores — About 14 min remaining". Empty while none run.
    public string Subtitle(DateTimeOffset now)
    {
        var restores = Count == 1 ? "1 restore" : $"{Count} restores";
        return (Count, Estimate?.Remaining(now)) switch
        {
            (0, _) => "",
            (_, null) => $"{restores} in progress",
            (_, var remaining) => $"{restores} — {remaining}",
        };
    }

    public ActiveRestores(IEnumerable<Device> devices)
    {
        var finishes = devices
            .Select(device => device.Port.Status)
            .OfType<PortStatus.Working>()
            .Where(working => working.Percent is not null && working.Kind is JobKind.Restore or JobKind.Revive)
            .Select(working => working.FinishAt)
            .ToList();
        Count = finishes.Count;
        var known = finishes.OfType<DateTimeOffset>().ToList();
        if (known.Count > 0 && known.Count == Count)
        {
            Estimate = new TimeEstimate(known.Max(), known.Min());
        }
    }
}

public sealed class TimeEstimate(DateTimeOffset finish, DateTimeOffset? validUntil = null)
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

    /// Such as "About 4 min".
    public string? About(DateTimeOffset now) => MinutesRemaining(now) switch
    {
        null => null,
        0 => "Less than a minute",
        var minutes => $"About {minutes} min",
    };

    /// Such as "About 4 min remaining".
    public string? Remaining(DateTimeOffset now) => About(now) is { } about ? $"{about} remaining" : null;

    /// The time left after a phase name, as a step's progress detail shows it.
    public static string? Detail(string? caption, DateTimeOffset? finish, DateTimeOffset now)
    {
        var time = finish is { } end ? new TimeEstimate(end).About(now) : null;
        return (caption, time) switch
        {
            (null, null) => null,
            (_, null) => caption,
            (null, _) => time,
            _ => $"{caption} — {time}",
        };
    }
}
