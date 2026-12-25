import SwiftUI

/// Wattage commits on Return or loss of focus. A supply always needs an explicit Apply or Save.
struct PowerPolicyEditor: View {
    let devices: [Device]
    let model: AgentModel
    @State private var edit: PowerPolicyEdit?
    @State private var applying = false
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
                TextField("Voltage (V)", text: draft.volts, prompt: Text("4.2-20"))
                    .focused($editing)
                    .help("4.2-20 V in 0.02 V steps")
                TextField(text: draft.amps, prompt: Text("0.05-4")) {
                    Text("Current Limit (A)").fixedSize()
                }
                .help("0.05-4 A in 0.05 A steps")
                if policy == nil, !entry.volts.isEmpty, !entry.amps.isEmpty {
                    Text("Use 4.2-20 V in 0.02 V steps and 0.05-4 A in 0.05 A steps.")
                        .foregroundStyle(.secondary)
                }
                Text("The wrong voltage can damage connected equipment.")
                    .font(.callout)
                Button(devices.supplyAction(policy)) { apply(policy) }
                    .disabled(policy == nil || policy == devices.commonPolicy)
            case .automatic, nil:
                EmptyView()
            }
        } footer: {
            switch entry.mode {
            case .limit, .priority:
                Text("Limit and Priority apply only on PD IN. Policies last until the hub restarts.")
            case .supply:
                Text("Off ports save the setting until restart. Live changes need sufficient PD IN power. After input loss, turn the supply back on manually.")
            default:
                Text("Policies last until the hub restarts.")
            }
        }
        .disabled(applying)
        .onChange(of: devices.map(\.port.powerPolicy)) { edit = nil }
    }

    private func select(_ mode: PowerPolicy.Mode?) {
        var entry = draft.wrappedValue
        guard let mode, mode != entry.mode else { return }
        entry.mode = mode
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

extension [Device] {
    fileprivate var commonPolicy: PowerPolicy? {
        guard let policy = first?.port.powerPolicy, allSatisfy({ $0.port.powerPolicy == policy }) else { return nil }
        return policy
    }

    func supplyAction(_ policy: PowerPolicy?) -> String {
        let live = contains(where: \.port.enabled)
        guard let voltage = policy?.voltage else { return live ? "Apply" : "Save" }
        let target = count == 1 ? "Port \(self[0].port.number)" : "\(count) Ports"
        return live ? "Apply \(voltage) to \(target)" : "Save \(voltage) for \(target)"
    }
}
