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
    public void APortSaysWhatItNeedsInWords()
    {
        var state = Fixtures.State;
        Device Port(int number) => state.Devices()[number - 1];
        Assert.Null(Port(1).Note);
        Assert.Null(Port(2).Note);
        Assert.Null(Port(3).Note);
        Assert.Equal(new Note("Protection tripped", Alert: true), Port(5).Note);

        state.Hubs[0].Ports[4].Enabled = false;
        state.Hubs[0].Ports[4].Status = new PortStatus.Off();
        Assert.Equal(new Note("Protection tripped", Alert: true), Port(5).Note);

        state.Hubs[0].Ports[1].Mode = DeviceMode.PortDfu;
        Assert.Null(Port(2).Note);
        Assert.Equal("Port DFU", Port(2).State);
        state.Hubs[0].Ports[1].Mode = DeviceMode.Booted;
        state.Hubs[0].Ports[1].Status = new PortStatus.Idle();
        Assert.Null(Port(2).Note);
        state.Hubs[0].Ports[1].Status = new PortStatus.Restarting();
        Assert.Equal("Restarting", Port(2).Activity);
        state.Hubs[0].Ports[1].Status = new PortStatus.NotDfuPort();
        state.Hubs[0].Ports[1].Hint = Fixtures.Example.Devices()[12].Port.Hint;
        Assert.Equal("Not the DFU port", Port(2).Note?.Text);
    }

    [Fact]
    public void WorkWithoutProgressShowsAnIndeterminateMark()
    {
        var state = Fixtures.State;
        var port = state.Hubs[0].Ports[3];
        foreach (var (step, activity) in new[]
        {
            (JobKind.Revive, "Preparing Revive"),
            (JobKind.AdvanceSetup, "Advancing Setup"),
        })
        {
            port.Status = new PortStatus.Working(step);
            var device = state.Devices()[3];
            Assert.Equal(Mark.Progress(null), device.Mark);
            Assert.Null(device.Note);
            Assert.Equal(activity, device.Activity);
            Assert.Equal(activity, device.Summary);
        }
    }

    [Fact]
    public void TrayRowsStayOnOneLineAndKeepTheStatusSeparate()
    {
        var ports = Fixtures.Example.Devices();
        Assert.Equal("1  iPad\t42%", ports[0].TrayLabel);
        Assert.Equal("2  USB Keyboard", ports[1].TrayLabel);
        Assert.Equal("3  MacBook Air\t⚠", ports[2].TrayLabel);
        Assert.Equal("4  Apple Device\tⓘ", ports[3].TrayLabel);
        Assert.EndsWith("\t⟳", ports[5].TrayLabel);
        Assert.EndsWith("\t?", ports[8].TrayLabel);
        Assert.EndsWith("\t×", ports[9].TrayLabel);
        Assert.EndsWith("\t✓", Fixtures.State.Devices()[3].TrayLabel);
    }

    [Fact]
    public void OnlyTheLinkedCompletedRestoreShowsItsInstalledVersion()
    {
        var state = Fixtures.Example;
        var device = state.Devices()[0];
        var job = Assert.IsType<JobRecord>(device.Job);
        Assert.Equal(3UL, job.Id);
        var active = job.Operations[0];
        Assert.Equal(Mark.Progress(0.42), active.ActivityMark(job));
        Assert.Equal("42%", active.InspectorValue(job));
        var complete = new OperationSummary(JobKind.Restore, OperationState.Complete, "Complete");
        Assert.Null(complete.InspectorValue(job));
        job.Run.Steps[0].State = StepState.Complete;
        Assert.Equal("iPadOS 26.2", complete.InspectorValue(job));
        Assert.Null((complete with { Kind = JobKind.AdvanceSetup }).InspectorValue(job));
        device.Port.Job = 999;
        Assert.Null(state.Devices()[0].Job);
        Assert.Null(complete.InspectorValue(null));
    }

    [Fact]
    public void AnErrorCanStandAloneButUncertaintyStaysExplicit()
    {
        var job = Fixtures.Example.Jobs[7];
        Assert.Equal("Unconfirmed", job.Operations[0].InspectorValue(job));
        Assert.Null(job.Operations[1].InspectorValue(job));
        Assert.Equal("Invalid Profile (MCProfileErrorDomain 1000)", job.Operations[1].Detail);
    }

    [Fact]
    public void AStepDetailNamesItsSystemOrLanguage()
    {
        var steps = Fixtures.State.Jobs.Single(job => job.Port == 3).Run.Steps;
        Assert.Equal("iPadOS 27.2.1 (24B156)", steps[0].Detail());
        Assert.Contains("en-AU", steps[1].Detail());
    }

    [Fact]
    public void OnlyAnActiveRestoreReportsItsPercent()
    {
        var step = Fixtures.State.Jobs.Single(job => job.Port == 3).Run.Steps[0];
        Assert.Equal(43, step.ActiveRestoreProgress()?.Percent);
        step.State = StepState.Failed;
        Assert.Null(step.ActiveRestoreProgress());
        step.State = StepState.Complete;
        Assert.Null(step.ActiveRestoreProgress());
    }

    [Fact]
    public void OperationsKeepTheirOwnResults()
    {
        var jobs = Fixtures.Example.Jobs;
        Assert.Equal([OperationState.Complete, OperationState.Complete], jobs[5].Operations.Select(op => op.State));
        Assert.Equal([OperationState.Unconfirmed, OperationState.Failed], jobs[7].Operations.Select(op => op.State));
        Assert.Equal(jobs[6].Operations[0], jobs[7].Operations[1]);
        Assert.Equal(jobs[6].Operations[0], jobs[10].Operations[1]);
        Assert.Equal("Invalid Profile (MCProfileErrorDomain 1000)", jobs[6].Operations[0].Detail);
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
