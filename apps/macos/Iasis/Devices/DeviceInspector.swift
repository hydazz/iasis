import SwiftUI

struct DeviceInspector: View {
    let device: Device
    let model: AgentModel
    let showsPower: Bool
    @Environment(\.openWindow) private var openWindow

    var body: some View {
        Form {
            if showsPower {
                PowerButtons(devices: [device], model: model)
                PowerPolicyEditor(devices: [device], model: model)
                Section {
                    Button("Power Timeline") { openWindow(value: device.id) }
                }
            } else if let name = device.name {
                Section {} header: {
                    DeviceHeader(device: device, name: name)
                }
            }
            // A section with no rows still takes its spacing.
            if device.note != nil || hasActivity {
                Section {
                    if let note = device.note {
                        Label(note.detail ?? note.text, systemImage: note.alert ? "exclamationmark.triangle" : "info.circle")
                    }
                    if hasActivity { activity }
                }
            }
            if showsPower {
                Section { power }
            } else {
                if device.port.fault != nil || !device.port.enabled {
                    PowerButtons(devices: [device], model: model)
                }
                details
            }
        }
        .formStyle(.grouped)
        .textSelection(.enabled)
    }

    @ViewBuilder private var details: some View {
        if device.hasIdentity {
            Section { identity }
        }
        Section { connection }
        if let cable = device.port.cable {
            Section {
                DisclosureGroup("Cable Details") {
                    let kind = cable.active ? "Active" : "Passive"
                    LabeledContent("Cable Type", value: cable.supported ? kind : "\(kind) (unsupported)")
                    if let current = cable.milliamps {
                        LabeledContent("Rated Current", value: current == 0 ? "No VBUS" : amps(current))
                    }
                    if let usb = cable.usb {
                        LabeledContent("USB Rating", value: usb)
                            .help("USB signalling per lane reported by the cable marker.")
                    }
                }
            }
        }
        if !device.port.connectedDevices.isEmpty {
            Section("Connected Devices") {
                ForEach(device.port.connectedDevices.indices, id: \.self) { index in
                    let usb = device.port.connectedDevices[index]
                    Text("\(usb.product ?? "Unknown Device") (\(usb.usbID))")
                        .help(usb.vendor ?? "")
                }
            }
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
        switch device.port.status {
        // A running operation shows its own restart.
        case .restarting where device.port.operations.contains { $0.state == .running }: nil
        case .restarting, .enteringDfu, .dfuUnconfirmed: device.activity
        default: device.port.operations.isEmpty ? device.activity : nil
        }
    }

    @ViewBuilder private var identity: some View {
        if let state = device.state {
            LabeledContent("State", value: state)
        }
        if let system = device.port.system {
            LabeledContent("System", value: "\(system.os) \(system.version) (\(system.build))")
        }
        if let usb = device.port.usbDevice {
            LabeledContent("USB ID", value: usb.usbID)
                .help(usb.vendor ?? "")
        }
        if let serial = device.port.serial {
            LabeledContent("Serial Number", value: serial)
        }
        if let ecid = device.ecid {
            LabeledContent("ECID", value: ecid)
        }
    }

    @ViewBuilder private var power: some View {
        electrical
        if device.port.reservedMw > 0 {
            LabeledContent("Reserved", value: watts(device.port.reservedMw))
        }
    }

    @ViewBuilder private var electrical: some View {
        if let source = device.alternateSource {
            LabeledContent("Power Source", value: source)
        }
        if showsPower || device.port.power?.agreement == .supply {
            VoltageRow(device: device, model: model)
        }
        if let power = device.port.power, !showsPower || power.agreement != .supply {
            LabeledContent(power.quantity, value: power.reading)
        }
        if let output = device.output {
            LabeledContent("Output", value: output)
        }
    }

    @ViewBuilder private var connection: some View {
        PortField(hub: device.hubTitle, number: device.port.number)
        if let label = device.port.label {
            LabeledContent("Label", value: label)
        }
        if let usb = device.usb {
            LabeledContent("USB Link", value: usb)
        }
        if let partner = device.port.pdPartner {
            LabeledContent("PD Partner", value: partner.vendor.map { "\($0) (\(partner.usbID))" } ?? partner.usbID)
        }
        electrical
        // The agent shares only with a booted Apple device on USB, so other devices have no row.
        if let sharing = device.sharing {
            if let problem = sharing.problem {
                LabeledContent("Internet Sharing") {
                    Text(problem).foregroundStyle(.red)
                }
            } else {
                LabeledContent("Internet Sharing", value: sharing.active ? "Active" : "Inactive")
            }
        }
        if let orientation = device.port.orientation {
            LabeledContent("CC Orientation", value: orientation)
        }
    }
}

struct PortField: View {
    let hub: String
    let number: Int

    var body: some View {
        LabeledContent("Port", value: "\(hub) · \(number)")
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
