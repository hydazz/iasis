using System.Globalization;
using System.Text.Json;
using Iasis.Agent;
using Iasis.Devices;
using Xunit;

namespace Iasis.Tests;

public class DeviceTests
{
    private static readonly DateTimeOffset Epoch = DateTimeOffset.UnixEpoch;

    private static DeviceActions Actions(IEnumerable<Device> devices) => new(devices.ToList());

    [Fact]
    public void ASupplyTakesOnlyWhatTheHubCanSet()
    {
        CultureInfo.CurrentCulture = CultureInfo.GetCultureInfo("en-AU");
        Assert.Equal(new PowerPolicy(PolicyMode.Supply, Millivolts: 12020, Milliamps: 1500), PowerReadings.Supply("12.02", "1.5"));
        Assert.Null(PowerReadings.Supply("12.01", "1.5"));
        Assert.Null(PowerReadings.Supply("20.02", "1.5"));
        Assert.Null(PowerReadings.Supply("12", "0.01"));
        Assert.Null(PowerReadings.Supply("12", ""));
    }

    [Fact]
    public void UsbWithPowerOffStaysVisibleWithoutDeviceActions()
    {
        var devices = Fixtures.State.Devices();
        var device = devices[0];
        var mac = devices[3];
        device.Port.Enabled = false;
        device.Port.Status = new PortStatus.Off();
        device.Port.UsbDevice = new UsbIdentity(null, 0x0483, 0x5750, "USB Meter");
        Assert.True(device.AppearsInTrayMenu);
        Assert.Null(Actions([device, mac]).Restore);

        device.Port.PowerPolicy = new(PolicyMode.Supply, Millivolts: 4200, Milliamps: 1000);
        var hub = Assert.Single(Actions([device, mac]).Restore!);
        Assert.Equal(mac.Target, Assert.Single(hub.Targets));
    }

