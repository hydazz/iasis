import SwiftUI

/// One port on one line: its number in the colour of its light, the device,
/// and at the trailing edge one mark for what the port is doing.
struct DeviceRowView: View {
    let device: Device

    var body: some View {
        let activity = device.activity
        HStack(spacing: 8) {
            PortBadge(number: device.port.number, light: device.port.light)
            DeviceName(device: device)
            ConnectionMarks(device: device)
            if device.port.wrongDfuPort {
                Text("PORT")
                    .font(.caption2.weight(.medium))
                    .foregroundStyle(.secondary)
                    .help(Device.dfuPortHelp)
                    .accessibilityLabel(Device.dfuPortHelp)
            }
            // A mode is the device's own state. An operation is the mark's to show.
            if activity.mark == .none, activity != .idle {
                Text(activity.text)
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
            }
            Spacer(minLength: 4)
            if device.port.awaiting == nil, let finish = device.run?.steps.first(where: \.isActiveRestore)?.estimatedCompletionAt {
                RestoreTimeRemaining(estimate: RestoreEstimate(finish: finish), compact: true)
                    .lineLimit(1)
            }
            ActivityMark(activity: activity)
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
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    let device: Device

    var lineLimit: Int? = 1

    var body: some View {
        Text(device.name)
            .italic(device.port.identification == .identifying)
            .foregroundStyle(device.port.identification != nil || !device.port.occupied ? .secondary : .primary)
            .lineLimit(lineLimit)
            .padding(.leading, 26)
            .overlay(alignment: .topLeading) {
                Group {
                    if device.port.identification == .identifying {
                        Image(systemName: ActivityMark.turning)
                            .symbolEffect(.rotate, options: .repeat(.continuous), isActive: !reduceMotion)
                    } else if let symbol = device.symbol {
                        Image(systemName: symbol)
                    }
                }
                .frame(width: 20)
                .foregroundStyle(.secondary)
                .accessibilityHidden(true)
            }
            .help(device.name)
    }
}

private struct ConnectionMarks: View {
    let device: Device

    var body: some View {
        HStack(spacing: 6) {
            if device.port.short {
                let detail = "The device reports insufficient power."
                Image(systemName: "bolt.trianglebadge.exclamationmark.fill")
                    .foregroundStyle(.orange)
                    .help(detail)
                    .accessibilityLabel(detail)
            } else if let power = device.port.power, power.source == .pd, power.milliamps > 0 {
                let detail = "\(power.title) · \(power.reading)"
                Image(systemName: "bolt.fill")
                    .help(detail)
                    .accessibilityLabel(detail)
            }
            if let link = device.port.link {
                Image(systemName: "cable.connector")
                    .symbolRenderingMode(.palette)
                    .foregroundStyle(Color.secondary, link == .usb3 ? Color(nsColor: .controlAccentColor) : Color.secondary)
                    .help(link.title)
                    .accessibilityLabel(link.title)
            }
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
        .foregroundStyle(.secondary)
    }
}

/// What a port is doing or how it ended, as one circled symbol: an open
/// circle while work runs, a filled one once it ends. Work with a known
/// fraction is its operation's symbol in a ring drawn that far round; without
/// one, arrows turn.
struct ActivityMark: View {
    static let turning = "arrow.trianglehead.2.clockwise.rotate.90"

    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    let activity: Activity

    var body: some View {
        Group {
            switch activity.mark {
            case .none:
                EmptyView()
            case .pending:
                Image(systemName: "circle").foregroundStyle(.tertiary)
            case .skipped:
                Image(systemName: "minus.circle").foregroundStyle(.secondary)
            case let .working(fraction?):
                Image(systemName: activity.symbol, variableValue: fraction)
                    .symbolVariableValueMode(.draw)
            case .working(nil):
                Image(systemName: "\(Self.turning).circle")
                    .symbolEffect(.rotate, options: .repeat(.continuous), isActive: !reduceMotion)
            case .onDevice:
                Image(systemName: "hand.tap.fill").foregroundStyle(.secondary)
            case .done:
                Image(systemName: "checkmark.circle.fill").foregroundStyle(.green)
            case .failed:
                Image(systemName: "xmark.circle.fill").foregroundStyle(.red)
            case .uncertain:
                Image(systemName: "questionmark.circle.fill").foregroundStyle(.purple)
            case .caution:
                Image(systemName: "exclamationmark.circle.fill").foregroundStyle(.yellow)
            }
        }
        .imageScale(.large)
        .help(activity.text)
        .accessibilityLabel(activity.text)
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
