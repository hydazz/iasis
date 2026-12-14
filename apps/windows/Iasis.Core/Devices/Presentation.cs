using System.Runtime.InteropServices;
using Iasis.Agent;

namespace Iasis.Devices;

public static class OverallTitles
{
    /// The notification-area icon's tooltip.
    public static string Description(this Overall overall) => overall switch
    {
        Overall.Offline => "No hub connected",
        Overall.Ready => "Ready",
        Overall.Busy => "Busy",
        _ => "Needs attention",
    };
}

public static class JobResults
{
    public static string Title(this JobKind kind) => kind switch
    {
        JobKind.Restore => "Restore",
        JobKind.Revive => "Revive",
        _ => "Advance Setup",
    };

    /// How a job ended, such as "Restored" or "Erase Failed". A partial restore or revive still
    /// installed its system, and the follow-up names what didn't finish.
    public static string Title(this Outcome outcome, JobKind kind, OperationRun? run) => (outcome, kind) switch
    {
        (Outcome.Failed, _) when run?.Steps.FirstOrDefault()?.Erase?.Status == EraseStatus.Failed => "Erase Failed",
        (Outcome.Succeeded, JobKind.AdvanceSetup) => "Setup Steps Complete",
        (Outcome.Succeeded, _) => $"{kind.Title()} Complete",
        (Outcome.Partial, JobKind.AdvanceSetup) => "Setup Incomplete",
        (Outcome.Partial, JobKind.Restore) => "Restored",
        (Outcome.Partial, _) => "Revived",
        (Outcome.Failed, _) when run?.Steps.FirstOrDefault()?.State == StepState.NotStarted => $"{kind.Title()} Did Not Start",
        (Outcome.Failed, JobKind.AdvanceSetup) => "Setup Failed",
        (Outcome.Failed, _) => $"{kind.Title()} Failed",
        (Outcome.Unconfirmed, JobKind.AdvanceSetup) => "Setup Unconfirmed",
        _ => $"{kind.Title()} Unconfirmed",
    };

    /// The step that didn't finish after a partial job.
    public static string? FollowUp(this Outcome outcome, OperationRun? run) => outcome switch
    {
        Outcome.Partial => run?.Steps.FirstOrDefault(step => step.State is not (StepState.Complete or StepState.Skipped))?.StateTitle(),
        _ => null,
    };

    /// How the job ended, or the step under way.
    public static string Result(this JobRecord job) =>
        job.Outcome is { } outcome ? outcome.Title(job.Kind, job.Run)
        : job.Run.Steps.FirstOrDefault(step => step.State is StepState.Active or StepState.Pending) is { } step ? step.Prompt?.Title() ?? step.Kind.Working(step.Progress?.Percent)
        : "In Progress";

    public static string? FollowUp(this JobRecord job) => job.Outcome switch
    {
        Outcome.Succeeded when job.Run.NoChanges() => "No changes were needed.",
        Outcome.Failed or Outcome.Unconfirmed => job.Run.Steps.FirstOrDefault(step => step.Error is not null)?.Error,
        _ => job.Outcome?.FollowUp(job.Run),
    };
}

public static class ImageTitles
{
    public static string Title(this Image image) => image.Os.Length == 0 ? image.Version : $"{image.Os} {image.Version}";

    public static string Title(this Release release) => release.Os.Length == 0 ? release.Version : $"{release.Os} {release.Version}";

    /// The models an image serves, shortened when a Wi-Fi and Cellular pair share a name.
    public static string DeviceTitle(this Image image)
    {
        var names = image.Models.Select(model => model.Replace("WiFi", "Wi-Fi", StringComparison.Ordinal)).ToList();
        if (image.Os == "macOS" && names.Count != 1)
        {
            return "Mac";
        }
        if (names.Count == 0)
        {
            return image.Id;
        }
        if (names.Count == 1)
        {
            return names[0];
        }
        if (names.Count == 2)
        {
            if (names.FirstOrDefault(name => name.Contains("Wi-Fi", StringComparison.Ordinal)) is { } wifi
                && names.Contains(wifi.Replace("Wi-Fi", "Cellular", StringComparison.Ordinal)))
            {
                var family = wifi.Replace("(Wi-Fi, ", "(", StringComparison.Ordinal)
                    .Replace(", Wi-Fi, ", ", ", StringComparison.Ordinal)
                    .Replace(", Wi-Fi)", ")", StringComparison.Ordinal)
                    .Replace(" (Wi-Fi)", "", StringComparison.Ordinal);
                if (family != wifi)
                {
                    return family;
                }
            }
            return $"{names[0]} and {names[1]}";
        }
        return $"{names[0]} + {names.Count - 1} more";
    }

    public static string Summary(IEnumerable<Image> images)
    {
        var held = images.Where(image => image.Ready).ToList();
        if (held.Count == 0)
        {
            return "0 images";
        }
        return $"{held.Count} image{(held.Count == 1 ? "" : "s")} · {Bytes.Format(held.Sum(image => image.Bytes))}";
    }

    public static int Percent(this Fetch fetch) => (int)(fetch.Done * 100 / Math.Max(fetch.Bytes, 1));

