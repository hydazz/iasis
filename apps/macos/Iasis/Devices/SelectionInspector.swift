import SwiftUI

struct SelectionInspector: View {
    let devices: [Device]
    let model: AgentModel
    let showsPower: Bool

    var body: some View {
        if showsPower {
            Form {
                PowerButtons(devices: devices, model: model)
                PowerPolicyEditor(devices: devices, model: model)
            }
            .formStyle(.grouped)
        } else {
            Text("\(devices.count) Ports Selected")
                .foregroundStyle(.secondary)
                .padding()
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }
}
