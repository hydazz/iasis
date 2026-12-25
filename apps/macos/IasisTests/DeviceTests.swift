import Foundation
import Testing

struct DeviceTests {
    @Test func liveVoltageClearsAStaleValueAndResubscribes() async throws {
        let failed = AsyncThrowingStream.makeStream(of: Timeline.self)
        failed.continuation.yield(.init(averageMv: 5043, samples: []))
        failed.continuation.finish(throwing: AgentError.unavailable)
        let live = AsyncThrowingStream.makeStream(of: Timeline.self)
        // Voltage noise can wait a second. Losing the reading and getting it back cannot.
        for value in [5100, 5103, 5099] {
            live.continuation.yield(.init(averageMv: value, samples: []))
        }
        let contract = Timeline.Event(label: "15 V 3 A contract", contractMv: 15000, fault: false, observed: false)
        let fault = Timeline.Event(label: "Overcurrent", contractMv: nil, fault: true, observed: true)
        live.continuation.yield(.init(averageMv: 14880, samples: [.init(ms: 10, mv: 14880, events: [contract])]))
        live.continuation.yield(.init(averageMv: 501, samples: [.init(ms: 20, mv: 501, events: [fault])]))
        live.continuation.yield(.init(averageMv: nil, samples: []))
        live.continuation.yield(.init(averageMv: 9014, samples: []))
        var attempts = 0
        var readings: [Int?] = []
        let reader = Task {
            await VoltageRow.watch {
                attempts += 1
                return attempts == 1 ? failed.stream : live.stream
            } update: { readings.append($0) }
        }
        try await waitUntil { readings.last == 9014 }
        reader.cancel()
        await reader.value
        #expect(attempts == 2)
        #expect(readings == [5043, nil, 5100, 14880, 501, nil, 9014])
    }

