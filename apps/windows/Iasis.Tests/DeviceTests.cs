using System.Globalization;
using Iasis.Agent;
using Iasis.Devices;
using Xunit;

namespace Iasis.Tests;

public class DeviceTests
{
    private static readonly DateTimeOffset Epoch = DateTimeOffset.UnixEpoch;

    private static DeviceActions Actions(IEnumerable<Device> devices) => new(devices);

    private static (string Name, string? Note, string? Activity, Mark Mark) Row(Device device) =>
        (device.Name, device.Note?.Text, device.Activity, device.Mark);

    [Fact]
    public void EachStatusReadsAsEveryAppShowsIt()
    {
        var rows = Fixtures.Example.Devices().Select(Row).ToList();
        (string, string?, string?, Mark)[] expected =
        [
            ("iPad (10th generation)", null, "Restoring 42%", Mark.Progress(0.42)),
            ("USB Keyboard", "Revive Outcome Unknown", "Revive Outcome Unknown", Mark.Unconfirmed),
            ("MacBook Air (M1, 2020)", "Overcurrent", null, Mark.None),
            ("iPhone 17 Pro", "Unlock to Identify Device", null, Mark.None),
            ("Off", null, null, Mark.None),
            ("Mac mini (2024)", "Waiting for Image", "Waiting for Image", Mark.Progress(null)),
            ("Mac Studio (2025)", "Restarting", "Restarting", Mark.Progress(null)),
            ("Mac Pro (2023)", "Entering DFU", "Entering DFU", Mark.Progress(null)),
            ("iMac (24-inch, 2024)", "DFU Not Confirmed", null, Mark.None),
            ("iPod touch (7th generation)", "Continue on Device", null, Mark.None),
            ("Empty", null, null, Mark.None),
            ("HomePod mini", "Waiting for Power", null, Mark.None),
            ("Mac", "Not the DFU Port", null, Mark.None),
            ("Identifying…", null, null, Mark.None),
            ("Apple Watch Series 11", "Recovery", null, Mark.None),
            ("Apple Vision Pro", null, null, Mark.None),
            ("MacBook Air (M1, 2020)", "DFU", null, Mark.None),
            ("HomePod (2nd generation)", null, null, Mark.None),
            ("Apple TV 4K (3rd generation)", null, null, Mark.None),
            ("Bench B", null, null, Mark.None),
        ];
        Assert.Equal(expected, rows);
        var devices = Fixtures.Example.Devices();
        Assert.True(devices[2].Note!.Alert);
        Assert.Equal("Choose a Wi-Fi network on the device", devices[9].Note!.Detail);
        Assert.Equal([false, false, true], new[] { 4, 10, 13 }.Select(index => devices[index].IsPresent));
        // A device on Debug USB alone is unknown until the agent identifies it.
        Assert.Null(devices[13].State);
        Assert.Equal("USB 2 (480 Mb/s) · Debug USB", devices[16].Usb);
        Assert.Equal("USB 2 (480 Mb/s)", devices[17].Usb);
    }

    [Fact]
    public void WaitingForUsbSaysWhatTheKindOfDeviceNeeds()
    {
        var state = Fixtures.Example;
        var port = state.Hubs[0].Ports[3];
        foreach (var (kind, note) in new (DeviceKind?, string)[]
        {
            (DeviceKind.IPhone, "Unlock to Identify Device"),
            (DeviceKind.Mac, "Wake or Unlock the Mac"),
            (DeviceKind.MacBook, "Wake or Unlock the Mac"),
            (DeviceKind.AppleTv, "Waiting for USB"),
            (null, "Waiting for USB"),
        })
        {
            port.Kind = kind;
            Assert.Equal(new Note(note), state.Devices()[3].Note);
        }
    }

