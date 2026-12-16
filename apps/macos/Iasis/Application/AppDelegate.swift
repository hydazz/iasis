import AppKit
import Observation
import OSLog
import Sparkle
import SwiftUI

@Observable
final class AppDelegate: NSObject, NSApplicationDelegate, SPUUpdaterDelegate {
    private(set) var isBackgroundLogin = false
    @ObservationIgnored
    private(set) lazy var updates = SPUStandardUpdaterController(startingUpdater: false, updaterDelegate: self, userDriverDelegate: nil)
    @ObservationIgnored
    private var openWindow: OpenWindowAction?
    @ObservationIgnored
    private weak var model: AgentModel?
    @ObservationIgnored
    private var statusMenu: StatusMenu?

    func installStatusMenu(browser: DeviceBrowser, openWindow: OpenWindowAction, openSettings: OpenSettingsAction) {
        self.openWindow = openWindow
        guard statusMenu == nil else { return }
        model = browser.model
        statusMenu = StatusMenu(browser: browser, showDevices: Self.showDevices) {
            openWindow(id: ActivityView.windowID)
            Self.activatePresentedWindow()
        } showSettings: {
            openSettings()
            Self.activatePresentedWindow()
        }
    }

    func updater(_: SPUUpdater, mayPerform updateCheck: SPUUpdateCheck) throws {
        if updateCheck == .updatesInBackground, model?.hasActiveWork != false {
            throw CocoaError(.userCancelled)
        }
    }

    func updaterShouldRelaunchApplication(_: SPUUpdater) -> Bool {
        let busy = model?.hasActiveWork
        guard busy != false else { return true }
        // Sparkle requires an explicit install choice (SUAllowsAutomaticUpdates is false).
        let alert = NSAlert()
        alert.messageText = busy == true ? "Interrupt operations and update Iasis?" : "Update Iasis while the agent is unavailable?"
        alert.informativeText = "Updating Iasis replaces the running agent and can interrupt device operations and hub firmware updates."
        alert.addButton(withTitle: "Cancel")
        alert.addButton(withTitle: "Update Iasis")
        return alert.runModal() == .alertSecondButtonReturn
    }

    private static func showDevices() {
        let configuration = NSWorkspace.OpenConfiguration()
        configuration.activates = true
        NSWorkspace.shared.openApplication(at: Bundle.main.bundleURL, configuration: configuration) { _, error in
            if let error {
                Log.application.error("Couldn't open Iasis. \(error.localizedDescription, privacy: .public)")
            }
        }
    }

    private static func activatePresentedWindow() {
        // Apply the window's Dock policy before asking for focus.
        NSApp.updateWindows()
        NSApp.activate()
    }

    func applicationDidBecomeActive(_: Notification) {
        model?.refreshSharingApproval()
    }

    func applicationDidFinishLaunching(_: Notification) {
        let event = NSAppleEventManager.shared().currentAppleEvent
        if event?.eventID == kAEOpenApplication,
           event?.paramDescriptor(forKeyword: keyAEPropData)?.enumCodeValue == keyAELaunchedAsLogInItem
        {
            isBackgroundLogin = true
            // AppKit may already have restored windows before delivering the launch event.
            NSApp.hide(nil)
        } else {
            Self.showDevices()
        }

        // Session restoration would bypass the Open at Login setting.
        NSApp.disableRelaunchOnLogin()
        updates.startUpdater()
        let agent = BundledHelper.agent
        if agent.isBundled {
            Task {
                do {
                    try await agent.reconcileRegistration()
                } catch {
                    Log.agent.error("Couldn't register the background agent. \(error.localizedDescription, privacy: .public)")
                }
            }
        }
    }

    func applicationShouldTerminateAfterLastWindowClosed(_: NSApplication) -> Bool {
        false
    }

    func applicationShouldHandleReopen(_: NSApplication, hasVisibleWindows _: Bool) -> Bool {
        openWindow?(id: DevicesView.windowID)
        Self.activatePresentedWindow()
        return false
    }

    func applicationDidUpdate(_: Notification) {
        // Hiding the app orders its windows out without closing them.
        guard !NSApp.isHidden else { return }
        let hasOpenWindow = NSApp.windows.contains { window in
            window.isMiniaturized || (window.isVisible && window.canBecomeMain)
        }
        let policy: NSApplication.ActivationPolicy = hasOpenWindow ? .regular : .accessory
        if NSApp.activationPolicy() != policy {
            NSApp.setActivationPolicy(policy)
        }
    }
}