    [Fact]
    public void AReadingDoesNotInvalidateOtherWindows()
    {
        var before = Fixtures.State;
        var next = Fixtures.State;
        next.Hubs[0].Ports[0].MeasuredMw = 7321;
        Assert.True(before.SameActivity(next));
        Assert.True(before.HubDevices().SameTray(next.HubDevices()));
        next.Hubs[0].Ports[1].Generation++;
        Assert.False(before.HubDevices().SameTray(next.HubDevices()));
        Assert.True(before.Images.SameImages(next.Images));
        Assert.Equal(before.RestoreSettings, next.RestoreSettings);

        next.Jobs[0].CanCancel = !next.Jobs[0].CanCancel;
        Assert.False(before.SameActivity(next));
        next = Fixtures.State;
        next.Jobs[0].Run.Steps[0].Error = "Interrupted";
        Assert.False(before.SameActivity(next));
        next = Fixtures.State;
        next.Hubs[0].Title = "Lab";
        Assert.False(before.SameActivity(next));
        next.Images.Error = "Storage unavailable";
        Assert.False(before.Images.SameImages(next.Images));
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

    [Fact]
    public void TheMarkAndTrayLabelFollowTheAgentsDisplay()
    {
        var device = Fixtures.State.Devices()[2];
        device.Display.PowerStatus = null;
        device.Display.Activity = new(ActivityMark.Progress, 42, "Restoring 42%");
        Assert.Equal(Mark.Progress(0.42), device.Mark);
        Assert.EndsWith("\t42%", device.TrayLabel);
        device.Display.Activity = new(ActivityMark.Unconfirmed, null, "Restore unconfirmed");
        Assert.Equal(Mark.Unconfirmed, device.Mark);
        device.Display.PowerStatus = new("Overcurrent", true);
        Assert.EndsWith("\tOvercurrent", device.TrayLabel);
        device.Display.Activity = null;
        Assert.Equal(Mark.None, device.Mark);
    }

    [Fact]
    public void OnlyTheActiveInstallationHasAnEstimate()
    {
        var job = Fixtures.State.Jobs[0];
        var step = job.Run.Steps[0];
        step.EstimatedCompletionAt = Epoch.AddSeconds(1000);
        Assert.Equal(2, job.Estimate()?.MinutesRemaining(Epoch.AddSeconds(900)));
        Assert.Equal(0, job.Estimate()?.MinutesRemaining(Epoch.AddSeconds(941)));
        Assert.Null(job.Estimate()?.MinutesRemaining(Epoch.AddSeconds(1000)));
        step.Prompt = PairingPrompt.Trust;
        Assert.Null(job.Estimate());
        step.Prompt = null;
        step.InstalledAt = Epoch.AddSeconds(980);
        Assert.Null(job.Estimate());
        step.State = StepState.Complete;
        Assert.Null(job.Estimate());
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

    private sealed record Bench(Dictionary<int, SetupAction> Setup, Case[] Cases);
    private sealed record Case(int[] Ports, List<Selection>? Dfu, List<Selection>? Restart, List<Selection>? Restore,
        List<Selection>? Advance, List<Selection>? Cycle, int[] On, int[] Off);

    [Fact]
    public void BenchSelections()
    {
        var state = Fixtures.State;
        var json = File.ReadAllText(Fixtures.Path("selections.json"));
        var bench = JsonSerializer.Deserialize<Bench>(json, JsonSerializerOptions.Web)!;
        foreach (var (port, setup) in bench.Setup)
        {
            state.Hubs[0].Ports[port - 1].AdvanceSetup = setup;
        }
        foreach (var example in bench.Cases)
        {
            var actions = Actions(state.Devices().Where(device => example.Ports.Contains(device.Port.Number)));
            Assert.Equal(Fixtures.Wire(example.Dfu is null ? null : new DfuRequest(example.Dfu)), Fixtures.Wire(actions.Dfu));
            Assert.Equal(Fixtures.Wire(example.Restart is null ? null : new RestartRequest(example.Restart)), Fixtures.Wire(actions.Restart));
            Assert.Equal(Fixtures.Wire(example.Restore is null ? null : new PlanRequest(example.Restore, Operation.Restore)),
                Fixtures.Wire(actions.Restore is null ? null : new PlanRequest(actions.Restore, Operation.Restore)));
            Assert.Equal(Fixtures.Wire(example.Advance is null ? null : new AdvanceSetupRequest(example.Advance)), Fixtures.Wire(actions.AdvanceSetup));
            Assert.Equal(Fixtures.Wire(example.Cycle is null ? null : new PowerCycleRequest(example.Cycle)), Fixtures.Wire(actions.PowerCycle));
            Assert.Equal(example.On.Select(port => new PowerRequest(state.Hubs[0].Serial, port, true)), actions.PowerOn);
            Assert.Equal(example.Off.Select(port => new PowerRequest(state.Hubs[0].Serial, port, false)), actions.PowerOff);
        }
    }

    [Fact]
    public void ARestoreWaitingOnAppleDevicesStaysOffered()
    {
        var state = Fixtures.State;
        var port = state.Hubs[0].Ports[3];
        port.Restore = false;
        port.Needs = AppleDevicesPrompt.PrerequisiteId;
        var waiting = Actions([state.Devices()[3]]).Restore;
        Assert.NotNull(waiting);
        Assert.True(AppleDevicesPrompt.Blocks(state, waiting));

        port.Needs = null;
        Assert.False(AppleDevicesPrompt.Blocks(state, waiting));
        Assert.Null(Actions([state.Devices()[3]]).Restore);
    }

    [Fact]
    public void SetupAsksForAppleDevicesWhileTheHostLacksIt()
    {
        var state = Fixtures.State;
        Assert.False(AppleDevicesPrompt.Missing(state));
        state.Missing.Add(new Prerequisite(AppleDevicesPrompt.PrerequisiteId, "Apple Devices", null, "Install Apple Devices."));
        Assert.True(AppleDevicesPrompt.Missing(state));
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
        // The mode on screen is not authority to skip a device.
        state.Hubs[0].Ports[1].Dfu = null;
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
    }

    [Fact]
    public void PowerCommandsCountTheirPortsAndKeepEachSetpoint()
    {
        var device = Fixtures.State.Devices()[0];
        var port = device.Port;
        port.Enabled = false;
        port.PowerPolicy = new(PolicyMode.Supply, Millivolts: 20000, Milliamps: 1000);
        Assert.Equal("Turn Power On", Actions([device]).PowerOnTitle);
        var pinned = Assert.Single(new[] { device }.PowerRequests(true));
        var other = Fixtures.State.Devices()[1];
        other.Port.Enabled = false;
        other.Port.PowerPolicy = new(PolicyMode.Automatic);
        Assert.Equal("Turn Power On", Actions([other]).PowerOnTitle);
        Assert.Equal("Turn 2 Ports On", Actions([device, other]).PowerOnTitle);
        other.Port.PowerPolicy = new(PolicyMode.Supply, Millivolts: 9000, Milliamps: 500);
        Assert.Equal("Turn 2 Ports On", Actions([device, other]).PowerOnTitle);

        port.Enabled = true;
        port.Fault = "Protection tripped";
        Assert.Equal("Retry Power", Actions([device]).PowerOnTitle);
        port.PowerPolicy = other.Port.PowerPolicy;
        Assert.Equal(new SupplyProfile(20000, 1000), pinned.Supply);
    }

    [Fact]
    public void AWaitingPortIsEnabledAndCanBeSwitchedOff()
    {
        var device = Fixtures.State.Devices()[0];
        device.Port.Status = new PortStatus.WaitingForPower();
        Assert.Empty(Actions([device]).PowerOn);
        Assert.Single(Actions([device]).PowerOff);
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
