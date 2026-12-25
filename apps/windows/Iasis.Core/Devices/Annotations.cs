using Iasis.Agent;

namespace Iasis.Devices;

/// Events sharing a sample retain their individual positions in the event list.
public sealed record TimedEvent(long Ms, int Index, TimelineEvent Event)
{
    public static List<TimedEvent> In(IReadOnlyList<TimelineSample> samples)
    {
        var events = new List<TimedEvent>();
        foreach (var sample in samples)
        {
            if (sample.Events is { } changes)
            {
                events.AddRange(changes.Select((change, index) => new TimedEvent(sample.Ms, index, change)));
            }
        }
        return events;
    }
}

/// A strip label spans a contiguous run in the visible event list.
public sealed record Annotation(int First, int Last, int Representative, string Title, double Left, double Width)
{
    public static List<Annotation> Layout(IReadOnlyList<TimedEvent> events, Func<long, double> position,
        double width, Func<string, double> measure)
    {
        var labels = new List<Annotation>();
        for (var i = 0; i < events.Count; i++)
        {
            var label = Place(i, i);
            // A wider merged label can collide with an earlier neighbour too.
            while (labels.Count > 0 && labels[^1].Left + labels[^1].Width + 6 > label.Left)
            {
                label = Place(labels[^1].First, i);
                labels.RemoveAt(labels.Count - 1);
            }
            labels.Add(label);
        }
        return labels;

        Annotation Place(int first, int last)
        {
            var middle = (position(events[first].Ms) + position(events[last].Ms)) / 2;
            var (title, representative) = Summarize(events, first, last);
            var size = Math.Min(width, measure(title));
            return new(first, last, representative, title, Math.Clamp(middle - size / 2, 0, width - size), size);
        }
    }

    private static (string Title, int Representative) Summarize(IReadOnlyList<TimedEvent> events, int first, int last)
    {
        int start = first, length = 1;
        for (var i = first; i <= last; i++)
        {
            if (events[i].Event.Fault)
            {
                return Summary(events[i].Event.Label, i, 1);
            }
            if (events[i].Event.ContractMv is null)
            {
                continue;
            }
            var end = i;
            while (end < last && events[end + 1].Event.ContractMv is { } next && next != events[end].Event.ContractMv)
            {
                end++;
            }
            if (end - i + 1 > length || events[start].Event.ContractMv is null)
            {
                start = i;
                length = end - i + 1;
            }
            i = end;
        }
        if (length is > 1 and <= 5)
        {
            var volts = Enumerable.Range(start, length).Select(i => PowerReadings.Thousandths(events[i].Event.ContractMv));
            return Summary($"PD {string.Join(" → ", volts)} V", start, length);
        }
        var item = events[start].Event;
        return Summary(item.ContractMv is { } mv ? $"{PowerReadings.Thousandths(mv)} V contract" : item.Label, start, 1);

        (string, int) Summary(string title, int representative, int count)
        {
            var more = last - first + 1 - count;
            return (more > 0 ? $"{title} +{more}" : title, representative);
        }
    }
}
