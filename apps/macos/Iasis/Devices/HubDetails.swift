import SwiftUI

/// The hub's settings, power input and identity.
struct HubDetails: View {
    static let updateNotice = "Disconnects all devices. All ports restart on Automatic."

    let hub: AgentState.Hub
    let model: AgentModel

    var body: some View {
        Form {
            if !hub.ports.isEmpty {
                Section {
                    HubSettings(hub: hub, model: model)
                }
                Section("Power") {
                    power
                }
            }
            Section("About") {
                LabeledContent("Serial Number", value: hub.serial)
                LabeledContent("Hardware Version", value: hub.hardware ?? "Unknown")
                if !hub.firmware.isEmpty {
                    LabeledContent("IasisOS") {
                        Text(hub.firmware)
                        if let update = hub.update {
                            if model.updating.contains(hub.serial) {
                                ProgressView()
                                    .controlSize(.small)
                            } else {
                                Button("Update to \(update.version)") { model.updateFirmware(of: hub.serial) }
                            }
                        }
                    }
                    if hub.update != nil, !model.updating.contains(hub.serial) {
                        Text(Self.updateNotice)
                            .font(.callout)
                            .foregroundStyle(.secondary)
                    }
                }
            }
        }
        .formStyle(.grouped)
        .textSelection(.enabled)
        .fixedSize(horizontal: false, vertical: true)
        .frame(width: 380)
    }

    @ViewBuilder private var power: some View {
        LabeledContent("Source", value: hub.supply.title)
        if let profile = hub.supplyProfile {
            LabeledContent("Input", value: profile.reading)
        }
        if !hub.supplyProfiles.isEmpty {
            LabeledContent("PD IN Profiles") {
                Text(hub.supplyProfiles.map(\.reading).joined(separator: "\n"))
                    .multilineTextAlignment(.trailing)
            }
        }
        if let pool = hub.pool {
            LabeledContent("Reserved", value: "\(watts(pool.reservedMw)) of \(watts(pool.budgetMw))")
        }
        if hub.supply == .host || hub.ports.contains(where: { $0.feed == .host }) {
            if let allowance = hub.hostAllowanceMa {
                LabeledContent("Host Current", value: amps(allowance))
            }
            if let limit = hub.hostLimitMa {
                LabeledContent("Shared by Ports", value: amps(limit))
            }
        }
    }
}

private struct HubSettings: View {
    let hub: AgentState.Hub
    let model: AgentModel
    @State private var draft: String?
    @FocusState private var naming: Bool
    @State private var lightLevel = LightLevelEdit()
    @State private var writing: Task<Void, Never>?

    var body: some View {
        let name = Binding(get: { draft ?? hub.name }, set: { draft = $0 })
        TextField("Name", text: name, prompt: Text("Iasis"))
            .limitToHubText(name)
            .focused($naming)
            .onSubmit(saveName)
            .onChange(of: naming) { _, focused in
                if !focused {
                    saveName()
                }
            }
            .onDisappear(perform: saveName)
        Slider(
            value: Binding(get: { lightLevel.value(reading: hub.brightness) }, set: { lightLevel.drag(to: $0) }),
            in: 10 ... 100
        ) {
            Text("Light Brightness")
        } onEditingChanged: { editing in
            if !editing, let percent = lightLevel.release(reading: hub.brightness) {
                let previous = writing
                writing = Task {
                    await previous?.value
                    await model.send(.brightness(hub: hub.serial, percent: percent))
                    lightLevel.reconcile(percent)
                }
            }
        }
        .accessibilityValue("\(Int(lightLevel.value(reading: hub.brightness).rounded())) percent")
        .onChange(of: hub.name) { _, name in
            if draft == name {
                draft = nil
            }
        }
    }

    private func saveName() {
        guard let draft, draft != hub.name else { return }
        model.perform([.rename(hub: hub.serial, name: draft)])
    }
}
