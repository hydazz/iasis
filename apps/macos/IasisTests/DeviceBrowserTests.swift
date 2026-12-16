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
            port.dfu = false
            return port
        }
        let (model, agent) = try await started(state)
        let browser = DeviceBrowser(model: model)
        browser.selection = Set(state.devices.map(\.id))
        let hubs = try #require(browser.actions.restore)
        await agent.requireTrust()
        browser.begin(.restore, on: hubs)
        try await waitUntil { browser.preparation?.isEmpty == false }
        #expect(browser.restorePrompt == nil)
        await agent.answerTrust()
        try await waitUntil { browser.restorePrompt != nil }
        #expect(browser.preparation == nil)
        guard case let .restore(confirmation) = browser.restorePrompt else {
            Issue.record("Expected a single erase confirmation")
            return
        }
        #expect(confirmation.devices(latest: false).map(\.ecid) == state.devices.compactMap(\.port.ecid))
        #expect(await agent.received == [.plan(hubs: hubs, operation: .restore)])
    }

    @Test func aPowerWarningPrecedesPlanningAndTheEraseConfirmation() async throws {
        var state = try Fixtures.state
        state.hubs[0].ports[1].restore = true
        state.hubs[0].shortage = .limit
        var cart = state.hubs[0]
        cart.serial = "80000000a515000f"
        cart.name = "Cart"
        cart.title = "Cart"
        cart.ports[3].ecid = "00020000a5150012"
        cart.shortage = .limit
        var spare = cart
        spare.serial = "spare"
        spare.name = "Spare"
        spare.title = "Spare"
        state.hubs += [cart, spare]
        let (model, agent) = try await started(state)
        let browser = DeviceBrowser(model: model)
        browser.selection = Set([state.devices[1].id, state.devices[3].id, state.hubDevices[1].devices[3].id])
        let hubs = try #require(browser.actions.restore)
        browser.begin(.restore, on: hubs)
        guard case let .power(message, operation, selection) = browser.restorePrompt else {
            Issue.record("Expected a power warning before planning")
            return
        }
        #expect(message.contains(state.hubs[0].title))
        #expect(message.contains(cart.title))
        #expect(!message.contains(spare.title))
        #expect(await agent.received.isEmpty)
        browser.restorePrompt = nil
        browser.proceed(with: operation, on: selection)
        try await waitUntil { browser.restorePrompt != nil }
        #expect(await agent.received == [.plan(hubs: hubs, operation: .restore)])

        state.hubs = []
        await agent.publish(state)
        try await waitUntil { model.state?.hubs.isEmpty == true }
        guard case let .restore(confirmation) = browser.restorePrompt else {
            Issue.record("Expected the planned devices to remain available for confirmation")
            return
        }
        #expect(confirmation.devices(latest: false).map(\.ecid) == ["00100000a5150007", "00020000a5150009", "00020000a5150012"])
        #expect(await agent.received == [.plan(hubs: hubs, operation: .restore)])
    }

    @Test(arguments: [false, true])
    func reviveOnlyNeedsConfirmationForAPowerWarning(warns: Bool) async throws {
        var state = try Fixtures.state
        state.hubs[0].ports[1].restore = true
        state.hubs[0].shortage = warns ? .limit : nil
        let (model, agent) = try await started(state)
        let browser = DeviceBrowser(model: model)
        let hubs = try #require([state.devices[1]].selections)
        var opened = false
        browser.begin(.revive, on: hubs) { opened = true }
        #expect(opened)
        if warns {
            #expect(await agent.received.isEmpty)
            guard case let .power(_, operation, selection) = browser.restorePrompt else {
                Issue.record("Expected a power warning before revive")
                return
            }
            browser.proceed(with: operation, on: selection)
        }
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

    private func started(_ state: AgentState) async throws -> (AgentModel, FakeAgent) {
        let agent = FakeAgent(reports: [state])
        let model = AgentModel(agent: agent)
        model.start()
        try await waitUntil { model.state != nil }
        return (model, agent)
    }
}
