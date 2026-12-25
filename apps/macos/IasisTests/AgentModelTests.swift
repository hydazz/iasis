import Foundation
import ServiceManagement
import Testing

struct AgentModelTests {
    @Test func aFailedAgentReplacementCanBeRetriedWithoutAConnection() async throws {
        let service = FakeHelperService()
        let failure = NSError(domain: NSPOSIXErrorDomain, code: Int(EPERM))
        service.status = .enabled
        service.changed = true
        service.updateFailure = (failure, .notRegistered)
        let model = AgentModel(agent: FakeAgent(reports: []), agentService: service)
        model.start()
        try await waitUntil { model.registrationProblem == failure.localizedDescription }
        #expect(service.updates == 1)
        #expect(!model.agentNeedsApproval)

        model.registerAgent()
        try await waitUntil { model.agentNeedsApproval }
        #expect(service.registrations == 1)
        #expect(model.registrationProblem == nil)
    }

    @Test func aSingleDropImportsEveryImageInOrder() async throws {
        let urls = ["ipsw", "IPSW"].map { URL.temporaryDirectory.appending(path: "\(UUID()).\($0)") }
        defer { for url in urls { try? FileManager.default.removeItem(at: url) } }
        for url in urls { try Data([0]).write(to: url) }
        let agent = FakeAgent(reports: [])
        let model = AgentModel(agent: agent)
        model.importImages(urls)
        try await waitUntil { await agent.imports == urls && model.importing == nil }
    }

    @Test func aMissingImageFailsBeforeUpload() {
        let missing = URL.temporaryDirectory.appending(path: "\(UUID()).ipsw")
        #expect(throws: CocoaError.self) { try AgentModel.Importing(file: missing) }
    }

    @Test(arguments: [false, true])
    func aFailedSharingUpdateShowsTheSystemApprovalState(approvalRequired: Bool) async throws {
        let agent = try FakeAgent(reports: [Fixtures.state])
        let service = FakeHelperService()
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
        let service = FakeHelperService()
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

    @Test(arguments: [false, true])
    func activeWorkSurvivesHubRemoval(flashingHub: Bool) async throws {
        var state = try Fixtures.state
        state.hubs = []
        if flashingHub {
            state.jobs.removeAll { $0.finishedAt == nil }
            state.updatingHubs = ["A0000000A5150010"]
        }
        let agent = FakeAgent(reports: [state])
        let model = AgentModel(agent: agent)
        model.start()
        try await waitUntil { model.hasActiveWork == true }
        if flashingHub {
            state.updatingHubs.removeAll()
        } else {
            for index in state.jobs.indices where state.jobs[index].finishedAt == nil {
                state.jobs[index].finishedAt = .now
                state.jobs[index].operations = [.init(kind: .restore, state: .complete, status: "Complete")]
            }
        }
        await agent.publish(state)
        try await waitUntil { model.hasActiveWork == false }
    }
}

private final class FakeHelperService: HelperService {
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
