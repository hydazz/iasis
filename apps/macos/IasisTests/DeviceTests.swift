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
        recording.append(.init(averageMv: 5001, samples: [
            .init(ms: 1_800_000_000_500, mv: 5001, events: nil, current: .init(ms: 1_800_000_000_496, ua: 760_400)),
        ]))
        #expect(recording.scan?.ua == 760_400)
        recording.append(.init(averageMv: 9014, samples: [
            .init(ms: 1_800_000_000_501, mv: nil, events: nil),
            .init(ms: 1_800_000_010_510, mv: 9014, events: [
                .init(label: "9 V 3 A contract", contractMv: 9000, fault: false, observed: false),
                .init(label: "USB 2 enumerated", contractMv: nil, fault: false, observed: true),
            ]),
        ]))
        #expect(recording.latest(seconds: 10).count == 1)
        #expect(recording.csv == """
        time,mv,ua,event
        2027-01-15T08:00:00.500Z,5001,760400,
        2027-01-15T08:00:00.501Z,,,
        2027-01-15T08:00:10.510Z,9014,,"9 V 3 A contract / USB 2 enumerated"

        """)
    }

    @Test func theRowDrawsWhatTheAgentDescribes() throws {
        var state = try Fixtures.state
        #expect(state.devices[0].symbol == nil)
        #expect(state.devices[0].mark == .none)
        state.hubs[0].ports[0].display.name = .init(text: "USB Serial", placeholder: false)
        #expect(state.devices[0].symbol == DeviceSymbol.unknown)
        state.hubs[0].ports[0].kind = .iasis
        #expect(state.devices[0].symbol == DeviceSymbol.iasis)
        state.hubs[0].ports[0].display.activity = .init(kind: .progress, percent: 42, help: "Restoring 42%")
        #expect(state.devices[0].mark == .progress(0.42))
        state.hubs[0].ports[0].display.activity = .init(kind: .progress, percent: nil, help: "Restarting")
        #expect(state.devices[0].mark == .progress(nil))
        state.hubs[0].ports[0].display.activity = .init(kind: .failed, percent: nil, help: "Restore failed")
        #expect(state.devices[0].mark == .failed)
    }

    @Test func usbWithPowerOffStaysVisibleWithoutDeviceActions() throws {
        var state = try Fixtures.state
        state.hubs[0].ports[0].enabled = false
        state.hubs[0].ports[0].status = .off
        state.hubs[0].ports[0].usbDevice = .init(vendorId: 0x0483, productId: 0x5750, vendor: nil, product: "USB Meter")
        let mac = state.devices[3]
        #expect(state.devices[0].appearsInStatusMenu)
        #expect(DeviceActions([state.devices[0], mac]).restore == nil)

        state.hubs[0].ports[0].powerPolicy = .init(mode: .supply, millivolts: 4200, milliamps: 1000)
        #expect(DeviceActions([state.devices[0], mac]).restore == [mac].selections)
    }

    @Test func aSupplyTakesNoDeviceActionsAndTurnsOnAtItsSetpoint() throws {
        var state = try Fixtures.state
        state.hubs[0].ports[0].occupied = true
        state.hubs[0].ports[0].device = "USB Serial"
        state.hubs[0].ports[0].powerPolicy = .init(mode: .supply, millivolts: 12000, milliamps: 1500)
        #expect(DeviceActions([state.devices[0]]).restore == nil)
        #expect(state.devices[0].port.powerPolicy.title == "12 V 1.5 A")
        state.hubs[0].ports[0].enabled = false
        let device = state.devices[0]
        let supply = AgentState.SupplyProfile(millivolts: 12000, milliamps: 1500)
        #expect([device].powerRequests(on: true) == [.power(hub: device.serial, port: 1, on: true, supply: supply)])
    }

    @Test func switchingPowerUsesTheAppliedSettingUntilAnEditIsCommitted() throws {
        var state = try Fixtures.state
        let applied = PowerPolicy(mode: .supply, millivolts: 4200, milliamps: 1000)
        state.hubs[0].ports[0].enabled = false
        state.hubs[0].ports[0].powerPolicy = applied
        let off = state.devices[0]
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

    @Test func policyDraftFollowsThePortUntilItsSessionOrPolicyChanges() throws {
        var state = try Fixtures.state
        let target = PolicyTarget(state.devices[1])
        state.hubs[0].ports[1].measuredMw = 7321
        state.hubs[0].ports[1].generation += 1
        #expect(target == PolicyTarget(state.devices[1]))
        #expect(target.isCurrent(in: state))
        state.hubs[0].session = 78
        #expect(!target.isCurrent(in: state))
        state.hubs[0].session = target.session
        state.hubs[0].ports[1].powerPolicy = PowerPolicy(mode: .limit, watts: 7)
        #expect(!target.isCurrent(in: state))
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
        state.hubs[0].ports[0].occupied = false
        #expect(DeviceActions(state.devices).dfu == nil)
        state.hubs[0].ports[0].occupied = true
        state.hubs[0].ports[0].dfu = nil
        let blocked = DeviceActions(state.devices)
        #expect(blocked.dfu == nil)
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

    @Test func benchSelections() throws {
        struct Case: Decodable {
            let ports: [Int]
            let dfu, restart, restore, advance, cycle: [RestoreSelection]?
            let on, off: [Int]
        }

        struct Bench: Decodable {
            let setup: [Int: AgentState.SetupAction]
            let cases: [Case]
        }

        var state = try Fixtures.state
        let bench = try JSONDecoder().decode(Bench.self, from: Fixtures.contract("selections.json"))
        for (port, setup) in bench.setup {
            state.hubs[0].ports[port - 1].advanceSetup = setup
        }
        for example in bench.cases {
            let devices = state.devices.filter { example.ports.contains($0.port.number) }
            let actions = DeviceActions(devices)
            #expect(actions.dfu == example.dfu)
            #expect(actions.restart == example.restart)
            #expect(actions.restore == example.restore)
            #expect(actions.advanceSetup == example.advance)
            #expect(devices.powerCycle == example.cycle.map { .powerCycle(hubs: $0) })
            for (ports, on) in [(example.on, true), (example.off, false)] {
                let requests = ports.map { AgentRequest.power(hub: state.hubs[0].serial, port: $0, on: on, supply: nil) }
                #expect(devices.powerRequests(on: on) == requests)
            }
        }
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
    }
}
