import Sparkle
import SwiftUI

struct SettingsView: View {
    let model: AgentModel
    let updater: SPUUpdater

    var body: some View {
        TabView {
            Tab("General", systemImage: "gearshape") {
                GeneralSettings(model: model, updater: updater)
            }
            Tab("Restore", systemImage: DeviceSymbol.restore) {
                RestoreSettings(model: model)
            }
            Tab("Hubs", systemImage: "cpu") {
                HubsSettings(model: model)
            }
            Tab("Images", systemImage: "internaldrive") {
                ImageSettings(model: model)
            }
        }
        .frame(width: 480)
    }
}
