using Iasis.Agent;
using Iasis.Devices;
using Xunit;

namespace Iasis.Tests;

public class RecordingTests
{
    [Fact]
    public void ARecordingExportsMoreThanThePlotShows()
    {
        var recording = new Recording();
        recording.Append(new Timeline(5001, [new(1_800_000_000_500, 5001, Current: new(1_800_000_000_496, 760_400))]));
        recording.Append(new Timeline(9014, [
            new(1_800_000_000_501, null),
            new(1_800_000_010_510, 9014, [new("9 V 3 A contract", false, false, 9000), new("USB 2, \"A\"", false, true)]),
        ]));
        Assert.Single(recording.Latest(10));
        Assert.Equal(760_400, recording.Scan?.Ua);
        Assert.Equal(
            "time,mv,ua,event\n" +
            "2027-01-15T08:00:00.500Z,5001,760400,\n" +
            "2027-01-15T08:00:00.501Z,,,\n" +
            "2027-01-15T08:00:10.510Z,9014,,\"9 V 3 A contract / USB 2, \"\"A\"\"\"\n",
            recording.Csv());
    }

    [Fact]
    public void LabelsGroupByScreenSpaceAndNeverHideFaults()
    {
        var events = TimedEvent.In([
            new(0, 5100, [new("5 V 3 A contract", false, false, 5000)]),
            new(10, 14900, [new("15 V 2.33 A contract", false, false, 15000)]),
            new(20, 5200, [new("5 V 3 A contract", false, false, 5000)]),
            new(50, null, [new("USB disconnected", false, true), new("Protection tripped", true, true)]),
        ]);
        List<Annotation> At(double scale) => Annotation.Layout(events, ms => ms * scale, 50 * scale, title => title.Length * 7);
        var wide = At(25);
        Assert.Equal(["5 V contract", "15 V contract", "5 V contract", "Protection tripped +1"], wide.Select(label => label.Title));
        Assert.Equal(1, events[wide[^1].Representative].Index);
        var medium = At(6);
        Assert.Equal(["PD 5 → 15 → 5 V", "Protection tripped +1"], medium.Select(label => label.Title));
        Assert.True(medium[0].Left + medium[0].Width < medium[1].Left);
        Assert.Equal(300, medium[1].Left + medium[1].Width);
        var merged = Assert.Single(At(3));
        Assert.Equal("Protection tripped +4", merged.Title);
        Assert.Equal(4, merged.Representative);
    }

    [Fact]
    public void AnInterveningEventBreaksAContractSequence()
    {
        var events = TimedEvent.In([
            new(0, 4900, [new("5 V contract", false, false, 5000)]),
            new(5, null, [new("No agreement", false, true)]),
            new(10, 15000, [new("15 V contract", false, false, 15000)]),
        ]);
        var group = Assert.Single(Annotation.Layout(events, ms => ms, 200, _ => 90));
        Assert.Equal("5 V contract +2", group.Title);
    }
}
