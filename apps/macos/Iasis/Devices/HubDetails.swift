import SwiftUI

/// The hub's settings, power input and identity.
struct HubDetails: View {
    let hub: AgentState.Hub
    let model: AgentModel
    @State private var updateOffer: AgentState.FirmwareUpdate?

    var body: some View {
        Form {
            Section {
                if let notice = hub.notice { Text(notice) }
                if !hub.ports.isEmpty { HubSettings(hub: hub, model: model) }
            } header: {
                Label(hub.title, systemImage: "cable.connector.horizontal")
                    .font(.headline)
            }
            if model.updating.contains(hub.serial) {
                ProgressView("Updating IasisOS…").controlSize(.small)
            } else if let update = hub.update {
                Button("Update IasisOS…") { updateOffer = update }
                    .alert(
                        "Update \(hub.title) to IasisOS \(updateOffer?.version ?? update.version)?",
                        isPresented: Binding { updateOffer != nil } set: { shown in
                            if !shown { updateOffer = nil }
                        },
                        presenting: updateOffer
                    ) { offer in
                        Button("Update") {
                            model.updateFirmware(of: hub.serial, to: offer)
                        }
                        Button("Cancel", role: .cancel) {}
                    } message: { _ in
                        Text("Updating this hub will disconnect all devices and reset each port's power settings.")
                    }
            }
            if !hub.ports.isEmpty {
                Section("Power") { power }
            }
            Section("About") {
                LabeledContent("Serial Number", value: hub.serial)
                LabeledContent("Hardware Version", value: hub.hardware ?? "Unknown")
                if !hub.firmware.isEmpty {
                    LabeledContent("IasisOS", value: hub.firmware)
                }
            }
        }
        .formStyle(.grouped)
        .textSelection(.enabled)
    }

    @ViewBuilder private var power: some View {
        let onHost = hub.supply == .host || hub.ports.contains { $0.feed == .host }
        let allowance = onHost ? hub.hostAllowanceMa : nil
        // A contract or a host current already says where the power comes from.
        if hub.supplyProfile == nil, allowance == nil {
            LabeledContent("Power Source", value: hub.supply.title)
        }
        if let profile = hub.supplyProfile {
            LabeledContent("PD Contract", value: profile.reading)
        }
        if let pool = hub.pool {
            LabeledContent("Reserved", value: "\(watts(pool.reservedMw)) of \(watts(pool.budgetMw))")
        }
        if let allowance {
            LabeledContent("Host Current", value: amps(allowance))
        }
        if onHost, let limit = hub.hostLimitMa {
            LabeledContent("Shared by Ports", value: amps(limit))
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
            Text("LED Brightness")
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
