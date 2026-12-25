import Sparkle
import SwiftUI

@main
struct IasisApp: App {
    @NSApplicationDelegateAdaptor private var delegate: AppDelegate
    @Environment(\.openWindow) private var openWindow
    @Environment(\.openSettings) private var openSettings
    @State private var browser: DeviceBrowser
    private var model: AgentModel {
        browser.model
    }

    init() {
        let bundled = BundledHelper.agent.isBundled
        let model = AgentModel(
            agent: AgentClient(bundled: bundled),
            agentService: bundled ? BundledHelper.agent : nil,
            sharingService: bundled ? BundledHelper.gateway : nil
        )
        model.start()
        _browser = State(initialValue: DeviceBrowser(model: model))
    }

    var body: some Scene {
        let _ = delegate.installStatusMenu(browser: browser, openWindow: openWindow, openSettings: openSettings)

        Window("Iasis", id: DevicesView.windowID) {
            DevicesView(browser: browser)
        }
        .defaultSize(width: 960, height: 520)
        .defaultLaunchBehavior(delegate.isBackgroundLogin ? .suppressed : .presented)
        .commands {
            UpdateCommands(updater: delegate.updates.updater)
            FileCommands()
            DetailsCommands()
            DeviceCommands()
            HelpCommands(model: model)
        }

        WindowGroup("Iasis", id: "additional") {
            DevicesView(browser: DeviceBrowser(model: model))
        }
        .defaultSize(width: 960, height: 520)
        .defaultLaunchBehavior(.suppressed)

        Window("Restore Images", id: RestoreImagesView.windowID) {
            RestoreImagesView(model: model)
        }
        .defaultSize(width: 570, height: 420)
        .defaultLaunchBehavior(.suppressed)

        Window("Activity", id: ActivityView.windowID) {
            ActivityView(model: model)
        }
        .defaultSize(width: 1280, height: 570)
        .defaultLaunchBehavior(.suppressed)

        WindowGroup("Power Timeline", for: Device.ID.self) { $port in
            if let port {
                PowerTimeline(port: port, model: model)
            }
        }
        .defaultSize(width: 800, height: 400)
        .defaultLaunchBehavior(.suppressed)
        .commandsRemoved()

        Window("Indicator Lights", id: IndicatorLightsView.windowID) {
            IndicatorLightsView()
        }
        .defaultSize(width: 440, height: 640)
        .windowResizability(.contentMinSize)
        .defaultLaunchBehavior(.suppressed)

        Settings {
            SettingsView(model: model, updater: delegate.updates.updater)
        }
    }
}
