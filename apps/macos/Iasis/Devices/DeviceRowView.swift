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
            if showsPower, let policy = device.policyLabel {
                Text(policy).foregroundStyle(.secondary)
            }
            HStack(spacing: 8) {
                label.frame(maxWidth: .infinity, alignment: .leading)
                ConnectionMarks(device: device, showsPower: showsPower, selected: selected)
                    .fixedSize()
            }
            .frame(width: 180)
            ProgressMark(mark: device.mark, activity: device.activity)
        }
        .accessibilityElement(children: .combine)
    }

    private var attachment: some View {
        HStack(spacing: 7) {
            if let name = device.name {
                ViewThatFits(in: .horizontal) {
                    Text(name).fixedSize()
                    Text(Device.shortName(name))
                }
                .foregroundStyle(device.port.device == nil && device.port.power?.agreement != .supply ? .secondary : .primary)
                .lineLimit(1)
                .help(name)
            }
            if let status = showsPower ? device.powerStatus : device.rowStatus {
                let failed = device.port.fault != nil || device.mark == .failed
                Text(status)
                    .font(.callout)
                    .foregroundStyle(failed && !selected ? AnyShapeStyle(.red) : AnyShapeStyle(.secondary))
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
    let device: Device
    let showsPower: Bool
    let selected: Bool

    var body: some View {
        HStack(spacing: 4) {
            if showsPower {
                if let agreement = device.agreement {
                    Text(agreement)
                        .monospacedDigit()
                        .foregroundStyle(.primary)
                        .help(device.powerHelp)
                }
            } else {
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
            }
            MarkPlace {
                if let mark = device.powerMark {
                    Image(systemName: mark.symbol)
                        .foregroundStyle(selected ? Color.primary : mark.color)
                        .help(device.powerHelp)
                        .accessibilityLabel(device.powerHelp)
                }
            }
        }
        .foregroundStyle(.secondary)
    }
}

private extension PowerMark {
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
