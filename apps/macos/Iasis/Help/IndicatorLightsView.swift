import SwiftUI

struct IndicatorLightsView: View {
    static let windowID = "lights"

    var body: some View {
        Form {
            Section {
                light(.white, "White", "Device connected")
                light(.green, "Green", "Device ready for hub actions")
                light(.white, "Pulsing White", "DFU or reboot requested", .pulse)
                light(.amber, "Amber", "Waiting for power")
                light(.purple, "Purple", "Waiting for the host to report")
                light(.purple, "Pulsing Purple", "Restore, revive or setup in progress", .pulse)
                light(.red, "Red", "Port fault")
            } header: {
                Text("Port Lights")
            } footer: {
                Text("Unselected ports dim. Faults stay bright.")
            }
            Section {
                light(.white, "White", "Hub running without the host agent")
                light(.green, "Green", "Host agent connected")
                light(.blue, "Blue", "DFU selected")
                light(.amber, "Amber", "Reboot selected")
                light(.purple, "Purple", "Restore selected")
                light(.purple, "Blinking Purple", "Waiting for erase confirmation", .blink)
                light(.red, "Red", "Port power off after an input or I²C fault")
            } header: {
                Text("Status Light")
            }
        }
        .formStyle(.grouped)
        .frame(minWidth: 380, minHeight: 320)
    }

    private func light(_ hue: AgentState.Hue, _ label: LocalizedStringKey, _ meaning: LocalizedStringKey, _ pattern: LightSample.Pattern = .steady) -> some View {
        HStack(spacing: 12) {
            LightSample(hue: hue, pattern: pattern)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 2) {
                Text(label)
                Text(meaning)
                    .font(.callout)
                    .foregroundStyle(.secondary)
            }
        }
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