    [Fact]
    public void AFinishedPortNamesItsJobsOutcome()
    {
        var state = Fixtures.Example;
        var port = state.Hubs[0].Ports[1];
        Device Shown(ulong job, Outcome outcome)
        {
            var record = state.Jobs.First(record => record.Id == job);
            port.Job = job;
            port.Run = record.Run;
            port.Status = new PortStatus.Finished(record.Kind, outcome);
            return state.Devices()[1];
        }
        Assert.Equal(("Restored", "Set Region Failed", Mark.None), Shows(Shown(1, Outcome.Partial)));
        Assert.Equal(("Restored", null, Mark.None), Shows(Shown(1, Outcome.Succeeded)));
        Assert.Equal(("Restore Failed", null, Mark.Failed), Shows(Shown(1, Outcome.Failed)));
        Assert.Equal(("Erase Failed", null, Mark.Failed), Shows(Shown(5, Outcome.Failed)));
        Assert.Equal(("Set Up", null, Mark.None), Shows(Shown(2, Outcome.Succeeded)));
        Assert.Equal(("Advance Setup Outcome Unknown", null, Mark.Unconfirmed), Shows(Shown(2, Outcome.Unconfirmed)));
        state.Jobs[1].Run.Steps[1].State = StepState.Failed;
        Assert.Equal(("Setup Incomplete", "Activate Failed", Mark.None), Shows(Shown(2, Outcome.Partial)));
        Assert.Equal("Revive Outcome Unknown", Shown(4, Outcome.Unconfirmed).Activity);

        static (string?, string?, Mark) Shows(Device device) => (device.Note?.Text, device.Note?.Detail, device.Mark);
    }

    [Fact]
    public void EveryPortIsARowThatKeepsItsPlace()
    {
        var state = Fixtures.State;
        var devices = state.Devices();
        Assert.Equal([1, 2, 3, 4, 5], devices.Select(device => device.Port.Number));
        Assert.Equal(["Empty", "MacBook Air (13-inch, M5)", "iPad", "Unknown Device", "Unknown Device"], devices.Select(device => device.Name));

        state.Hubs[0].Ports[2].Status = new PortStatus.Working(StepKind.Restore, 44);
        state.Hubs[0].Ports[3].Generation += 1;
        state.Hubs[0].Ports[3].Ecid = "0000000000001234";
        Assert.Equal(devices.Select(device => device.Id), state.Devices().Select(device => device.Id));

        state.Hubs[0].Ports[0].Enabled = false;
        state.Hubs[0].Ports[0].Status = new PortStatus.Off();
        Assert.Equal("Off", state.Devices()[0].Name);
    }

    [Fact]
    public void APeripheralWithNoAppleModeIsAnOrdinaryDevice()
    {
        var state = Fixtures.State;
        var port = state.Hubs[0].Ports[0];
        port.Occupied = true;
        port.Status = new PortStatus.Identifying();
        Assert.Equal("Identifying…", state.Devices()[0].Name);
        Assert.Null(state.Devices()[0].Note);
        port.Status = new PortStatus.Idle();
        Assert.Equal("Unknown Device", state.Devices()[0].Name);
        port.Device = "USB JTAG/serial debug unit";
        var device = state.Devices()[0];
        Assert.Equal("USB JTAG/serial debug unit", device.Name);
        Assert.Null(device.Note);
        Assert.Equal(Mark.None, device.Mark);
        Assert.False(device.IsApple);
    }

    [Fact]
    public void WaitingForUsbKeepsRestoreAvailable()
    {
        var state = Fixtures.State;
        var port = state.Hubs[0].Ports[0];
        port.Occupied = true;
        port.Device = "iPad";
        port.Kind = DeviceKind.IPad;
        port.Usb = Usb.Absent;
        port.Status = new PortStatus.WaitingForUsb();
        port.Dfu = true;
        port.Restore = true;
        var device = state.Devices()[0];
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
        port.Status = new PortStatus.Idle();
        var device = state.Devices()[0];
        Assert.Equal("Apple DFU", device.Name);
        Assert.Equal(Note.WaitingForDriver, device.Note);
        port.Status = new PortStatus.EnteringDfu();
        Assert.Equal("Entering DFU", state.Devices()[0].Note?.Text);
        port.Fault = "Overcurrent";
        port.Status = new PortStatus.Fault();
        Assert.Equal(new Note("Overcurrent", Alert: true), state.Devices()[0].Note);
    }

    [Fact]
    public void ASilentAppleDeviceIsAppleWhateverItsStatus()
    {
        var state = Fixtures.State;
        var port = state.Hubs[0].Ports[0];
        port.Occupied = true;
        port.Device = "Apple Device";
        port.Usb = Usb.Absent;
        foreach (var status in new PortStatus[] { new PortStatus.Idle(), new PortStatus.WaitingForUsb(), new PortStatus.NotDfuPort(), new PortStatus.EnteringDfu() })
        {
            port.Status = status;
            Assert.True(state.Devices()[0].IsApple);
        }
    }

