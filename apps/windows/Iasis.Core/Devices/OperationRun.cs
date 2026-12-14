using Iasis.Agent;

namespace Iasis.Devices;

public static class OperationRuns
{
    public static string Title(this PairingPrompt prompt) => prompt switch
    {
        PairingPrompt.Trust => "Waiting for Trust",
        PairingPrompt.Unlock => "Waiting for Unlock",
        _ => throw new ArgumentOutOfRangeException(nameof(prompt)),
    };

    public static string Instruction(this PairingPrompt prompt) => prompt switch
    {
        PairingPrompt.Trust => "Tap Trust on the device.",
        PairingPrompt.Unlock => "Unlock the device.",
        _ => throw new ArgumentOutOfRangeException(nameof(prompt)),
    };

    /// The step under way, such as "Restoring 43%".
    public static string Working(this StepKind kind, int? percent) =>
        percent is { } value ? $"{kind.ActiveTitle()} {value}%" :
        kind is StepKind.Restore or StepKind.Revive ? $"Preparing {kind.Title()}" : kind.ActiveTitle();

    public static bool NoChanges(this OperationRun run) =>
        run.Steps.Any(step => step.Kind == StepKind.SetRegion)
        && run.Steps.All(step => step.Kind == StepKind.CheckSetup || step.State == StepState.Skipped);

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
        StepState.Active => step.Kind.ActiveTitle(),
        StepState.Complete => step.Kind.CompletedTitle(),
        StepState.OnDevice => "Continue on Device",
        StepState.NotStarted => $"{step.Kind.Subject()} Did Not Start",
        StepState.Failed => $"{step.Kind.Subject()} Failed",
        StepState.Unconfirmed => $"{step.Kind.Subject()} Unconfirmed",
        _ => $"{step.Kind.Title()} Skipped",
    };

    public static Progress? ActiveRestoreProgress(this OperationStep step) => step.IsActiveRestore() ? step.Progress : null;

    public static bool IsActiveRestore(this OperationStep step) =>
        step.State == StepState.Active && step.Kind is StepKind.Restore or StepKind.Revive;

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
        StepState.OnDevice => "Continue on Device",
        StepState.NotStarted => "Did Not Start",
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
            .Where(working => working.Percent is not null && working.Step is StepKind.Restore or StepKind.Revive)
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
