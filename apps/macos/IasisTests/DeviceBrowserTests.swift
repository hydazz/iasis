import Foundation
import Testing

struct DeviceBrowserTests {
    @Test func preparationKeepsAllFiveIPadsTogetherUntilTrustIsResolved() async throws {
        var state = try Fixtures.state
        let template = state.hubs[0].ports[1]
        state.hubs[0].ports = (1 ... 5).map { number in
            var port = template
            port.number = number
            port.ecid = String(format: "%016x", number)
            port.device = "iPad (WiFi, 9th generation)"
            port.kind = .iPad
            port.mode = .booted
            port.status = .idle
            port.restore = true
            port.dfu = nil
            return port
        }
        let (model, agent) = try await started(state)
        let browser = DeviceBrowser(model: model)
        browser.selection = Set(state.devices.map(\.id))
        let hubs = try #require(DeviceActions(browser.selected).restore)
        await agent.requireTrust()
        browser.begin(.restore, on: hubs)
        try await waitUntil { browser.preparation?.isEmpty == false }
        #expect(browser.restorePrompt == nil)
        await agent.answerTrust()
        try await waitUntil { browser.restorePrompt != nil }
        #expect(browser.preparation == nil)
        guard case let .restore(confirmation, false) = browser.restorePrompt else {
            Issue.record("Expected a single erase confirmation")
            return
        }
        #expect(confirmation.devices.map(\.ecid) == state.devices.compactMap(\.port.ecid))
        #expect(browser.restorePrompt?.title == "Restore 5 devices to factory settings?")
        #expect(browser.restorePrompt?.message == "This erases all data and can't be undone.")
        #expect(await agent.received == [.plan(hubs: hubs, operation: .restore)])
    }

    @Test func reviveStartsAfterPreparationWithoutAnErasePrompt() async throws {
        var state = try Fixtures.state
        state.hubs[0].ports[1].restore = true
        let (model, agent) = try await started(state)
        let browser = DeviceBrowser(model: model)
        let hubs = try #require([state.devices[1]].selections)
        browser.begin(.revive, on: hubs)
        try await waitUntil { await agent.received == [.plan(hubs: hubs, operation: .revive), .revive(hubs: hubs, latest: false)] }
    }

    @Test func decliningTrustEndsPreparationWithoutOfferingAnErase() async throws {
        let state = try Fixtures.state
        let (model, agent) = try await started(state)
        await agent.requireTrust()
        let browser = DeviceBrowser(model: model)
        let hubs = try #require([state.devices[1]].selections)
        browser.begin(.restore, on: hubs)
        try await waitUntil { browser.preparation?.isEmpty == false }
        let reason = "Port 2: Pairing declined"
        await agent.answerTrust(.refused(reason))
        try await waitUntil { browser.restorePrompt != nil }
        #expect(browser.preparation == nil)
        guard case let .failure(message) = browser.restorePrompt else {
            Issue.record("Expected a preparation failure")
            return
        }
        #expect(message == reason)
        #expect(await agent.received == [.plan(hubs: hubs, operation: .restore)])
    }

    @Test(arguments: [DeviceOperation.restore, .revive])
    func cancellingPreparationDiscardsEvenALateReply(_ operation: DeviceOperation) async throws {
        let state = try Fixtures.state
        let (model, agent) = try await started(state)
        await agent.requireTrust()
        let browser = DeviceBrowser(model: model)
        let hubs = try #require([state.devices[1]].selections)
        browser.begin(operation, on: hubs)
        try await waitUntil { browser.preparation?.isEmpty == false }
        browser.cancelPreparation()
        await agent.answerTrust()
        try await Task.sleep(for: .milliseconds(50))
        #expect(browser.preparation == nil)
        #expect(browser.restorePrompt == nil)
        #expect(await agent.received == [.plan(hubs: hubs, operation: operation)])
    }

    @Test func hubDetailsReplacePortSelectionAndFollowOnlyThatHub() async throws {
        var state = try Fixtures.state
        let (model, agent) = try await started(state)
        let browser = DeviceBrowser(model: model)
        let serial = state.hubs[0].serial
        browser.selection = Set(state.devices.map(\.id))
        browser.openHub(serial)
        #expect(browser.selected.isEmpty && browser.selectedHub == serial)
        browser.openDevice(state.devices[0].id)
        #expect(browser.selectedHub == nil)
        browser.openHub(serial)
        browser.retainHubs([])
        #expect(browser.selectedHub == nil)
        let offer = AgentState.FirmwareUpdate(version: "0.3.0", required: false)
        state.hubs[0].update = offer
        await agent.publish(state)
        try await waitUntil { model.state?.hubs[0].update == offer }
        model.updateFirmware(of: serial, to: .init(version: "0.2.0", required: false))
        model.updateFirmware(of: "another hub", to: offer)
        model.updateFirmware(of: serial, to: offer)
        try await waitUntil { await !agent.received.isEmpty }
        #expect(await agent.received == [.update(hub: serial, bytes: nil)])
    }

    private func started(_ state: AgentState) async throws -> (AgentModel, FakeAgent) {
        let agent = FakeAgent(reports: [state])
        let model = AgentModel(agent: agent)
        model.start()
        try await waitUntil { model.state != nil }
        return (model, agent)
    }
}
