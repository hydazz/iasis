using System.Globalization;
using System.Text;
using Iasis.Agent;

namespace Iasis.Devices;

/// Everything since Start, up to about an hour.
public sealed class Recording
{
    public static readonly int[] Ranges = [1, 5, 10, 30, 60];
    private const int Limit = 360_000;
    private readonly List<TimelineSample> samples = [];

    public int? AverageMv { get; private set; }

    /// The newest scan, on a hub that measures current.
    public CurrentSample? Scan { get; private set; }

    public void Append(Timeline batch)
    {
        AverageMv = batch.AverageMv;
        Scan = batch.Samples.LastOrDefault(s => s.Current is not null)?.Current ?? Scan;
        samples.AddRange(batch.Samples);
        if (samples.Count > Limit)
        {
            samples.RemoveRange(0, Limit / 10);
        }
    }

    public IReadOnlyList<TimelineSample> Latest(int seconds)
    {
        var start = samples.Count == 0 ? 0 : samples[^1].Ms - seconds * 1000;
        return samples[(samples.FindLastIndex(s => s.Ms < start) + 1)..];
    }

    public string Csv()
    {
        // A scan is listed with the sample it arrived on, which it precedes by a few milliseconds.
        var csv = new StringBuilder("time,mv,ua,event\n");
        foreach (var sample in samples)
        {
            var time = DateTimeOffset.FromUnixTimeMilliseconds(sample.Ms);
            var text = "";
            if (sample.Events is { Count: > 0 } events)
            {
                var labels = string.Join(" / ", events.Select(e => e.Label));
                text = "\"" + labels.Replace("\"", "\"\"") + "\"";
            }
            csv.Append(CultureInfo.InvariantCulture, $"{time:yyyy-MM-ddTHH:mm:ss.fffZ},{sample.Mv},{sample.Current?.Ua},{text}\n");
        }
        return csv.ToString();
    }
}