    public static double Fraction(this Fetch fetch) => fetch.Bytes > 0 ? (double)fetch.Done / fetch.Bytes : 0;

    /// The line under the download's progress bar, such as "4.4 GB of 10.1 GB — About 4 min".
    public static string Detail(this Fetch fetch, DateTimeOffset now)
    {
        var size = $"{Bytes.Format(fetch.Done)} of {Bytes.Format(fetch.Bytes)}";
        return fetch.EstimatedCompletionAt is { } finish && new TimeEstimate(finish).About(now) is { } about
            ? $"{size} — {about}"
            : size;
    }
}

public static partial class Bytes
{
    private const int TruncateUndisplayedDecimalDigits = 2;

    /// Sizes as File Explorer shows them.
    public static string Format(long bytes)
    {
        var text = new char[32];
        Marshal.ThrowExceptionForHR(StrFormatByteSizeEx((ulong)Math.Max(bytes, 0), TruncateUndisplayedDecimalDigits, text, (uint)text.Length));
        return new string(text, 0, Array.IndexOf(text, '\0'));
    }

    [LibraryImport("shlwapi.dll", StringMarshalling = StringMarshalling.Utf16)]
    private static partial int StrFormatByteSizeEx(ulong size, int flags, [Out] char[] text, uint length);
}

public static class HubFacts
{
    /// The hub's link to this computer.
    public static UsbLink? Upstream(this Hub hub) => hub.UpstreamMbps is { } speed
        ? speed >= 5000 ? UsbLink.Usb3 : UsbLink.Usb2
        : null;

    public static string? UpstreamDetail(this Hub hub) => hub.Upstream() is { } link
        ? $"Connected at {link.Title(hub.UpstreamMbps)}"
        : null;

    public static string? PoolText(this Hub hub) => hub.Pool is { } pool
        ? $"{PowerReadings.WholeWatts(pool.AllocatedMw)} / {PowerReadings.WholeWatts(pool.BudgetMw)} W"
        : null;

    public static string Detail(this Hub hub) => $"IasisOS {hub.Firmware}, serial {hub.Serial}";

    public static string? TrayMessage(this Hub hub) =>
        hub.Notice is null ? hub.Message() : hub.Ports.Count == 0 ? "Hub Unavailable" : "Hub Needs Attention";

    /// What the hub's header calls out: an access error, else a power shortage.
    public static string? Message(this Hub hub) => hub.Notice ?? hub.Shortage switch
    {
        Shortage.NoPower => "Needs Power",
        Shortage.Limit => "Power Limit Reached",
        _ => null,
    };
}

public static class UsbLinks
{
    /// Such as "USB 3 (10 Gb/s)".
    public static string Title(this UsbLink link, int? mbps)
    {
        var name = link switch
        {
            UsbLink.Usb2 => "USB 2",
            UsbLink.Usb3 => "USB 3",
            _ => "USB",
        };
        return mbps switch
        {
            >= 1000 => $"{name} ({mbps / 1000} Gb/s)",
            { } rate => $"{name} ({rate} Mb/s)",
            null => name,
        };
    }
}

/// Apple's usbmuxd on Windows comes with Apple Devices, which restores and revives of running
/// iPhones and iPads need.
public sealed record AppleDevicesNotice(string Title, string Message, string Action, bool Installed, bool Warning)
{
    public const string PrerequisiteId = "apple-devices";
    public const string PackageFamily = "AppleInc.AppleDevices_nzyj5cx40ttqa";
    public const string App = $@"shell:AppsFolder\{PackageFamily}!App";
    public const string Store = "ms-windows-store://pdp/?ProductId=9NP83LWLPZ9K";

    public static AppleDevicesNotice? For(AgentState? state, bool installed)
    {
        if (state is null || !state.Missing.Any(missing => missing.Id == PrerequisiteId))
        {
            return null;
        }
        var warning = state.Hubs.SelectMany(hub => hub.Ports).Any(port => port.Needs == PrerequisiteId);
        return installed
            ? new("Apple Devices Isn't Running", "Open Apple Devices to restore or revive a running iPhone or iPad.", "Open Apple Devices", true, warning)
            : new("Apple Devices Required", "Install Apple Devices to restore or revive a running iPhone or iPad.", "Get Apple Devices", false, warning);
    }

    /// What a port waiting on the prerequisite should say: the notice knows whether Apple Devices is installed.
    public static string Reason(Prerequisite needs, AppleDevicesNotice? notice) =>
        needs.Id == PrerequisiteId && notice is not null ? notice.Message : needs.Reason;
}

/// Shows a submitted brightness until the agent has written it.
public sealed class LightLevelEdit
{
    private double? dragValue;

    public int? Submitted { get; private set; }

    public double Value(int reading) => dragValue ?? Submitted ?? reading;

    public void Drag(double value) => dragValue = value;

    public int? Release(int reading)
    {
        if (dragValue is not { } value)
        {
            return null;
        }
        dragValue = null;
        var percent = (int)Math.Round(value, MidpointRounding.AwayFromZero);
        if (percent == (Submitted ?? reading))
        {
            return null;
        }
        Submitted = percent;
        return percent;
    }

    public void Reconcile(int percent)
    {
        if (Submitted == percent)
        {
            Submitted = null;
        }
    }
}
