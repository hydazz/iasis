import Foundation
import Testing

struct DeviceTests {
    @Test func internetSharingFollowsTheActivePortOnItsHub() throws {
        var state = try Fixtures.state
        var other = state.hubs[0]
        other.serial = "80000000a515000f"
        state.hubs.append(other)

        #expect(state.devices.filter(\.sharesInternet).map(\.id) == [
            Device.ID(hub: "a0000000a5150010", port: 3),
        ])
        #expect(state.devices[3].sharing?.problem == "Cannot open USB interface")
        #expect(state.devices[8].sharing?.problem == nil)
        state.sharing.ports = []
        #expect(state.devices.filter(\.sharesInternet).isEmpty)
    }

    @Test func everyPortIsARowThatKeepsItsPlace() throws {
        var state = try Fixtures.state
        let devices = state.devices
        #expect(devices.map(\.port.number) == [1, 2, 3, 4, 5])
        #expect(devices.map(\.name) == ["Empty", "MacBook Air (13-inch, M5)", "iPad", "Unknown Device", "Unknown Device"])
        #expect(devices[1].symbol == "laptopcomputer")
        #expect(devices[0].symbol == nil)

        state.hubs[0].ports[2].run?.steps[0].progress?.percent = 44
        state.hubs[0].ports[3].generation += 1
        state.hubs[0].ports[3].ecid = "0000000000001234"
        #expect(state.devices.map(\.id) == devices.map(\.id))

        state.hubs[0].ports[0].enabled = false
        #expect(state.devices[0].name == "Off")
    }

    @Test func aPeripheralWithNoAppleModeIsAnOrdinaryDevice() throws {
        var state = try Fixtures.state
        state.hubs[0].ports[0].occupied = true
        state.hubs[0].ports[0].hint = .identifying
        #expect(state.devices[0].name == "Identifying…")
        #expect(state.devices[0].note == nil)
        state.hubs[0].ports[0].hint = nil
        #expect(state.devices[0].name == "Unknown Device")
        state.hubs[0].ports[0].device = "USB JTAG/serial debug unit"
        #expect(state.devices[0].name == "USB JTAG/serial debug unit")
        #expect(state.devices[0].note == nil && state.devices[0].mark == .none)
        #expect(!state.devices[0].isApple)
    }

    @Test func waitingForUSBShowsTheHintAndKeepsRestoreAvailable() throws {
        var state = try Fixtures.state
        var port = state.hubs[0].ports[0]
        port.occupied = true
        port.device = "Apple Device"
        port.usb = .absent
        port.hint = .unlock
        port.dfu = true
        port.restore = true
        state.hubs[0].ports[0] = port
        let device = state.devices[0]
        #expect(device.name == "Apple Device")
        #expect(device.note == Note("Unlock to Identify Device"))
        #expect(device.menuSubtitle == "Unlock to Identify Device")
        #expect(DeviceActions([device]).restore != nil)
    }

    @Test func aSilentAppleDeviceIsAppleWhateverItsHint() throws {
        var state = try Fixtures.state
        var port = state.hubs[0].ports[0]
        port.occupied = true
        port.device = "Apple Device"
        port.usb = .absent
        for hint in [nil, .unlock, .notDfuPort, .enteringDfu] as [AgentState.Hint?] {
            port.hint = hint
            state.hubs[0].ports[0] = port
            #expect(state.devices[0].isApple)
        }
    }

    @Test func aRestartingDeviceKeepsItsNameAndSaysSo() throws {
        var state = try Fixtures.state
        var port = state.hubs[0].ports[3]
        port.device = "MacBook Neo"
        port.hint = .restarting
        port.dfu = false
        port.reboot = false
        port.restore = false
        for occupied in [false, true] {
            port.occupied = occupied
            state.hubs[0].ports[3] = port
            let device = state.devices[3]
            #expect(device.name == "MacBook Neo")
            #expect(device.symbol == "laptopcomputer")
            #expect(device.note == Note("Restarting"))
            #expect(device.mark == .none)
            #expect(device.isPresent && device.appearsInStatusMenu)
            #expect(DeviceActions([device]).restore == nil)
        }
        port.device = nil
        port.occupied = false
        port.hint = nil
        state.hubs[0].ports[3] = port
        #expect(state.devices[3].name == "Empty" && !state.devices[3].isPresent)
    }

    @Test func theEcidReadsAsAppleConfiguratorShowsIt() throws {
        #expect(try Fixtures.state.devices[1].ecid == "0x100000A5150007")
    }

    @Test func precisePowerReadingsDistinguishAnAllowanceFromAContract() {
        let usb = AgentState.PortPower(source: .usb, millivolts: 5000, milliamps: 900)
        #expect(usb.reading == "USB 5 V 900 mA (4.5 W)")
        var pd = AgentState.PortPower(source: .pd, millivolts: 20000, milliamps: 780)
        #expect(pd.reading == "20 V 780 mA (15.6 W)")
        pd.milliamps = 2250
        #expect(pd.reading == "20 V 2.25 A (45 W)")
        pd.milliamps = 0
        #expect(pd.reading == "20 V 0 A (0 W)")
    }

    @Test func aPortSaysWhatItNeedsInWords() throws {
        var state = try Fixtures.state
        let device = { (state: AgentState, port: Int) in state.devices[port - 1] }
        #expect(device(state, 1).note == nil)
        #expect(device(state, 2).note == Note("DFU"))
        #expect(device(state, 3).note == nil)
        #expect(device(state, 5).note == Note("Protection tripped", alert: true))
        state.hubs[0].ports[4].enabled = false
        #expect(device(state, 5).note == Note("Protection tripped", alert: true))

        state.hubs[0].ports[1].mode = .booted
        #expect(device(state, 2).note == nil)
        state.hubs[0].ports[1].mode = nil
        state.hubs[0].ports[1].hint = .restarting
        #expect(device(state, 2).note == Note("Restarting"))
        state.hubs[0].ports[1].hint = .notDfuPort
        #expect(device(state, 2).note?.text == "Not the DFU Port")

        state.hubs[0].ports[3].run = .init(steps: [.init(kind: .requestEnrollment, state: .onDevice, error: "Sign in to continue enrollment.")])
        state.hubs[0].ports[3].hint = .continueOnDevice
        #expect(device(state, 4).note == Note("Continue on Device", detail: "Sign in to continue enrollment."))
    }

    @Test func aPortShowsItsOperationInOneMark() throws {
        var state = try Fixtures.state
        let device = { (state: AgentState, port: Int) in state.devices[port - 1] }
        #expect(device(state, 1).mark == .none)
        #expect(device(state, 3).mark == .progress(0.43))
        #expect(device(state, 3).activity == "Restoring 43%")

        #expect(device(state, 4).mark == .none)
        state.hubs[0].ports[3].run?.steps[0].state = .failed
        #expect(device(state, 4).mark == .failed)
        #expect(device(state, 4).activity == "Restore Failed")
        state.hubs[0].ports[3].run?.steps[0].state = .unconfirmed
        #expect(device(state, 4).mark == .unconfirmed)
        state.hubs[0].ports[3].run = nil
        #expect(device(state, 4).mark == .none)
        state.hubs[0].ports[3].job = .init(operation: .revive, phase: .running)
        #expect(device(state, 4).mark == .progress(nil))
        #expect(device(state, 4).activity == "Reviving")
    }

    @Test func aStepDetailNamesItsSystemOrLanguage() throws {
        let steps = try #require(Fixtures.state.devices[2].port.run?.steps)
        #expect(steps[0].detail == "iPadOS 27.2.1 (24B156)")
        #expect(steps[1].detail?.contains("en-AU") == true)
    }

    @Test func onlyAnActiveRestoreReportsItsPercent() throws {
        var step = try #require(Fixtures.state.devices[2].port.run?.steps[0])
        #expect(step.activeRestoreProgress?.percent == 43)
        #expect(step.activeRestoreProgress?.activityCaption == "Sending filesystem")
        step.progress?.name = "Sending Image"
        #expect(step.activeRestoreProgress?.activityCaption == "Sending image")
        step.state = .failed
        #expect(step.activeRestoreProgress == nil)
        step.state = .complete
        #expect(step.activeRestoreProgress == nil)
    }

    typealias Step = AgentState.OperationStep

    @Test(arguments: [
        ([Step(kind: .restore, state: .active)], "Preparing to Restore" as String?, Mark.progress(nil)),
        ([Step(kind: .restore, state: .notStarted)], "Restore Did Not Start", .failed),
        ([Step(kind: .restore, state: .complete, erase: .init(status: .failed, evidence: "Failed"))], "Erase Failed", .failed),
        ([Step(kind: .restore, state: .complete, erase: .init(status: .unconfirmed))], nil, .none),
        ([Step(kind: .restore, state: .complete), Step(kind: .setRegion, state: .active)], "Setting Language and Region", .progress(nil)),
        (
            [
                Step(kind: .restore, state: .complete),
                Step(kind: .setRegion, state: .failed),
                Step(kind: .activate, state: .skipped),
                Step(kind: .requestEnrollment, state: .skipped),
            ],
            "Set Region Failed",
            .failed
        ),
        ([Step(kind: .setRegion, state: .complete), Step(kind: .activate, state: .active)], "Activating", .progress(nil)),
        ([Step(kind: .setRegion, state: .skipped), Step(kind: .activate, state: .skipped)], nil, .none),
        ([Step(kind: .requestEnrollment, state: .active)], "Requesting Enrollment", .progress(nil)),
        ([Step(kind: .requestEnrollment, state: .complete)], nil, .none),
        ([Step(kind: .requestEnrollment, state: .unconfirmed)], "Request Enrollment Unconfirmed", .unconfirmed),
        ([Step(kind: .setRegion, state: .complete), Step(kind: .requestEnrollment, state: .onDevice)], nil, .none),
    ])
    func aRunReportsItsActivityAndMark(steps: [Step], activity: String?, mark: Mark) {
        let run = AgentState.OperationRun(steps: steps)
        #expect(run.activity == activity)
        #expect(run.mark(waitingForImage: false) == mark)
    }

    @Test func aFinishedJobNamesItsResultAndWhatFollowedIt() {
        var job = AgentState.RecordedJob(id: 1, hub: "a0e0", port: 2, run: .init(steps: [
            .init(kind: .restore, state: .complete),
            .init(kind: .setRegion, state: .failed),
        ]))
        #expect(job.result == "Restored")
        #expect(job.followUp == "Set Region Failed")

        job.run.steps = [job.run.steps[0]]
        job.run.steps[0].erase = .init(status: .failed)
        #expect(job.result == "Restored")
        #expect(job.followUp == "Erase Failed")
        job.run.steps[0].erase = .init(status: .unconfirmed)
        #expect(job.followUp == "No Erase Checkpoint Reported")
    }

    @Test func aPortWaitingForADownloadSaysSo() throws {
        var state = try Fixtures.state
        state.hubs[0].ports[2].awaiting = state.images.fetch?.id
        state.hubs[0].ports[2].hint = .waitingForImage
        #expect(state.devices[2].mark == .progress(nil))
        #expect(state.devices[2].note?.text == "Waiting for Image")
    }

    @Test func theEstimateCoversEveryActiveRestoreOrNone() throws {
        var state = try Fixtures.state
        let at = { (seconds: TimeInterval) in Date(timeIntervalSince1970: seconds) }
        let restores = { ActiveRestores(devices: state.devices) }
        state.hubs[0].ports[2].run?.steps[0].estimatedCompletionAt = at(1000)
        #expect(restores().count == 1)
        #expect(restores().estimate?.secondsRemaining(at: at(900)) == 100)

        state.hubs[0].ports[3].run?.steps[0].kind = .revive
        state.hubs[0].ports[3].run?.steps[0].state = .active
        #expect(restores().count == 2)
        #expect(restores().estimate == nil)
        state.hubs[0].ports[3].run?.steps[0].estimatedCompletionAt = at(1090)
        let estimate = try #require(restores().estimate)
        #expect(estimate.secondsRemaining(at: at(935)) == 155)
        #expect(estimate.secondsRemaining(at: at(999)) == 91)
        #expect(estimate.secondsRemaining(at: at(1000)) == nil)

        for phase: AgentState.RestorePhase in [.preparing, .running] {
            state.hubs[0].ports[1].job = .init(operation: .restore, phase: phase)
            #expect(restores().count == 3)
            #expect(restores().estimate == nil)
        }
        state.hubs[0].ports[1].job = nil
        state.hubs[0].ports[2].awaiting = "image"
        #expect(restores().estimate == nil)
        state.hubs[0].ports[2].awaiting = nil
        state.hubs[0].ports[2].run?.steps[0].progress = nil
        #expect(restores().estimate?.secondsRemaining(at: at(935)) == 155)

        state.hubs[0].ports[2].run?.steps[0].state = .complete
        state.hubs[0].ports[2].run?.steps[1].state = .active
        #expect(restores().count == 1)
        let remaining = try #require(restores().estimate)
        #expect(remaining.secondsRemaining(at: at(1030)) == 60)
        #expect(remaining.remaining(at: at(1031)) == "Less than a minute remaining")
        #expect(remaining.remaining(at: at(1090)) == nil)
        state.hubs[0].ports[3].run?.steps[0].estimatedCompletionAt = nil
        #expect(restores().estimate == nil)
        state.hubs[0].ports[3].run?.steps[0].estimatedCompletionAt = at(1090)
        state.hubs[0].ports[3].run?.steps[0].state = .failed
        #expect(restores().count == 0)
        #expect(restores().estimate == nil)
    }

    @Test func anActiveRunStaysWithTheDeviceTheAgentHolds() throws {
        var state = try Fixtures.state
        state.hubs[0].ports[2].occupied = false
        state.hubs[0].ports[2].job = nil
        let away = state.devices[2]
        #expect(away.name == "iPad" && away.isPresent)
        #expect(away.activity == "Restoring 43%")
        #expect(away.mark == .progress(0.43))
    }

    @Test func menuActionsFollowARestartButNeverAReplacement() throws {
        var state = try Fixtures.state
        let shown = state.devices[1]
        state.hubs[0].ports[1].generation += 1
        #expect(shown.attachment(state.devices[1]) != nil)
        state.hubs[0].session = 78
        #expect(shown.attachment(state.devices[1]) == nil)
        state.hubs[0].session = shown.session
        state.hubs[0].ports[1].ecid = "0000000000001234"
        #expect(shown.attachment(state.devices[1]) == nil)
        state.hubs[0].ports[1].ecid = nil
        let unidentified = state.devices[1]
        state.hubs[0].ports[1].generation += 1
        #expect(unidentified.attachment(state.devices[1]) == nil)
    }

    @Test func aRestorePinsEveryAttachmentAcrossHubs() throws {
        var state = try Fixtures.state
        state.hubs[0].ports[1].restore = true
        var other = state.hubs[0]
        other.serial = "80000000a515000f"
        other.name = "Cart"
        other.session = 9
        state.hubs.append(other)

        let chosen = state.devices.filter { [2, 4].contains($0.port.number) }
        let actions = DeviceActions(chosen)
        let confirmation = try #require(actions.restore)
        let targets = [
            RestoreTarget(port: 2, generation: 2, ecid: "00100000a5150007"),
            RestoreTarget(port: 4, generation: 4, ecid: "00020000a5150009"),
        ]
        let hubs = [
            RestoreSelection(hub: "a0000000a5150010", session: 77, targets: targets),
            RestoreSelection(hub: "80000000a515000f", session: 9, targets: targets),
        ]
        #expect(confirmation == hubs)

        #expect(DeviceActions(state.devices.filter { [3, 4].contains($0.port.number) }).restore == nil)
        state.hubs[1].session = nil
        #expect(DeviceActions(state.devices.filter { [2, 4].contains($0.port.number) }).restore == nil)
    }

    @Test func aRestoreAsksWhichImageOnlyWhenTheStoreHasAnOlderOne() {
        let hub = "a0000000a5150010"
        let release = { (version: String, build: String) in
            AgentState.Release(os: "macOS", version: version, build: build, bytes: 25_600_000_000)
        }
        let newest = release("27.2.1", "26B131")
        let older = release("26.6", "25G80")

        var planned: [AgentState.Planned] = [
            .init(hub: hub, port: 2, ecid: "00100000a5150007", offer: .init(latest: newest, held: newest)),
            .init(hub: hub, port: 4, ecid: "00020000a5150009", offer: .init(latest: newest)),
        ]
        var confirmation = RestoreConfirmation(planned: planned)
        #expect(confirmation.choices.map(\.latest) == [false])

        planned[0].offer = .init(latest: newest, held: older)
        confirmation = RestoreConfirmation(planned: planned)
        #expect(confirmation.choices.map(\.latest) == [true, false])
        // Numeric build ordering matters when the OS versions match.
        #expect(AgentState.Offer(latest: release("27.2.1", "26B131"), held: release("27.2.1", "26B99")).newer != nil)
        #expect(AgentState.Offer(latest: older, held: newest).newer == nil)

        planned[0].offer = .init(problem: "no route")
        confirmation = RestoreConfirmation(planned: planned)
        #expect(confirmation.choices.map(\.latest) == [false])
        #expect(confirmation.ecids == ["00100000a5150007", "00020000a5150009"])
        #expect(confirmation.title == "Restore 2 devices to factory settings?")
        planned[0].device = "MacBook Air (13-inch, M5)"
        let one = RestoreConfirmation(planned: [planned[0]])
        #expect(one.title == "Restore “MacBook Air” to factory settings?")
        #expect(one.ecids == ["00100000a5150007"])
        #expect(RestoreConfirmation(planned: [planned[1]]).title == "Restore this device to factory settings?")
    }

    @Test func actionsRequireEverySelectedDevice() throws {
        var state = try Fixtures.state
        let hub = "a0000000a5150010"
        let all = DeviceActions(state.devices)
        let mac = RestoreTarget(port: 2, generation: 2, ecid: "00100000a5150007")
        let other = RestoreTarget(port: 4, generation: 4, ecid: "00020000a5150009")
        #expect(all.dfu.isEmpty)
        #expect(all.restart.isEmpty)
        #expect(all.restore == nil)
        let pair = DeviceActions([state.devices[1], state.devices[3]])
        #expect(pair.dfu == [.dfu(hubs: [RestoreSelection(hub: hub, session: 77, targets: [other])])])
        #expect(pair.restart == [.reboot(hubs: [RestoreSelection(hub: hub, session: 77, targets: [mac, other])])])
        #expect(DeviceActions([state.devices[3]]).dfu == [.dfu(hubs: [RestoreSelection(hub: hub, session: 77, targets: [other])])])

        state.hubs[0].ports[1].restore = true
        let one = DeviceActions([state.devices[1]])
        #expect(one.restore == [RestoreSelection(hub: hub, session: 77, targets: [mac])])
    }

    @Test func advanceSetupLeavesOutDevicesWithNothingLeftToSetUp() throws {
        var state = try Fixtures.state
        let offered = { (ports: [Int]) in
            let devices = state.devices.filter { ports.contains($0.port.number) }
            return DeviceActions(devices).advanceSetup.flatMap { request in
                guard case let .advanceSetup(hubs) = request else { return [Int]() }
                return hubs.flatMap(\.targets).map(\.port)
            }
        }
        state.hubs[0].ports[1].advanceSetup = [.requestEnrollment]
        state.hubs[0].ports[3].advanceSetup = []
        #expect(offered([2, 4]) == [2])
        #expect(offered([4]).isEmpty)

        // A device that can't take Advance Setup withholds it.
        state.hubs[0].ports[3].advanceSetup = nil
        #expect(offered([2, 4]).isEmpty)
    }

    @Test func hubsWithOneNameAreToldApart() throws {
        var state = try Fixtures.state
        var other = state.hubs[0]
        other.serial = "80000000a515000f"
        other.name = other.name.uppercased()
        state.hubs.append(other)
        #expect(state.hubDevices.map(\.title) == ["Repair Bench · 0010", "REPAIR BENCH · 000f"])
    }
}
