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
    public void EveryPortIsARowThatKeepsItsPlace()
    {
        var state = Fixtures.State;
        var devices = state.Devices();
        Assert.Equal([1, 2, 3, 4, 5], devices.Select(device => device.Port.Number));
        Assert.Equal(["Empty", "MacBook Air (13-inch, M5)", "iPad", "Unknown Device", "Unknown Device"], devices.Select(device => device.Name));
        Assert.Equal(DeviceKind.Laptop, devices[1].Kind);
        Assert.Null(devices[0].Kind);

        state.Hubs[0].Ports[2].Run!.Steps[0].Progress!.Percent = 44;
        state.Hubs[0].Ports[3].Generation += 1;
        state.Hubs[0].Ports[3].Ecid = "0000000000001234";
        Assert.Equal(devices.Select(device => device.Id), state.Devices().Select(device => device.Id));

        state.Hubs[0].Ports[0].Enabled = false;
        Assert.Equal("Off", state.Devices()[0].Name);
    }

    [Fact]
    public void APeripheralWithNoAppleModeIsAnOrdinaryDevice()
    {
        var state = Fixtures.State;
        var port = state.Hubs[0].Ports[0];
        port.Occupied = true;
        port.Hint = Hint.Identifying;
        Assert.Equal("Identifying…", state.Devices()[0].Name);
        Assert.Null(state.Devices()[0].Note);
        port.Hint = null;
        Assert.Equal("Unknown Device", state.Devices()[0].Name);
        port.Device = "USB JTAG/serial debug unit";
        var device = state.Devices()[0];
        Assert.Equal("USB JTAG/serial debug unit", device.Name);
        Assert.Null(device.Note);
        Assert.Equal(Mark.None, device.Mark);
        Assert.False(device.IsApple);
    }

    [Fact]
    public void WaitingForUsbShowsTheHintAndKeepsRestoreAvailable()
    {
        var state = Fixtures.State;
        var port = state.Hubs[0].Ports[0];
        port.Occupied = true;
        port.Device = "Apple Device";
        port.Usb = Usb.Absent;
        port.Hint = Hint.Unlock;
        port.Dfu = true;
        port.Restore = true;
        var device = state.Devices()[0];
        Assert.Equal("Apple Device", device.Name);
        Assert.Equal(new Note("Unlock to Identify Device"), device.Note);
        Assert.Equal("Unlock to Identify Device", device.TraySubtitle);
        Assert.NotNull(Actions([device]).Restore);
    }

    [Fact]
    public void ADeviceWithoutADriverSaysSoUnlessSomethingElseMatters()
    {
        var state = Fixtures.State;
        var port = state.Hubs[0].Ports[0];
        port.Occupied = true;
        port.Device = "Apple DFU";
        port.Usb = Usb.InterfaceUnavailable;
        port.Link = UsbLink.Usb2;
        var device = state.Devices()[0];
        Assert.Equal("Apple DFU", device.Name);
        Assert.Equal(Note.WaitingForDriver, device.Note);
        port.Hint = Hint.EnteringDfu;
        Assert.Equal("Entering DFU", state.Devices()[0].Note?.Text);
        port.Fault = "Overcurrent";
        Assert.Equal(new Note("Overcurrent", Alert: true), state.Devices()[0].Note);
    }

    [Fact]
    public void ASilentAppleDeviceIsAppleWhateverItsHint()
    {
        var state = Fixtures.State;
        var port = state.Hubs[0].Ports[0];
        port.Occupied = true;
        port.Device = "Apple Device";
        port.Usb = Usb.Absent;
        foreach (var hint in new Hint?[] { null, Hint.Unlock, Hint.NotDfuPort, Hint.EnteringDfu })
        {
            port.Hint = hint;
            Assert.True(state.Devices()[0].IsApple);
        }
    }

    [Fact]
    public void ARestartingDeviceKeepsItsNameAndSaysSo()
    {
        var state = Fixtures.State;
        var port = state.Hubs[0].Ports[3];
        port.Device = "MacBook Neo";
        port.Hint = Hint.Restarting;
        port.Dfu = false;
        port.Reboot = false;
        port.Restore = false;
        foreach (var occupied in new[] { false, true })
        {
            port.Occupied = occupied;
            var device = state.Devices()[3];
            Assert.Equal("MacBook Neo", device.Name);
            Assert.Equal(DeviceKind.Laptop, device.Kind);
            Assert.Equal(new Note("Restarting"), device.Note);
            Assert.Equal(Mark.None, device.Mark);
            Assert.True(device.IsPresent && device.AppearsInTrayMenu);
            Assert.Null(Actions([device]).Restore);
        }
        port.Device = null;
        port.Occupied = false;
        port.Hint = null;
        Assert.Equal("Empty", state.Devices()[3].Name);
        Assert.False(state.Devices()[3].IsPresent);
    }

    [Fact]
    public void TheEcidReadsAsAppleConfiguratorShowsIt() =>
        Assert.Equal("0x100000A5150007", Fixtures.State.Devices()[1].Ecid);

    [Fact]
    public void PrecisePowerReadingsDistinguishAnAllowanceFromAContract()
    {
        CultureInfo.CurrentCulture = CultureInfo.GetCultureInfo("en-AU");
        Assert.Equal("USB 5 V 900 mA (4.5 W)", new PortPower(PowerSource.Usb, 5000, 900).Reading());
        Assert.Equal("20 V 780 mA (15.6 W)", new PortPower(PowerSource.Pd, 20000, 780).Reading());
        Assert.Equal("20 V 2.25 A (45 W)", new PortPower(PowerSource.Pd, 20000, 2250).Reading());
        Assert.Equal("20 V 0 A (0 W)", new PortPower(PowerSource.Pd, 20000, 0).Reading());
    }

    [Fact]
    public void APortSaysWhatItNeedsInWords()
    {
        var state = Fixtures.State;
        Device Port(int number) => state.Devices()[number - 1];
        Assert.Null(Port(1).Note);
        Assert.Equal(new Note("DFU"), Port(2).Note);
        Assert.Null(Port(3).Note);
        Assert.Equal(new Note("Protection tripped", Alert: true), Port(5).Note);
        state.Hubs[0].Ports[4].Enabled = false;
        Assert.Equal(new Note("Protection tripped", Alert: true), Port(5).Note);

        state.Hubs[0].Ports[1].Mode = AppleMode.Booted;
        Assert.Null(Port(2).Note);
        state.Hubs[0].Ports[1].Mode = null;
        state.Hubs[0].Ports[1].Hint = Hint.Restarting;
        Assert.Equal(new Note("Restarting"), Port(2).Note);
        state.Hubs[0].Ports[1].Hint = Hint.NotDfuPort;
        Assert.Equal("Not the DFU Port", Port(2).Note?.Text);

        state.Hubs[0].Ports[3].Run = new OperationRun
        {
            Steps = [new() { Kind = StepKind.RequestEnrollment, State = StepState.OnDevice, Error = "Sign in to continue enrollment." }],
        };
        state.Hubs[0].Ports[3].Hint = Hint.ContinueOnDevice;
        Assert.Equal(new Note("Continue on Device", "Sign in to continue enrollment."), Port(4).Note);
    }

    [Fact]
    public void APortShowsItsOperationInOneMark()
    {
        var state = Fixtures.State;
        Device Port(int number) => state.Devices()[number - 1];
        Assert.Equal(Mark.None, Port(1).Mark);
        Assert.Equal(Mark.Progress(0.43), Port(3).Mark);
        Assert.Equal("Restoring 43%", Port(3).Activity);

        Assert.Equal(Mark.None, Port(4).Mark);
        state.Hubs[0].Ports[3].Run!.Steps[0].State = StepState.Failed;
        Assert.Equal(Mark.Failed, Port(4).Mark);
        Assert.Equal("Restore Failed", Port(4).Activity);
        state.Hubs[0].Ports[3].Run!.Steps[0].State = StepState.Unconfirmed;
        Assert.Equal(Mark.Unconfirmed, Port(4).Mark);
        state.Hubs[0].Ports[3].Run = null;
        Assert.Equal(Mark.None, Port(4).Mark);
        state.Hubs[0].Ports[3].Job = new Job(Operation.Revive, RestorePhase.Running);
        Assert.Equal(Mark.Progress(null), Port(4).Mark);
        Assert.Equal("Reviving", Port(4).Activity);
    }

    [Fact]
    public void AStepDetailNamesItsSystemOrLanguage()
    {
        var steps = Fixtures.State.Hubs[0].Ports[2].Run!.Steps;
        Assert.Equal("iPadOS 27.2.1 (24B156)", steps[0].Detail());
        Assert.Contains("en-AU", steps[1].Detail());
    }

    [Fact]
    public void OnlyAnActiveRestoreReportsItsPercent()
    {
        var step = Fixtures.State.Hubs[0].Ports[2].Run!.Steps[0];
        Assert.Equal(43, step.ActiveRestoreProgress()?.Percent);
        Assert.Equal("Sending filesystem", step.ActiveRestoreProgress()?.Caption());
        step.Progress!.Name = "Sending Image";
        Assert.Equal("Sending image", step.ActiveRestoreProgress()?.Caption());
        step.State = StepState.Failed;
        Assert.Null(step.ActiveRestoreProgress());
        step.State = StepState.Complete;
        Assert.Null(step.ActiveRestoreProgress());
    }

    [Fact]
    public void ARunReportsItsActivityAndMark()
    {
        static OperationStep Step(StepKind kind, StepState state, EraseVerdict? erase = null) => new() { Kind = kind, State = state, Erase = erase };
        (OperationStep[] Steps, string? Activity, Mark Mark)[] cases =
        [
            ([Step(StepKind.Restore, StepState.Active)], "Preparing to Restore", Mark.Progress(null)),
            ([Step(StepKind.Restore, StepState.NotStarted)], "Restore Did Not Start", Mark.Failed),
            ([Step(StepKind.Restore, StepState.Complete, new EraseVerdict(EraseStatus.Failed, "Failed"))], "Erase Failed", Mark.Failed),
            ([Step(StepKind.Restore, StepState.Complete, new EraseVerdict(EraseStatus.Unconfirmed))], null, Mark.None),
            ([Step(StepKind.Restore, StepState.Complete), Step(StepKind.SetRegion, StepState.Active)], "Setting Language and Region", Mark.Progress(null)),
            (
                [
                    Step(StepKind.Restore, StepState.Complete),
                    Step(StepKind.SetRegion, StepState.Failed),
                    Step(StepKind.Activate, StepState.Skipped),
                    Step(StepKind.RequestEnrollment, StepState.Skipped),
                ],
                "Set Region Failed",
                Mark.Failed
            ),
            ([Step(StepKind.SetRegion, StepState.Complete), Step(StepKind.Activate, StepState.Active)], "Activating", Mark.Progress(null)),
            ([Step(StepKind.SetRegion, StepState.Skipped), Step(StepKind.Activate, StepState.Skipped)], null, Mark.None),
            ([Step(StepKind.RequestEnrollment, StepState.Active)], "Requesting Enrollment", Mark.Progress(null)),
            ([Step(StepKind.RequestEnrollment, StepState.Complete)], null, Mark.None),
            ([Step(StepKind.RequestEnrollment, StepState.Unconfirmed)], "Request Enrollment Unconfirmed", Mark.Unconfirmed),
            ([Step(StepKind.SetRegion, StepState.Complete), Step(StepKind.RequestEnrollment, StepState.OnDevice)], null, Mark.None),
        ];
        foreach (var (steps, activity, mark) in cases)
        {
            var run = new OperationRun { Steps = [.. steps] };
            Assert.Equal(activity, run.Activity());
            Assert.Equal(mark, run.Mark(waitingForImage: false));
        }
    }

    [Fact]
    public void AFinishedJobNamesItsResultAndWhatFollowedIt()
    {
        static JobRecord Job(params OperationStep[] steps) => new() { Run = new OperationRun { Steps = [.. steps] } };
        var restored = Job(
            new() { Kind = StepKind.Restore, State = StepState.Complete },
            new() { Kind = StepKind.SetRegion, State = StepState.Failed });
        Assert.Equal("Restored", restored.Result());
        Assert.Equal("Set Region Failed", restored.FollowUp());

        restored.Run.Steps = [restored.Run.Steps[0]];
        restored.Run.Steps[0].Erase = new EraseVerdict(EraseStatus.Failed);
        Assert.Equal("Restored", restored.Result());
        Assert.Equal("Erase Failed", restored.FollowUp());
        restored.Run.Steps[0].Erase = new EraseVerdict(EraseStatus.Unconfirmed);
        Assert.Equal("No Erase Checkpoint Reported", restored.FollowUp());
    }

    [Fact]
    public void DownloadsCountTheDevicesWaitingForThatImage()
    {
        var state = Fixtures.State;
        state.Hubs[0].Ports[2].Awaiting = state.Images.Fetch!.Id;
        state.Hubs[0].Ports[2].Hint = Hint.WaitingForImage;
        Assert.Equal(Mark.Progress(null), state.Devices()[2].Mark);
        Assert.Equal("Waiting for Image", state.Devices()[2].Note?.Text);
        Assert.Equal(1, state.WaitingForDownload());
        state.Hubs[0].Ports[3].Awaiting = state.Images.Fetch!.Id;
        state.Hubs[0].Ports[4].Awaiting = "UniversalMac_27.2.1_26B131_Restore.ipsw";
        Assert.Equal(2, state.WaitingForDownload());
    }

    [Fact]
    public void TheEstimateCoversEveryActiveRestoreOrNone()
    {
        var state = Fixtures.State;
        var ipad = state.Hubs[0].Ports[2].Run!.Steps;
        var mac = state.Hubs[0].Ports[3].Run!.Steps;
        ActiveRestores Restores() => new(state.Devices());
        ipad[0].EstimatedCompletionAt = Epoch.AddSeconds(1000);
        Assert.Equal(1, Restores().Count);
        Assert.Equal(2, Restores().Estimate?.MinutesRemaining(Epoch.AddSeconds(900)));

        mac[0].Kind = StepKind.Revive;
        mac[0].State = StepState.Active;
        Assert.Equal(2, Restores().Count);
        Assert.Null(Restores().Estimate);
        mac[0].EstimatedCompletionAt = Epoch.AddSeconds(1090);
        var estimate = Restores().Estimate!;
        Assert.Equal(3, estimate.MinutesRemaining(Epoch.AddSeconds(935)));
        Assert.Equal(2, estimate.MinutesRemaining(Epoch.AddSeconds(999)));
        Assert.Null(estimate.MinutesRemaining(Epoch.AddSeconds(1000)));

        foreach (var phase in new[] { RestorePhase.Preparing, RestorePhase.Running })
        {
            state.Hubs[0].Ports[1].Job = new Job(Operation.Restore, phase);
            Assert.Equal(3, Restores().Count);
            Assert.Null(Restores().Estimate);
        }
        state.Hubs[0].Ports[1].Job = null;
        state.Hubs[0].Ports[2].Awaiting = "image";
        Assert.Null(Restores().Estimate);
        state.Hubs[0].Ports[2].Awaiting = null;
        ipad[0].Progress = null;
        Assert.Equal(3, Restores().Estimate?.MinutesRemaining(Epoch.AddSeconds(935)));

        ipad[0].State = StepState.Complete;
        ipad[1].State = StepState.Active;
        Assert.Equal(1, Restores().Count);
        var remaining = Restores().Estimate!;
        Assert.Equal(1, remaining.MinutesRemaining(Epoch.AddSeconds(1030)));
        Assert.Equal(0, remaining.MinutesRemaining(Epoch.AddSeconds(1031)));
        Assert.Equal("Less than a minute remaining", remaining.Remaining(Epoch.AddSeconds(1031)));
        Assert.Null(remaining.MinutesRemaining(Epoch.AddSeconds(1090)));
        mac[0].EstimatedCompletionAt = null;
        Assert.Null(Restores().Estimate);
        mac[0].EstimatedCompletionAt = Epoch.AddSeconds(1090);
        mac[0].State = StepState.Failed;
        Assert.Equal(0, Restores().Count);
        Assert.Null(Restores().Estimate);
    }

    [Fact]
    public void AProgressDetailKeepsTheTimeWithThePhase()
    {
        var now = Epoch.AddSeconds(900);
        Assert.Equal("Sending image — About 2 min", RestoreEstimate.Detail("Sending image", Epoch.AddSeconds(1000), now));
        Assert.Equal("Less than a minute", RestoreEstimate.Detail(null, Epoch.AddSeconds(930), now));
        Assert.Equal("Sending image", RestoreEstimate.Detail("Sending image", Epoch.AddSeconds(800), now));
        Assert.Null(RestoreEstimate.Detail(null, null, now));
    }

    [Fact]
    public void AnActiveRunStaysWithTheDeviceTheAgentHolds()
    {
        var state = Fixtures.State;
        state.Hubs[0].Ports[2].Occupied = false;
        state.Hubs[0].Ports[2].Job = null;
        var away = state.Devices()[2];
        Assert.Equal("iPad", away.Name);
        Assert.True(away.IsPresent);
        Assert.Equal("Restoring 43%", away.Activity);
        Assert.Equal(Mark.Progress(0.43), away.Mark);
    }

    [Fact]
    public void ARestorePinsEveryAttachmentAcrossHubs()
    {
        var state = Fixtures.State;
        state.Hubs[0].Ports[1].Restore = true;
        var other = Fixtures.State.Hubs[0];
        other.Ports[1].Restore = true;
        other.Serial = "80000000a515000f";
        other.Name = "Cart";
        other.Session = 9;
        state.Hubs.Add(other);

        var chosen = state.Devices().Where(device => device.Port.Number is 2 or 4);
        List<Target> targets = [new(2, 2, "00100000a5150007"), new(4, 4, "00020000a5150009")];
        List<Selection> hubs = [new("a0000000a5150010", 77, targets), new("80000000a515000f", 9, targets)];
        Assert.Equal(Fixtures.Wire(new PlanRequest(hubs)), Fixtures.Wire(new PlanRequest(Actions(chosen).Restore!)));

        Assert.Null(Actions(state.Devices().Where(device => device.Port.Number is 3 or 4)).Restore);
        other.Session = null;
        Assert.Null(Actions(state.Devices().Where(device => device.Port.Number is 2 or 4)).Restore);
    }

    [Fact]
    public void ARestoreAsksWhichImageOnlyWhenTheStoreHasAnOlderOne()
    {
        const string hub = "a0000000a5150010";
        static Release Release(string version, string build) => new("macOS", version, build, 25_600_000_000);
        var newest = Release("27.2.1", "26B131");
        var older = Release("26.6", "25G80");
        List<Planned> planned =
        [
            new("00100000a5150007", hub, 2, Offer: new Offer(newest, newest)),
            new("00020000a5150009", hub, 4, Offer: new Offer(newest)),
        ];
        var confirmation = new RestoreConfirmation(planned);
        Assert.Equal([false], confirmation.Choices.Select(choice => choice.Latest));

        planned[0] = planned[0] with { Offer = new Offer(newest, older) };
        confirmation = new RestoreConfirmation(planned);
        Assert.Equal([true, false], confirmation.Choices.Select(choice => choice.Latest));
        Assert.NotNull(new Offer(Release("27.2.1", "26B131"), Release("27.2.1", "26B99")).Newer());
        Assert.Null(new Offer(older, newest).Newer());

        planned[0] = planned[0] with { Offer = new Offer(Problem: "no route") };
        confirmation = new RestoreConfirmation(planned);
        Assert.Equal([false], confirmation.Choices.Select(choice => choice.Latest));
        Assert.Equal(["00100000a5150007", "00020000a5150009"], confirmation.Ecids);
        Assert.Equal("Restore 2 devices to factory settings?", confirmation.Title);
        Assert.Equal("Restore this device to factory settings?", new RestoreConfirmation([planned[1]]).Title);
        var one = new RestoreConfirmation([planned[0] with { Device = "MacBook Air (13-inch, M5)" }]);
        Assert.Equal("Restore “MacBook Air” to factory settings?", one.Title);
        Assert.Equal(["00100000a5150007"], one.Ecids);
    }

    [Fact]
    public void ActionsRequireEverySelectedDevice()
    {
        var state = Fixtures.State;
        const string hub = "a0000000a5150010";
        var all = Actions(state.Devices());
        Target mac = new(2, 2, "00100000a5150007");
        Target other = new(4, 4, "00020000a5150009");
        Assert.Null(all.Dfu);
        Assert.Null(all.Restart);
        Assert.Null(all.Restore);
        var pair = Actions([state.Devices()[1], state.Devices()[3]]);
        Assert.Equal(Fixtures.Wire(new DfuRequest([new(hub, 77, [other])])), Fixtures.Wire(pair.Dfu));
        Assert.Equal(Fixtures.Wire(new RebootRequest([new(hub, 77, [mac, other])])), Fixtures.Wire(pair.Restart));

        state.Hubs[0].Ports[1].Restore = true;
        Assert.Equal(Fixtures.Wire(new ReviveRequest([new(hub, 77, [mac])], false)), Fixtures.Wire(new ReviveRequest(Actions([state.Devices()[1]]).Restore!, false)));
    }

    [Fact]
    public void AnEmptyPortOffersNothingAndItsNextAttachmentIsTargetedAfresh()
    {
        var state = Fixtures.State;
        Assert.True(Actions([state.Devices()[0]]).IsEmpty);
        var next = Fixtures.State.Hubs[0].Ports[1];
        next.Number = 1;
        next.Generation += 1;
        state.Hubs[0].Ports[0] = next;
        Assert.Equal(Fixtures.Wire(new RebootRequest([new("a0000000a5150010", 77, [new(1, 3, next.Ecid)])])), Fixtures.Wire(Actions([state.Devices()[0]]).Restart));
    }

    [Fact]
    public void EnterDfuGoesOnlyToDevicesThatNeedIt()
    {
        var state = Fixtures.State;
        List<Device> Chosen() => [state.Devices()[0], state.Devices()[1], state.Devices()[3]];
        Assert.Equal(Fixtures.Wire(new DfuRequest(new[] { state.Devices()[3] }.Selections()!)), Fixtures.Wire(Actions(Chosen()).Dfu));
        state.Hubs[0].Ports[3].Dfu = false;
        foreach (var mode in new[] { AppleMode.Dfu, AppleMode.PortDfu, AppleMode.Kis })
        {
            state.Hubs[0].Ports[3].Mode = mode;
            Assert.Null(Actions(Chosen()).Dfu);
        }
        state.Hubs[0].Ports[3].Dfu = true;
        state.Hubs[0].Ports[1].Mode = AppleMode.PortDfu;
        Assert.Null(Actions(Chosen()).Dfu);
    }

    [Fact]
    public void AdvanceSetupLeavesOutDevicesWithNothingLeftToSetUp()
    {
        var state = Fixtures.State;
        IEnumerable<int> Offered(int[] ports) =>
            Actions(state.Devices().Where(device => ports.Contains(device.Port.Number))).AdvanceSetup?.Hubs
                .SelectMany(hub => hub.Targets).Select(target => target.Port) ?? [];
        state.Hubs[0].Ports[1].AdvanceSetup = [StepKind.RequestEnrollment];
        state.Hubs[0].Ports[3].AdvanceSetup = [];
        Assert.Equal([2], Offered([2, 4]));
        Assert.Empty(Offered([4]));

        // A device that can't take Advance Setup withholds it.
        state.Hubs[0].Ports[3].AdvanceSetup = null;
        Assert.Empty(Offered([2, 4]));
    }

    [Fact]
    public void APowerWarningNamesItsHubOnlyAmongSeveral()
    {
        var state = Fixtures.State;
        state.Hubs[0].RestorePowerWarning = "Connect a power supply.";
        var cart = Fixtures.State.Hubs[0];
        cart.Serial = "80000000a515000f";
        cart.Name = "Cart";
        cart.RestorePowerWarning = "Use a larger power supply.";
        var spare = Fixtures.State.Hubs[0];
        spare.Serial = "50000000a515000c";
        spare.Name = "Spare";
        spare.RestorePowerWarning = "Connect a power supply.";
        state.Hubs.AddRange([cart, spare]);
        List<Selection> chosen = [new("a0000000a5150010", 77, []), new("80000000a515000f", 77, [])];
        Assert.Equal("Repair Bench\nConnect a power supply.\n\nCart\nUse a larger power supply.", state.PowerWarning(chosen));
        var single = Fixtures.State;
        single.Hubs[0].RestorePowerWarning = "Connect a power supply.";
        Assert.Equal("Connect a power supply.", single.PowerWarning(chosen));
        state.Hubs[0].RestorePowerWarning = null;
        cart.RestorePowerWarning = null;
        Assert.Null(state.PowerWarning(chosen));
    }

    [Fact]
    public void HubsWithOneNameAreToldApart()
    {
        var state = Fixtures.State;
        var other = Fixtures.State.Hubs[0];
        other.Serial = "80000000a515000f";
        other.Name = other.Name.ToUpperInvariant();
        state.Hubs.Add(other);
        Assert.Equal(["Repair Bench · 0010", "REPAIR BENCH · 000f"], state.HubDevices().Select(hub => hub.Title));
    }

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public void AReplacementCannotInheritAnOpenMenusActions(bool reconnectedHub)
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
            port.Hint = Hint.Restarting;
            port.Occupied = false;
            port.Generation += 1;
        });
        Assert.NotNull(shown.Follow(restarting.Devices()[1]));

        var replaced = Bench(port =>
        {
            port.Device = "iPhone SE";
            port.Ecid = "0000000000001234";
        });
        if (reconnectedHub)
        {
            replaced.Hubs[0].Session = 78;
        }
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
