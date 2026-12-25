using System.Globalization;
using Iasis.Agent;
using Iasis.Devices;
using Xunit;

namespace Iasis.Tests;

public class DeviceTests
{
    private static readonly DateTimeOffset Epoch = DateTimeOffset.UnixEpoch;

    private static DeviceActions Actions(IEnumerable<Device> devices) => new(devices);

    [Fact]
    public void PrecisePowerReadingsDistinguishAnAllowanceFromAContract()
    {
        CultureInfo.CurrentCulture = CultureInfo.GetCultureInfo("en-AU");
        Assert.Equal("USB-C 5 V 900 mA (4.5 W)", new PortPower(PowerAgreement.TypeC, 5000, 900).Reading());
        Assert.Equal("20 V 780 mA (15.6 W)", new PortPower(PowerAgreement.Pd, 20000, 780).Reading());
        Assert.Equal("20 V 2.25 A (45 W)", new PortPower(PowerAgreement.Pd, 20000, 2250).Reading());
        Assert.Equal("20 V 0 A (0 W)", new PortPower(PowerAgreement.Pd, 20000, 0).Reading());
    }

    [Fact]
    public void ASupplyTakesOnlyWhatTheHubCanSet()
    {
        CultureInfo.CurrentCulture = CultureInfo.GetCultureInfo("en-AU");
        Assert.Equal("12.02 V 1.5 A", PowerReadings.Supply("12.02", "1.5")?.Title());
        Assert.Null(PowerReadings.Supply("12.01", "1.5"));
        Assert.Null(PowerReadings.Supply("20.02", "1.5"));
        Assert.Null(PowerReadings.Supply("12", "0.01"));
        Assert.Null(PowerReadings.Supply("12", ""));
    }

    [Fact]
    public void JobDurationStopsAtTheRecordedFinish()
    {
        var job = Fixtures.State.Jobs[0];
        var now = job.StartedAt.AddSeconds(90);
        Assert.Equal(TimeSpan.FromSeconds(90), job.Duration(now));
        Assert.Equal(TimeSpan.Zero, job.Duration(now.AddSeconds(-120)));
        job.FinishedAt = job.StartedAt.AddMinutes(25);
        Assert.Equal(TimeSpan.FromMinutes(25), job.Duration(now));
    }

    /// The port's status names the operation whose result the row shows.
    [Fact]
    public void ARestoredDeviceStillShowsFailedSetup()
    {
        var state = Fixtures.State;
        var port = state.Hubs[0].Ports[3];
        port.Status = new PortStatus.Finished(JobKind.AdvanceSetup);
        port.Operations =
        [
            new(JobKind.Restore, OperationState.Complete, "Complete"),
            new(JobKind.AdvanceSetup, OperationState.Failed, "Failed", "Invalid Profile (MCProfileErrorDomain 1000)"),
        ];
        Assert.Equal(Mark.Failed, state.Devices()[3].Mark);
        Assert.Equal("Advance Setup failed", state.Devices()[3].Summary);

        port.Status = new PortStatus.Finished(JobKind.Restore);
        port.Operations =
        [
            new(JobKind.Restore, OperationState.Unconfirmed, "Unconfirmed", "Installation complete. Erase not confirmed."),
            new(JobKind.AdvanceSetup, OperationState.Complete, "Complete"),
        ];
        Assert.Equal(Mark.Unconfirmed, state.Devices()[3].Mark);
    }

    [Fact]
    public void ALivePromptTakesPrecedenceOverProgress()
    {
        var state = Fixtures.State;
        const string instruction = "Unlock the iPad";
        state.Hubs[0].Ports[2].Operations = [new(JobKind.Restore, OperationState.Intervention, "Waiting", instruction)];
        var device = state.Devices()[2];
        Assert.Equal(instruction, device.Summary);
        Assert.Equal(Mark.Intervention, device.Mark);
    }

