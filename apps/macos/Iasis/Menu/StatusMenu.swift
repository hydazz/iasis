import AppKit
import Observation
import OSLog
import SwiftUI

/// Updating existing items keeps an open submenu under the pointer.
final class StatusMenu: NSObject, NSMenuDelegate {
    let menu = NSMenu()
    private let item = NSStatusBar.system.statusItem(withLength: NSStatusItem.squareLength)
    private let browser: DeviceBrowser
    private let showDevices: () -> Void
    private let showActivity: () -> Void
    private let showSettings: () -> Void
    private var tracking = false
    private var updateHubs: [String: (HubDevices?, Bool) -> Void] = [:]
    private let empty = NSMenuItem()
    private let downloadDivider = NSMenuItem.separator()
    private let download = NSMenuItem()

    init(browser: DeviceBrowser, showDevices: @escaping () -> Void, showActivity: @escaping () -> Void, showSettings: @escaping () -> Void) {
        self.browser = browser
        self.showDevices = showDevices
        self.showActivity = showActivity
        self.showSettings = showSettings
        super.init()
        menu.autoenablesItems = false
        menu.delegate = self
        empty.isEnabled = false
        download.image = NSImage(systemSymbolName: DeviceSymbol.download, accessibilityDescription: nil)
        download.isEnabled = false
        item.menu = menu
        observe()
    }

    private func observe() {
        withObservationTracking {
            let state = browser.model.state
            _ = browser.model.updating
            let overall = state?.overall ?? .offline
            if item.button?.image !== overall.image {
                item.button?.image = overall.image
                item.button?.setAccessibilityLabel(overall.label)
            }
            if tracking {
                refresh(state)
            }
        } onChange: { [weak self] in
            Task { @MainActor in self?.observe() }
        }
    }

    private func refresh(_ state: AgentState?) {
        let groups = state?.hubDevices ?? []
        // Inserting or hiding a row can move the highlight onto a different command.
        let canChangeRows = !tracking || menu.highlightedItem == nil
        if canChangeRows {
            empty.isHidden = !groups.isEmpty
            for group in groups where updateHubs[group.id] == nil {
                addHub(group)
            }
        }
        empty.title = state == nil ? "Agent Not Running" : groups.isEmpty ? "No Hubs Connected" : "Hubs Connected"
        for (serial, update) in updateHubs {
            update(groups.first { $0.id == serial }, canChangeRows)
        }
        let fetch = state?.images.fetch
        if canChangeRows {
            download.isHidden = fetch == nil
            downloadDivider.isHidden = fetch == nil
        }
        if let fetch {
            download.title = "Downloading \(state?.images.fetching?.title ?? "Image")"
            download.badge = NSMenuItemBadge(string: "\(fetch.percent)%")
        } else {
            download.title = "No Download in Progress"
            download.badge = nil
        }
    }

    func menu(_ menu: NSMenu, willHighlight item: NSMenuItem?) {
        guard item == nil, tracking else { return }
        Task { @MainActor [weak self] in
            guard let self, tracking, menu.highlightedItem == nil else { return }
            refresh(browser.model.state)
        }
    }

    func menuWillOpen(_: NSMenu) {
        tracking = true
    }

    func menuDidClose(_: NSMenu) {
        tracking = false
    }

