import AppKit
import Observation
import OSLog
import SwiftUI

final class StatusMenu: NSObject, NSMenuDelegate {
    private let item = NSStatusBar.system.statusItem(withLength: NSStatusItem.squareLength)
    private let browser: DeviceBrowser
    private let showDevices: () -> Void
    private let showActivity: () -> Void
    private let showSettings: () -> Void

    init(browser: DeviceBrowser, showDevices: @escaping () -> Void, showActivity: @escaping () -> Void, showSettings: @escaping () -> Void) {
        self.browser = browser
        self.showDevices = showDevices
        self.showActivity = showActivity
        self.showSettings = showSettings
        super.init()
        let menu = NSMenu()
        menu.autoenablesItems = false
        menu.delegate = self
        item.menu = menu
        observeIcon()
    }

    private func observeIcon() {
        withObservationTracking {
            let overall = browser.model.state?.overall ?? .offline
            if item.button?.image !== overall.image {
                item.button?.image = overall.image
                item.button?.setAccessibilityLabel(overall.label)
            }
        } onChange: { [weak self] in
            Task { @MainActor in self?.observeIcon() }
        }
    }

    /// Keep the open menu still, even if a device is unplugged under the pointer.
    func menuNeedsUpdate(_ menu: NSMenu) {
        menu.removeAllItems()
        let state = browser.model.state
        let groups = state?.hubDevices ?? []
        if groups.isEmpty {
            menu.addItem(withTitle: state == nil ? "Agent Not Running" : "No Hubs Connected", action: nil, keyEquivalent: "").isEnabled = false
        }
        let layout = DeviceMenuLayout(devices: groups.flatMap(\.devices))
        for group in groups {
            let hub = group.hub
            let devices = group.devices.filter(\.appearsInStatusMenu)
            menu.addItem(.sectionHeader(title: hub.title))
            if let notice = hub.menuNotice {
                let warning = menu.addItem(withTitle: notice, action: nil, keyEquivalent: "")
                warning.image = NSImage(systemSymbolName: "exclamationmark.triangle", accessibilityDescription: nil)
                warning.isEnabled = false
            } else if hub.update?.required == true {
                let update = menu.addItem(withTitle: "Update Required", action: #selector(openHub), keyEquivalent: "")
                update.subtitle = "Open Hub Details"
                update.target = self
                update.representedObject = hub.serial
                update.image = NSImage(systemSymbolName: DeviceSymbol.download, accessibilityDescription: nil)
                update.isEnabled = !browser.model.updating.contains(hub.serial)
            } else if devices.isEmpty {
                menu.addItem(withTitle: "No Devices", action: nil, keyEquivalent: "").isEnabled = false
            }
            for device in devices {
                let row = layout.item(for: device)
                row.representedObject = device
                row.submenu = submenu(for: device)
                menu.addItem(row)
            }
        }

        if let images = state?.images, let fetch = images.fetch {
            menu.addItem(.separator())
            let download = menu.addItem(withTitle: "Downloading \(images.fetching?.title ?? "Image")", action: nil, keyEquivalent: "")
            download.image = NSImage(systemSymbolName: DeviceSymbol.download, accessibilityDescription: nil)
            download.badge = NSMenuItemBadge(string: "\(fetch.percent)%")
            download.isEnabled = false
        }
        menu.addItem(.separator())
        menu.addItem(withTitle: "Open Iasis", action: #selector(openDevices), keyEquivalent: "").target = self
        menu.addItem(withTitle: "Activity", action: #selector(openActivity), keyEquivalent: "").target = self
        menu.addItem(withTitle: "Settings…", action: #selector(openSettings), keyEquivalent: ",").target = self
        menu.addItem(.separator())
        menu.addItem(withTitle: "Quit", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "").target = NSApp
    }

    private func submenu(for device: Device) -> NSMenu {
        let menu = NSMenu()
        let open = menu.addItem(withTitle: "Open Port", action: #selector(openPort), keyEquivalent: "")
        open.target = self
        open.image = NSImage(systemSymbolName: "macwindow", accessibilityDescription: nil)

        if [device].powerCycle != nil {
            let cycle = menu.addItem(withTitle: "Cycle Power", action: #selector(cyclePower), keyEquivalent: "")
            cycle.target = self
            cycle.image = NSImage(systemSymbolName: "arrow.trianglehead.clockwise", accessibilityDescription: nil)
        }
        return menu
    }

    @objc private func openPort(_ item: NSMenuItem) {
        guard let shown = item.parent?.representedObject as? Device else { return }
        browser.openDevice(shown.id)
        showDevices()
    }

    @objc private func cyclePower(_ item: NSMenuItem) {
        guard let shown = item.parent?.representedObject as? Device,
              let live = shown.attachment(browser.model.state?.devices.first { $0.id == shown.id }),
              let request = [live].powerCycle
        else { return }
        browser.model.perform([request])
    }

    @objc private func openHub(_ item: NSMenuItem) {
        guard let serial = item.representedObject as? String else { return }
        browser.openHub(serial)
        showDevices()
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

/// A single tab stop keeps percentages aligned across hubs with different device names.
struct DeviceMenuLayout {
    private let font = NSFont.menuFont(ofSize: 0)
    private let digits: NSFont
    private let paragraph = NSMutableParagraphStyle()

    init(devices: [Device]) {
        digits = .monospacedDigitSystemFont(ofSize: font.pointSize, weight: .regular)
        let widest = devices.filter { $0.appearsInStatusMenu && $0.menuPercent != nil }.map {
            ($0.menuTitle as NSString).size(withAttributes: [.font: font]).width
        }.max() ?? 0
        let percent = ("100%" as NSString).size(withAttributes: [.font: digits]).width
        let column = ceil(widest + font.pointSize + percent)
        paragraph.tabStops = [NSTextTab(textAlignment: .right, location: column)]
    }

    func item(for device: Device) -> NSMenuItem {
        let item = NSMenuItem(title: device.menuTitle, action: nil, keyEquivalent: "")
        if let percent = device.menuPercent {
            let title = NSMutableAttributedString(string: item.title, attributes: [.font: font, .paragraphStyle: paragraph])
            title.append(NSAttributedString(string: "\t\(percent)%", attributes: [
                .font: digits, .foregroundColor: NSColor.secondaryLabelColor, .paragraphStyle: paragraph,
            ]))
            item.attributedTitle = title
        }
        item.image = device.menuImage
        if #available(macOS 27, *) {
            item.preferredImageVisibility = .visible
        }
        item.subtitle = device.display.status?.text
        let status = device.display.activity?.help ?? device.display.status?.text
        item.setAccessibilityLabel(["Port \(device.port.number)", device.name.map(Device.shortName), status].compactMap(\.self).joined(separator: ", "))
        item.toolTip = status
        return item
    }
}

extension AgentState.Hub {
    /// The Devices window shows the full diagnostic.
    var menuNotice: String? {
        guard notice != nil else { return display.message }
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
        if case .working = port.status { return true }
        return isPresent || port.fault != nil
    }

    fileprivate var menuTitle: String {
        name.map { "\(port.number)  \(Device.shortName($0))" } ?? "Port \(port.number)"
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
        guard let note = display.note else { return nil }
        let warning = note.alert || port.status == .waitingForPower
        return NSImage(systemSymbolName: warning ? "exclamationmark.triangle" : "info.circle", accessibilityDescription: nil)
    }
}
