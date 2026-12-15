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
            ("USB Keyboard", null, null, Mark.None),
            ("MacBook Air (M1, 2020)", "Overcurrent", null, Mark.None),
            ("Apple Device", "Waiting for USB", null, Mark.None),
            ("Off", "Overcurrent", null, Mark.None),
            ("Mac mini (2024)", null, "Waiting for Image", Mark.Progress(null)),
            ("Mac Studio (2025)", null, "Restarting", Mark.Progress(null)),
            ("Mac Pro (2023)", null, "Entering DFU", Mark.Progress(null)),
            ("iMac (24-inch, 2024)", "DFU Unconfirmed", null, Mark.None),
            ("iPod touch (7th generation)", "Restored · Continue on Device", null, Mark.None),
            ("Empty", null, null, Mark.None),
            ("HomePod mini", "Waiting for Power", null, Mark.None),
            ("Mac", "Not the DFU Port", null, Mark.None),
            ("Apple Device", "Waiting for Device", null, Mark.None),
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
        Assert.Equal(devices[5].Serial, devices[19].Port.DownstreamHub);
        Assert.Equal("Choose a Wi-Fi network on the device", devices[9].Note!.Detail);
        Assert.Equal([false, false, true], new[] { 4, 10, 13 }.Select(index => devices[index].IsPresent));
        Assert.Null(devices[3].Usb);
        Assert.Null(devices[13].State);
        Assert.Equal("USB 2 (480 Mb/s) · Debug USB", devices[13].Usb);
        Assert.Equal("Waiting for Device", devices[13].TraySubtitle);
        Assert.NotNull(devices[13].Attention!.Detail);
        Assert.Equal(devices[13].Attention!.Detail, devices[3].Attention!.Detail);
        Assert.Equal("USB 2 (480 Mb/s) · Debug USB", devices[16].Usb);
        Assert.Equal("USB 2 (480 Mb/s)", devices[17].Usb);
    }

    [Fact]
    public void AFinishedPortNamesItsJobsOutcome()
    {
        var state = Fixtures.Example;
        var port = state.Hubs[0].Ports[0];
        port.Mode = DeviceMode.Booted;
        Device Shown(ulong job, Outcome outcome)
        {
            var record = state.Jobs.First(record => record.Id == job);
            port.Job = job;
            port.Run = record.Run;
            port.Status = new PortStatus.Finished(record.Kind, outcome);
            return state.Devices()[0];
        }
        var partial = Shown(1, Outcome.Partial);
        Assert.Equal("Restored · Region Failed", partial.TraySubtitle);
        Assert.Equal("The device does not support the requested region", partial.Run!.Steps[2].Error);
        Assert.Equal(("Restore Complete", null, Mark.None), Shows(Shown(1, Outcome.Succeeded)));
        Assert.Equal(("Restore Failed", null, Mark.Failed), Shows(Shown(1, Outcome.Failed)));
        Assert.Equal(("Erase Failed", null, Mark.Failed), Shows(Shown(5, Outcome.Failed)));
        Assert.Equal(("Setup Steps Complete", null, Mark.None), Shows(Shown(2, Outcome.Succeeded)));
        Assert.Equal(("Setup Unconfirmed", null, Mark.Unconfirmed), Shows(Shown(2, Outcome.Unconfirmed)));
        state.Jobs[1].Run.Steps[2].State = StepState.Failed;
        Assert.Equal(("Setup Incomplete · Activation Failed", null, Mark.None), Shows(Shown(2, Outcome.Partial)));
        Assert.Equal("Revive Unconfirmed", Shown(4, Outcome.Unconfirmed).Activity);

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
        Assert.False(device.HasIdentity);
        port.Serial = "A123";
        Assert.True(state.Devices()[0].HasIdentity);
        Assert.Null(state.Devices()[0].State);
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
        Assert.Equal("Waiting for USB", device.TraySubtitle);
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
        Assert.Equal("Entering DFU", state.Devices()[0].Activity);
        port.Fault = "Overcurrent";
        port.Status = new PortStatus.Fault();
        Assert.Equal(new Note("Overcurrent", Alert: true), state.Devices()[0].Note);
    }

    [Fact]
    public void ANameAloneDoesNotEstablishIdentity()
    {
        var state = Fixtures.State;
        var port = state.Hubs[0].Ports[0];
        port.Occupied = true;
        port.Device = "Apple Device";
        port.Usb = Usb.Absent;
        Assert.False(state.Devices()[0].HasIdentity);
        port.Mode = DeviceMode.Recovery;
        Assert.True(state.Devices()[0].HasIdentity);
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
            Assert.Equal("Restarting", device.Activity);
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

        state.Hubs[0].Ports[4].Enabled = false;
        state.Hubs[0].Ports[4].Status = new PortStatus.Off();
        Assert.Equal(new Note("Protection tripped", Alert: true), Port(5).Note);
        Assert.Equal(new Note("Protection tripped", Alert: true), Port(5).Attention);

        state.Hubs[0].Ports[1].Mode = DeviceMode.PortDfu;
        Assert.Equal(new Note("Port DFU"), Port(2).Note);
        state.Hubs[0].Ports[1].Mode = DeviceMode.Booted;
        state.Hubs[0].Ports[1].Status = new PortStatus.Idle();
        Assert.Null(Port(2).Note);
        state.Hubs[0].Ports[1].Status = new PortStatus.Restarting();
        Assert.Equal("Restarting", Port(2).Activity);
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
            (StepKind.Revive, "Preparing Revive"),
            (StepKind.CheckSetup, "Checking Setup"),
            (StepKind.SetRegion, "Setting Language and Region"),
            (StepKind.RequestEnrollment, "Requesting Enrollment"),
        })
        {
            port.Status = new PortStatus.Working(step);
            var device = state.Devices()[3];
            Assert.Equal(Mark.Progress(null), device.Mark);
            Assert.Null(device.Note);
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
        var state = Fixtures.Example;
        var jobs = state.Jobs;
        Assert.Equal(
            ["Restored", "Setup Steps Complete", "Restoring 42%", "Revive Unconfirmed", "Erase Failed"],
            jobs.Select(job => job.Result()));
        Assert.Equal(["Region Failed", null, null, "The device disconnected", null], jobs.Select(job => job.FollowUp()));

        jobs[1].Run.Steps.ForEach(step => step.State = step.Kind == StepKind.CheckSetup ? StepState.Complete : StepState.Skipped);
        Assert.Equal("Setup Steps Complete", jobs[1].Result());

        Assert.Equal("No changes were needed.", jobs[1].FollowUp());
        var restored = jobs[0];
        restored.Outcome = Outcome.Succeeded;
        restored.Run.Steps = [restored.Run.Steps[0]];
        restored.Run.Steps[0].Erase = new EraseVerdict(EraseStatus.Unconfirmed);
        Assert.Null(restored.FollowUp());

        var starting = jobs[2];
        starting.Run.Steps[0].State = StepState.Pending;
        starting.Run.Steps[0].Progress = null;
        Assert.Equal("Preparing Restore", starting.Result());
        state.Hubs[0].Ports[0].Run = starting.Run;
        state.Hubs[0].Ports[0].Status = new PortStatus.Working(StepKind.Restore);
        foreach (var (prompt, title, instruction) in new[]
        {
            (PairingPrompt.Trust, "Waiting for Trust", "Tap Trust on the device."),
            (PairingPrompt.Unlock, "Waiting for Unlock", "Unlock the device."),
        })
        {
            starting.Run.Steps[0].Prompt = prompt;
            var device = state.Devices()[0];
            Assert.Equal(title, starting.Result());
            Assert.Equal(title, device.TraySubtitle);
            Assert.Equal(new Note(title, instruction), device.Note);
            Assert.Equal(Mark.None, device.Mark);
            Assert.Equal(0, new ActiveRestores(state.Devices()).Count);
        }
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
        Assert.Equal(1, Restores().Count);
        mac.Status = new PortStatus.Working(StepKind.Revive, 0);
        Assert.Equal(2, Restores().Count);
        Assert.Null(Restores().Estimate);
        mac.Status = new PortStatus.Working(StepKind.Revive, 1, FinishAt: Epoch.AddSeconds(1090));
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

        var mixed = Actions(state.Devices().Where(device => device.Port.Number is 3 or 4));
        Assert.NotNull(mixed.Restore);
        Assert.Null(mixed.Revive);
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
        var confirmation = new RestoreConfirmation(planned, []);
        Assert.Equal([false], confirmation.Choices.Select(choice => choice.Latest));

        planned[0] = planned[0] with { Offer = new Offer(newest, older, Newer: true) };
        confirmation = new RestoreConfirmation(planned, []);
        Assert.Equal([true, false], confirmation.Choices.Select(choice => choice.Latest));
        Assert.Equal("This erases all data and can't be undone.", confirmation.Message);
        Assert.Equal(["25G80", "26B131"], confirmation.Devices(false).Select(device => device.Build));
        Assert.Equal(["26B131", "26B131"], confirmation.Devices(true).Select(device => device.Build));

        planned[0] = planned[0] with { Offer = new Offer(Problem: "no route") };
        confirmation = new RestoreConfirmation(planned, []);
        Assert.Equal([false], confirmation.Choices.Select(choice => choice.Latest));
        Assert.Equal([new Confirmed("00100000a5150007"), new Confirmed("00020000a5150009", "26B131")], confirmation.Devices(false));
        Assert.Equal("Restore 2 devices to factory settings?", confirmation.Title);
        Assert.Equal("This erases all data and can't be undone.", confirmation.Message);
        Assert.Equal("Restore this device to factory settings?", new RestoreConfirmation([planned[1]], []).Title);
        var one = new RestoreConfirmation([planned[0] with { Device = "MacBook Air (13-inch, M5)" }], ["Skipped port 5. The device disconnected."]);
        Assert.Equal("This erases all data and can't be undone.\n\nSkipped port 5. The device disconnected.", one.Message);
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
        Assert.Null(all.Revive);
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
    public void APowerWarningNamesItsHubOnlyAmongSeveral()
    {
        var state = Fixtures.State;
        state.Hubs[0].Shortage = Shortage.Limit;
        var cart = Fixtures.State.Hubs[0];
        cart.Serial = "80000000a515000f";
        cart.Title = "Cart";
        cart.Shortage = Shortage.Limit;
        var spare = Fixtures.State.Hubs[0];
        spare.Serial = "50000000a515000c";
        spare.Title = "Spare";
        spare.Shortage = Shortage.Limit;
        state.Hubs.AddRange([cart, spare]);
        List<Selection> chosen = [new("a0000000a5150010", 77, []), new("80000000a515000f", 77, [])];
        Assert.Equal("Repair Bench\nPower limit reached.\n\nCart\nPower limit reached.", state.PowerWarning(chosen));
        var single = Fixtures.State;
        single.Hubs[0].Shortage = Shortage.Limit;
        Assert.Equal("Power limit reached.", single.PowerWarning(chosen));
        // A hub with no power for any port has nothing for a restore to share.
        state.Hubs[0].Shortage = Shortage.NoPower;
        cart.Shortage = null;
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
