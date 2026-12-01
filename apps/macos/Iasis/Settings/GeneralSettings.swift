import Sparkle
import SwiftUI

struct GeneralSettings: View {
    let model: AgentModel
    let updater: SPUUpdater
    @State private var opensAtLogin = false
    @State private var revealsDevices = true
    @State private var automaticallyChecksForUpdates = false

    var body: some View {
        Form {
            Section("Application") {
                Toggle("Open at Login", isOn: Binding {
                    opensAtLogin
                } set: { opens in
                    OpenAtLogin.set(opens)
                    readSystemSettings()
                })
                Toggle("Automatically Check for Updates", isOn: Binding {
                    automaticallyChecksForUpdates
                } set: { enabled in
                    updater.automaticallyChecksForUpdates = enabled
                })
                .onReceive(updater.publisher(for: \.automaticallyChecksForUpdates)) { automaticallyChecksForUpdates = $0 }
            }
            Section {
                Toggle("Share Internet over USB", isOn: Binding {
                    model.state?.sharing.enabled == true
                } set: { enabled in
                    model.perform([.sharing(enabled: enabled)])
                })
                .disabled(model.state == nil)
                if let approval = model.sharingApproval {
                    SharingApprovalNotice(approval: approval, refresh: model.refreshSharingApproval)
                } else if let problem = model.state?.sharing.problem {
                    Label(problem, systemImage: "exclamationmark.triangle")
                        .textSelection(.enabled)
                }
                Toggle("Open Finder for DFU and Recovery", isOn: Binding {
                    revealsDevices
                } set: { reveals in
                    FinderReveal.set(reveals)
                    readSystemSettings()
                })
            } header: {
                Text("Devices")
            } footer: {
                Text("The Finder setting also applies when Iasis is closed.")
            }
        }
        .formStyle(.grouped)
        .fixedSize(horizontal: false, vertical: true)
        .onAppear {
            readSystemSettings()
            model.refreshSharingApproval()
        }
        .onReceive(NotificationCenter.default.publisher(for: NSApplication.didBecomeActiveNotification)) { _ in
            readSystemSettings()
        }
    }

    /// System Settings and defaults can change these values while Iasis is open.
    private func readSystemSettings() {
        opensAtLogin = OpenAtLogin.isEnabled
        revealsDevices = FinderReveal.isEnabled
    }
}
