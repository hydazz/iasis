import Foundation
@testable import Iasis
import ServiceManagement
import SwiftUI
import Testing

struct AgentModelTests {
    @Test func aChangedSharingServiceUpdatesOnceWhenEnabledAndApproved() async throws {
        var state = try Fixtures.state
        state.sharing.enabled = false
        let agent = FakeAgent(reports: [state])
        let service = FakeSharingService()
        service.changed = true
        service.status = .requiresApproval
        let model = AgentModel(agent: agent, sharingService: service)
        model.start()
        try await waitUntil { model.state != nil }
        #expect(service.updates == 0)
        state.sharing.enabled = true
        await agent.publish(state)
        try await waitUntil { model.sharingApproval == .required }
        #expect(service.updates == 0)
        service.status = .enabled
        model.refreshSharingApproval()
        model.refreshSharingApproval()
        try await waitUntil { model.sharingApproval == nil }
        model.refreshSharingApproval()
        #expect(service.updates == 1)
        #expect(service.registrations == 0)
    }

    @Test(arguments: [false, true])
    func aFailedSharingUpdateShowsTheSystemApprovalState(approvalRequired: Bool) async throws {
        let agent = try FakeAgent(reports: [Fixtures.state])
        let service = FakeSharingService()
        let failure = NSError(domain: NSPOSIXErrorDomain, code: Int(EPERM))
        service.changed = true
        service.status = .enabled
        service.updateFailure = (failure, approvalRequired ? .requiresApproval : .notRegistered)
        let model = AgentModel(agent: agent, sharingService: service)
        model.start()
        try await waitUntil {
            model.sharingApproval == (approvalRequired ? .required : .failed(failure.localizedDescription))
        }
        #expect(service.updates == 1)
        #expect(service.registrations == 0)
    }

    @Test func approvingTheNotificationClearsTheVisibleNoticeOnAnIdleAgent() async throws {
        let agent = try FakeAgent(reports: [Fixtures.state])
        let service = FakeSharingService()
        let model = AgentModel(agent: agent, sharingService: service)
        model.start()
        try await waitUntil { model.sharingApproval == .required }

        let notice = SharingApprovalNotice(approval: .required, refresh: model.refreshSharingApproval)
        let window = NSWindow(contentViewController: NSHostingController(rootView: notice))
        window.orderBack(nil)
        defer { window.orderOut(nil) }
        service.status = .enabled
        try await waitUntil { model.sharingApproval == nil }
        #expect(service.registrations == 1)
        #expect(await agent.received.isEmpty)
    }

    @Test(arguments: [false, true])
    func internetSharingFollowsThePreferenceAndSystemApproval(initiallyEnabled: Bool) async throws {
        var state = try Fixtures.state
        state.sharing.enabled = initiallyEnabled
        let agent = FakeAgent(reports: [state])
        let service = FakeSharingService()
        let model = AgentModel(agent: agent, sharingService: service)
        model.start()
        try await waitUntil { model.state != nil }
        if !initiallyEnabled {
            #expect(service.registrations == 0)
            state.sharing.enabled = true
            await agent.publish(state)
        }
        try await waitUntil { model.sharingApproval == .required }
        #expect(service.registrations == 1)

        service.status = .enabled
        model.refreshSharingApproval()
        #expect(model.sharingApproval == nil)
        service.status = .requiresApproval
        model.refreshSharingApproval()
        #expect(model.sharingApproval == .required)

        state.sharing.enabled = false
        await agent.publish(state)
        try await waitUntil { model.state?.sharing.enabled == false }
        #expect(model.sharingApproval == nil)
        #expect(service.registrations == 1)
        #expect(await agent.received.isEmpty)
    }

    @Test func theModelFollowsTheAgent() async throws {
        let state = try Fixtures.state
        let agent = FakeAgent(reports: [state])
        let model = AgentModel(agent: agent)
        #expect(model.state == nil)
        model.start()
        try await waitUntil { model.state != nil }
        #expect(model.state == state)
        var next = state
        next.hubs[0].ports[1].device = "iPhone"
        await agent.publish(next)
        try await waitUntil { model.state?.devices[1].name == "iPhone" }
    }

    @Test func anAgentOfAnotherVersionIsRestartedOnce() async throws {
        var state = try Fixtures.state
        state.version = "0.0.1"
        let agent = FakeAgent(reports: [state])
        let restarts = Restarts()
        let model = AgentModel(agent: agent) { await restarts.count() }
        model.start()
        try await waitUntil { await restarts.total == 1 }
        #expect(model.state == nil)
        await agent.publish(state)
        try await waitUntil { model.state != nil }
        #expect(await restarts.total == 1)
    }

    @Test func anAgentWhoseStateCannotBeReadIsRestarted() async throws {
        let agent = FakeAgent(reports: [])
        let restarts = Restarts()
        let model = AgentModel(agent: agent) { await restarts.count() }
        model.start()
        await agent.fail(with: DecodingError.dataCorrupted(.init(codingPath: [], debugDescription: "another build's state")))
        try await waitUntil { await restarts.total == 1 }
        #expect(model.state == nil)
    }

    @Test func menuStatusFollowsConnectedHubsAndPortLights() throws {
        var state = try Fixtures.state
        #expect(MenuBarStatus(nil) == .offline)
        #expect(MenuBarStatus(state) == .fault)
        state.hubs[0].ports.removeAll { $0.light.hue == .red }
        state.images.fetch = nil
        #expect(MenuBarStatus(state) == .busy)
        state.hubs[0].ports.removeAll { $0.light.pulse }
        #expect(MenuBarStatus(state) == .ready)
        state.hubs[0].ports[0].run = .init(steps: [.init(kind: .setRegion, state: .active)])
        #expect(MenuBarStatus(state) == .busy)
        state.hubs[0].ports[0].run?.steps[0].state = .complete
        #expect(MenuBarStatus(state) == .ready)
        state.images.fetch = try Fixtures.state.images.fetch
        #expect(MenuBarStatus(state) == .busy)
        state.hubs[0].notice = "Cannot read hub"
        #expect(MenuBarStatus(state) == .fault)
        state.hubs = []
        #expect(MenuBarStatus(state) == .offline)
    }

    /// Allow time for the 2-second reconnect delay.
    private func waitUntil(_ done: () async -> Bool) async throws {
        for _ in 0 ..< 400 {
            if await done() {
                return
            }
            try await Task.sleep(for: .milliseconds(10))
        }
        Issue.record("the condition never held")
    }
}

private final class FakeSharingService: SharingService {
    var status: SMAppService.Status = .notRegistered
    var changed = false
    var updateFailure: (NSError, SMAppService.Status)?
    var needsUpdate: Bool {
        changed && status == .enabled
    }

    private(set) var updates = 0
    private(set) var registrations = 0

    func register() throws {
        registrations += 1
        status = .requiresApproval
        throw NSError(domain: SMAppServiceErrorDomain, code: Int(kSMErrorLaunchDeniedByUser))
    }

    func update() async throws {
        updates += 1
        await Task.yield()
        if let (error, next) = updateFailure {
            status = next
            throw error
        }
        changed = false
    }
}

private actor Restarts {
    private(set) var total = 0

    func count() {
        total += 1
    }
}
