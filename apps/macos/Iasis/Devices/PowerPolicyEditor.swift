import SwiftUI

/// Commit wattage on Return or loss of focus. Apply both supply settings together.
struct PowerPolicyEditor: View {
    let devices: [Device]
    let model: AgentModel
    @State private var edit: PowerPolicyEdit?
    @State private var applying = false
    @State private var confirming = false
    @FocusState private var editing: Bool

    private var draft: Binding<PowerPolicyEdit> {
        Binding { edit ?? PowerPolicyEdit(devices.commonPolicy) } set: { edit = $0 }
    }

    var body: some View {
        let entry = draft.wrappedValue
        let policy = entry.policy
        Section {
            Picker("Policy", selection: Binding(get: { entry.mode }, set: select)) {
                if entry.mode == nil { Text("Mixed").tag(PowerPolicy.Mode?.none) }
                ForEach(PowerPolicy.Mode.allCases, id: \.self) { mode in
                    if mode == .supply { Divider() }
                    Text(mode.title).tag(Optional(mode))
                }
            }
            switch entry.mode {
            case .limit, .priority:
                TextField(entry.mode == .limit ? "Maximum (W)" : "Target (W)", text: draft.watts, prompt: Text("5-80"))
                    .focused($editing)
                    .onSubmit(applyWatts)
                    .onChange(of: editing) { if !editing { applyWatts() } }
                if !entry.watts.isEmpty, policy == nil {
                    Text("Enter a whole number from 5 to 80 W.").foregroundStyle(.secondary)
                }
            case .supply:
                SupplyField(title: "Voltage (V)", text: draft.volts, range: 4200 ... 20000, step: 100)
                    .help("4.2-20 V in 0.02 V steps")
                SupplyField(title: "Current Limit (A)", text: draft.amps, range: 50 ... 4000, step: 50)
                    .help("0.05-4 A in 0.05 A steps")
                if policy == nil, !entry.volts.isEmpty, !entry.amps.isEmpty {
                    Text("Enter 4.2-20 V in 0.02 V steps and 0.05-4 A in 0.05 A steps.")
                        .foregroundStyle(.secondary)
                }
                Button("Apply") {
                    if devices.contains(where: { $0.port.powerPolicy.mode != .supply }) {
                        confirming = true
                    } else {
                        apply(policy)
                    }
                }
                .disabled(policy == nil || policy == devices.commonPolicy)
                .alert("Switch to Power Supply?", isPresented: $confirming) {
                    Button("Cancel", role: .cancel) {}
                    Button("Apply") { apply(policy) }
                } message: {
                    Text("The wrong voltage can damage connected equipment.")
                }
            case .automatic, nil:
                EmptyView()
            }
        }
        .disabled(applying)
        .onChange(of: devices.map(\.port.powerPolicy)) { edit = nil }
    }

    private func select(_ mode: PowerPolicy.Mode?) {
        var entry = draft.wrappedValue
        guard let mode, mode != entry.mode else { return }
        entry.mode = mode
        if mode == .supply {
            if entry.volts.isEmpty { entry.volts = "5" }
            if entry.amps.isEmpty { entry.amps = "1" }
        }
        edit = entry
        editing = entry.policy == nil
        if mode != .supply { apply(entry.policy) }
    }

    private func applyWatts() {
        if edit?.mode == .limit || edit?.mode == .priority { apply(edit?.policy) }
    }

    private func apply(_ policy: PowerPolicy?) {
        guard !applying, let policy, policy != devices.commonPolicy else { return }
        applying = true
        Task {
            defer { applying = false }
            for (hub, ports) in Dictionary(grouping: devices, by: \.serial) {
                guard await model.send(.setPowerPolicy(hub: hub, ports: ports.map(\.port.number), policy: policy)) else {
                    edit = nil
                    return
                }
            }
        }
    }
}

private struct SupplyField: View {
    let title: String
    @Binding var text: String
    let range: ClosedRange<Int>
    let step: Int

    var body: some View {
        let value = Binding {
            thousandths(text) ?? range.lowerBound
        } set: { amount in
            text = scaled(amount, by: 1000)
        }
        LabeledContent(title) {
            HStack {
                TextField(title, text: $text)
                    .multilineTextAlignment(.trailing)
                Stepper(title, value: value, in: range, step: step)
            }
            .labelsHidden()
        }
    }
}

struct PowerPolicyEdit {
    var mode: PowerPolicy.Mode?
    var watts: String
    var volts: String
    var amps: String

    init(_ policy: PowerPolicy?) {
        mode = policy?.mode
        watts = policy?.watts.map(String.init) ?? ""
        volts = policy?.millivolts.map { scaled($0, by: 1000) } ?? ""
        amps = policy?.milliamps.map { scaled($0, by: 1000) } ?? ""
    }

    var policy: PowerPolicy? {
        guard let mode else { return nil }
        let entry = switch mode {
        case .automatic: PowerPolicy(mode: mode)
        case .limit, .priority: PowerPolicy(mode: mode, watts: Int(watts))
        case .supply: PowerPolicy(mode: mode, millivolts: thousandths(volts), milliamps: thousandths(amps))
        }
        return entry.isValid ? entry : nil
    }
}

/// Matches the whole entry, where the number format's own parser accepts a numeric prefix.
private func thousandths(_ text: String) -> Int? {
    guard let number = text.wholeMatch(of: Decimal.FormatStyle.number.grouping(.never))?.output else { return nil }
    let thousandths = NSDecimalNumber(decimal: number * 1000).intValue
    return Decimal(thousandths) == number * 1000 ? thousandths : nil
}

private extension [Device] {
    var commonPolicy: PowerPolicy? {
        guard let policy = first?.port.powerPolicy, allSatisfy({ $0.port.powerPolicy == policy }) else { return nil }
        return policy
    }
}
