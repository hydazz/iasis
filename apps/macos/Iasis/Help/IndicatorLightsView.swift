import SwiftUI

struct IndicatorLightsView: View {
    static let windowID = "lights"

    var body: some View {
        Form {
            Section {
                light(.off, "Off", "Port empty, switched off or identifying a device")
                light(.white, "White", "Device connected with no hub actions available")
                light(.green, "Green", "Device ready for a hub action, or restore complete")
                light(.blue, "Blue", "Host detected the device in DFU or recovery")
                light(.blue, "Pulsing Blue", "Waiting for the host to detect DFU", .pulse)
                light(.amber, "Dim Amber", "Waiting for power")
                light(.amber, "Pulsing Amber", "Restart requested", .pulse)
                light(.purple, "Pulsing Purple", "Downloading an image, preparing a restore or installing", .pulse)
                light(.red, "Red", "Port fault or restore failed")
            } header: {
                Text("Port Lights")
            } footer: {
                Text("Unselected ports dim. Faults stay bright.")
            }
            Section("Status Light") {
                light(.white, "White", "Hub running without the host agent")
                light(.green, "Green", "Host agent connected")
                light(.blue, "Blue", "Release the button to enter DFU")
                light(.amber, "Amber", "Release the button to restart")
                light(.purple, "Purple", "Release the button to prepare a restore")
                light(.purple, "Blinking Purple", "Hold for 3 seconds to erase the selected devices, or tap to cancel.", .blink)
                light(.red, "Red", "Port power is off after an input protection or I²C fault. A brief flash is normal when you unplug the power supply.")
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
        let light = Image(systemName: hue == .off ? "circle" : "circle.fill")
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
