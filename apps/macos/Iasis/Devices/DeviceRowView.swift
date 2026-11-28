import SwiftUI

/// One port on one line. Each place carries one meaning: the port number in
/// its light's colour, the device, a note beside it, then fixed places for
/// sharing, USB, power and the operation's progress.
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

/// The port's number, drawn as its light on the hub: same colour, and
/// pulsing while the light pulses.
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

    var lineLimit: Int? = 1

    var body: some View {
        Text(device.name)
            .foregroundStyle(device.port.device == nil ? .secondary : .primary)
            .lineLimit(lineLimit)
            .padding(.leading, 26)
            .overlay(alignment: .topLeading) {
                if let symbol = device.symbol {
                    Image(systemName: symbol)
                        .frame(width: 20)
                        .foregroundStyle(.secondary)
                        .accessibilityHidden(true)
                }
            }
            .help(device.name)
    }
}

/// Sharing, USB and power, each in a place of its own that stays put when
/// the mark is absent.
private struct ConnectionMarks: View {
    let device: Device

    var body: some View {
        HStack(spacing: 4) {
            MarkPlace {
                if let problem = device.sharing?.problem {
                    Image(systemName: "exclamationmark.triangle")
                        .foregroundStyle(.orange)
                        .help(problem)
                        .accessibilityLabel("Internet sharing: \(problem)")
                } else if device.sharesInternet {
                    Image(systemName: DeviceSymbol.lan)
                        .help("Sharing internet over USB")
                        .accessibilityLabel("Sharing internet over USB")
                }
            }
            MarkPlace {
                if let link = device.port.link {
                    Image(systemName: "cable.connector")
                        .symbolRenderingMode(.palette)
                        .foregroundStyle(Color.secondary, link == .usb3 ? Color.accentColor : Color.secondary)
                        .help(link.title)
                        .accessibilityLabel(link.title)
                }
            }
            MarkPlace {
                if let power = device.port.power, power.source == .pd, power.milliamps > 0 {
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

/// An operation's progress, or how it ended short of success.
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
