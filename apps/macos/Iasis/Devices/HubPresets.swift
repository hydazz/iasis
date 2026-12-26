import SwiftUI

/// Every port's power policy, saved under a name to apply later or to start the hub with.
struct HubPresets: View {
    let model: AgentModel
    private let serial: String
    private let presets: [AgentState.Preset]
    private let full: Bool
    private let policies: [String]
    private let supplying: Bool
    /// The preset on show, or `draft` while a new one is named.
    @State private var selection: String?
    /// The row whose name is being typed.
    @State private var naming: String?
    @State private var name = ""
    @FocusState private var typing: Bool
    @State private var prompt: HazardPrompt?

    init(hub: AgentState.Hub, model: AgentModel) {
        self.model = model
        serial = hub.serial
        presets = hub.presets
        full = hub.presetsFull
        policies = hub.display.policies
        supplying = hub.ports.contains { $0.powerPolicy.mode == .supply }
    }

    /// Stands for the preset being added. A saved preset's name is never empty.
    private static let draft = ""

    private var selected: AgentState.Preset? {
        presets.first { $0.name == selection }
    }

    var body: some View {
        Group {
            Section("Presets") {
                VStack(spacing: 0) {
                    HStack(spacing: 0) {
                        // A list measured by a form row pushes the row's content down. Of the
                        // card, which is the pane less the form's margins, the preview keeps
                        // room for a supply's voltage and current.
                        Color.clear
                            .containerRelativeFrame(.horizontal) { pane, _ in min(170, max(100, pane - 40 - 127)) }
                            .overlay { names }
                        Divider()
                        // A new preset stores the policies in effect.
                        Preview(policies: selection == Self.draft ? policies : selected?.display ?? [])
                    }
                    .frame(height: 140)
                    Divider()
                    HStack(spacing: 0) {
                        Button("Add", systemImage: "plus", action: add).frame(width: 28).disabled(full)
                        Divider().frame(height: 14)
                        Button("Remove", systemImage: "minus") {
                            if let selected { model.perform([.removePreset(hub: serial, name: selected.name)]) }
                        }
                        .frame(width: 28)
                        .disabled(selected == nil)
                        Spacer()
                        Button("Apply") { if let selected { apply(selected) } }
                            .buttonStyle(.bordered)
                            .disabled(selected?.active != false)
                    }
                    .labelStyle(.iconOnly)
                    .buttonStyle(.borderless)
                    .padding(6)
                }
                // The list and its dividers reach the card's edge. A grouped form pads its rows
                // by 10 points and ignores listRowInsets.
                .padding(-10)
            }
            if !presets.isEmpty {
                Section {
                    Picker("Boot Preset", selection: Binding(get: { presets.first(where: \.boot)?.name }, set: boot)) {
                        Text("None").tag(String?.none)
                        ForEach(presets) { Text($0.name).tag(Optional($0.name)) }
                    }
                }
            }
        }
        .onChange(of: presets.map(\.name), initial: true) { before, names in
            // Follow the list when the preset on show leaves it.
            if selection == nil || (before.contains(selection ?? "") && !names.contains(selection ?? "")) {
                selection = presets.first(where: \.active)?.name ?? names.first
            }
        }
        .hazardConfirmation($prompt, model: model)
    }

