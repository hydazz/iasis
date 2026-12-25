import SwiftUI

/// Sets the policy for every selected port. A choice takes effect at once, a wattage when the
/// field loses focus or on Return, and a supply's voltage and current together on Apply.
struct PowerPolicyEditor: View {
    let devices: [Device]
    let model: AgentModel
    /// A mode still waiting for its values.
    @State private var choice: PowerPolicy.Mode?
    @State private var watts: Int?
    @State private var volts = ""
    @State private var amps = ""
    @State private var confirming = false
    @FocusState private var editing: Bool

    init(devices: [Device], model: AgentModel) {
        self.devices = devices
        self.model = model
        let common = devices.commonPolicy
        _watts = State(initialValue: common?.watts)
        _volts = State(initialValue: common?.volts ?? "")
        _amps = State(initialValue: common?.amps ?? "")
    }

    var body: some View {
        let common = devices.commonPolicy
        let mode = choice ?? common?.mode
        Section {
            Picker("Power Policy", selection: Binding(get: { mode }, set: { select($0) })) {
                if mode == nil { Text("Mixed").tag(PowerPolicy.Mode?.none) }
                ForEach(PowerPolicy.Mode.allCases, id: \.self) { mode in
                    if mode == .supply { Divider() }
                    Text(mode.title).tag(Optional(mode))
                }
            }
            switch mode {
            case .limit, .priority:
                TextField(mode == .limit ? "Maximum (W)" : "Target (W)", value: $watts, format: .number, prompt: Text("5-80"))
                    .focused($editing)
                    .onSubmit(apply)
                    .onChange(of: editing) { if !editing { apply() } }
            case .supply:
                Group {
                    TextField("Voltage (V)", text: $volts, prompt: Text("4.2-20"))
                        .focused($editing)
                        .help("4.2-20 V in 0.02 V steps")
                    TextField("Current Limit (A)", text: $amps, prompt: Text("0.05-4"))
                        .help("0.05-4 A in 0.05 A steps")
                }
                .onSubmit(apply)
                Button("Apply", action: apply)
                    .disabled(edited == nil || edited == common)
            case .automatic, nil:
                EmptyView()
            }
        } footer: {
            Text("Policies last until the hub restarts.")
        }
        .alert("Switch to Power Supply?", isPresented: $confirming) {
            Button("Cancel", role: .cancel) {}
            Button("Switch") { edit(.supply) }
        } message: {
            Text("The wrong voltage can damage connected equipment.")
        }
        .onChange(of: common) {
            choice = nil
            watts = common?.watts
            volts = common?.volts ?? ""
            amps = common?.amps ?? ""
        }
    }

    /// The policy as entered, once it's one the hub can set.
    private var edited: PowerPolicy? {
        guard let mode = choice ?? devices.commonPolicy?.mode else { return nil }
        let policy = switch mode {
        case .automatic: PowerPolicy(mode: mode)
        case .limit, .priority: PowerPolicy(mode: mode, watts: watts)
        case .supply: PowerPolicy(mode: mode, millivolts: thousandths(volts), milliamps: thousandths(amps))
        }
        return policy.isValid ? policy : nil
    }

    private func select(_ mode: PowerPolicy.Mode?) {
        guard let mode, mode != choice ?? devices.commonPolicy?.mode else { return }
        if mode == .supply {
            confirming = true
        } else {
            edit(mode)
            apply()
        }
    }

    private func edit(_ mode: PowerPolicy.Mode) {
        choice = mode
        editing = mode != .automatic && edited == nil
    }

    private func apply() {
        guard let policy = edited, policy != devices.commonPolicy else { return }
        model.perform(Dictionary(grouping: devices, by: \.serial).map { hub, devices in
            .setPowerPolicy(hub: hub, ports: devices.map(\.port.number), policy: policy)
        })
    }
}

/// Matches the whole entry, where the number format's own parser accepts a numeric prefix.
private func thousandths(_ text: String) -> Int? {
    guard let number = text.wholeMatch(of: Decimal.FormatStyle.number.grouping(.never))?.output else { return nil }
    let thousandths = NSDecimalNumber(decimal: number * 1000).intValue
    return Decimal(thousandths) == number * 1000 ? thousandths : nil
}

private extension PowerPolicy {
    var volts: String? {
        millivolts.map { scaled($0, by: 1000) }
    }

    var amps: String? {
        milliamps.map { scaled($0, by: 1000) }
    }
}

private extension [Device] {
    /// The policy every device's port has.
    var commonPolicy: PowerPolicy? {
        guard let policy = first?.port.powerPolicy, allSatisfy({ $0.port.powerPolicy == policy }) else { return nil }
        return policy
    }
}
