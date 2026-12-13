import SwiftUI

/// The Device menu, the toolbar's Actions menu and the context menu list the same actions.
struct DeviceActionButtons: View {
    let browser: DeviceBrowser?
    var contextSelection: Set<Device.ID>?
    /// Only the Device menu registers the shortcuts.
    var shortcuts = true

    var body: some View {
        let ids = contextSelection ?? browser?.selection ?? []
        let devices = browser?.devices(in: ids) ?? []
        let actions = DeviceActions(devices)
        let fullMenu = contextSelection == nil
        let registers = fullMenu && shortcuts

        Section {
            if fullMenu || actions.restore != nil {
                Button("Restore…", systemImage: DeviceSymbol.restore) {
                    browser?.begin(.restore, on: actions.restore)
                }
                .keyboardShortcut(registers ? KeyboardShortcut("r") : nil)
                .disabled(actions.restore == nil)
                Button("Revive", systemImage: DeviceSymbol.revive) {
                    browser?.begin(.revive, on: actions.restore)
                }
                .disabled(actions.restore == nil)
            }
        }
        Section {
            if fullMenu || !actions.dfu.isEmpty {
                Button("Enter DFU", systemImage: DeviceSymbol.dfu) { browser?.model.perform(actions.dfu) }
                    .keyboardShortcut(registers ? KeyboardShortcut("d", modifiers: [.command, .shift]) : nil)
                    .disabled(actions.dfu.isEmpty)
            }
            if fullMenu || !actions.restart.isEmpty {
                Button("Restart", systemImage: DeviceSymbol.restart) { browser?.model.perform(actions.restart) }
                    .keyboardShortcut(registers ? KeyboardShortcut("r", modifiers: [.command, .shift]) : nil)
                    .disabled(actions.restart.isEmpty)
            }
        }
        Section {
            if fullMenu || !actions.advanceSetup.isEmpty {
                Button("Advance Setup", systemImage: DeviceSymbol.advanceSetup) {
                    browser?.model.perform(actions.advanceSetup)
                }
                .disabled(actions.advanceSetup.isEmpty)
            }
        }
    }
}

enum DeviceSymbol {
    static let dfu = "memorychip"
    static let restart = "restart"
    static let revive = "cross.case"
    static let restore = "arrow.counterclockwise"
    static let advanceSetup = "globe"
    static let lan = "rectangle.connected.to.line.below"
    static let download = "arrow.down.circle"
    static let unknown = "questionmark.square.dashed"
    /// Not an SF Symbol: `DeviceImage` draws the app's own mark for another hub.
    static let iasis = "iasis"

    static func system(_ name: String) -> String {
        switch name {
        case "macOS": "laptopcomputer"
        case "iPadOS": "ipad"
        case "iOS": "iphone"
        case "tvOS": "appletv"
        case "watchOS": "applewatch"
        case "visionOS": "vision.pro"
        case "HomePod Software": "homepod"
        default: "doc.zipper"
        }
    }

    static func kind(_ kind: AgentState.DeviceKind) -> String {
        switch kind {
        case .macBook: "laptopcomputer"
        case .macMini: "macmini"
        case .macStudio: "macstudio"
        case .macPro: "macpro.gen3"
        case .mac, .iMac: "desktopcomputer"
        case .iPad: "ipad"
        case .iPhone: "iphone"
        case .iPod: "ipodtouch"
        case .homePod: "homepod"
        case .homePodMini: "homepodmini"
        case .appleTV: "appletv"
        case .appleWatch: "applewatch"
        case .appleVision: "vision.pro"
        case .iasis: iasis
        }
    }

    /// Catalog entries name a device without its kind.
    static func kind(named name: String) -> String {
        let name = name.lowercased()
        let kinds: [(String, AgentState.DeviceKind)] = [
            ("ipad", .iPad),
            ("iphone", .iPhone),
            ("ipod", .iPod),
            ("macbook", .macBook),
            ("mac mini", .macMini),
            ("mac studio", .macStudio),
            ("mac pro", .macPro),
            ("imac", .iMac),
            ("mac", .mac),
            ("homepod mini", .homePodMini),
            ("homepod", .homePod),
            ("audioaccessory", .homePod),
            ("apple tv", .appleTV),
            ("appletv", .appleTV),
            ("apple watch", .appleWatch),
            ("apple vision", .appleVision),
        ]
        return kinds.first { name.hasPrefix($0.0) }.map { kind($0.1) } ?? unknown
    }
}

/// A device's symbol at the current font size. Another hub takes the app's mark, sized to the
/// box an SF Symbol would fill.
struct DeviceImage: View {
    let symbol: String

    var body: some View {
        if symbol == DeviceSymbol.iasis {
            Image(systemName: "square")
                .hidden()
                .overlay {
                    Image(.iasis)
                        .renderingMode(.template)
                        .resizable()
                        .scaledToFit()
                }
        } else {
            Image(systemName: symbol)
        }
    }
}
