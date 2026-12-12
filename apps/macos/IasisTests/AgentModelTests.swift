import Foundation
import ServiceManagement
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
        try await waitUntil { model.sharingApproval == nil }
        service.status = .requiresApproval
        model.refreshSharingApproval()
        try await waitUntil { model.sharingApproval == .required }

        state.sharing.enabled = false
        await agent.publish(state)
        try await waitUntil { model.state?.sharing.enabled == false }
        #expect(model.sharingApproval == nil)
        #expect(service.registrations == 1)
        #expect(await agent.received.isEmpty)
    }

    @Test func aMalformedStateShowsItsError() async throws {
        let agent = FakeAgent(reports: [])
        let model = AgentModel(agent: agent)
        model.start()
        await agent.fail(with: DecodingError.dataCorrupted(.init(codingPath: [], debugDescription: "malformed step")))
        try await waitUntil { model.connectionProblem?.contains("malformed step") == true }
        #expect(model.state == nil)
    }

    @Test(arguments: [false, true])
    func activeWorkSurvivesHubRemoval(flashingHub: Bool) async throws {
        var state = try Fixtures.state
        state.hubs = []
        // The fixture's second job is under way.
        if flashingHub {
            state.jobs.removeLast()
            state.updatingHubs = ["a0000000a5150010"]
        }
        let agent = FakeAgent(reports: [state])
        let model = AgentModel(agent: agent)
        model.start()
        try await waitUntil { model.hasActiveWork == true }
        if flashingHub {
            state.updatingHubs.removeAll()
        } else {
            state.jobs[1].finishedAt = .now
            state.jobs[1].outcome = .succeeded
        }
        await agent.publish(state)
        try await waitUntil { model.hasActiveWork == false }
    }
}

private final class FakeSharingService: SharingService {
    var status: SMAppService.Status = .notRegistered
    var changed = false
    var updateFailure: (NSError, SMAppService.Status)?

    private(set) var updates = 0
    private(set) var registrations = 0

    func reconcileRegistration() async throws {
        if status == .notRegistered {
            registrations += 1
            status = .requiresApproval
            return
        }
        guard status == .enabled, changed else { return }
        updates += 1
        await Task.yield()
        if let (error, next) = updateFailure {
            status = next
            throw error
        }
        changed = false
    }
}
