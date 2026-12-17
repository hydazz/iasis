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
        .defaultSize(width: 770, height: 475)
        .defaultLaunchBehavior(delegate.isBackgroundLogin ? .suppressed : .presented)
        .commands {
            UpdateCommands(updater: delegate.updates.updater)
            FileCommands(model: model)
            DetailsCommands()
            DeviceCommands()
            HubCommands(model: model)
            HelpCommands(model: model)
        }

        Window("Activity", id: ActivityView.windowID) {
            ActivityView(browser: browser)
        }
        .defaultSize(width: 1180, height: 570)
        .defaultLaunchBehavior(.suppressed)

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
