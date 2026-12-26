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
                        Text("Updating this hub will disconnect all devices and restart the hub.")
                    }
            }
            if !hub.ports.isEmpty { HubPresets(hub: hub, model: model) }
            if !hub.display.power.isEmpty {
                Section("Power") { Facts(facts: hub.display.power) }
            }
            Section("About") { Facts(facts: hub.display.about) }
        }
        .formStyle(.grouped)
        .textSelection(.enabled)
    }
}

/// Facts in the agent's order and words.
struct Facts: View {
    let facts: [AgentState.Fact]
    /// The port whose readings stay live.
    var live: (device: Device, model: AgentModel)?

    var body: some View {
        // Two devices behind a hub can share a name.
        ForEach(Array(facts.enumerated()), id: \.offset) { _, fact in
            if fact.live == .voltage, let live {
                VoltageRow(label: fact.label, device: live.device, model: live.model)
            } else if let info = fact.info {
                LabeledContent {
                    Text(fact.value)
                } label: {
                    HStack(spacing: 5) {
                        Text(fact.label)
                        FactInfo(label: fact.label, text: info)
                    }
                }
            } else if fact.alert {
                LabeledContent(fact.label) { Text(fact.value).foregroundStyle(.red) }
            } else {
                LabeledContent(fact.label, value: fact.value).help(fact.help ?? "")
            }
        }
    }
}

private struct FactInfo: View {
    let label: String
    let text: String
    @State private var showing = false

    var body: some View {
        Button("About \(label)", systemImage: "info.circle") { showing.toggle() }
            .labelStyle(.iconOnly)
            .buttonStyle(.plain)
            .foregroundStyle(.secondary)
            .popover(isPresented: $showing) {
                Text(text)
                    .frame(width: 250, alignment: .leading)
                    .fixedSize(horizontal: false, vertical: true)
                    .padding()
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