    [Fact]
    public void ARestartingDeviceKeepsItsNameAndSaysSo()
    {
        var state = Fixtures.State;
        var port = state.Hubs[0].Ports[3];
        port.Device = "MacBook Neo";
        port.Status = new PortStatus.Restarting();
        port.Dfu = false;
        port.Reboot = false;
        port.Restore = false;
        foreach (var occupied in new[] { false, true })
        {
            port.Occupied = occupied;
            var device = state.Devices()[3];
            Assert.Equal("MacBook Neo", device.Name);
            Assert.Equal(new Note("Restarting"), device.Note);
            Assert.Equal(Mark.Progress(null), device.Mark);
            Assert.True(device.IsPresent && device.AppearsInTrayMenu);
            Assert.Null(Actions([device]).Restore);
        }
        port.Device = null;
        port.Occupied = false;
        port.Status = new PortStatus.Empty();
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
        Assert.Equal("USB-C 5 V 900 mA (4.5 W)", new PortPower(PowerAgreement.TypeC, 5000, 900).Reading());
        Assert.Equal("20 V 780 mA (15.6 W)", new PortPower(PowerAgreement.Pd, 20000, 780).Reading());
        Assert.Equal("20 V 2.25 A (45 W)", new PortPower(PowerAgreement.Pd, 20000, 2250).Reading());
        Assert.Equal("20 V 0 A (0 W)", new PortPower(PowerAgreement.Pd, 20000, 0).Reading());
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

        // The row reads Off, and the inspector still shows why the port may have stopped.
        state.Hubs[0].Ports[4].Enabled = false;
        state.Hubs[0].Ports[4].Status = new PortStatus.Off();
        Assert.Null(Port(5).Note);
        Assert.Equal(new Note("Protection tripped", Alert: true), Port(5).Attention);

        state.Hubs[0].Ports[1].Mode = DeviceMode.PortDfu;
        Assert.Equal(new Note("Port DFU"), Port(2).Note);
        state.Hubs[0].Ports[1].Mode = DeviceMode.Booted;
        state.Hubs[0].Ports[1].Status = new PortStatus.Idle();
        Assert.Null(Port(2).Note);
        state.Hubs[0].Ports[1].Status = new PortStatus.Restarting();
        Assert.Equal(new Note("Restarting"), Port(2).Note);
        state.Hubs[0].Ports[1].Status = new PortStatus.NotDfuPort();
        Assert.Equal("Not the DFU Port", Port(2).Note?.Text);
    }

    [Fact]
    public void WorkWithoutProgressShowsAnIndeterminateMark()
    {
        var state = Fixtures.State;
        var port = state.Hubs[0].Ports[3];
        foreach (var (step, activity) in new[]
        {
            (StepKind.Revive, "Reviving"),
            (StepKind.SetRegion, "Setting Language and Region"),
            (StepKind.RequestEnrollment, "Requesting Enrollment"),
        })
        {
            port.Status = new PortStatus.Working(step);
            var device = state.Devices()[3];
            Assert.Equal(Mark.Progress(null), device.Mark);
            Assert.Equal(activity, device.Activity);
            Assert.Equal(activity, device.TraySubtitle);
        }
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
        step.State = StepState.Failed;
        Assert.Null(step.ActiveRestoreProgress());
        step.State = StepState.Complete;
        Assert.Null(step.ActiveRestoreProgress());
    }

    [Fact]
    public void AJobNamesItsResultAndWhatFollowedIt()
    {
        var jobs = Fixtures.Example.Jobs;
        Assert.Equal(
            ["Restored", "Set Up", "Restoring 42%", "Revive Outcome Unknown", "Erase Failed"],
            jobs.Select(job => job.Result()));
        Assert.Equal(["Set Region Failed", null, null, null, null], jobs.Select(job => job.FollowUp()));

        var restored = jobs[0];
        restored.Outcome = Outcome.Succeeded;
        restored.Run.Steps = [restored.Run.Steps[0]];
        restored.Run.Steps[0].Erase = new EraseVerdict(EraseStatus.Unconfirmed);
        Assert.Null(restored.FollowUp());

        var starting = jobs[2];
        starting.Run.Steps[0].State = StepState.Pending;
        starting.Run.Steps[0].Progress = null;
        Assert.Equal("Restoring", starting.Result());
    }

    [Fact]
    public void ARestoreWaitingForADownloadIsNotYetRunning()
    {
        var state = Fixtures.State;
        state.Hubs[0].Ports[2].Awaiting = state.Images.Fetch!.Id;
        state.Hubs[0].Ports[2].Status = new PortStatus.WaitingForImage();
        Assert.Equal("Waiting for Image", state.Devices()[2].TraySubtitle);
        Assert.Equal(0, new ActiveRestores(state.Devices()).Count);
    }

