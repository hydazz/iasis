import Foundation
@testable import Iasis
import Testing

struct ContractTests {
    private static let fixtures = URL(filePath: #filePath)
        .deletingLastPathComponent()
        .appending(path: "../../../crates/api/fixtures")
        .standardized

    @Test func theStateReadsWhole() throws {
        let json = try fixture("state.json")
        let reply = try AgentReply(line: Data(#"{"state":"#.utf8) + json + Data("}".utf8))
        guard case let .state(state) = reply else {
            Issue.record("read as \(reply)")
            return
        }
        #expect(try members(written(state)) == members(json))
    }

    @Test func everyReplyReadsWhole() throws {
        let examples = try #require(JSONSerialization.jsonObject(with: fixture("replies.json")) as? [Any])
        for example in examples {
            let line = try JSONSerialization.data(withJSONObject: example, options: .fragmentsAllowed)
            #expect(try members(written(AgentReply(line: line))) == members(line))
        }
    }

    @Test func everyRequestIsWrittenAsTheAgentReadsIt() throws {
        let hub = "80000000a515000f"
        let identity = "MIIJ4QIBAzCCCZcGCSqGSIb3DQEHAaCCCYgEggmEMIIJgDCCBDcGCSqGSIb3DQEH"
        let selection = [RestoreSelection(hub: hub, session: 3, targets: [.init(port: 2, generation: 7, ecid: "00020000a5150009")])]
        let requests: [AgentRequest] = [
            .state,
            .watch,
            .plan(hubs: selection),
            .restore(ecids: ["00020000a5150009"], latest: true),
            .revive(hubs: selection, latest: false),
            .dfu(hubs: selection),
            .reboot(hubs: selection),
            .advanceSetup(hubs: selection),
            .power(hub: hub, port: 2, on: true),
            .debugUsb(hub: hub, port: 1, on: true),
            .rename(hub: hub, name: "Bench A"),
            .brightness(hub: hub, percent: 50),
            .update(hub: hub, bytes: 518_144),
            .sharing(enabled: true),
            .restoreSettings(RestoreOptions(advanceSetup: true, setup: .init(language: "en-AU", locale: "en_AU"))),
            .createSupervision,
            .importSupervision(pkcs12: identity, password: "correct horse"),
            .exportSupervision(password: "correct horse"),
            .download(model: "MacBookAir10,1", build: "26B131"),
            .releases(model: "MacBookAir10,1"),
            .importImage(name: "UniversalMac_27.2.1_26B131_Restore.ipsw", bytes: 19_000_000_000),
            .remove(image: "26B131-UniversalMac_27.2.1_26B131_Restore.ipsw"),
            .catalog,
            .diagnostics(hub: hub),
            .report,
        ]
        let lines = try requests.map { try $0.line() }
        let sent = Data("[".utf8) + lines.joined(separator: Data(",".utf8)) + Data("]".utf8)
        #expect(try members(sent) == members(fixture("requests.json")))
    }

    @Test func aSettingsChangeNamesOnlyWhatItChanges() throws {
        let encoder = JSONEncoder()
        encoder.outputFormatting = .sortedKeys
        for (request, expected) in [
            (AgentRequest.restoreSettings(RestoreOptions(shutdownMacs: true)), #"{"op":"restore_settings","shutdown_macs":true}"#),
            (.restoreSettings(RestoreOptions(setup: .init(enroll: false))), #"{"op":"restore_settings","setup":{"enroll":false}}"#),
        ] {
            #expect(try String(decoding: encoder.encode(request), as: UTF8.self) == expected)
        }
    }

    @Test func anUnknownReplyIsRejected() {
        #expect(throws: DecodingError.self) { try AgentReply(line: Data(#""unknown""#.utf8)) }
        #expect(throws: DecodingError.self) { try AgentReply(line: Data(#"{"surprise":1}"#.utf8)) }
    }

    @Test(.enabled(if: ProcessInfo.processInfo.environment["IASIS_LIVE_AGENT"] != nil))
    func aRunningAgentsStateDecodes() async throws {
        let asked = ContinuousClock.now
        var states = AgentClient().states().makeAsyncIterator()
        let state = try #require(try await states.next())
        #expect(state.hubs.allSatisfy { $0.ports.count == 5 || $0.notice != nil || $0.update?.required == true })
        // The first snapshot must arrive even if the agent never sends another.
        #expect(ContinuousClock.now - asked < .seconds(1))
        _ = try await AgentClient().catalog()
    }

    private func fixture(_ name: String) throws -> Data {
        try Data(contentsOf: Self.fixtures.appending(path: name))
    }

    private func written(_ reply: AgentReply) throws -> Data {
        switch reply {
        case .ok: try written("ok")
        case let .error(message): try written(["error": message])
        case let .state(state): try written(["state": state])
        case let .catalog(models): try written(["catalog": models])
        case let .releases(releases): try written(["releases": releases])
        case let .jobs(ids): try written(["jobs": ids])
        case let .plan(planned): try written(["plan": planned])
        case let .supervision(identity): try written(["supervision": identity])
        case let .report(report): try written(["report": report])
        }
    }

    private func written(_ value: some Encodable) throws -> Data {
        let encoder = JSONEncoder()
        encoder.keyEncodingStrategy = .convertToSnakeCase
        encoder.dateEncodingStrategy = .iso8601
        return try encoder.encode(value)
    }

    /// Swift omits nil fields that the agent encodes as JSON null.
    private func members(_ json: Data) throws -> NSObject {
        func present(_ value: Any) -> Any {
            switch value {
            case let object as [String: Any]: object.filter { !($0.value is NSNull) }.mapValues(present)
            case let array as [Any]: array.map(present)
            default: value
            }
        }
        return try present(JSONSerialization.jsonObject(with: json, options: .fragmentsAllowed)) as! NSObject
    }
}
