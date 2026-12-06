import Foundation
@testable import Iasis
import Testing

nonisolated enum Fixtures {
    static let stateLine = #"""
    {"state":{"version":"0.1.0","hubs":[{"serial":"a0000000a5150010","name":"Repair Bench","session":77,"firmware":"0.1.0","upstream_mbps":10000,"supply":"brick","pool":{"budget_mw":70443,"allocated_mw":68970},"host":true,"restores":true,"brightness":50,"notice":null,"ports":[
    {"number":1,"light":{"hue":"off","pulse":false,"dim":false},"occupied":false,"generation":1,"usb":null,"link":null,"power":null,"allocated_mw":0,"fault":null,"dfu":false,"reboot":false,"advance_setup":null,"restore":false,"enabled":true,"job":null,"hint":null,"run":null},
    {"number":2,"light":{"hue":"green","pulse":false,"dim":false},"occupied":true,"generation":2,"device":"MacBook Air (13-inch, M5)","model":"Mac17,3","serial":"TESTDEVICE23","mode":"kis_dfu","ecid":"00100000a5150007","usb":"apple","link":"usb2","power":{"source":"pd","millivolts":9000,"milliamps":3000},"allocated_mw":28350,"fault":null,"dfu":false,"reboot":true,"advance_setup":null,"restore":false,"enabled":true,"job":null,"hint":null,"run":null},
    {"number":3,"light":{"hue":"purple","pulse":true,"dim":false},"occupied":true,"generation":3,"device":"iPad","mode":"restore","usb":"apple","link":"usb2","power":{"source":"pd","millivolts":5000,"milliamps":3000},"allocated_mw":16050,"fault":null,"dfu":false,"reboot":false,"advance_setup":null,"restore":false,"enabled":true,"job":{"phase":"Running","operation":"restore"},"run":{"ecid":null,"steps":[{"kind":"restore","state":"active","system":{"os":"iPadOS","version":"27.2.1","build":"24B156"},"progress":{"name":"Sending Filesystem","percent":43}},{"kind":"set_region","state":"pending","language":{"language":"en-AU","locale":"en_AU"}},{"kind":"activate","state":"pending"},{"kind":"request_enrollment","state":"pending"}]}},
    {"number":4,"light":{"hue":"green","pulse":false,"dim":false},"occupied":true,"generation":4,"ecid":"00020000a5150009","usb":"apple","link":"usb3","power":{"source":"pd","millivolts":9000,"milliamps":2600},"allocated_mw":24570,"fault":null,"dfu":true,"reboot":true,"advance_setup":null,"restore":true,"enabled":true,"job":null,"run":{"ecid":"00020000a5150009","steps":[{"kind":"restore","state":"complete","system":{"os":"macOS","version":"27.2.1","build":"26B131"},"progress":{"name":"Complete","percent":100}}]}},
    {"number":5,"light":{"hue":"red","pulse":false,"dim":false},"occupied":true,"generation":5,"usb":null,"link":null,"power":null,"allocated_mw":0,"fault":"Protection tripped","dfu":false,"reboot":false,"advance_setup":null,"restore":false,"enabled":true,"job":null,"hint":null,"run":null}]}],
    "updating_hubs":[],"jobs":[],
    "images":{"images":[
    {"id":"UniversalMac_27.2.1_26B131_Restore.ipsw","os":"macOS","version":"27.2.1","build":"26B131","bytes":25595954706,"models":["MacBook Air (M1, Late 2020)","Mac mini (M1, Late 2020)","MacBook Pro (M3 Max, 14-inch, Nov 2023)"],"ready":true,"error":null,"path":"/Users/Shared/Iasis/images/UniversalMac_27.2.1_26B131_Restore.ipsw","in_use":false},
    {"id":"iPad_Fall_2022_27.2.1_24B156_Restore.ipsw","os":"iPadOS","version":"27.2.1","build":"24B156","bytes":10941876409,"models":["iPad (WiFi, 10th generation)"],"ready":false,"error":null,"path":null,"in_use":false}],
    "fetch":{"id":"iPad_Fall_2022_27.2.1_24B156_Restore.ipsw","version":"27.2.1","build":"24B156","bytes":10941876409,"done":4704986855}},
    "sharing":{"enabled":true,"problem":null,
    "ports":[{"hub":"a0000000a5150010","port":3,"active":true},{"hub":"a0000000a5150010","port":4,"active":false,"problem":"Cannot open USB interface"}]},
    "restore_settings":{"shutdown_macs":false,"advance_setup":false,"setup":{"language":"en-AU","locale":"en_AU","enroll":false}},
    "supervision":{"name":"Iasis on bench","certificate":"MIIBszCCAVmgAwIBAgIIb3Vy","problem":null},
    "missing":[]}}
    """#

    static func decode(_ line: String) throws -> AgentReply {
        try AgentReply(line: Data(line.utf8))
    }

    static var state: AgentState {
        get throws {
            guard case let .state(state) = try decode(stateLine) else {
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

    func fail(with error: any Error) {
        stream.continuation.finish(throwing: error)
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

    func report() async throws -> String {
        ""
    }

    func plan(_ hubs: [RestoreSelection]) async throws -> [AgentState.Planned] {
        requests.append(.plan(hubs: hubs))
        return hubs.flatMap { hub in
            hub.targets.compactMap { target in
                target.ecid.map { AgentState.Planned(hub: hub.hub, port: target.port, ecid: $0) }
            }
        }
    }

    func importImage(_: URL, progress _: @escaping @Sendable (Int64) -> Void) async throws {}
}
