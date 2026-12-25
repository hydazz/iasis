import SwiftUI

struct DeviceRowView: View {
    let device: Device
    let showsPower: Bool
    let selected: Bool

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
            attachment
            if showsPower, let policy = device.display.policy {
                Text(policy).foregroundStyle(.secondary)
            }
            HStack(spacing: 8) {
                label.frame(maxWidth: .infinity, alignment: .leading)
                ConnectionMarks(display: device.display, showsPower: showsPower, selected: selected)
                    .fixedSize()
            }
            .frame(width: 180)
            ProgressMark(mark: device.mark, activity: device.display.activity?.help)
        }
        .accessibilityElement(children: .combine)
    }

    private var attachment: some View {
        HStack(spacing: 7) {
            if let name = device.display.name {
                ViewThatFits(in: .horizontal) {
                    Text(name.text).fixedSize()
                    Text(Device.shortName(name.text))
                }
                .foregroundStyle(name.placeholder ? .secondary : .primary)
                .lineLimit(1)
                .help(name.text)
            }
            if let status = showsPower ? device.display.powerStatus : device.display.status {
                Text(status.text)
                    .font(.callout)
                    .foregroundStyle(status.alert && !selected ? AnyShapeStyle(.red) : AnyShapeStyle(.secondary))
                    .fixedSize(horizontal: false, vertical: true)
                    .layoutPriority(1)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private var label: some View {
        Text(device.port.label ?? "")
            .foregroundStyle(.secondary)
            .lineLimit(1)
            .help(device.port.label ?? "")
    }
}

private struct ConnectionMarks: View {
    let display: AgentState.PortDisplay
    let showsPower: Bool
    let selected: Bool

    var body: some View {
        HStack(spacing: 4) {
            if showsPower {
                if let rating = display.rating {
                    Text(rating)
                        .monospacedDigit()
                        .foregroundStyle(.primary)
                        .help(display.power?.help ?? "")
                }
            } else {
                MarkPlace {
                    if let sharing = display.sharing {
                        Image(systemName: sharing.kind == .problem ? "exclamationmark.triangle" : DeviceSymbol.lan)
                            .foregroundStyle(sharing.kind == .problem ? AnyShapeStyle(.orange) : AnyShapeStyle(.secondary))
                            .help(sharing.help)
                            .accessibilityLabel(sharing.help)
                    }
                }
                MarkPlace {
                    if let link = display.link {
                        LinkMark(link: link)
                    }
                }
            }
            MarkPlace {
                if let power = display.power {
                    Image(systemName: power.kind.symbol)
                        .foregroundStyle(selected ? Color.primary : power.kind.color)
                        .help(power.help)
                        .accessibilityLabel(power.help)
                }
            }
        }
        .foregroundStyle(.secondary)
    }
}

/// A USB link, with the accent colour marking USB 3.
struct LinkMark: View {
    let link: AgentState.Mark<AgentState.USBLink>

    var body: some View {
        Image(systemName: "cable.connector")
            .symbolRenderingMode(.palette)
            .foregroundStyle(Color.secondary, link.kind == .usb3 ? Color.accentColor : Color.secondary)
            .help(link.help)
            .accessibilityLabel(link.help)
    }
}

private extension AgentState.PortDisplay.PowerMark {
    var symbol: String {
        switch self {
        case .on: "bolt.fill"
        case .supply: "bolt.circle.fill"
        case .off: "bolt.slash"
        case .waiting: "clock"
        case .fault: "exclamationmark.triangle.fill"
        }
    }

    var color: Color {
        switch self {
        case .supply: .cyan
        case .fault: .red
        case .waiting: .orange
        case .on, .off: .secondary
        }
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