    [Fact]
    public void TheEstimateCoversEveryActiveRestoreOrNone()
    {
        var state = Fixtures.State;
        var ipad = state.Hubs[0].Ports[2];
        var mac = state.Hubs[0].Ports[3];
        ActiveRestores Restores() => new(state.Devices());
        ipad.Status = new PortStatus.Working(JobKind.Restore, 43, Epoch.AddSeconds(1000));
        Assert.Equal(1, Restores().Count);
        Assert.Equal(2, Restores().Estimate?.MinutesRemaining(Epoch.AddSeconds(900)));

        mac.Status = new PortStatus.Working(JobKind.Revive);
        Assert.Equal(1, Restores().Count);
        mac.Status = new PortStatus.Working(JobKind.Revive, 0);
        Assert.Equal(2, Restores().Count);
        Assert.Null(Restores().Estimate);
        mac.Status = new PortStatus.Working(JobKind.Revive, 1, FinishAt: Epoch.AddSeconds(1090));
        var estimate = Restores().Estimate!;
        Assert.Equal(3, estimate.MinutesRemaining(Epoch.AddSeconds(935)));
        Assert.Equal(2, estimate.MinutesRemaining(Epoch.AddSeconds(999)));
        Assert.Null(estimate.MinutesRemaining(Epoch.AddSeconds(1000)));

        // Setting up after a restore isn't a restore.
        ipad.Status = new PortStatus.Working(JobKind.AdvanceSetup);
        Assert.Equal(1, Restores().Count);
        var remaining = Restores().Estimate!;
        Assert.Equal(1, remaining.MinutesRemaining(Epoch.AddSeconds(1030)));
        Assert.Equal(0, remaining.MinutesRemaining(Epoch.AddSeconds(1031)));
        Assert.Null(remaining.MinutesRemaining(Epoch.AddSeconds(1090)));
        mac.Status = new PortStatus.Finished(JobKind.Restore);
        Assert.Equal(0, Restores().Count);
        Assert.Null(Restores().Estimate);
    }

    [Fact]
    public void ARestorePinsEveryAttachmentAcrossHubs()
    {
        var state = Fixtures.State;
        state.Hubs[0].Ports[1].Restore = true;
        var other = Fixtures.State.Hubs[0];
        other.Ports[1].Restore = true;
        other.Serial = "80000000A515000F";
        other.Name = "Cart";
        other.Session = 9;
        state.Hubs.Add(other);

        var chosen = state.Devices().Where(device => device.Port.Number is 2 or 4);
        List<Target> targets = [new(2, 2, "00100000a5150007"), new(4, 4, "00020000a5150009")];
        List<Selection> hubs = [new("A0000000A5150010", 77, targets), new("80000000A515000F", 9, targets)];
        Assert.Equal(Fixtures.Wire(new PlanRequest(hubs, Operation.Restore)), Fixtures.Wire(new PlanRequest(Actions(chosen).Restore!, Operation.Restore)));

        var mixed = Actions(state.Devices().Where(device => device.Port.Number is 3 or 4));
        Assert.Null(mixed.Restore);
        Assert.Null(mixed.Revive);
        other.Session = null;
        Assert.Null(Actions(state.Devices().Where(device => device.Port.Number is 2 or 4)).Restore);
    }

    [Fact]
    public void RestorePinsKnownBuildsAndKeepsUnresolvedDevices()
    {
        const string hub = "A0000000A5150010";
        static Release Release(string version, string build) => new("macOS", version, build, 25_600_000_000);
        var newest = Release("27.2.1", "26B131");
        var older = Release("26.6", "25G80");
        List<Planned> planned =
        [
            new("00100000a5150007", hub, 2, Offer: new Offer(newest, newest)),
            new("00020000a5150009", hub, 4, Offer: new Offer(newest)),
        ];
        var confirmation = new RestoreConfirmation(new(planned, new()));

        planned[0] = planned[0] with { Offer = new Offer(newest, older) };
        Assert.Equal(["25G80", "26B131"], confirmation.Request(false).Devices.Select(device => device.Build));
        Assert.Equal(["26B131", "26B131"], confirmation.Request(true).Devices.Select(device => device.Build));

        planned[0] = planned[0] with { Offer = new Offer(Problem: "no route") };
        Assert.Equal([new Confirmed("00100000a5150007"), new Confirmed("00020000a5150009", "26B131")], confirmation.Request(false).Devices);
    }

