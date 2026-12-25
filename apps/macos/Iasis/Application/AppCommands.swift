import Sparkle
import SwiftUI
import UniformTypeIdentifiers

struct UpdateCommands: Commands {
    let updater: SPUUpdater
    @State private var canCheckForUpdates = false

    var body: some Commands {
        CommandGroup(after: .appInfo) {
            Button("Check for Updates…", action: updater.checkForUpdates)
                .disabled(!canCheckForUpdates)
                .onReceive(updater.publisher(for: \.canCheckForUpdates)) { canCheckForUpdates = $0 }
        }
    }
}

struct FileCommands: Commands {
    @Environment(\.openWindow) private var openWindow
    let model: AgentModel

    var body: some Commands {
        CommandGroup(replacing: .newItem) {
            Button("New Window") { openWindow(id: "additional") }
                .keyboardShortcut("n")
            Button("Add Restore Image…") {
                let panel = NSOpenPanel()
                panel.allowedContentTypes = [UTType(filenameExtension: "ipsw") ?? .data]
                panel.prompt = "Add"
                if panel.runModal() == .OK, let file = panel.url {
                    model.importImage(file)
                }
            }
            .disabled(model.importing != nil)
        }
    }
}

/// Replaces InspectorCommands, which names the pane Inspector.
struct DetailsCommands: Commands {
    @FocusedBinding(\.detailsVisibility) private var showsDetails

    var body: some Commands {
        CommandGroup(after: .sidebar) {
            Button(showsDetails == false ? "Show Details" : "Hide Details") {
                showsDetails?.toggle()
            }
            .keyboardShortcut("i", modifiers: [.control, .command])
            .disabled(showsDetails == nil)
        }
    }
}

struct DeviceCommands: Commands {
    @FocusedValue(\.deviceBrowser) private var browser

    var body: some Commands {
        CommandMenu("Device") {
            DeviceActionButtons(browser: browser)
        }
    }
}

struct HubCommands: Commands {
    let model: AgentModel

    var body: some Commands {
        CommandMenu("Hub") {
            HubMenuItems(model: model)
        }
    }
}

struct HubMenuItems: View {
    let model: AgentModel

    var body: some View {
        if let state = model.state, !state.hubs.isEmpty {
            ForEach(state.hubs) { hub in
                Section(hub.title) {
                    Button("Update IasisOS") { model.updateFirmware(of: hub.serial) }
                        .disabled(hub.update == nil || model.updating.contains(hub.serial))
                    if hub.update != nil, !model.updating.contains(hub.serial) {
                        Text(HubDetails.updateNotice)
                    }
                }
            }
        } else {
            Text(model.state == nil ? "Agent Not Running" : "No Hubs Connected")
        }
    }
}

struct HelpCommands: Commands {
    let model: AgentModel
    @Environment(\.openWindow) private var openWindow

    var body: some Commands {
        CommandGroup(replacing: .help) {
            Button("Indicator Lights") {
                openWindow(id: IndicatorLightsView.windowID)
            }
            Divider()
            Button("Save Diagnostic Report…") {
                let panel = NSSavePanel()
                // UTType.log has no filename extension.
                panel.allowedContentTypes = [UTType(filenameExtension: "log") ?? .log]
                panel.nameFieldStringValue = "Iasis Diagnostic Report \(Date.now.formatted(.iso8601.year().month().day())).log"
                panel.isExtensionHidden = false
                panel.message = "The report may include ECIDs and serial numbers."
                if panel.runModal() == .OK, let file = panel.url {
                    model.saveReport(to: file)
                }
            }
        }
    }
}
