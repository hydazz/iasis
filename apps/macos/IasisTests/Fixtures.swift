import Foundation
import Testing

nonisolated enum Fixtures {
    static let stateLine = #"""
    {"state":{"version":"0.1.0","overall":"attention","hubs":[{"serial":"A0000000A5150010","name":"Repair Bench","title":"Repair Bench","session":77,"firmware":"0.1.0","upstream_mbps":10000,"supply":"external","supply_profiles":[],"pool":{"budget_mw":70443,"reserved_mw":69662},"host":true,"restores":true,"brightness":50,"notice":null,"ports":[
    {"number":1,"connected_devices":[],"power_cycle":false,"power_policy":{"mode":"automatic"},"switchable":true,"generation":1,"enabled":true,"occupied":false,"status":{"state":"empty"},"light":{"hue":"off","pulse":false,"dim":false},"usb":null,"link":null,"debug_usb":false,"feed":"off","power":null,"reserved_mw":0,"fault":null,"dfu":false,"restart":false,"advance_setup":null,"restore":false,"job":null,"operations":[]},
    {"number":2,"connected_devices":[],"power_cycle":true,"power_policy":{"mode":"automatic"},"switchable":true,"generation":2,"enabled":true,"occupied":true,"status":{"state":"dfu"},"device":"MacBook Air (13-inch, M5)","kind":"macbook","model":"Mac17,3","serial":"TESTDEVICE23","mode":"dfu","ecid":"00100000a5150007","usb":"apple","link":"usb2","debug_usb":true,"light":{"hue":"green","pulse":false,"dim":false},"feed":"external","power":{"agreement":"pd","millivolts":9000,"milliamps":3000},"reserved_mw":28440,"fault":null,"dfu":false,"restart":true,"advance_setup":null,"restore":false,"job":null,"operations":[]},
    {"number":3,"connected_devices":[],"power_cycle":false,"power_policy":{"mode":"automatic"},"switchable":false,"generation":3,"enabled":true,"occupied":true,"status":{"state":"working","kind":"restore","percent":43},"device":"iPad","kind":"ipad","mode":"restore","usb":"apple","link":"usb2","debug_usb":false,"light":{"hue":"purple","pulse":true,"dim":false},"feed":"external","power":{"agreement":"pd","millivolts":5000,"milliamps":3000},"reserved_mw":16740,"fault":null,"dfu":false,"restart":false,"advance_setup":null,"restore":false,"job":2,"operations":[{"kind":"restore","state":"running","status":"43%"}]},
    {"number":4,"connected_devices":[],"power_cycle":true,"power_policy":{"mode":"automatic"},"switchable":true,"generation":4,"enabled":true,"occupied":true,"status":{"state":"finished","kind":"restore"},"ecid":"00020000a5150009","usb":"apple","link":"usb3","debug_usb":false,"light":{"hue":"green","pulse":false,"dim":false},"feed":"external","power":{"agreement":"pd","millivolts":9000,"milliamps":2600},"reserved_mw":24482,"fault":null,"dfu":true,"restart":true,"advance_setup":null,"restore":true,"job":1,"operations":[{"kind":"restore","state":"complete","status":"Complete"}]},
    {"number":5,"connected_devices":[],"power_cycle":false,"power_policy":{"mode":"automatic"},"switchable":true,"generation":5,"enabled":true,"occupied":true,"status":{"state":"fault"},"light":{"hue":"red","pulse":false,"dim":false},"usb":null,"link":null,"debug_usb":false,"feed":"off","power":null,"reserved_mw":0,"fault":"Protection tripped","dfu":false,"restart":false,"advance_setup":null,"restore":false,"job":null,"operations":[]}]}],
    "updating_hubs":[],
    "jobs":[
    {"id":1,"can_cancel":false,"kind":"restore","hub":"A0000000A5150010","port":4,"started_at":"2027-01-15T05:14:20Z","finished_at":"2027-01-15T05:39:20Z","operations":[{"kind":"restore","state":"complete","status":"Complete"}],"run":{"ecid":"00020000a5150009","steps":[{"kind":"restore","state":"complete","system":{"os":"macOS","version":"27.2.1","build":"26B131"},"progress":{"name":"Complete","percent":100}}]}},
    {"id":2,"can_cancel":false,"kind":"restore","hub":"A0000000A5150010","port":3,"device":"iPad","started_at":"2027-01-15T05:40:00Z","operations":[{"kind":"restore","state":"running","status":"43%"}],"run":{"ecid":null,"steps":[{"kind":"restore","state":"active","system":{"os":"iPadOS","version":"27.2.1","build":"24B156"},"progress":{"name":"Sending filesystem","percent":43}},{"kind":"set_region","state":"pending","language":{"language":"en-AU","locale":"en_AU"}},{"kind":"activate","state":"pending"},{"kind":"request_enrollment","state":"pending"}]}}],
    "images":{"images":[
    {"id":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","os":"macOS","version":"27.2.1","build":"26B131","bytes":25595954706,"models":[{"identifier":"MacBookAir10,1","name":"MacBook Air (M1, Late 2020)","ambiguous":false,"kind":"macbook"},{"identifier":"Macmini9,1","name":"Mac mini (M1, Late 2020)","ambiguous":false,"kind":"mac_mini"}],"ready":true,"error":null,"path":"/Users/Shared/Iasis/images/UniversalMac_27.2.1_26B131_Restore.ipsw","in_use":false},
    {"id":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","os":"iPadOS","version":"27.2.1","build":"24B156","bytes":10941876409,"models":[],"ready":false,"error":null,"path":null,"in_use":false}],
    "fetch":{"id":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","version":"27.2.1","build":"24B156","bytes":10941876409,"done":4704986855}},
    "sharing":{"enabled":true,"ready":true,"problem":null,
    "ports":[{"hub":"A0000000A5150010","port":3,"active":true},{"hub":"A0000000A5150010","port":4,"active":false,"problem":"Cannot open USB interface"}]},
    "restore_settings":{"shutdown_macs":false,"advance_setup":false,"setup":{"language":"en-AU","locale":"en_AU","enroll":false}},
    "supervision":{"name":"Iasis on bench","certificate":"MIIBszCCAVmgAwIBAgIIb3Vy","fingerprint":"3F:2A:9C:00:5B:E1:47:D8:6C:21:A0:9E:44:B7:13:C5:8D:F2:06:7A:19:E4:BB:30:52:C8:0D:6F:A1:93:27:E5","problem":null},
    "missing":[]}}
    """#

    /// The agent's wire examples, which the contract generates.
    static func contract(_ name: String) throws -> Data {
        let fixtures = URL(filePath: #filePath)
            .deletingLastPathComponent()
            .appending(path: "../../../crates/api/fixtures")
            .standardized
        return try Data(contentsOf: fixtures.appending(path: name))
    }

    static var state: AgentState {
        get throws {
            guard case let .state(state) = try AgentReply(line: Data(stateLine.utf8)) else {
                throw AgentError.unavailable
            }
            return state
        }
    }
}

/// Allows time for the model's 2-second reconnect delay.
func waitUntil(_ done: () async -> Bool) async throws {
    for _ in 0 ..< 400 {
        if await done() {
            return
        }
        try await Task.sleep(for: .milliseconds(10))
    }
    Issue.record("the condition never held")
}

actor FakeAgent: AgentService {
    private var requests: [AgentRequest] = []
    private let stream = AsyncThrowingStream<AgentState, any Error>.makeStream()

    init(reports: [AgentState]) {
        for report in reports {
            stream.continuation.yield(report)
        }
    }

    var received: [AgentRequest] {
        requests
    }

    nonisolated func states() -> AsyncThrowingStream<AgentState, any Error> {
        stream.stream
    }

    func publish(_ state: AgentState) {
        stream.continuation.yield(state)
    }

    func send(_ request: AgentRequest) async throws {
        requests.append(request)
    }

    func catalog() async throws -> [AgentState.CatalogModel] {
        []
    }

    func releases(of _: String) async throws -> [AgentState.Release] {
        []
    }

    func exportSupervision(password _: String) async throws -> String {
        ""
    }

    nonisolated func timeline(hub _: String, port _: Int) -> AsyncThrowingStream<Timeline, any Error> {
        AsyncThrowingStream { _ in }
    }

    func report() async throws -> String {
        ""
    }

    private var trust: AsyncThrowingStream<Void, any Error>.Continuation?
    private var waiting: AsyncThrowingStream<Void, any Error>?

    func requireTrust() {
        let (stream, continuation) = AsyncThrowingStream.makeStream(of: Void.self)
        waiting = stream
        trust = continuation
    }

    func answerTrust(_ error: AgentError? = nil) {
        trust?.finish(throwing: error)
    }

    func plan(_ hubs: [RestoreSelection], operation: DeviceOperation, instruction: @MainActor @Sendable (String) -> Void) async throws -> AgentReply {
        requests.append(.plan(hubs: hubs, operation: operation))
        if let waiting {
            await instruction("Pairing requested")
            for try await _ in waiting {}
        }
        if operation == .revive { return .prepared(hubs) }
        let devices = hubs.flatMap { hub in
            hub.targets.compactMap { target in
                target.ecid.map { AgentState.Planned(hub: hub.hub, port: target.port, ecid: $0) }
            }
        }
        return .plan(AgentState.RestorePlan(devices: devices, options: .init(advanceSetup: false)))
    }

    func importImage(_: URL, progress _: @escaping @Sendable (Int64) -> Void) async throws {}
}