    [Fact]
    public void ActionsRequireEverySelectedDevice()
    {
        var state = Fixtures.State;
        const string hub = "A0000000A5150010";
        var all = Actions(state.Devices());
        Target mac = new(2, 2, "00100000a5150007");
        Target other = new(4, 4, "00020000a5150009");
        Assert.Null(all.Dfu);
        Assert.Null(all.Restart);
        Assert.Null(all.Revive);
        var pair = Actions([state.Devices()[1], state.Devices()[3]]);
        Assert.Equal(Fixtures.Wire(new DfuRequest([new(hub, 77, [other])])), Fixtures.Wire(pair.Dfu));
        Assert.Equal(Fixtures.Wire(new RestartRequest([new(hub, 77, [mac, other])])), Fixtures.Wire(pair.Restart));

        state.Hubs[0].Ports[1].Restore = true;
        Assert.Equal(Fixtures.Wire(new ReviveRequest([new(hub, 77, [mac])], false)), Fixtures.Wire(new ReviveRequest(Actions([state.Devices()[1]]).Restore!, false)));
    }

    [Fact]
    public void EnterDfuGoesOnlyToDevicesThatNeedIt()
    {
        var state = Fixtures.State;
        List<Device> Chosen() => [state.Devices()[0], state.Devices()[1], state.Devices()[3]];
        Assert.Equal(Fixtures.Wire(new DfuRequest(new[] { state.Devices()[3] }.Selections()!)), Fixtures.Wire(Actions(Chosen()).Dfu));
        state.Hubs[0].Ports[3].Dfu = null;
        foreach (var mode in new DeviceMode?[] { DeviceMode.Dfu, DeviceMode.PortDfu, null })
        {
            state.Hubs[0].Ports[3].Mode = mode;
            Assert.Null(Actions(Chosen()).Dfu);
        }
        state.Hubs[0].Ports[3].Dfu = DfuAction.Enter;
        state.Hubs[0].Ports[1].Dfu = null;
        state.Hubs[0].Ports[1].Mode = DeviceMode.PortDfu;
        Assert.Null(Actions(Chosen()).Dfu);
    }

    /// One port the hub can't switch blocks the group. Only a fault on its own retries.
    [Fact]
    public void PowerRequestsChangeOnlyPortsTheHubCanSwitch()
    {
        var state = Fixtures.State;
        var hub = state.Hubs[0];
        var rows = state.Devices();
        Assert.Equal([new PowerRequest(hub.Serial, 2, false)], rows[1..2].PowerRequests(false));
        Assert.Empty(rows[1..2].PowerRequests(true));
        Assert.Empty(rows[1..3].PowerRequests(false));
        Assert.Equal([new PowerRequest(hub.Serial, 5, true)], rows[4..5].PowerRequests(true));

        hub.Ports[0].Enabled = false;
        rows = state.Devices();
        Assert.Equal([new PowerRequest(hub.Serial, 1, true)], new[] { rows[0], rows[1], rows[4] }.PowerRequests(true));
        hub.Ports[0].Switchable = false;
        Assert.Empty(state.Devices()[..2].PowerRequests(true));

        Assert.Equal(2, Assert.Single(Assert.Single(Actions(rows[1..2]).PowerCycle!.Hubs).Targets).Port);
        Assert.Null(Actions(new[] { rows[1], rows[3] }).PowerCycle);
    }

