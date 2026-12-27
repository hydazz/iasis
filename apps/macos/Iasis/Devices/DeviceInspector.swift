import SwiftUI

struct DeviceInspector: View {
    let device: Device
    let model: AgentModel
    let showsPower: Bool
    @Environment(\.openWindow) private var openWindow
    @State private var showsCable = false

    var body: some View {
        Form {
            if let name = device.name {
                Section {} header: {
                    DeviceHeader(device: device, name: name)
                }
            }
            if showsPower {
                PowerPolicyEditor(devices: [device], model: model)
            }
            // A section with no rows still takes its spacing.
            if device.display.note != nil || hasActivity {
                Section {
                    if let note = device.display.note {
                        if note.alert {
                            Label(note.text, systemImage: "exclamationmark.triangle")
                        } else {
                            Text(note.text)
                        }
                    }
                    if hasActivity { activity }
                }
            }
            if showsPower {
                Section {
                    Facts(facts: details.power, live: (device, model))
                    Button("Power Timeline") { openWindow(value: device.id) }
                } footer: {
                    PowerButtons(devices: [device], model: model)
                }
            } else {
                if device.port.fault != nil || !device.port.enabled {
                    PowerButtons(devices: [device], model: model)
                }
                facts
            }
        }
        .formStyle(.grouped)
        .textSelection(.enabled)
    }

    private var details: AgentState.PortDisplay.Details {
        device.display.details
    }

    @ViewBuilder private var facts: some View {
        if !details.identity.isEmpty {
            Section { Facts(facts: details.identity) }
        }
        Section { Facts(facts: details.connection, live: (device, model)) }
        if !details.cable.isEmpty {
            Section {
                DisclosureGroup(isExpanded: $showsCable) {
                    Facts(facts: details.cable)
                } label: {
                    Text("Cable Details")
                        .textSelection(.disabled)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .contentShape(.rect)
                        .onTapGesture { showsCable.toggle() }
                }
                // The binding alone can leave the group stale after switching back from Power.
                .animation(.default, value: showsCable)
            }
        }
        if !details.connected.isEmpty {
            Section("Connected Devices") { Facts(facts: details.connected) }
        }
    }

    private var hasActivity: Bool {
        !showsPower && (!device.port.operations.isEmpty || separateActivity != nil || device.needs != nil)
    }

    @ViewBuilder private var activity: some View {
        ForEach(device.port.operations, id: \.kind) { operation in
            OperationRow(operation: operation, device: device)
        }
        if let activity = separateActivity {
            HStack {
                ProgressMark(mark: device.mark, activity: nil)
                Text(activity)
            }
        }
        if let needs = device.needs {
            Label(needs.reason, systemImage: "exclamationmark.triangle")
            if let url = needs.url.flatMap(URL.init(string:)) {
                Link("Get \(needs.name)", destination: url)
            }
        }
    }

    private var separateActivity: String? {
        guard let activity = device.display.activity, activity.standalone else { return nil }
        return activity.help
    }
}

private struct OperationRow: View {
    let operation: AgentState.OperationSummary
    let device: Device

    var body: some View {
        HStack(alignment: .firstTextBaseline) {
            if operation.state == .running, operation.kind != .advanceSetup {
                VStack(alignment: .leading, spacing: 4) {
                    LabeledContent(operation.kind.title, value: operation.status)
                    if case let .progress(fraction) = device.mark {
                        InstallationProgress(fraction: fraction)
                    }
                    if case let .working(_, _, finish) = device.port.status, operation.detail != nil || finish != nil {
                        ProgressDetail(caption: operation.detail, finish: finish)
                    }
                }
            } else {
                ProgressMark(mark: operation.mark, activity: nil)
                    .accessibilityHidden(true)
                VStack(alignment: .leading, spacing: 4) {
                    if let value {
                        LabeledContent(operation.kind.title, value: value)
                    } else {
                        Text(operation.kind.title)
                    }
                    if let detail = operation.detail {
                        Text(detail).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                    }
                }
            }
        }
        .accessibilityElement(children: .combine)
        .accessibilityValue(operation.status)
    }

    private var value: String? {
        switch operation.state {
        case .complete:
            guard operation.kind == .restore, let system = device.job?.installedSystem else { return nil }
            return "\(system.os) \(system.version)"
        case .unconfirmed, .running:
            return operation.status
        case .failed, .intervention:
            return operation.detail == nil ? operation.status : nil
        }
    }
}

private struct DeviceHeader: View {
    let device: Device
    let name: String

    var body: some View {
        HStack(spacing: 10) {
            DeviceImage(symbol: device.symbol ?? DeviceSymbol.unknown)
                .font(.system(size: 26, weight: .light))
                .foregroundStyle(.secondary)
                .frame(width: 36, height: 36)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 1) {
                Text(name)
                    .lineLimit(2)
                    .font(.headline)
                    .foregroundStyle(.primary)
                if let model = device.port.model {
                    Text(model)
                        .foregroundStyle(.secondary)
                }
            }
            .lineLimit(1)
        }
        .help(name)
        .textCase(nil)
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

#Preview("Active Restore") {
    DeviceInspector(device: AgentState.preview.devices[0], model: DeviceBrowser.preview().model, showsPower: false)
}
