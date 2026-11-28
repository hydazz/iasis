import SwiftUI

/// What is known about the selected device: who it is, its operation and
/// anything it needs, then its identity and connection in fixed places.
struct DeviceInspector: View {
    let device: Device

    var body: some View {
        Form {
            Section {} header: {
                DeviceHeader(device: device)
            }
            // A section with no rows still takes its spacing.
            if hasStatus {
                Section { status }
            }
            if device.isApple {
                Section { identity }
            }
            Section { connection }
        }
        .formStyle(.grouped)
        .textSelection(.enabled)
    }

    private var hasStatus: Bool {
        device.attention != nil || device.run != nil || device.activity != nil || device.needs != nil
    }

    @ViewBuilder private var status: some View {
        if let note = device.attention {
            VStack(alignment: .leading, spacing: 4) {
                Text(note.text)
                    .foregroundStyle(note.alert ? AnyShapeStyle(.red) : AnyShapeStyle(.primary))
                if let detail = note.detail {
                    Text(detail).font(.callout).foregroundStyle(.secondary)
                }
            }
        }
        if let steps = device.run?.steps {
            ForEach(steps, id: \.kind) { step in
                OperationStepRow(step: step, waitingForImage: device.port.awaiting != nil)
            }
        } else if let activity = device.activity {
            HStack {
                ProgressMark(mark: device.mark, activity: activity)
                Text(activity)
            }
            .accessibilityElement(children: .combine)
        }
        if let needs = device.needs {
            Label(needs.reason, systemImage: "exclamationmark.triangle")
            if let url = needs.url.flatMap(URL.init(string:)) {
                Link("Get \(needs.name)", destination: url)
            }
        }
    }

    @ViewBuilder private var identity: some View {
        LabeledContent("State", value: device.state ?? "Unknown")
        if let serial = device.port.serial {
            LabeledContent("Serial Number", value: serial)
        }
        if let ecid = device.ecid {
            LabeledContent("ECID", value: ecid)
        }
    }

    @ViewBuilder private var connection: some View {
        LabeledContent("Port", value: "\(device.hubTitle) · \(device.port.number)")
        LabeledContent("USB", value: device.port.link?.title ?? "None")
        LabeledContent("Power", value: device.port.power?.reading ?? "None")
        if device.sharingEnabled {
            if let problem = device.sharing?.problem {
                LabeledContent("Internet Sharing") {
                    Text(problem).foregroundStyle(.red)
                }
            } else {
                LabeledContent("Internet Sharing", value: device.sharesInternet ? "Active" : "Inactive")
            }
        }
    }
}

/// The device's symbol beside its name and model identifier.
private struct DeviceHeader: View {
    let device: Device

    var body: some View {
        HStack(spacing: 10) {
            Image(systemName: device.symbol ?? DeviceSymbol.unknown)
                .font(.system(size: 26, weight: .light))
                .foregroundStyle(.secondary)
                .frame(width: 36, height: 36)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 1) {
                Text(device.name)
                    .font(.headline)
                    .foregroundStyle(.primary)
                if let model = device.port.model {
                    Text(model)
                        .foregroundStyle(.secondary)
                }
            }
            .lineLimit(1)
        }
        .help(device.name)
        .textCase(nil)
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

extension Device {
    /// An Apple device, so one with a state Apple names.
    var isApple: Bool {
        // Without USB, the agent only names Apple devices.
        port.usb == .apple || port.ecid != nil || port.model != nil || (port.usb == .absent && port.device != nil)
    }
}
