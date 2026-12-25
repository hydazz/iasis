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
        recording.Append(new Timeline(5001, [new(1_800_000_000_500, 5001)]));
        recording.Append(new Timeline(9014, [
            new(1_800_000_000_501, null),
            new(1_800_000_010_510, 9014, "USB PD 9 V 3 A / USB 2"),
        ]));
        Assert.Single(recording.Latest(10));
        Assert.Equal(
            "time,mv,event\n" +
            "2027-01-15T08:00:00.500Z,5001,\n" +
            "2027-01-15T08:00:00.501Z,,\n" +
            "2027-01-15T08:00:10.510Z,9014,\"USB PD 9 V 3 A / USB 2\"\n",
            recording.Csv());
    }
}
