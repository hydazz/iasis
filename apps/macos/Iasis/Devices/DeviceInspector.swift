import SwiftUI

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
            if device.isApple, device.port.status != .identifying {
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
        if let system = device.port.system {
            LabeledContent(system.os, value: "\(system.version) (\(system.build))")
        }
        if let serial = device.port.serial {
            LabeledContent("Serial Number", value: serial)
        }
        if let ecid = device.ecid {
            LabeledContent("ECID", value: ecid)
        }
    }

    @ViewBuilder private var connection: some View {
        LabeledContent("Port", value: "\(device.hubTitle) · \(device.port.number)")
        LabeledContent("USB", value: device.usb)
        if let power = device.port.power {
            LabeledContent("Power", value: power.reading)
        }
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
    }
}

private struct DeviceHeader: View {
    let device: Device

    var body: some View {
        HStack(spacing: 10) {
            DeviceImage(symbol: device.symbol ?? DeviceSymbol.unknown)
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
    var isApple: Bool {
        // Without USB, the agent only names Apple devices.
        port.usb == .apple || port.ecid != nil || port.model != nil || (port.usb == .absent && port.device != nil)
    }
}
