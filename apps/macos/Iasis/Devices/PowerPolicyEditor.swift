import SwiftUI

/// Sets the policy for every selected port. A choice takes effect at once, and a wattage when
/// the field loses focus or on Return.
struct PowerPolicyEditor: View {
    let devices: [Device]
    let model: AgentModel
    /// A mode still waiting for a valid wattage.
    @State private var choice: PowerPolicy.Mode?
    @State private var watts: Int?
    @FocusState private var editing: Bool

    init(devices: [Device], model: AgentModel) {
        self.devices = devices
        self.model = model
        _watts = State(initialValue: devices.commonPolicy?.watts)
    }

    var body: some View {
        let common = devices.commonPolicy
        let mode = choice ?? common?.mode
        Section {
            Picker("Power Policy", selection: Binding(get: { mode }, set: { select($0) })) {
                if mode == nil { Text("Mixed").tag(PowerPolicy.Mode?.none) }
                ForEach(PowerPolicy.Mode.allCases, id: \.self) { Text($0.title).tag(Optional($0)) }
            }
            if let mode, mode != .automatic {
                TextField(mode == .limit ? "Maximum (W)" : "Target (W)", value: $watts, format: .number, prompt: Text("5-80"))
                    .focused($editing)
                    .onSubmit { apply(mode) }
                    .onChange(of: editing) { if !editing { apply(mode) } }
            }
        } footer: {
            Text("Policies last until the hub restarts.")
        }
        .onChange(of: common) {
            choice = nil
            watts = common?.watts
        }
    }

    private func select(_ mode: PowerPolicy.Mode?) {
        guard let mode else { return }
        choice = mode
        apply(mode)
        editing = mode != .automatic && watts == nil
    }

    private func apply(_ mode: PowerPolicy.Mode) {
        let policy = PowerPolicy(mode: mode, watts: mode == .automatic ? nil : watts)
        guard policy.isValid, policy != devices.commonPolicy else { return }
        model.perform(Dictionary(grouping: devices, by: \.serial).map { hub, devices in
            .setPowerPolicy(hub: hub, ports: devices.map(\.port.number), policy: policy)
        })
    }
}

private extension [Device] {
    /// The policy every device's port has.
    var commonPolicy: PowerPolicy? {
        guard let policy = first?.port.powerPolicy, allSatisfy({ $0.port.powerPolicy == policy }) else { return nil }
        return policy
    }
}
