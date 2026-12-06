import AppKit
import OSLog
import Sparkle
import SwiftUI

final class AppDelegate: NSObject, NSApplicationDelegate, SPUUpdaterDelegate {
    private(set) lazy var updates = SPUStandardUpdaterController(startingUpdater: false, updaterDelegate: self, userDriverDelegate: nil)
    private var openWindow: OpenWindowAction?
    private weak var model: AgentModel?
    private var showDevicesOnActivation = false
    private var statusMenu: StatusMenu?
    private var observers: [any NSObjectProtocol] = []

    func installStatusMenu(browser: DeviceBrowser, openWindow: OpenWindowAction, openSettings: OpenSettingsAction) {
        self.openWindow = openWindow
        guard statusMenu == nil else { return }
        model = browser.model
        statusMenu = StatusMenu(browser: browser, showDevices: showDevices) {
            openSettings()
            NSApp.activate()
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

    private func showDevices() {
        if NSApp.isActive || !Self.hasOpenWindow {
            openWindow?(id: DevicesView.windowID)
        } else {
            showDevicesOnActivation = true
        }
        NSApp.activate()
    }

    func applicationDidBecomeActive(_: Notification) {
        model?.refreshSharingApproval()
        guard showDevicesOnActivation else { return }
        showDevicesOnActivation = false
        openWindow?(id: DevicesView.windowID)
    }

    func applicationDidFinishLaunching(_: Notification) {
        updates.startUpdater()

        // Session restoration would bypass the Open at Login setting.
        NSApp.disableRelaunchOnLogin()
        for name in [NSWindow.didBecomeKeyNotification, NSWindow.willCloseNotification] {
            observers.append(NotificationCenter.default.addObserver(forName: name, object: nil, queue: .main) { _ in
                // AppKit still counts the window as visible during willClose.
                Task { @MainActor in Self.followWindows() }
            })
        }
        // Only the launch event distinguishes a login item from a manual launch.
        let event = NSAppleEventManager.shared().currentAppleEvent
        if event?.paramDescriptor(forKeyword: keyAEPropData)?.enumCodeValue != keyAELaunchedAsLogInItem {
            openWindow?(id: DevicesView.windowID)
        }
        // The first window can open before the app becomes active.
        Task { Self.followWindows() }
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
        guard !Self.hasOpenWindow else { return true }
        openWindow?(id: DevicesView.windowID)
        NSApp.activate()
        return false
    }

    private static var hasOpenWindow: Bool {
        NSApp.windows.contains { ($0.isVisible || $0.isMiniaturized) && $0.styleMask.contains(.titled) }
    }

    private static func followWindows() {
        let open = hasOpenWindow
        let policy: NSApplication.ActivationPolicy = open ? .regular : .accessory
        guard NSApp.activationPolicy() != policy else { return }
        NSApp.setActivationPolicy(policy)
        if open {
            NSApp.activate()
        } else {
            NSApp.deactivate()
        }
    }
}
