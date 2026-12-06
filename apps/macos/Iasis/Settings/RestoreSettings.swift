import SwiftUI

struct RestoreSettings: View {
    let model: AgentModel

    var body: some View {
        Form {
            if let settings = model.state?.restoreSettings {
                Section("After Erasing a Mac") {
                    Toggle("Shut Down", isOn: change(settings.shutdownMacs) { RestoreOptions(shutdownMacs: $0) })
                }
                Section {
                    Toggle("Advance Setup After Erase", isOn: change(settings.advanceSetup) { RestoreOptions(advanceSetup: $0) })
                    SetupPickers(setup: settings.setup) { model.perform([.restoreSettings(RestoreOptions(setup: $0))]) }
                    Toggle("Request Enrollment", isOn: change(settings.setup.enroll) { RestoreOptions(setup: .init(enroll: $0)) })
                } header: {
                    Text("iPhone and iPad Setup")
                } footer: {
                    Text("These settings apply to restores started from the app, the CLI or the hub.")
                }
            } else {
                Section {
                    Text("Agent Not Running")
                        .foregroundStyle(.secondary)
                }
            }
            SupervisionSection(model: model)
        }
        .formStyle(.grouped)
        .fixedSize(horizontal: false, vertical: true)
    }

    /// The control shows the agent's setting, so it changes once the agent applies the change.
    private func change(_ value: Bool, to options: @escaping (Bool) -> RestoreOptions) -> Binding<Bool> {
        Binding { value } set: { model.perform([.restoreSettings(options($0))]) }
    }
}

private struct SetupPickers: View {
    let setup: AgentState.SetupOptions
    let change: (RestoreOptions.Setup) -> Void

    var body: some View {
        let region = Locale(identifier: setup.locale).region?.identifier ?? setup.locale
        Picker("Language", selection: Binding { setup.language } set: { change(.init(language: $0)) }) {
            if !SetupChoices.languages.contains(where: { $0.id == setup.language }) {
                Text(Locale.current.localizedString(forIdentifier: setup.language) ?? setup.language).tag(setup.language)
            }
            ForEach(SetupChoices.languages) { language in
                Text(language.name).tag(language.id)
            }
        }
        Picker("Region", selection: Binding {
            region
        } set: { id in
            if let locale = SetupChoices.regions.first(where: { $0.id == id })?.locale {
                change(.init(locale: locale))
            }
        }) {
            if !SetupChoices.regions.contains(where: { $0.id == region }) {
                Text(Locale.current.localizedString(forRegionCode: region) ?? setup.locale).tag(region)
            }
            ForEach(SetupChoices.regions) { region in
                Text(region.name).tag(region.id)
            }
        }
    }
}
