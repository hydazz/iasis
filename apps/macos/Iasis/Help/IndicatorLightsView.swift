import SwiftUI

/// What the hub's lights mean, port by port and for the status light.
struct IndicatorLightsView: View {
    static let windowID = "lights"

    var body: some View {
        Form {
            Section {
                light(.off, "Off", "Empty, turned off or identifying")
                light(.white, "White", "Device Iasis can't act on")
                light(.green, "Green", "Target Iasis can act on, or restore complete")
                light(.blue, "Blue", "Host sees DFU or Recovery")
                light(.blue, "Pulsing Blue", "DFU requested, waiting for the host", .pulse)
                light(.amber, "Amber", "Waiting for power")
                light(.amber, "Pulsing Amber", "Restart requested", .pulse)
                light(.purple, "Purple", "Restore outcome unknown. Check the host.")
                light(.purple, "Pulsing Purple", "Fetching an image or restoring", .pulse)
                light(.red, "Red", "Port fault or restore failed")
            } header: {
                Text("Port Lights")
            } footer: {
                Text("Unselected ports dim. Faults stay bright.")
            }
            Section("Status Light") {
                light(.white, "White", "Hub running on its own")
                light(.green, "Green", "Host connected")
                light(.blue, "Blue", "Release the button to enter DFU")
                light(.amber, "Amber", "Release the button to restart")
                light(.purple, "Purple", "Release the button to request a restore")
                light(.purple, "Blinking Purple", "Hold to confirm erasing or tap to cancel.", .blink)
                light(.red, "Red", "Shared power protection or I²C fault. The target ports are off. This can flash briefly when the charging supply is unplugged.")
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

/// A light as the device list draws its port badge: the same colour and
/// pulse.
private struct LightSample: View {
    enum Pattern { case steady, pulse, blink }

    let hue: AgentState.Hue
    let pattern: Pattern
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        let light = Image(systemName: hue == .off ? "circle" : "circle.fill")
            .imageScale(.large)
            .foregroundStyle(Color(nsColor: hue.color))
        if pattern == .blink, !reduceMotion {
            // The hub's blink: full and a quarter for 0.4 s each.
            TimelineView(.periodic(from: .now, by: 0.4)) { context in
                let phase = context.date.timeIntervalSinceReferenceDate.truncatingRemainder(dividingBy: 0.8)
                light.opacity(phase < 0.4 ? 1 : 0.25)
            }
        } else {
            light.symbolEffect(.pulse, options: .repeating, isActive: pattern == .pulse && !reduceMotion)
        }
    }
}