    func menuNeedsUpdate(_: NSMenu) {
        guard !tracking else { return }
        menu.removeAllItems()
        updateHubs.removeAll()
        menu.addItem(empty)
        menu.addItem(downloadDivider)
        menu.addItem(download)
        menu.addItem(.separator())
        menu.addItem(withTitle: "Open Iasis", action: #selector(openDevices), keyEquivalent: "").target = self
        menu.addItem(withTitle: "Activity", action: #selector(openActivity), keyEquivalent: "").target = self
        menu.addItem(withTitle: "Settings…", action: #selector(openSettings), keyEquivalent: ",").target = self
        menu.addItem(.separator())
        menu.addItem(withTitle: "Quit", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "").target = NSApp
        refresh(browser.model.state)
    }

    private func addHub(_ group: HubDevices) {
        let model = browser.model
        let serial = group.id
        let header = NSMenuItem.sectionHeader(title: group.hub.title)
        menu.insertItem(header, at: menu.index(of: downloadDivider))
        let message = NSMenuItem(title: "", action: #selector(updateFirmware), keyEquivalent: "")
        message.target = self
        message.representedObject = serial
        menu.insertItem(message, at: menu.index(of: downloadDivider))
        var rows: [Int: DeviceMenu] = [:]
        updateHubs[serial] = { [menu, browser, showDevices] live, canChangeRows in
            if let live {
                header.title = live.hub.title
            }
            let devices = live?.devices.filter(\.appearsInStatusMenu) ?? []
            if canChangeRows {
                header.isHidden = live == nil
                message.isHidden = live == nil || (live?.hub.menuNotice == nil && live?.hub.update?.required != true && !devices.isEmpty)
            }
            if let notice = live?.hub.menuNotice {
                message.isEnabled = false
                message.title = notice
                message.image = NSImage(systemSymbolName: "exclamationmark.triangle", accessibilityDescription: nil)
            } else if live?.hub.update?.required == true {
                message.title = "Update IasisOS"
                message.image = NSImage(systemSymbolName: DeviceSymbol.download, accessibilityDescription: nil)
                message.isEnabled = !model.updating.contains(serial)
            } else {
                message.isEnabled = false
                message.title = live == nil ? "Hub Disconnected" : devices.isEmpty ? "No Devices" : "Devices Connected"
                message.image = nil
            }
            for (port, row) in rows {
                row.update(devices.first { $0.port.number == port })
                if row.disconnected, canChangeRows {
                    menu.removeItem(row.item)
                    rows.removeValue(forKey: port)
                }
            }
            guard canChangeRows else { return }
            var previous = message
            for device in devices {
                if let row = rows[device.port.number] {
                    previous = row.item
                } else {
                    let row = DeviceMenu(device: device, browser: browser, showDevices: showDevices)
                    menu.insertItem(row.item, at: menu.index(of: previous) + 1)
                    rows[device.port.number] = row
                    previous = row.item
                }
            }
        }
    }

    @objc private func updateFirmware(_ item: NSMenuItem) {
        guard let serial = item.representedObject as? String,
              let hub = browser.model.state?.hubs.first(where: { $0.serial == serial }),
              hub.notice == nil, hub.update?.required == true
        else { return }
        browser.model.updateFirmware(of: serial)
    }

    @objc private func openDevices() {
        Log.application.notice("Open Iasis selected in the menu bar.")
        showDevices()
    }

    @objc private func openActivity() {
        showActivity()
    }

    @objc private func openSettings() {
        showSettings()
    }
}

final class DeviceMenu: NSObject {
    let item = NSMenuItem()
    private let id: Device.ID
    private let browser: DeviceBrowser
    private let showDevices: () -> Void
    private var shown: Device?
    var disconnected: Bool {
        shown == nil
    }

    private let openDevice = NSMenuItem.command("Open Device", symbol: "macwindow")
    private let dfu = NSMenuItem.command("Enter DFU", symbol: DeviceSymbol.dfu)
    private let restart = NSMenuItem.command("Restart", symbol: DeviceSymbol.restart)
    private let revive = NSMenuItem.command("Revive", symbol: DeviceSymbol.revive)
    private let advanceSetup = NSMenuItem.command("Advance Setup", symbol: DeviceSymbol.advanceSetup)
    private let restore = NSMenuItem.command("Restore…", symbol: DeviceSymbol.restore)

    init(device: Device, browser: DeviceBrowser, showDevices: @escaping () -> Void) {
        id = device.id
        shown = device
        self.browser = browser
        self.showDevices = showDevices
        super.init()
        let submenu = NSMenu()
        submenu.autoenablesItems = false
        for command in [openDevice, .separator(), restore, revive, .separator(), dfu, restart, .separator(), advanceSetup] {
            if !command.isSeparatorItem {
                command.target = self
                command.action = #selector(chooseDeviceAction)
            }
            submenu.addItem(command)
        }
        item.submenu = submenu
        if #available(macOS 27, *) {
            item.preferredImageVisibility = .visible
        }
        update(device)
    }

    func update(_ device: Device?) {
        shown = shown?.attachment(device)
        if let shown {
            let name = shown.name.map(Device.shortName)
            item.title = [String(id.port), name].compactMap(\.self).joined(separator: "  ")
            item.image = shown.menuImage
            item.badge = shown.menuPercent.map { NSMenuItemBadge(string: "\($0)%") }
            let status = shown.activity ?? shown.note?.text
            item.setAccessibilityLabel(["Port \(id.port)", name, status].compactMap(\.self).joined(separator: ", "))
            item.toolTip = status
        } else {
            item.title = "\(id.port)  Disconnected"
            item.setAccessibilityLabel("Port \(id.port), disconnected")
            item.toolTip = nil
            item.image = nil
            item.badge = nil
        }
        let actions = shown.map { DeviceActions([$0]) } ?? DeviceActions()
        openDevice.isEnabled = shown != nil
        dfu.isEnabled = !actions.dfu.isEmpty
        restart.isEnabled = !actions.restart.isEmpty
        revive.isEnabled = actions.revive != nil
        restore.isEnabled = actions.restore != nil
        advanceSetup.isEnabled = !actions.advanceSetup.isEmpty
    }

    @objc private func chooseDeviceAction(_ command: NSMenuItem) {
        guard let live = shown?.attachment(browser.model.state?.devices.first { $0.id == id }) else { return }
        let actions = DeviceActions([live])
        switch command {
        case openDevice:
            browser.openDevice(id)
            showDevices()
        case advanceSetup: browser.model.perform(actions.advanceSetup)
        case dfu: browser.model.perform(actions.dfu)
        case restart: browser.model.perform(actions.restart)
        case revive: browser.begin(.revive, on: actions.revive, showDevices: showDevices)
        case restore: browser.begin(.restore, on: actions.restore, showDevices: showDevices)
        default: break
        }
    }
}

private extension NSMenuItem {
    static func command(_ title: String, symbol: String) -> NSMenuItem {
        let item = NSMenuItem(title: title, action: nil, keyEquivalent: "")
        item.image = NSImage(systemSymbolName: symbol, accessibilityDescription: nil)
        return item
    }
}

extension AgentState.Hub {
    /// The Devices window shows the full diagnostic.
    var menuNotice: String? {
        guard notice != nil else { return shortage?.title }
        return ports.isEmpty ? "Hub Unavailable" : "Hub Needs Attention"
    }
}

extension Device {
    /// An ECID survives a restart. Until it is known, bind the submenu to this attachment.
    func attachment(_ device: Device?) -> Device? {
        guard let device, device.appearsInStatusMenu, id == device.id, session == device.session else { return nil }
        if let ecid = port.ecid {
            return device.port.ecid == ecid ? device : nil
        }
        return port.generation == device.port.generation ? device : nil
    }

    var appearsInStatusMenu: Bool {
        isPresent || !port.enabled
    }

    fileprivate var menuPercent: Int? {
        guard case .progress(.some) = mark, case let .working(_, percent, _) = port.status else { return nil }
        return percent
    }

    fileprivate var menuImage: NSImage? {
        if let symbol = mark.symbol {
            let tint = NSImage.SymbolConfiguration(paletteColors: [NSColor(symbol.color)])
            return NSImage(systemSymbolName: symbol.name, accessibilityDescription: nil)?
                .withSymbolConfiguration(tint.applying(.preferringMonochrome()))
        }
        if case .progress = mark {
            return NSImage(systemSymbolName: "arrow.trianglehead.2.clockwise.rotate.90", accessibilityDescription: nil)
        }
        guard let note else { return nil }
        let warning = note.alert || port.status == .waitingForPower
        return NSImage(systemSymbolName: warning ? "exclamationmark.triangle" : "info.circle", accessibilityDescription: nil)
    }
}