    private var names: some View {
        List(selection: $selection) {
            ForEach(presets) { preset in
                HStack {
                    if naming == preset.name {
                        field
                    } else {
                        // Selectable text takes a right-click for its own menu.
                        Text(preset.name).lineLimit(1).textSelection(.disabled)
                    }
                    Spacer(minLength: 0)
                    if preset.active {
                        Image(systemName: "checkmark").foregroundStyle(.secondary).accessibilityLabel("Applied")
                    }
                }
                .tag(preset.name)
                .help(preset.name)
                .listRowSeparator(.hidden)
            }
            if naming == Self.draft { field.tag(Self.draft).listRowSeparator(.hidden) }
        }
        .listStyle(.inset)
        .scrollContentBackground(.hidden)
        .contentMargins(.vertical, 4, for: .scrollContent)
        .contextMenu(forSelectionType: String.self) { names in
            if let name = names.first, name != Self.draft {
                Button("Rename") { rename(name) }
                Button("Overwrite") { save(name) }
                    .disabled(presets.first { $0.name == name }?.active != false)
                Button("Remove") { model.perform([.removePreset(hub: serial, name: name)]) }
            }
        } primaryAction: { names in
            if let name = names.first { rename(name) }
        }
        .onKeyPress(.return) {
            guard naming == nil, let selected else { return .ignored }
            rename(selected.name)
            return .handled
        }
        .onChange(of: selection) { if naming != nil, selection != naming { commit() } }
    }

    private var field: some View {
        TextField("Name", text: $name)
            .textFieldStyle(.plain)
            .limitToHubText($name)
            .focused($typing)
            // Focus set before the field exists doesn't land.
            .onAppear { typing = true }
            .onSubmit(commit)
            .onExitCommand { end() }
            .onChange(of: typing) { if !typing { commit() } }
    }

    private func add() {
        commit()
        name = ""
        naming = Self.draft
        selection = Self.draft
    }

    private func rename(_ preset: String) {
        guard preset != Self.draft, naming == nil else { return }
        name = preset
        naming = preset
        selection = preset
    }

    /// Leaves the name as it was.
    private func end() {
        if selection == Self.draft { selection = presets.first(where: \.active)?.name ?? presets.first?.name }
        naming = nil
    }

    private func commit() {
        guard let row = naming else { return }
        let typed = name.trimmingCharacters(in: .whitespaces)
        end()
        guard !typed.isEmpty, typed != row else { return }
        if row == Self.draft {
            save(typed)
        } else {
            send(.renamePreset(hub: serial, name: row, to: typed), thenShow: typed)
        }
    }

    private func send(_ request: AgentRequest, thenShow preset: String) {
        Task { if await model.send(request) { selection = preset } }
    }

    /// Saving over the boot preset changes what the hub starts with.
    private func save(_ preset: String) {
        let store = { send(.savePreset(hub: serial, name: preset), thenShow: preset) }
        let boots = presets.contains { $0.boot && $0.name == preset }
        guard boots, supplying else { return store() }
        prompt = model.confirm(HazardPrompt(hazard: .bootPreset, title: "Boot With These Settings?", action: "Save", run: store))
    }

    private func apply(_ preset: AgentState.Preset) {
        let request = AgentRequest.applyPreset(hub: serial, name: preset.name)
        guard preset.supplies else { return model.perform([request]) }
        let applying = HazardPrompt(hazard: .powerSupply, title: "Apply \(preset.name)?", action: "Apply") { model.perform([request]) }
        prompt = model.confirm(applying)
    }

    private func boot(_ name: String?) {
        let request = AgentRequest.setBootPreset(hub: serial, name: name)
        guard let name, presets.first(where: { $0.name == name })?.supplies == true else { return model.perform([request]) }
        let booting = HazardPrompt(hazard: .bootPreset, title: "Boot With \(name)?", action: "Boot With Preset") { model.perform([request]) }
        prompt = model.confirm(booting)
    }
}

/// What a preset gives each port, by port number.
private struct Preview: View {
    let policies: [String]

    var body: some View {
        VStack(spacing: 0) {
            ForEach(Array(policies.enumerated()), id: \.offset) { index, policy in
                if index > 0 { Divider() }
                HStack(spacing: 4) {
                    Text(index + 1, format: .number)
                        .monospacedDigit()
                        .foregroundStyle(.secondary)
                        .accessibilityLabel("Port \(index + 1)")
                    Spacer(minLength: 0)
                    Text(policy).lineLimit(1).minimumScaleFactor(0.85)
                }
                .frame(maxHeight: .infinity)
                .accessibilityElement(children: .combine)
            }
        }
        .padding(.horizontal, 8)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
}