    [Fact]
    public void TheEstimateCoversEveryActiveRestoreOrNone()
    {
        var state = Fixtures.State;
        var ipad = state.Hubs[0].Ports[2];
        var mac = state.Hubs[0].Ports[3];
        ActiveRestores Restores() => new(state.Devices());
        ipad.Status = new PortStatus.Working(StepKind.Restore, 43, Epoch.AddSeconds(1000));
        Assert.Equal(1, Restores().Count);
        Assert.Equal(2, Restores().Estimate?.MinutesRemaining(Epoch.AddSeconds(900)));

        mac.Status = new PortStatus.Working(StepKind.Revive);
        Assert.Equal(2, Restores().Count);
        Assert.Null(Restores().Estimate);
        mac.Status = new PortStatus.Working(StepKind.Revive, FinishAt: Epoch.AddSeconds(1090));
        var estimate = Restores().Estimate!;
        Assert.Equal(3, estimate.MinutesRemaining(Epoch.AddSeconds(935)));
        Assert.Equal(2, estimate.MinutesRemaining(Epoch.AddSeconds(999)));
        Assert.Null(estimate.MinutesRemaining(Epoch.AddSeconds(1000)));

        // Setting up after a restore isn't a restore.
        ipad.Status = new PortStatus.Working(StepKind.SetRegion);
        Assert.Equal(1, Restores().Count);
        var remaining = Restores().Estimate!;
        Assert.Equal(1, remaining.MinutesRemaining(Epoch.AddSeconds(1030)));
        Assert.Equal(0, remaining.MinutesRemaining(Epoch.AddSeconds(1031)));
        Assert.Equal("Less than a minute remaining", remaining.Remaining(Epoch.AddSeconds(1031)));
        Assert.Null(remaining.MinutesRemaining(Epoch.AddSeconds(1090)));
        mac.Status = new PortStatus.Finished(JobKind.Restore, Outcome.Failed);
        Assert.Equal(0, Restores().Count);
        Assert.Null(Restores().Estimate);
    }

    [Fact]
    public void AProgressDetailKeepsTheTimeWithThePhase()
    {
        var now = Epoch.AddSeconds(900);
        Assert.Equal("Sending image — About 2 min", TimeEstimate.Detail("Sending image", Epoch.AddSeconds(1000), now));
        Assert.Equal("Less than a minute", TimeEstimate.Detail(null, Epoch.AddSeconds(930), now));
        Assert.Equal("Sending image", TimeEstimate.Detail("Sending image", Epoch.AddSeconds(800), now));
        Assert.Null(TimeEstimate.Detail(null, null, now));
    }

    [Fact]
    public void AnActiveRunStaysWithTheDeviceTheAgentHolds()
    {
        var state = Fixtures.State;
        state.Hubs[0].Ports[2].Occupied = false;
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

        planned[0] = planned[0] with { Offer = new Offer(newest, older, Newer: true) };
        confirmation = new RestoreConfirmation(planned);
        Assert.Equal([true, false], confirmation.Choices.Select(choice => choice.Latest));

        planned[0] = planned[0] with { Offer = new Offer(Problem: "no route") };
        confirmation = new RestoreConfirmation(planned);
        Assert.Equal([false], confirmation.Choices.Select(choice => choice.Latest));
        Assert.Equal([new Confirmed("00100000a5150007"), new Confirmed("00020000a5150009", "26B131")], confirmation.Devices(false));
        Assert.Equal("Restore 2 devices to factory settings?", confirmation.Title);
        Assert.Equal("Restore this device to factory settings?", new RestoreConfirmation([planned[1]]).Title);
        var one = new RestoreConfirmation([planned[0] with { Device = "MacBook Air (13-inch, M5)" }]);
        Assert.Equal("Restore “MacBook Air” to factory settings?", one.Title);
        Assert.Equal([new Confirmed("00100000a5150007")], one.Devices(true));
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
        foreach (var mode in new DeviceMode?[] { DeviceMode.Dfu, DeviceMode.PortDfu, null })
        {
            state.Hubs[0].Ports[3].Mode = mode;
            Assert.Null(Actions(Chosen()).Dfu);
        }
        state.Hubs[0].Ports[3].Dfu = true;
        state.Hubs[0].Ports[1].Mode = DeviceMode.PortDfu;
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
        cart.Title = "Cart";
        cart.RestorePowerWarning = "Use a larger power supply.";
        var spare = Fixtures.State.Hubs[0];
        spare.Serial = "50000000a515000c";
        spare.Title = "Spare";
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
            port.Status = new PortStatus.Restarting();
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