    @Test func aRecordingExportsMoreThanThePlotShows() {
        var recording = Recording()
        recording.append(.init(averageMv: 5001, samples: [.init(ms: 1_800_000_000_500, mv: 5001, events: nil)]))
        recording.append(.init(averageMv: 9014, samples: [
            .init(ms: 1_800_000_000_501, mv: nil, events: nil),
            .init(ms: 1_800_000_010_510, mv: 9014, events: [
                .init(label: "9 V 3 A contract", contractMv: 9000, fault: false, observed: false),
                .init(label: "USB 2 enumerated", contractMv: nil, fault: false, observed: true),
            ]),
        ]))
        #expect(recording.latest(seconds: 10).count == 1)
        #expect(recording.csv == """
        time,mv,event
        2027-01-15T08:00:00.500Z,5001,
        2027-01-15T08:00:00.501Z,,
        2027-01-15T08:00:10.510Z,9014,"9 V 3 A contract / USB 2 enumerated"

        """)
    }

    @Test func precisePowerReadingsDistinguishAnAllowanceFromAContract() {
        let typeC = AgentState.PortPower(agreement: .typeC, millivolts: 5000, milliamps: 900)
        #expect(typeC.reading == "USB-C 5 V 900 mA (4.5 W)")
        var pd = AgentState.PortPower(agreement: .pd, millivolts: 20000, milliamps: 780)
        #expect(pd.reading == "20 V 780 mA (15.6 W)")
        pd.milliamps = 2250
        #expect(pd.reading == "20 V 2.25 A (45 W)")
        pd.milliamps = 0
        #expect(pd.reading == "20 V 0 A (0 W)")
        let supply = AgentState.PortPower(agreement: .supply, millivolts: 12000, milliamps: 500)
        #expect(supply.reading == "12 V / 500 mA limit")
    }

    @Test func aSupplyNamesItsPort() throws {
        var state = try Fixtures.state
        state.hubs[0].ports[0].occupied = true
        state.hubs[0].ports[0].powerPolicy = .init(mode: .supply, millivolts: 12000, milliamps: 1500)
        #expect(state.devices[0].name == "Power Supply")
        #expect(state.devices[0].port.powerPolicy.title == "12 V 1.5 A")
        state.hubs[0].ports[0].enabled = false
        let device = state.devices[0]
        let supply = AgentState.SupplyProfile(millivolts: 12000, milliamps: 1500)
        #expect([device].powerRequests(on: true) == [.power(hub: device.serial, port: 1, on: true, supply: supply)])
    }

    @Test func thePortCanStayOnHostPowerWhenTheHubUsesPDIn() throws {
        var state = try Fixtures.state
        #expect(state.hubs[0].supply.title == "PD IN")
        state.hubs[0].ports[0].feed = .host
        #expect(state.devices[0].powerSource == "Host · 5 V shared")
        #expect(state.devices[1].powerSource == "PD IN")
    }

    @Test func aSupplyDescribesVoltageWithoutInferringCurrent() throws {
        var state = try Fixtures.state
        let readings: [(AgentState.SupplyVoltage, String)] = [
            (.atSetpoint, "At setpoint"), (.below, "Below setpoint"), (.above, "Above setpoint"), (.unavailable, "Unavailable"),
        ]
        for (voltage, label) in readings {
            state.hubs[0].ports[0].status = .supplying(voltage: voltage)
            #expect(state.devices[0].output == label)
        }
    }

    @Test func aSupplyEditDistinguishesSavingFromEnabling() throws {
        var state = try Fixtures.state
        let saved = PowerPolicy(mode: .supply, millivolts: 20000, milliamps: 1000)
        state.hubs[0].ports[0].enabled = false
        state.hubs[0].ports[0].powerPolicy = saved
        let off = state.devices[0]
        #expect(off.powerSource == "Off · 20 V / 1 A saved")
        #expect([off].powerOnTitle == "Turn Power On (20 V)")
        var edit = PowerPolicyEdit(saved)
        edit.volts = scaled(9010, by: 1000)
        #expect(edit.policy == nil)
        edit.volts = "9"
        let policy = try #require(edit.policy)
        #expect(policy == .init(mode: .supply, millivolts: 9000, milliamps: 1000))
        #expect([off].supplyAction(policy) == "Save 9 V for Port 1")
        #expect([state.devices[1]].supplyAction(policy) == "Apply 9 V to Port 2")
        #expect([off, state.devices[1]].supplyAction(policy) == "Apply 9 V to 2 Ports")
        state.hubs[0].ports[4].powerPolicy = saved
        #expect([state.devices[4]].powerOnTitle == "Retry Power (20 V)")
        state.hubs[0].ports[1].powerPolicy = policy
        #expect([off, state.devices[1]].powerOnTitle == "Turn Power On (20 V)")
        state.hubs[0].ports[1].enabled = false
        #expect([off, state.devices[1]].powerOnTitle == "Turn Power On (9 V, 20 V)")
        state.hubs[0].ports[1].powerPolicy = .init(mode: .automatic)
        #expect([off, state.devices[1]].powerOnTitle == "Turn Power On (USB, 20 V)")
        #expect([state.devices[1]].powerOnTitle == "Turn Power On")
    }

    /// The port's status names the operation whose result the row shows.
    @Test func restoredDeviceStillShowsFailedSetup() throws {
        var state = try Fixtures.state
        let port = 3
        state.hubs[0].ports[port].status = .finished(.advanceSetup)
        state.hubs[0].ports[port].operations = [
            .init(kind: .restore, state: .complete, status: "Complete"),
            .init(kind: .advanceSetup, state: .failed, status: "Failed", detail: "Invalid Profile (MCProfileErrorDomain 1000)"),
        ]
        #expect(state.devices[port].mark == .failed)
        #expect(state.devices[port].activity == "Advance Setup failed")

        state.hubs[0].ports[port].status = .finished(.restore)
        state.hubs[0].ports[port].operations = [
            .init(kind: .restore, state: .unconfirmed, status: "Unconfirmed", detail: "Installation complete. Erase not confirmed."),
            .init(kind: .advanceSetup, state: .complete, status: "Complete"),
        ]
        #expect(state.devices[port].mark == .unconfirmed)
    }

    @Test func aLivePromptTakesPrecedenceOverProgress() throws {
        var state = try Fixtures.state
        let instruction = "Unlock the iPad"
        state.hubs[0].ports[2].operations = [.init(kind: .restore, state: .intervention, status: "Waiting", detail: instruction)]
        let device = state.devices[2]
        #expect(device.activity == instruction)
        #expect(device.mark == .intervention)
    }

    @Test func theEstimateCoversEveryActiveRestoreOrNone() throws {
        var state = try Fixtures.state
        let at = { (seconds: TimeInterval) in Date(timeIntervalSince1970: seconds) }
        let restores = { ActiveRestores(devices: state.devices) }
        state.hubs[0].ports[2].status = .working(kind: .restore, percent: 43, finishAt: at(1000))
        #expect(restores().count == 1)
        #expect(restores().estimate?.secondsRemaining(at: at(900)) == 100)

        state.hubs[0].ports[3].status = .working(kind: .revive, percent: nil, finishAt: nil)
        #expect(restores().count == 1)
        state.hubs[0].ports[3].status = .working(kind: .revive, percent: 0, finishAt: nil)
        #expect(restores().count == 2)
        #expect(restores().estimate == nil)
        state.hubs[0].ports[3].status = .working(kind: .revive, percent: 1, finishAt: at(1090))
        let estimate = try #require(restores().estimate)
        #expect(estimate.secondsRemaining(at: at(935)) == 155)
        #expect(estimate.secondsRemaining(at: at(999)) == 91)
        #expect(estimate.secondsRemaining(at: at(1000)) == nil)

        state.hubs[0].ports[2].status = .working(kind: .advanceSetup, percent: nil, finishAt: nil)
        #expect(restores().count == 1)
        let remaining = try #require(restores().estimate)
        #expect(remaining.secondsRemaining(at: at(1030)) == 60)
        #expect(remaining.secondsRemaining(at: at(1090)) == nil)
        state.hubs[0].ports[3].status = .finished(.restore)
        #expect(restores().count == 0)
        #expect(restores().estimate == nil)
    }

    @Test func menuActionsFollowARestartButNeverAReplacement() throws {
        var state = try Fixtures.state
        let shown = state.devices[1]
        state.hubs[0].ports[1].generation += 1
        state.hubs[0].ports[1].occupied = false
        state.hubs[0].ports[1].status = .restarting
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
        other.serial = "80000000A515000F"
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
            RestoreSelection(hub: "A0000000A5150010", session: 77, targets: targets),
            RestoreSelection(hub: "80000000A515000F", session: 9, targets: targets),
        ]
        #expect(confirmation == hubs)

        #expect(actions.revive == actions.restore)
        let mixed = DeviceActions(state.devices.filter { [3, 4].contains($0.port.number) })
        #expect(mixed.restore == nil)
        #expect(mixed.revive == nil)
        state.hubs[1].session = nil
        #expect(DeviceActions(state.devices.filter { [2, 4].contains($0.port.number) }).restore == nil)
    }

    @Test func restorePinsKnownBuildsAndKeepsUnresolvedDevices() {
        let hub = "A0000000A5150010"
        let release = { (version: String, build: String) in
            AgentState.Release(os: "macOS", version: version, build: build, bytes: 25_600_000_000)
        }
        let newest = release("27.2.1", "26B131")
        let older = release("26.6", "25G80")

        let planned: [AgentState.Planned] = [
            .init(hub: hub, port: 2, ecid: "00100000a5150007", offer: .init(latest: newest, held: newest)),
            .init(hub: hub, port: 4, ecid: "00020000a5150009", offer: .init(latest: newest)),
        ]
        let options = RestoreOptions(shutdownMacs: true, advanceSetup: false)
        var confirmation = AgentState.RestorePlan(devices: planned, options: options)

        confirmation.devices[0].offer = .init(latest: newest, held: older)
        let local = ConfirmedDevice(ecid: "00100000a5150007", build: "25G80")
        let latest = ConfirmedDevice(ecid: "00100000a5150007", build: "26B131")
        let other = ConfirmedDevice(ecid: "00020000a5150009", build: "26B131")
        #expect(confirmation.request(latest: false) == .restore(devices: [local, other], latest: false, options: options))
        #expect(confirmation.request(latest: true) == .restore(devices: [latest, other], latest: true, options: options))

        confirmation.devices[0].offer = .init(problem: "no route")
        let unresolved = ConfirmedDevice(ecid: "00100000a5150007", build: nil)
        #expect(confirmation.request(latest: false) == .restore(devices: [unresolved, other], latest: false, options: options))
    }

    @Test func actionsRequireEverySelectedDevice() throws {
        var state = try Fixtures.state
        let hub = "A0000000A5150010"
        let all = DeviceActions(state.devices)
        let mac = RestoreTarget(port: 2, generation: 2, ecid: "00100000a5150007")
        let other = RestoreTarget(port: 4, generation: 4, ecid: "00020000a5150009")
        #expect(all.dfu.isEmpty)
        #expect(all.restart.isEmpty)
        #expect(all.revive == nil)
        let pair = DeviceActions([state.devices[1], state.devices[3]])
        #expect(pair.dfu == [.dfu(hubs: [RestoreSelection(hub: hub, session: 77, targets: [other])])])
        #expect(pair.restart == [.restart(hubs: [RestoreSelection(hub: hub, session: 77, targets: [mac, other])])])
        #expect(DeviceActions([state.devices[3]]).dfu == [.dfu(hubs: [RestoreSelection(hub: hub, session: 77, targets: [other])])])

        state.hubs[0].ports[1].restore = true
        let one = DeviceActions([state.devices[1]])
        #expect(one.restore == [RestoreSelection(hub: hub, session: 77, targets: [mac])])
    }

    /// One port the hub can't switch blocks the group. Only a fault on its own retries.
    @Test func powerRequestsChangeOnlyPortsTheHubCanSwitch() throws {
        var state = try Fixtures.state
        let hub = "A0000000A5150010"
        let selected = { (ports: [Int]) in state.devices.filter { ports.contains($0.port.number) } }
        #expect(selected([2]).powerRequests(on: false) == [.power(hub: hub, port: 2, on: false)])
        #expect(selected([2]).powerRequests(on: true).isEmpty)
        #expect(selected([2, 3]).powerRequests(on: false).isEmpty)
        #expect(selected([5]).powerRequests(on: true) == [.power(hub: hub, port: 5, on: true)])

        state.hubs[0].ports[0].enabled = false
        #expect(selected([1, 2, 5]).powerRequests(on: true) == [.power(hub: hub, port: 1, on: true)])
        state.hubs[0].ports[0].switchable = false
        #expect(selected([1, 2]).powerRequests(on: true).isEmpty)

        let mac = RestoreTarget(port: 2, generation: 2, ecid: "00100000a5150007")
        #expect(selected([2]).powerCycle == .powerCycle(hubs: [RestoreSelection(hub: hub, session: 77, targets: [mac])]))
        #expect(selected([2, 4]).powerCycle == nil)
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
        state.hubs[0].ports[1].advanceSetup = .advance
        state.hubs[0].ports[3].advanceSetup = .complete
        #expect(offered([2, 4]) == [2])
        #expect(offered([4]).isEmpty)

        state.hubs[0].ports[2].advanceSetup = .check
        #expect(offered([2, 3, 4]) == [2, 3])

        // A device that can't take Advance Setup withholds it.
        state.hubs[0].ports[3].advanceSetup = nil
        #expect(offered([2, 4]).isEmpty)
    }
}
