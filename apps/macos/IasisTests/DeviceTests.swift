import AppKit
import Testing

struct DeviceTests {
    @Test func theMenuLeavesHubDiagnosticsInTheDevicesWindow() throws {
        var hub = try Fixtures.state.hubs[0]
        hub.shortage = .noPower
        #expect(hub.menuNotice == "Needs Power")
        hub.notice = "Couldn't open the management interface. USB access denied."
        #expect(hub.menuNotice == "Hub Needs Attention")
        hub.ports = []
        #expect(hub.menuNotice == "Hub Unavailable")
    }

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
        #expect(devices.map(\.name) == [nil, "MacBook Air (13-inch, M5)", "iPad", "Unknown Device", "Unknown Device"])
        #expect(devices[1].symbol == "laptopcomputer")
        #expect(devices[0].symbol == nil)

        state.hubs[0].ports[2].status = .working(kind: .restore, percent: 44, finishAt: nil)
        state.hubs[0].ports[3].generation += 1
        state.hubs[0].ports[3].ecid = "0000000000001234"
        #expect(state.devices.map(\.id) == devices.map(\.id))
    }

    @Test func aPeripheralWithNoAppleModeIsAnOrdinaryDevice() throws {
        var state = try Fixtures.state
        state.hubs[0].ports[0].occupied = true
        state.hubs[0].ports[0].status = .identifying
        #expect(state.devices[0].name == "Identifying…")
        #expect(state.devices[0].symbol == DeviceSymbol.unknown)
        #expect(state.devices[0].note == nil)
        state.hubs[0].ports[0].status = .idle
        #expect(state.devices[0].name == "Unknown Device")
        state.hubs[0].ports[0].device = "USB JTAG/serial debug unit"
        #expect(state.devices[0].name == "USB JTAG/serial debug unit")
        #expect(state.devices[0].symbol == DeviceSymbol.unknown)
        #expect(state.devices[0].note == nil && state.devices[0].mark == .none)
        #expect(!state.devices[0].hasIdentity)
        state.hubs[0].ports[0].serial = "A123"
        #expect(state.devices[0].hasIdentity)
        #expect(state.devices[0].state == nil)
    }

    @Test(arguments: [.macBook, .iPhone, nil] as [AgentState.DeviceKind?])
    func aDeviceSilentOnUSBSaysWhatToDoAndKeepsRestoreAvailable(kind: AgentState.DeviceKind?) throws {
        var state = try Fixtures.state
        var port = state.hubs[0].ports[0]
        port.occupied = true
        port.device = "Apple Device"
        port.kind = kind
        port.usb = .absent
        port.status = .waitingForUsb
        port.hint = try Fixtures.contractState.devices[3].port.hint
        port.dfu = true
        port.restore = true
        state.hubs[0].ports[0] = port
        let device = state.devices[0]
        #expect(device.note?.text == "Waiting for USB")
        #expect(DeviceActions([device]).restore != nil)
    }

    @Test func aNameAloneDoesNotEstablishIdentity() throws {
        var state = try Fixtures.state
        state.hubs[0].ports[0].occupied = true
        state.hubs[0].ports[0].device = "Apple Device"
        state.hubs[0].ports[0].usb = .absent
        #expect(!state.devices[0].hasIdentity)
        state.hubs[0].ports[0].mode = .recovery
        #expect(state.devices[0].hasIdentity)
    }

    @Test func aRestartingDeviceKeepsItsNameAndSaysSo() throws {
        var state = try Fixtures.state
        var port = state.hubs[0].ports[3]
        port.device = "MacBook Neo"
        port.kind = .macBook
        port.status = .restarting
        port.dfu = false
        port.reboot = false
        port.restore = false
        for occupied in [false, true] {
            port.occupied = occupied
            state.hubs[0].ports[3] = port
            let device = state.devices[3]
            #expect(device.name == "MacBook Neo")
            #expect(device.symbol == "laptopcomputer")
            #expect(device.activity == "Restarting")
            #expect(device.mark == .progress(nil))
            #expect(device.isPresent && device.appearsInStatusMenu)
            #expect(DeviceActions([device]).restore == nil)
        }
        port.device = nil
        port.kind = nil
        port.occupied = false
        port.status = .empty
        state.hubs[0].ports[3] = port
        #expect(state.devices[3].name == nil && !state.devices[3].isPresent)
    }

    @Test func theEcidReadsAsAppleConfiguratorShowsIt() throws {
        #expect(try Fixtures.state.devices[1].ecid == "0x100000A5150007")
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
    }

    @Test func eachStatusReadsAsItsMeaning() throws {
        let devices = try Fixtures.contractState.devices
        let expected: [(String?, String?, Mark)] = [
            ("iPad (10th generation)", nil, .progress(0.42)),
            ("USB Keyboard", nil, .none),
            ("MacBook Air (M1, 2020)", "Overcurrent", .none),
            ("Apple Device", "Waiting for USB", .none),
            ("Off", "Overcurrent", .none),
            ("Mac mini (2024)", nil, .progress(nil)),
            ("Mac Studio (2025)", nil, .progress(nil)),
            ("Mac Pro (2023)", nil, .progress(nil)),
            ("iMac (24-inch, 2024)", nil, .unconfirmed),
            ("iPod touch (7th generation)", nil, .failed),
            (nil, nil, .none),
            ("HomePod mini", "Not enough power", .none),
            ("Mac", "Not the DFU port", .none),
            ("Apple Device", "Waiting for device", .none),
            ("Apple Watch Series 11", nil, .none),
            ("Apple Vision Pro", nil, .none),
            ("MacBook Air (M1, 2020)", nil, .none),
            ("HomePod (2nd generation)", nil, .none),
            ("Apple TV 4K (3rd generation)", nil, .none),
            ("Bench B", nil, .none),
        ]
        #expect(devices.count == expected.count)
        for (device, row) in zip(devices, expected) {
            #expect((device.name, device.note?.text, device.mark) == row)
        }
        #expect(devices[0].activity == "Restoring 42%")
        #expect(devices[1].port.operations.isEmpty)
        #expect(devices[4].note?.alert == true)
        #expect(devices[2].note?.alert == true)
        #expect(devices[9].note == nil)
        #expect(devices[16].note == nil)
        #expect(devices[19].symbol == DeviceSymbol.iasis)
        #expect(devices[19].port.downstreamHub == devices[5].serial)
        #expect([4, 10, 13].map { devices[$0].symbol } == [nil, nil, DeviceSymbol.unknown])
        #expect(devices[3].usb == nil)
        #expect(devices[13].state == nil)
        #expect(devices[13].usb == "USB 2 (480 Mb/s) · Debug USB")
        #expect(devices[13].note?.text == "Waiting for device")
        #expect(devices[13].note?.detail != nil)
        #expect(devices[3].note?.detail != nil)
        #expect(devices[16].usb == "USB 2 (480 Mb/s) · Debug USB")
        #expect(devices[17].usb == "USB 2 (480 Mb/s)")
    }

    @Test func restoredDeviceStillShowsFailedSetup() throws {
        let device = try Fixtures.contractState.devices[9]
        #expect(device.port.operations.map(\.state) == [.complete, .failed])
        #expect(device.activity == "Advance Setup failed")
        #expect(device.mark == .failed)
        #expect(device.note == nil)
    }

    @Test func aPortShowsItsOperationInOneMark() throws {
        var state = try Fixtures.state
        let device = { (state: AgentState) in state.devices[2] }
        #expect(device(state).mark == .progress(0.43))
        #expect(device(state).note == nil)
        #expect(device(state).activity == "Restoring 43%")
        let job = try #require(device(state).job)
        #expect(job.mark(for: job.operations[0]) == .progress(0.43))
        state.hubs[0].ports[2].status = .working(kind: .advanceSetup, percent: nil, finishAt: nil)
        #expect(device(state).mark == .progress(nil))
        #expect(device(state).activity == "Advancing Setup")
        #expect(device(state).note == nil)
    }

    @Test func successfulOperationsLeaveOneTickAndNoHint() throws {
        let device = try Fixtures.state.devices[3]
        #expect(device.note == nil)
        #expect(device.mark == .complete)
        #expect(device.activity == "Restore complete")
    }

    @Test func installedVersionComesFromTheCompletedRestoreOnThisAttachment() throws {
        var state = try Fixtures.state
        let port = 3
        state.hubs[0].ports[port].system = .init(os: "macOS", version: "27.3", build: "26C100")
        #expect(state.devices[port].job?.installedSystem?.version == "27.2.1")
        #expect(state.devices[2].job?.installedSystem == nil)
        state.jobs[0].run.steps[0].state = .unconfirmed
        #expect(state.devices[port].job?.installedSystem == nil)
        state.hubs[0].ports[port].job = nil
        #expect(state.devices[port].job == nil)
    }

    @Test func aStepDetailNamesItsSystemOrLanguage() throws {
        let steps = try Fixtures.state.jobs[1].run.steps
        #expect(steps[0].detail == "iPadOS 27.2.1 (24B156)")
        #expect(steps[1].detail?.contains("en-AU") == true)
    }

    @Test func onlyAnActiveRestoreReportsItsPercent() throws {
        var step = try Fixtures.state.jobs[1].run.steps[0]
        #expect(step.activeRestoreProgress?.percent == 43)
        step.state = .failed
        #expect(step.activeRestoreProgress == nil)
        step.state = .complete
        #expect(step.activeRestoreProgress == nil)
    }

    @Test func operationResultsAreIndependentOfEarlierWork() throws {
        let jobs = try Fixtures.contractState.jobs
        #expect(jobs[5].operations.map(\.mark) == [.complete, .complete])
        #expect(jobs[7].operations.map(\.mark) == [.unconfirmed, .failed])
        #expect(jobs[7].operations[0].detail == "Installation complete. Erase not confirmed.")
        #expect(jobs[7].operations[1] == jobs[6].operations[0])
        #expect(jobs[10].operations[1] == jobs[6].operations[0])
        #expect(jobs[6].operations[0].detail == "Invalid Profile (MCProfileErrorDomain 1000)")
        #expect(jobs[9].operations[0].mark == .unconfirmed)
        #expect(jobs[3].operations[0].mark == .failed)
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
        #expect(state.devices[3].activity == "Preparing Revive")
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
        #expect(remaining.remaining(at: at(1031)) == "Less than a minute remaining")
        #expect(remaining.remaining(at: at(1090)) == nil)
        state.hubs[0].ports[3].status = .finished(.restore)
        #expect(restores().count == 0)
        #expect(restores().estimate == nil)
    }

    @Test func menuProgressAndResultsShareOneNativeRow() throws {
        var state = try Fixtures.contractState
        let browser = DeviceBrowser(model: AgentModel(agent: FakeAgent(reports: [])))
        let row = DeviceMenu(device: state.devices[0], browser: browser, showDevices: {})
        let item = row.item
        let menu = NSMenu()
        menu.addItem(item)
        let height = menu.size.height
        #expect(item.title == "1  iPad")
        #expect(item.badge?.stringValue == "42%")
        #expect(item.image != nil && item.subtitle == nil && item.view == nil)
        #expect(item.submenu != nil)
        let instruction = "Pairing requested"
        state.hubs[0].ports[0].operations = [.init(kind: .restore, state: .intervention, status: "Waiting", detail: instruction)]
        row.update(state.devices[0])
        #expect(item.badge == nil && item.toolTip == instruction)
        #expect(item.image != nil && item.subtitle == nil)
        #expect(menu.size.height == height)
        for index in [5, 7, 10] {
            let operations = state.jobs[index].operations
            state.hubs[0].ports[0].status = .finished(operations.first(where: { $0.state != .complete })?.kind ?? .restore)
            state.hubs[0].ports[0].operations = operations
            row.update(state.devices[0])
            #expect(item.title == "1  iPad" && item.subtitle == nil && item.badge == nil)
            #expect(item.image != nil && item.toolTip == state.devices[0].activity)
            #expect(menu.size.height == height)
        }
        row.update(nil)
        #expect(item.image == nil && item.badge == nil && item.subtitle == nil && item.toolTip == nil)
        #expect(item.title == "1  Disconnected")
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

        #expect(actions.revive == actions.restore)
        let mixed = DeviceActions(state.devices.filter { [3, 4].contains($0.port.number) })
        #expect(mixed.restore != nil)
        #expect(mixed.revive == nil)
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
            .init(hub: hub, port: 2, ecid: "00100000a5150007", offer: .init(latest: newest, held: newest, newer: false)),
            .init(hub: hub, port: 4, ecid: "00020000a5150009", offer: .init(latest: newest, newer: false)),
        ]
        var confirmation = RestoreConfirmation(planned: planned)
        #expect(confirmation.choices.map(\.latest) == [false])

        planned[0].offer = .init(latest: newest, held: older, newer: true)
        confirmation = RestoreConfirmation(planned: planned)
        #expect(confirmation.choices.map(\.latest) == [true, false])
        #expect(confirmation.message == "This erases all data and can't be undone.")
        #expect(confirmation.devices(latest: false).map(\.build) == ["25G80", "26B131"])
        #expect(confirmation.devices(latest: true).map(\.build) == ["26B131", "26B131"])

        planned[0].offer = .init(problem: "no route", newer: false)
        confirmation = RestoreConfirmation(planned: planned)
        #expect(confirmation.choices.map(\.latest) == [false])
        #expect(confirmation.devices(latest: false) == [
            ConfirmedDevice(ecid: "00100000a5150007", build: nil),
            ConfirmedDevice(ecid: "00020000a5150009", build: "26B131"),
        ])
        #expect(confirmation.title == "Restore 2 devices to factory settings?")
        #expect(confirmation.message == "This erases all data and can't be undone.")
        planned[0].device = "MacBook Air (13-inch, M5)"
        let one = RestoreConfirmation(planned: [planned[0]], skipped: ["Skipped port 5. The device disconnected."])
        #expect(one.message == "This erases all data and can't be undone.\n\nSkipped port 5. The device disconnected.")
        #expect(one.title == "Restore “MacBook Air” to factory settings?")
        #expect(one.devices(latest: true) == [ConfirmedDevice(ecid: "00100000a5150007", build: nil)])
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
        #expect(all.revive == nil)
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
