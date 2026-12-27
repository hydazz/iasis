import Foundation
import Testing

struct ContractTests {
    @Test func theStateReadsWhole() throws {
        let json = try Fixtures.contract("state.json")
        let reply = try AgentReply(line: Data(#"{"state":"#.utf8) + json + Data("}".utf8))
        guard case let .state(state) = reply else {
            Issue.record("read as \(reply)")
            return
        }
        #expect(try members(written(state)) == members(json))
    }

    @Test func everyReplyReadsWhole() throws {
        let examples = try #require(JSONSerialization.jsonObject(with: Fixtures.contract("replies.json")) as? [Any])
        for example in examples {
            let line = try JSONSerialization.data(withJSONObject: example, options: .fragmentsAllowed)
            #expect(try members(written(AgentReply(line: line))) == members(line))
        }
    }

    @Test func everyRequestIsWrittenAsTheAgentReadsIt() throws {
        let hub = "80000000A515000F"
        let identity = "MIIJ4QIBAzCCCZcGCSqGSIb3DQEHAaCCCYgEggmEMIIJgDCCBDcGCSqGSIb3DQEH"
        let selection = [RestoreSelection(hub: hub, session: 3, targets: [.init(port: 2, generation: 7, ecid: "00020000a5150009")])]
        let requests: [AgentRequest] = [
            .state,
            .watch,
            .plan(hubs: selection, operation: .restore),
            .restore(
                devices: [ConfirmedDevice(ecid: "00020000a5150009", build: "26B131"), ConfirmedDevice(ecid: "00100000a5150007", build: nil)],
                latest: true,
                options: .init(shutdownMacs: false, advanceSetup: true, setup: .init(language: "en-AU", locale: "en_AU", enroll: true))
            ),
            .revive(hubs: selection, latest: false),
            .dfu(hubs: selection),
            .restart(hubs: selection),
            .advanceSetup(hubs: selection),
            .power(hub: hub, port: 2, on: true, supply: .init(millivolts: 9000, milliamps: 1500)),
            .setPowerPolicy(hub: hub, ports: [2, 3], policy: .init(mode: .limit, watts: 10)),
            .setPowerPolicy(hub: hub, ports: [2], policy: .init(mode: .supply, millivolts: 12000, milliamps: 1500)),
            .setPortLabel(hub: hub, port: 2, label: "Meters"),
            .powerCycle(hubs: selection),
            .debugUsb(hub: hub, port: 1, on: true),
            .rename(hub: hub, name: "Bench A"),
            .brightness(hub: hub, percent: 50),
            .update(hub: hub, bytes: 518_144),
            .savePreset(hub: hub, name: "Meters"),
            .renamePreset(hub: hub, name: "Meters", to: "Bench"),
            .applyPreset(hub: hub, name: "Meters"),
            .removePreset(hub: hub, name: "Meters"),
            .setBootPreset(hub: hub, name: "Meters"),
            .setBootPreset(hub: hub, name: nil),
            .sharing(enabled: true),
            .setConfirmation(hazard: .powerSupply, ask: false),
            .restoreSettings(RestoreOptions(advanceSetup: true, setup: .init(language: "en-AU", locale: "en_AU"))),
            .createSupervision,
            .checkSupervisionAccess,
            .importSupervision(pkcs12: identity, password: "correct horse"),
            .exportSupervision(password: "correct horse"),
            .download(model: "MacBookAir10,1", build: "26B131"),
            .releases(model: "MacBookAir10,1"),
            .importImage(name: "UniversalMac_27.2.1_26B131_Restore.ipsw", bytes: 19_000_000_000),
            .cancelDownload(image: String(repeating: "b", count: 64)),
            .retryDownload(image: String(repeating: "c", count: 64)),
            .remove(image: "233e85a09887579d47d0b195e7db72be7f204261059c6946f719acf6b300814f"),
            .catalog,
            .diagnostics(hub: hub),
            .timeline(hub: hub, port: 1, samples: true),
            .timeline(hub: hub, port: 1, samples: false),
            .report,
            .cancelJob(id: 7),
        ]
        let lines = try requests.map { try $0.line() }
        let sent = Data("[".utf8) + lines.joined(separator: Data(",".utf8)) + Data("]".utf8)
        #expect(try members(sent) == members(Fixtures.contract("requests.json")))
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

    private func written(_ reply: AgentReply) throws -> Data {
        switch reply {
        case .ok: try written("ok")
        case .firmwareCurrent: try written("firmware_current")
        case let .error(message): try written(["error": message])
        case let .state(state): try written(["state": state])
        case let .catalog(models): try written(["catalog": models])
        case let .releases(releases): try written(["releases": releases])
        case let .submission(result): try written(["submission": result])
        case let .jobs(ids): try written(["jobs": ids])
        case let .preparing(message): try written(["preparing": message])
        case let .prepared(hubs): try written(["prepared": hubs])
        case let .plan(planned): try written(["plan": planned])
        case let .supervision(identity): try written(["supervision": identity])
        case let .timeline(timeline): try written(["timeline": timeline])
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
