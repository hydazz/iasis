import SwiftUI

struct DeviceRowView: View {
    let device: Device
    let showsPower: Bool

    var body: some View {
        HStack(spacing: 8) {
            Text(device.port.number, format: .number)
                .monospacedDigit()
                .foregroundStyle(.secondary)
                .frame(width: 16)
                .accessibilityLabel(device.port.status == .empty ? "Port \(device.port.number), not connected" : "Port \(device.port.number)")
            MarkPlace(width: 20) {
                if let symbol = device.symbol {
                    DeviceImage(symbol: symbol)
                        .foregroundStyle(.secondary)
                        .accessibilityHidden(true)
                }
            }
            if let name = device.name {
                Text(name)
                    .foregroundStyle(device.port.device == nil ? .secondary : .primary)
                    .lineLimit(1)
                    .help(name)
            }
            if let note = device.note {
                Text(note.text)
                    .foregroundStyle(note.alert ? AnyShapeStyle(.red) : AnyShapeStyle(.secondary))
                    .lineLimit(1)
                    .layoutPriority(1)
            }
            Spacer(minLength: 8)
            if let label = device.port.label {
                Text(label)
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
                    .layoutPriority(1)
            }
            // The label stays put between the views because both take this width.
            HStack(spacing: 8) {
                if showsPower {
                    PowerColumns(port: device.port)
                } else {
                    ConnectionMarks(device: device)
                }
            }
            .frame(width: 164, alignment: .trailing)
            ProgressMark(mark: device.mark, activity: device.activity)
        }
        .accessibilityElement(children: .combine)
    }
}

/// Every row keeps the same columns, so a policy stays put as devices come and go.
private struct PowerColumns: View {
    let port: AgentState.Port

    var body: some View {
        Text(port.powerPolicy.mode == .automatic ? "" : port.powerPolicy.title)
            .foregroundStyle(.secondary)
            .frame(width: 100, alignment: .trailing)
        Group {
            if !port.enabled {
                Text("Off").foregroundStyle(.secondary)
            } else if port.feed == .host {
                Text("Host").help("5 V shared")
            } else if let power = port.power, power.agreement != .supply {
                Text(watts(power.millivolts * power.milliamps / 1000))
                    .help("\(port.feed.title) · \(power.reading)")
            } else if port.feed == .external {
                Text(port.feed.title)
            } else {
                Text("")
            }
        }
        .monospacedDigit()
        .frame(width: 56, alignment: .trailing)
    }
}

private struct ConnectionMarks: View {
    let device: Device

    var body: some View {
        HStack(spacing: 4) {
            MarkPlace {
                if device.port.enabled, let problem = device.sharing?.problem {
                    Image(systemName: "exclamationmark.triangle")
                        .foregroundStyle(.orange)
                        .help(problem)
                        .accessibilityLabel("USB internet sharing. \(problem)")
                } else if device.port.enabled, device.sharesInternet {
                    Image(systemName: DeviceSymbol.lan)
                        .help("Sharing internet over USB")
                        .accessibilityLabel("Sharing internet over USB")
                }
            }
            MarkPlace {
                if device.port.enabled, let link = device.port.link {
                    let title = link.title(mbps: device.port.linkMbps)
                    Image(systemName: "cable.connector")
                        .symbolRenderingMode(.palette)
                        .foregroundStyle(Color.secondary, link == .usb3 ? Color.accentColor : Color.secondary)
                        .help(title)
                        .accessibilityLabel(title)
                }
            }
            MarkPlace {
                if !device.port.enabled {
                    Image(systemName: "bolt.slash")
                        .help("Port Off")
                        .accessibilityLabel("Off")
                } else if let power = device.port.power, power.agreement != .typeC, power.milliamps > 0 {
                    Image(systemName: "bolt.fill")
                        .foregroundStyle(power.agreement == .supply ? AnyShapeStyle(.cyan) : AnyShapeStyle(.secondary))
                        .help(power.reading)
                        .accessibilityLabel("Powered, \(power.reading)")
                }
            }
        }
        .foregroundStyle(.secondary)
    }
}

/// Keeps a mark's place in the row when there's nothing to show.
private struct MarkPlace<Content: View>: View {
    var width: CGFloat = 18
    @ViewBuilder let content: Content

    var body: some View {
        Color.clear
            .frame(width: width, height: 18)
            .overlay { content }
    }
}

extension Mark {
    var symbol: (name: String, color: Color)? {
        switch self {
        case .complete: ("checkmark.circle.fill", .green)
        case .intervention: ("exclamationmark.circle.fill", .orange)
        case .failed: ("xmark.circle.fill", .red)
        case .unconfirmed: ("questionmark.circle.fill", .orange)
        case .progress, .none: nil
        }
    }
}

struct ProgressMark: View {
    let mark: Mark
    let activity: String?

    var body: some View {
        Group {
            if let symbol = mark.symbol {
                Image(systemName: symbol.name).foregroundStyle(symbol.color)
            } else if case let .progress(fraction?) = mark {
                ProgressView(value: fraction)
            } else if case .progress = mark {
                // A view that has shown a fraction doesn't spin once the fraction is nil.
                ProgressView()
            } else {
                Color.clear
            }
        }
        .progressViewStyle(.circular)
        .controlSize(.small)
        .frame(width: 18, height: 18)
        .help(activity ?? "")
        .accessibilityLabel(activity ?? "")
    }
}
