import SwiftUI

struct IndicatorLightsView: View {
    static let windowID = "lights"

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 18) {
                section("Port Lights", footer: "Unselected ports dim. Faults stay bright.") {
                    light(.white, "White", "Device connected")
                    light(.green, "Green", "Ready for hub actions")
                    light(.amber, "Amber", "Waiting for power")
                    light(.cyan, "Cyan", "Supplying power")
                    light(.purple, "Purple", "Awaiting host report")
                    light(.white, "Pulsing White", "DFU or restart requested", .pulse)
                    light(.amber, "Pulsing Amber", "Job needs attention", .pulse)
                    light(.purple, "Pulsing Purple", "Operation in progress", .pulse)
                    light(.red, "Red", "Port fault")
                }
                section("Hub Status") {
                    light(.white, "White", "Host agent disconnected")
                    light(.green, "Green", "Host agent connected")
                    light(.red, "Red", "Power or I²C fault")
                }
                section("Action Selection") {
                    light(.blue, "Blue", "DFU")
                    light(.amber, "Amber", "Restart")
                    light(.purple, "Purple", "Restore")
                    light(.purple, "Blinking Purple", "Erase confirmation", .blink)
                }
            }
            .padding(.horizontal, 20)
            .padding(.top, 12)
            .padding(.bottom, 18)
        }
        .frame(minWidth: 380, minHeight: 320)
    }

    private func section(_ title: LocalizedStringKey, footer: LocalizedStringKey? = nil, @ViewBuilder rows: () -> some View) -> some View {
        VStack(alignment: .leading, spacing: 7) {
            Text(title)
                .font(.headline)
                .padding(.leading, 10)
                .accessibilityAddTraits(.isHeader)
            Group(subviews: rows()) { lights in
                VStack(spacing: 0) {
                    ForEach(lights) { light in
                        if light.id != lights.first?.id {
                            Divider().padding(.leading, 31)
                        }
                        light
                    }
                }
            }
            .padding(.horizontal, 10)
            .background(.quaternary.opacity(0.5), in: .rect(cornerRadius: 12))
            if let footer {
                Text(footer)
                    .font(.callout)
                    .padding(.leading, 10)
                    .foregroundStyle(.secondary)
            }
        }
    }

    private func light(_ hue: AgentState.Hue, _ label: LocalizedStringKey, _ meaning: LocalizedStringKey, _ pattern: LightSample.Pattern = .steady) -> some View {
        HStack(spacing: 11) {
            LightSample(hue: hue, pattern: pattern)
                .frame(width: 20)
                .accessibilityHidden(true)
            Text(label)
                .frame(width: 110, alignment: .leading)
            Text(meaning)
                .foregroundStyle(.secondary)
        }
        .frame(maxWidth: .infinity, minHeight: 31, alignment: .leading)
        .accessibilityElement(children: .combine)
    }
}

private struct LightSample: View {
    enum Pattern { case steady, pulse, blink }

    let hue: AgentState.Hue
    let pattern: Pattern
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        let light = Image(systemName: "circle.fill")
            .imageScale(.large)
            .foregroundStyle(Color(nsColor: hue.color))
        if pattern == .blink, !reduceMotion {
            // Match the blink timing and low brightness level on the hub.
            TimelineView(.periodic(from: .now, by: 0.4)) { context in
                let phase = context.date.timeIntervalSinceReferenceDate.truncatingRemainder(dividingBy: 0.8)
                light.opacity(phase < 0.4 ? 1 : 0.25)
            }
        } else {
            light.symbolEffect(.pulse, options: .repeating, isActive: pattern == .pulse && !reduceMotion)
        }
    }
}

private extension AgentState.Hue {
    var color: NSColor {
        switch self {
        case .red: .systemRed
        case .green: .systemGreen
        case .blue: .systemBlue
        case .cyan: .systemCyan
        case .amber: .systemOrange
        case .purple: .systemPurple
        case .white: .secondaryLabelColor
        case .off: .tertiaryLabelColor
        }
    }
}
