import Foundation
@testable import Iasis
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
        state.hubs[0].ports[0].link = .usb2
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
        #expect(device.isApple && device.state == nil)
        #expect(DeviceActions([device]).restore != nil)
        state.hubs[0].ports[0].device = "iPad (A16)"
        state.hubs[0].ports[0].hint = nil
        #expect(state.devices[0].name == "iPad (A16)")
        #expect(state.devices[0].note == nil)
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

    @Test func identifiersReadAsAppleConfiguratorShowsThem() throws {
        var state = try Fixtures.state
        let mac = state.devices[1]
        #expect(mac.ecid == "0x100000A5150007")
        #expect(mac.port.model == "Mac17,3")
        #expect(mac.state == "DFU")
        for (mode, name) in [(AgentState.AppleMode.booted, "Booted"), (.restore, "Restore"), (.recovery, "Recovery"), (.kis, "Debug USB")] {
            state.hubs[0].ports[1].mode = mode
            #expect(state.devices[1].state == name)
        }
        state.hubs[0].ports[1].mode = .booted
        #expect(state.devices[1].note == nil)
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

    @Test func aPortSaysWhatItNeedsInWordsAndItsOperationInOneMark() throws {
        var state = try Fixtures.state
        let device = { (state: AgentState, port: Int) in state.devices[port - 1] }
        #expect(device(state, 1).note == nil && device(state, 1).mark == .none)
        #expect(device(state, 2).note == Note("DFU"))
        #expect(device(state, 3).note == nil)
        #expect(device(state, 3).mark == .progress(0.43))
        #expect(device(state, 3).activity == "Restoring 43%")
        #expect(device(state, 5).note == Note("Protection tripped", alert: true))
        state.hubs[0].ports[4].enabled = false
        #expect(device(state, 5).note == Note("Protection tripped", alert: true))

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

        state.hubs[0].ports[1].mode = nil
        #expect(device(state, 2).note == nil)
        state.hubs[0].ports[1].hint = .restarting
        #expect(device(state, 2).note == Note("Restarting"))
        state.hubs[0].ports[1].hint = .notDfuPort
        #expect(device(state, 2).note?.text == "Not the DFU Port")
    }

    @Test func onlyTheActiveRestoreReportsItsPercentAndActivity() throws {
        var state = try Fixtures.state
        var run = try #require(state.devices[2].port.run)
        #expect(run.steps.map(\.kind) == [.restore, .setRegion, .activate, .requestEnrollment])
        #expect(run.steps[0].detail == "iPadOS 27.2.1 (24B156)")
        #expect(run.steps[1].detail?.contains("en-AU") == true)
        #expect(run.steps[0].activeRestoreProgress?.percent == 43)
        #expect(run.steps[0].activeRestoreProgress?.activityCaption == "Sending filesystem")
        run.steps[0].progress?.name = "Sending Image"
        #expect(run.steps[0].activeRestoreProgress?.activityCaption == "Sending image")
        run.steps[0].state = .failed
        #expect(run.steps[0].activeRestoreProgress == nil)
        run.steps[0].state = .complete
        #expect(run.steps[0].activeRestoreProgress == nil)
        run.steps[1].state = .active
        state.hubs[0].ports[2].run = run
        #expect(state.devices[2].activity == "Setting Language and Region")
        #expect(state.devices[2].mark == .progress(nil))
        run.steps[1].state = .failed
        run.steps[1].error = "The device does not support this region."
        run.steps[2].state = .skipped
        run.steps[3].state = .skipped
        #expect(run.activity == "Set Region Failed")
        #expect(run.mark(waitingForImage: false) == .failed)

        run.steps = [.init(kind: .setRegion, state: .complete), .init(kind: .activate, state: .active)]
        #expect(run.activity == "Activating")
        run.steps = [.init(kind: .setRegion, state: .skipped), .init(kind: .activate, state: .skipped)]
        #expect(run.activity == nil && run.mark(waitingForImage: false) == .none)

        run.steps = [.init(kind: .requestEnrollment, state: .active)]
        state.hubs[0].ports[3].run = run
        state.hubs[0].ports[3].mode = .booted
        #expect(state.devices[3].activity == "Requesting Enrollment")
        run.steps[0].state = .complete
        #expect(run.activity == nil)
        run.steps[0].state = .unconfirmed
        #expect(run.activity == "Request Enrollment Unconfirmed")
        run.steps = [.init(kind: .setRegion, state: .complete), .init(kind: .requestEnrollment, state: .onDevice, error: "Sign in to continue enrollment.")]
        #expect(!run.inProgress)
        #expect(run.mark(waitingForImage: false) == .none)
        state.hubs[0].ports[3].run = run
        state.hubs[0].ports[3].hint = .continueOnDevice
        #expect(state.devices[3].note == Note("Continue on Device", detail: "Sign in to continue enrollment."))
    }

    @Test func downloadsCountTheDevicesWaitingForThatImage() throws {
        var state = try Fixtures.state
        state.hubs[0].ports[2].awaiting = state.images.fetch?.id
        state.hubs[0].ports[2].hint = .waitingForImage
        #expect(state.devices[2].mark == .progress(nil))
        #expect(state.devices[2].note?.text == "Waiting for Image")
        #expect(state.waitingForDownload == 1)
        state.hubs[0].ports[3].awaiting = state.images.fetch?.id
        state.hubs[0].ports[4].awaiting = "UniversalMac_27.2.1_26B131_Restore.ipsw"
        #expect(state.waitingForDownload == 2)
    }

    @Test func theSelectionEstimatesTheLastActiveRestore() throws {
        var state = try Fixtures.state
        state.hubs[0].ports[2].run?.steps[0].estimatedCompletionAt = Date(timeIntervalSince1970: 1000)
        state.hubs[0].ports[3].run?.steps[0].kind = .revive
        state.hubs[0].ports[3].run?.steps[0].state = .active
        state.hubs[0].ports[3].run?.steps[0].estimatedCompletionAt = Date(timeIntervalSince1970: 1090)
        let estimate = try #require(ActiveRestores(devices: state.devices).estimate)
        #expect(estimate.minutesRemaining(at: Date(timeIntervalSince1970: 935)) == 3)
        #expect(estimate.minutesRemaining(at: Date(timeIntervalSince1970: 999)) == 2)
        #expect(estimate.minutesRemaining(at: Date(timeIntervalSince1970: 1000)) == nil)

        for phase: AgentState.RestorePhase in [.preparing, .running] {
            state.hubs[0].ports[1].job = .init(operation: .restore, phase: phase)
            #expect(ActiveRestores(devices: state.devices).estimate == nil)
        }
        state.hubs[0].ports[1].job = nil
        state.hubs[0].ports[2].awaiting = "image"
        #expect(ActiveRestores(devices: state.devices).estimate == nil)
        state.hubs[0].ports[2].awaiting = nil
        state.hubs[0].ports[2].run?.steps[0].progress = nil
        #expect(ActiveRestores(devices: state.devices).estimate?.minutesRemaining(at: Date(timeIntervalSince1970: 935)) == 3)
        state.hubs[0].ports[2].run?.steps[0].state = .complete
        state.hubs[0].ports[2].run?.steps[1].state = .active
        let remaining = try #require(ActiveRestores(devices: state.devices).estimate)
        #expect(remaining.minutesRemaining(at: Date(timeIntervalSince1970: 1030)) == 1)
        #expect(remaining.minutesRemaining(at: Date(timeIntervalSince1970: 1031)) == 0)
        #expect(remaining.minutesRemaining(at: Date(timeIntervalSince1970: 1090)) == nil)
        state.hubs[0].ports[3].run?.steps[0].estimatedCompletionAt = nil
        #expect(ActiveRestores(devices: state.devices).estimate == nil)
        state.hubs[0].ports[3].run?.steps[0].estimatedCompletionAt = Date(timeIntervalSince1970: 1090)
        state.hubs[0].ports[3].run?.steps[0].state = .failed
        #expect(ActiveRestores(devices: state.devices).estimate == nil)
    }

    @Test func theWindowFollowsRestoresAsTheyJoinAndLeaveAcrossHubs() throws {
        var state = try Fixtures.state
        let now = Date(timeIntervalSince1970: 900)
        let first = Date(timeIntervalSince1970: 1000)
        state.hubs[0].ports[2].run?.steps[0].estimatedCompletionAt = Date(timeIntervalSince1970: 1000)
        let restores = { (state: AgentState) in ActiveRestores(devices: state.devices) }
        #expect(restores(state).count == 1)
        #expect(restores(state).estimate?.minutesRemaining(at: now) == 2)

        var cart = state.hubs[0]
        cart.serial = "80000000a515000f"
        cart.ports = [cart.ports[2]]
        cart.ports[0].run?.steps[0].kind = .revive
        cart.ports[0].run?.steps[0].estimatedCompletionAt = nil
        state.hubs.append(cart)
        #expect(restores(state).count == 2)
        #expect(restores(state).estimate == nil)
        state.hubs[1].ports[0].run?.steps[0].estimatedCompletionAt = Date(timeIntervalSince1970: 1090)
        #expect(restores(state).estimate?.minutesRemaining(at: now) == 3)
        #expect(restores(state).estimate?.minutesRemaining(at: first) == nil)
        #expect(restores(state).count == 2)
        #expect(state.devices[2].activity == "Restoring 43%")

        state.hubs[0].ports[2].run?.steps[0].state = .complete
        state.hubs[0].ports[2].run?.steps[1].state = .active
        #expect(restores(state).count == 1)
        #expect(restores(state).estimate?.minutesRemaining(at: first) == 2)
        state.hubs[1].ports[0].run?.steps[0].state = .unconfirmed
        #expect(restores(state).count == 0)
        #expect(restores(state).estimate == nil)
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
        #expect(confirmation.choices.map(\.title) == ["Restore"])
        #expect(confirmation.message == "This erases all data and can't be undone.")

        planned[0].offer = .init(latest: newest, held: older)
        confirmation = RestoreConfirmation(planned: planned)
        #expect(confirmation.choices == [
            .init(title: "Restore with Latest Signed Releases", latest: true),
            .init(title: "Prefer Local Images and Restore", latest: false),
        ])
        #expect(confirmation.message == "This erases all data and can't be undone.")
        // Numeric build ordering matters when the OS versions match.
        #expect(AgentState.Offer(latest: release("27.2.1", "26B131"), held: release("27.2.1", "26B99")).newer != nil)
        #expect(AgentState.Offer(latest: older, held: newest).newer == nil)

        planned[0].offer = .init(problem: "no route")
        confirmation = RestoreConfirmation(planned: planned)
        #expect(confirmation.choices.map(\.title) == ["Restore"])
        #expect(confirmation.ecids == ["00100000a5150007", "00020000a5150009"])
        let partial = RestoreConfirmation(planned: [planned[0]], deviceName: "MacBook Air")
        #expect(partial.title == "Restore “MacBook Air” to factory settings?")
        #expect(partial.ecids == ["00100000a5150007"])
        #expect(RestoreConfirmation(planned: []).choices.isEmpty)
    }

    @Test func preparationAndEraseOutcomesRemainDistinctFromInstallation() {
        var run = AgentState.OperationRun(steps: [.init(kind: .restore, state: .active)])
        #expect(run.activity == "Preparing to Restore")
        #expect(run.mark(waitingForImage: false) == .progress(nil))
        run.steps[0].state = .notStarted
        #expect(run.activity == "Restore Did Not Start")
        #expect(run.mark(waitingForImage: false) == .failed)
        run.steps[0].state = .complete
        run.steps[0].erase = .init(status: .failed, evidence: "Failed")
        #expect(run.activity == "Erase Failed")
        #expect(run.mark(waitingForImage: false) == .failed)
        run.steps[0].erase = .init(status: .unconfirmed)
        #expect(run.mark(waitingForImage: false) == .none)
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

    @Test func advanceSetupIsOfferedForTheStepsTheSettingsRequest() throws {
        var state = try Fixtures.state
        let setup = { SetupOptions(language: "en-AU", locale: "en_AU", enroll: $0) }
        let offered = { (ports: [Int], enroll: Bool) in
            let devices = state.devices.filter { ports.contains($0.port.number) }
            return DeviceActions(devices, setup: setup(enroll)).advanceSetup.flatMap(\.targets).map(\.port)
        }
        state.hubs[0].ports[1].advanceSetup = [.requestEnrollment]
        #expect(offered([2], false).isEmpty)
        #expect(offered([2], true) == [2])

        // A selection can include devices that need nothing.
        state.hubs[0].ports[3].advanceSetup = [.activate, .requestEnrollment]
        #expect(offered([2, 4], false) == [4])
        #expect(offered([2, 4], true) == [2, 4])
        state.hubs[0].ports[3].advanceSetup = []
        #expect(offered([2, 4], false).isEmpty)
        #expect(offered([2, 4], true) == [2])

        // A device that can't take Advance Setup withholds it.
        state.hubs[0].ports[3].advanceSetup = nil
        #expect(offered([2, 4], true).isEmpty)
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
