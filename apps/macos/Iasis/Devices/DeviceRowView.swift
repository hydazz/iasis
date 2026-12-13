import SwiftUI

struct DeviceRowView: View {
    let device: Device

    var body: some View {
        HStack(spacing: 8) {
            PortBadge(number: device.port.number, light: device.port.light)
            DeviceName(device: device)
            if let note = device.note {
                Text(note.text)
                    .foregroundStyle(note.alert ? AnyShapeStyle(.red) : AnyShapeStyle(.secondary))
                    .lineLimit(1)
                    .help(note.detail ?? note.text)
            }
            Spacer(minLength: 8)
            ConnectionMarks(device: device)
            ProgressMark(mark: device.mark, activity: device.activity)
        }
        .accessibilityElement(children: .combine)
    }
}

struct PortBadge: View {
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    let number: Int
    let light: AgentState.Light

    var body: some View {
        Image(systemName: light.hue.symbol(forPort: number))
            .imageScale(.large)
            .foregroundStyle(Color(nsColor: light.hue.color))
            .symbolEffect(.pulse, options: .repeating, isActive: light.pulse && !reduceMotion)
            .accessibilityLabel("Port \(number)")
    }
}

struct DeviceName: View {
    let device: Device

    var body: some View {
        HStack(spacing: 6) {
            ZStack {
                if let symbol = device.symbol {
                    DeviceImage(symbol: symbol)
                        .foregroundStyle(.secondary)
                        .accessibilityHidden(true)
                }
            }
            .frame(width: 20)
            Text(device.name)
                .foregroundStyle(device.port.device == nil ? .secondary : .primary)
                .lineLimit(1)
        }
        .help(device.name)
    }
}

private struct ConnectionMarks: View {
    let device: Device

    var body: some View {
        HStack(spacing: 4) {
            MarkPlace {
                if let problem = device.sharing?.problem {
                    Image(systemName: "exclamationmark.triangle")
                        .foregroundStyle(.orange)
                        .help(problem)
                        .accessibilityLabel("USB internet sharing. \(problem)")
                } else if device.sharesInternet {
                    Image(systemName: DeviceSymbol.lan)
                        .help("Sharing internet over USB")
                        .accessibilityLabel("Sharing internet over USB")
                }
            }
            MarkPlace {
                if let link = device.port.link {
                    let title = link.title(mbps: device.port.linkMbps)
                    Image(systemName: "cable.connector")
                        .symbolRenderingMode(.palette)
                        .foregroundStyle(Color.secondary, link == .usb3 ? Color.accentColor : Color.secondary)
                        .help(title)
                        .accessibilityLabel(title)
                }
            }
            MarkPlace {
                if let power = device.port.power, power.agreement == .pd, power.milliamps > 0 {
                    Image(systemName: "bolt.fill")
                        .help(power.reading)
                        .accessibilityLabel("Powered, \(power.reading)")
                }
            }
        }
        .foregroundStyle(.secondary)
    }
}

private struct MarkPlace<Content: View>: View {
    @ViewBuilder let content: Content

    var body: some View {
        content.frame(width: 18)
    }
}

struct ProgressMark: View {
    let mark: Mark
    let activity: String?

    var body: some View {
        Group {
            switch mark {
            case .none:
                Color.clear
            case let .progress(fraction?):
                ProgressView(value: fraction)
            case .progress(nil):
                ProgressView()
            case .failed:
                Image(systemName: "xmark.circle.fill").foregroundStyle(.red)
            case .unconfirmed:
                Image(systemName: "questionmark.circle.fill").foregroundStyle(.purple)
            }
        }
        .progressViewStyle(.circular)
        .controlSize(.small)
        .frame(width: 18, height: 18)
        .help(activity ?? "")
        .accessibilityLabel(activity ?? "")
    }
}

extension AgentState.Hue {
    func symbol(forPort number: Int) -> String {
        self == .off ? "\(number).circle" : "\(number).circle.fill"
    }

    var color: NSColor {
        switch self {
        case .red: .systemRed
        case .green: .systemGreen
        case .blue: .systemBlue
        case .amber: .systemOrange
        case .purple: .systemPurple
        case .white: .secondaryLabelColor
        case .off: .tertiaryLabelColor
        }
    }
}
