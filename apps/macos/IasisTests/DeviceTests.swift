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
        #expect(typeC.reading == "5 V 900 mA (4.5 W)")
        var pd = AgentState.PortPower(agreement: .pd, millivolts: 20000, milliamps: 780)
        #expect(pd.reading == "20 V 780 mA (15.6 W)")
        pd.milliamps = 2250
        #expect(pd.reading == "20 V 2.25 A (45 W)")
        pd.milliamps = 0
        #expect(pd.reading == "20 V 0 A (0 W)")
        let supply = AgentState.PortPower(agreement: .supply, millivolts: 12000, milliamps: 500)
        #expect(supply.reading == "12 V 500 mA")
    }

    @Test func powerMarksDistinguishWaitingFromOffAndPrioritiseFaults() throws {
        var state = try Fixtures.state
        state.hubs[0].ports[0].enabled = true
        state.hubs[0].ports[0].feed = .external
        state.hubs[0].ports[0].power = .init(agreement: .typeC, millivolts: 5000, milliamps: 3000)
        #expect(state.devices[0].powerMark == .on)
        state.hubs[0].ports[0].power?.agreement = .pd
        #expect(state.devices[0].powerMark == .on)
        state.hubs[0].ports[0].power?.agreement = .supply
        #expect(state.devices[0].powerMark == .supply)
        state.hubs[0].ports[0].power = nil
        state.hubs[0].ports[0].status = .waitingForPower
        #expect(state.devices[0].powerMark == .waiting)
        #expect(state.devices[0].powerStatus == "Waiting for power")
        state.hubs[0].ports[0].enabled = false
        #expect(state.devices[0].powerMark == .off)
        #expect(state.devices[0].powerStatus == nil)
        state.hubs[0].ports[0].fault = "Overcurrent"
        #expect(state.devices[0].powerMark == .fault("Overcurrent"))
    }

    @Test func attachmentNameFollowsDiscovery() throws {
        var state = try Fixtures.state
        state.hubs[0].ports[0].occupied = true
        state.hubs[0].ports[0].device = nil
        state.hubs[0].ports[0].status = .identifying
        #expect(state.devices[0].name == "Identifying…")
        state.hubs[0].ports[0].status = .idle
        #expect(state.devices[0].name == "Unknown Device")
        state.hubs[0].ports[0].device = "USB Serial"
        #expect(state.devices[0].name == "USB Serial")
    }

    @Test func aSupplyNamesItsPort() throws {
        var state = try Fixtures.state
        state.hubs[0].ports[0].occupied = true
        state.hubs[0].ports[0].device = nil
        state.hubs[0].ports[0].powerPolicy = .init(mode: .supply, millivolts: 12000, milliamps: 1500)
        #expect(state.devices[0].name == "Power Supply")
        state.hubs[0].ports[0].power = .init(agreement: .supply, millivolts: 12000, milliamps: 1500)
        #expect(state.devices[0].name == "Power Supply")
        state.hubs[0].ports[0].device = "USB Serial"
        #expect(state.devices[0].name == "USB Serial")
        #expect(state.devices[0].agreement == "12 V 1.5 A")
        #expect(state.devices[0].policyLabel == nil)
        #expect(DeviceActions([state.devices[0]]).restore == nil)
        state.hubs[0].ports[0].power = nil
        #expect(state.devices[0].port.powerPolicy.title == "12 V 1.5 A")
        state.hubs[0].ports[0].enabled = false
        let device = state.devices[0]
        let supply = AgentState.SupplyProfile(millivolts: 12000, milliamps: 1500)
        #expect([device].powerRequests(on: true) == [.power(hub: device.serial, port: 1, on: true, supply: supply)])
    }

    @Test func thePortCanStayOnHostPowerWhenTheHubUsesPDIn() throws {
        var state = try Fixtures.state
        #expect(state.hubs[0].supply.title == "External")
        state.hubs[0].ports[0].feed = .host
        state.hubs[0].ports[0].power = nil
        #expect(state.devices[0].alternateSource == "Host")
        #expect(state.devices[0].powerMark == .on)
        #expect(state.devices[1].alternateSource == nil)
        state.hubs[0].supply = .host
        #expect(state.devices[0].alternateSource == nil)
        state.hubs[0].ports[0].feed = .off
        #expect(state.devices[0].powerMark == nil)
    }

    @Test func aSupplyDescribesVoltageWithoutInferringCurrent() throws {
        var state = try Fixtures.state
        let readings: [(AgentState.SupplyVoltage, String?)] = [
            (.atSetpoint, nil), (.below, "Below setpoint"), (.above, "Above setpoint"), (.unavailable, "Voltage unavailable"),
        ]
        for (voltage, label) in readings {
            state.hubs[0].ports[0].status = .supplying(voltage: voltage)
            #expect(state.devices[0].output == label)
        }
    }

    @Test func switchingPowerUsesTheAppliedSettingUntilAnEditIsCommitted() throws {
        var state = try Fixtures.state
        let applied = PowerPolicy(mode: .supply, millivolts: 4200, milliamps: 1000)
        state.hubs[0].ports[0].enabled = false
        state.hubs[0].ports[0].powerPolicy = applied
        let off = state.devices[0]
        #expect(off.agreement == "4.2 V 1 A")
        #expect(off.powerMark == .off)
        #expect(off.alternateSource == nil)
        #expect([off].powerOnTitle == "Turn Power On")
        #expect([off, state.devices[1]].powerOnTitle == "Turn 1 Port On")
        #expect([state.devices[4]].powerOnTitle == "Retry Power")
        var edit = PowerPolicyEdit(applied)
        edit.volts = scaled(9010, by: 1000)
        #expect(edit.policy == nil)
        edit.volts = scaled(9020, by: 1000)
        #expect(edit.policy == .init(mode: .supply, millivolts: 9020, milliamps: 1000))
        let supply = AgentState.SupplyProfile(millivolts: 4200, milliamps: 1000)
        #expect([off].powerRequests(on: true) == [.power(hub: off.serial, port: 1, on: true, supply: supply)])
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
        #expect(state.devices[port].rowStatus == "Setup Failed")
        #expect(state.devices[port].activity == "Advance Setup failed")

        state.hubs[0].ports[port].status = .finished(.restore)
        state.hubs[0].ports[port].operations = [
            .init(kind: .restore, state: .unconfirmed, status: "Unconfirmed", detail: "Installation complete. Erase not confirmed."),
            .init(kind: .advanceSetup, state: .complete, status: "Complete"),
        ]
        #expect(state.devices[port].mark == .unconfirmed)
        #expect(state.devices[port].rowStatus == "Unconfirmed")
    }

    @Test func aLivePromptTakesPrecedenceOverProgress() throws {
        var state = try Fixtures.state
        let instruction = "Unlock the iPad"
        state.hubs[0].ports[2].operations = [.init(kind: .restore, state: .intervention, status: "Unlock", detail: instruction)]
        let device = state.devices[2]
        #expect(device.activity == instruction)
        #expect(device.rowStatus == "Unlock")
        #expect(device.mark == .intervention)
    }

    @Test func estimatesExpireIndependently() {
        let now = Date()
        let estimate = TimeEstimate(finish: now.addingTimeInterval(45))
        #expect(estimate.about(at: now) == "Less than a minute")
        #expect(estimate.about(at: now.addingTimeInterval(45)) == nil)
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

    @Test func readyAndEmptyPortsContributeToDifferentCommandScopes() throws {
        var state = try Fixtures.state
        let dfu = state.hubs[0].ports[1]
        let ready = state.hubs[0].ports[3]
        let empty = state.hubs[0].ports[0]
        state.hubs[0].ports = [dfu, dfu, ready, empty, empty]
        for index in 0 ..< 5 {
            state.hubs[0].ports[index].number = index + 1
            state.hubs[0].ports[index].restore = index < 3
        }
        var second = state.hubs[0]
        second.serial = "A0000000A5150011"
        state.hubs.append(second)
        let actions = DeviceActions(state.devices)
        #expect(actions.restore?.targetCount == 6)
        #expect(actions.dfu?.map { $0.targets.map(\.port) } == [[3], [3]])
        #expect(state.devices.powerRequests(on: false).count == 10)
        #expect(state.devices[0].state == "DFU")
        #expect(state.devices[0].rowStatus == nil)
        state.hubs[0].ports[0].occupied = false
        #expect(DeviceActions(state.devices).dfu == nil)
        state.hubs[0].ports[0].occupied = true
        state.hubs[0].ports[0].dfu = nil
        let blocked = DeviceActions(state.devices)
        #expect(blocked.dfu == nil)
        #expect(state.devices[0].agreement == "9 V 3 A")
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

        #expect(confirmation.targetCount == 4)
        let mixed = DeviceActions(state.devices.filter { [3, 4].contains($0.port.number) })
        #expect(mixed.restore == nil)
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
        #expect(all.dfu == nil)
        #expect(all.restart == nil)
        #expect(all.restore == nil)
        let pair = DeviceActions([state.devices[1], state.devices[3]])
        #expect(pair.dfu == [RestoreSelection(hub: hub, session: 77, targets: [other])])
        #expect(pair.restart == [RestoreSelection(hub: hub, session: 77, targets: [mac, other])])
        #expect(DeviceActions([state.devices[3]]).dfu == [RestoreSelection(hub: hub, session: 77, targets: [other])])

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
            return DeviceActions(devices).advanceSetup?.flatMap(\.targets).map(\.port) ?? []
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