    [Fact]
    public void PowerUsesThePortsFeedAndShowsWhatExplicitlyEnablingItWillDo()
    {
        var device = Fixtures.State.Devices()[0];
        var port = device.Port;
        Assert.Empty(device.PowerRating);
        Assert.Equal("27 W", Fixtures.State.Devices()[1].PowerRating);
        port.Feed = Supply.Host;
        Assert.Equal("Host", device.PowerRating);
        Assert.Equal("Host · 5 V shared", device.Feed);

        port.Feed = Supply.Off;
        port.Enabled = false;
        port.PowerPolicy = new(PolicyMode.Supply, Millivolts: 20000, Milliamps: 1000);
        Assert.Equal("Off", device.PowerRating);
        Assert.Equal("Off · 20 V / 1 A saved", device.Feed);
        Assert.Equal("Turn Power On (20 V)", new[] { device }.PowerOnTitle());
        var pinned = Assert.Single(new[] { device }.PowerRequests(true));
        var other = Fixtures.State.Devices()[1];
        other.Port.Enabled = false;
        other.Port.PowerPolicy = new(PolicyMode.Automatic);
        Assert.Equal("Turn Power On", new[] { other }.PowerOnTitle());
        Assert.Equal("Turn Power On (USB, 20 V)", new[] { device, other }.PowerOnTitle());
        other.Port.PowerPolicy = new(PolicyMode.Supply, Millivolts: 9000, Milliamps: 500);
        Assert.Equal("Turn Power On (9 V, 20 V)", new[] { device, other }.PowerOnTitle());

        port.Enabled = true;
        port.Feed = Supply.External;
        port.Power = new(PowerAgreement.Supply, 20000, 1000);
        port.Status = new PortStatus.Supplying(SupplyVoltage.Below);
        Assert.Equal("PD IN", device.PowerRating);
        Assert.Equal("PD IN", device.Feed);
        Assert.Equal("Below setpoint", device.Output);

        port.Fault = "Protection tripped";
        Assert.Equal("Retry Power (20 V)", new[] { device }.PowerOnTitle());
        port.PowerPolicy = other.Port.PowerPolicy;
        Assert.Equal(new SupplyProfile(20000, 1000), pinned.Supply);
    }

    [Fact]
    public void AdvanceSetupLeavesOutDevicesWithNothingLeftToSetUp()
    {
        var state = Fixtures.State;
        IEnumerable<int> Offered(int[] ports) =>
            Actions(state.Devices().Where(device => ports.Contains(device.Port.Number))).AdvanceSetup?.Hubs
                .SelectMany(hub => hub.Targets).Select(target => target.Port) ?? [];
        state.Hubs[0].Ports[1].AdvanceSetup = SetupAction.Advance;
        state.Hubs[0].Ports[3].AdvanceSetup = SetupAction.Complete;
        Assert.Equal([2], Offered([2, 4]));
        Assert.Empty(Offered([4]));

        state.Hubs[0].Ports[2].AdvanceSetup = SetupAction.Check;
        Assert.Equal([2, 3], Offered([2, 3, 4]));

        // A device that can't take Advance Setup withholds it.
        state.Hubs[0].Ports[3].AdvanceSetup = null;
        Assert.Empty(Offered([2, 4]));
    }

    [Fact]
    public void AReplacementCannotInheritAnOpenMenusActions()
    {
        // Each state is decoded afresh, as each agent update is.
        AgentState Bench(Action<Port> change)
        {
            var state = Fixtures.State;
            state.Hubs[0].Ports[1].Device = "iPad Air";
            change(state.Hubs[0].Ports[1]);
            return state;
        }
        var shown = Bench(_ => { }).Devices()[1];
        Assert.NotNull(shown.Follow(Bench(_ => { }).Devices()[1]));
        var restarting = Bench(port =>
        {
            port.Status = new PortStatus.Restarting();
            port.Occupied = false;
            port.Generation += 1;
        });
        Assert.NotNull(shown.Follow(restarting.Devices()[1]));
        restarting.Hubs[0].Session = 78;
        Assert.Null(shown.Follow(restarting.Devices()[1]));

        var replaced = Bench(port =>
        {
            port.Device = "iPhone SE";
            port.Ecid = "0000000000001234";
        });
        Assert.Null(shown.Follow(replaced.Devices()[1]));

        var unidentified = Fixtures.State;
        unidentified.Hubs[0].Ports[0].Occupied = true;
        var next = Fixtures.State;
        next.Hubs[0].Ports[0].Occupied = true;
        Assert.NotNull(unidentified.Devices()[0].Follow(next.Devices()[0]));
        next.Hubs[0].Ports[0].Generation += 1;
        Assert.Null(unidentified.Devices()[0].Follow(next.Devices()[0]));
    }
}
