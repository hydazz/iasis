import Foundation
import Testing

struct DeviceBrowserTests {
    @Test func inspectingAnEmptyPortFollowsItsNextAttachment() async throws {
        var state = try Fixtures.state
        let (model, agent) = try await started(state)
        let browser = DeviceBrowser(model: model)
        let port = state.devices[0].id
        browser.selection = [port]
        #expect(browser.inspected?.id == port)
        #expect(browser.inspected?.name == "Empty")
        #expect(browser.actions == DeviceActions())

        var next = state.hubs[0].ports[1]
        next.number = port.port
        next.generation += 1
        state.hubs[0].ports[0] = next
        await agent.publish(state)
        try await waitUntil { model.state == state }
        #expect(browser.inspected?.id == port)
        #expect(browser.inspected?.port.ecid == next.ecid)
        let target = RestoreTarget(port: port.port, generation: next.generation, ecid: next.ecid)
        #expect(browser.actions.restart == [.reboot(hubs: [.init(hub: port.hub, session: 77, targets: [target])])])
    }

    @Test func aPowerWarningPrecedesPlanningAndTheEraseConfirmation() async throws {
        var state = try Fixtures.state
        state.hubs[0].ports[1].restore = true
        state.hubs[0].restorePowerWarning = "Connect a power supply."
        var cart = state.hubs[0]
        cart.serial = "80000000a515000f"
        cart.name = "Cart"
        cart.title = "Cart"
        cart.ports[3].ecid = "00020000a5150012"
        cart.restorePowerWarning = "Use a larger power supply."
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
        #expect(message == "Repair Bench\nConnect a power supply.\n\nCart\nUse a larger power supply.")
        #expect(await agent.received.isEmpty)
        browser.restorePrompt = nil
        browser.proceed(with: operation, on: selection)
        try await waitUntil { browser.restorePrompt?.title == "Restore 3 devices to factory settings?" }
        #expect(await agent.received == [.plan(hubs: hubs)])

        state.hubs = []
        await agent.publish(state)
        try await waitUntil { model.state?.hubs.isEmpty == true }
        guard case let .restore(confirmation) = browser.restorePrompt else {
            Issue.record("Expected the planned devices to remain available for confirmation")
            return
        }
        #expect(confirmation.devices(latest: false).map(\.ecid) == ["00100000a5150007", "00020000a5150009", "00020000a5150012"])
        #expect(await agent.received == [.plan(hubs: hubs)])
    }

    @Test(arguments: [false, true])
    func reviveOnlyNeedsConfirmationForAPowerWarning(warns: Bool) async throws {
        var state = try Fixtures.state
        state.hubs[0].ports[1].restore = true
        state.hubs[0].restorePowerWarning = warns ? "Connect a power supply." : nil
        let (model, agent) = try await started(state)
        let browser = DeviceBrowser(model: model)
        let hubs = try #require([state.devices[1]].selections)
        var opened = false
        browser.begin(.revive, on: hubs) { opened = true }
        #expect(opened == warns)
        if warns {
            #expect(await agent.received.isEmpty)
            guard case let .power(_, operation, selection) = browser.restorePrompt else {
                Issue.record("Expected a power warning before revive")
                return
            }
            browser.proceed(with: operation, on: selection)
        }
        try await waitUntil { await agent.received == [.revive(hubs: hubs, latest: false)] }
    }

    private func started(_ state: AgentState) async throws -> (AgentModel, FakeAgent) {
        let agent = FakeAgent(reports: [state])
        let model = AgentModel(agent: agent)
        model.start()
        try await waitUntil { model.state != nil }
        return (model, agent)
    }
}
