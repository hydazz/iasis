import SwiftUI

/// The Device menu, the toolbar's Actions menu and the context menu list the same actions.
struct DeviceActionButtons: View {
    @Environment(\.openWindow) private var openWindow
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
        let multiple = devices.count > 1
        let restoreCount = multiple ? actions.restore?.targetCount : nil
        let dfuCount = multiple ? actions.dfu?.targetCount : nil
        let restartCount = multiple ? actions.restart?.targetCount : nil
        let setupCount = multiple ? actions.advanceSetup?.targetCount : nil

        Section {
            if fullMenu || actions.restore != nil {
                Button(restoreCount.map { "Restore \(deviceCount($0))…" } ?? "Restore…", systemImage: DeviceSymbol.restore) {
                    browser?.begin(.restore, on: actions.restore)
                }
                .keyboardShortcut(registers ? KeyboardShortcut("r") : nil)
                .disabled(actions.restore == nil)
            }
            if fullMenu || actions.restore != nil {
                Button(restoreCount.map { "Revive \(deviceCount($0))" } ?? "Revive", systemImage: DeviceSymbol.revive) {
                    browser?.begin(.revive, on: actions.restore)
                }
                .disabled(actions.restore == nil)
            }
        }
        Section {
            if fullMenu || actions.dfu != nil {
                Button(dfuCount.map { "Enter DFU on \(deviceCount($0))" } ?? "Enter DFU", systemImage: DeviceSymbol.dfu) {
                    if let hubs = actions.dfu { browser?.model.perform([.dfu(hubs: hubs)]) }
                }
                .keyboardShortcut(registers ? KeyboardShortcut("d", modifiers: [.command, .shift]) : nil)
                .disabled(actions.dfu == nil)
            }
            if fullMenu || actions.restart != nil {
                Button(restartCount.map { "Restart \(deviceCount($0))" } ?? "Restart", systemImage: DeviceSymbol.restart) {
                    if let hubs = actions.restart { browser?.model.perform([.restart(hubs: hubs)]) }
                }
                .keyboardShortcut(registers ? KeyboardShortcut("r", modifiers: [.command, .shift]) : nil)
                .disabled(actions.restart == nil)
            }
        }
        Section {
            if fullMenu || actions.advanceSetup != nil {
                Button(setupCount.map { "Advance Setup on \(deviceCount($0))" } ?? "Advance Setup", systemImage: DeviceSymbol.advanceSetup) {
                    if let hubs = actions.advanceSetup { browser?.model.perform([.advanceSetup(hubs: hubs)]) }
                }
                .disabled(actions.advanceSetup == nil)
            }
        }
        if let browser {
            Section { PowerCommands(devices: devices, model: browser.model) }
        }
        Section {
            if fullMenu || devices.count == 1 {
                Button("Edit Port Label…", systemImage: "tag") {
                    if let device = devices.first { browser?.editLabel(of: device) }
                }
                .disabled(devices.count != 1)
            }
        }
        if devices.count == 1, let job = devices.first?.job {
            Section {
                Button("Show in Activity", systemImage: DeviceSymbol.activity) {
                    browser?.openJob(job)
                    openWindow(id: ActivityView.windowID)
                }
            }
        }
    }

    private func deviceCount(_ count: Int) -> String {
        count == 1 ? "1 Device" : "\(count) Devices"
    }
}

struct PowerButtons: View {
    let devices: [Device]
    let model: AgentModel

    var body: some View {
        HStack {
            Spacer(minLength: 0)
            PowerCommands(devices: devices, model: model)
        }
        .labelStyle(.titleOnly)
        .controlSize(.small)
    }
}

private struct PowerCommands: View {
    let devices: [Device]
    let model: AgentModel

    var body: some View {
        let turnOn = devices.powerRequests(on: true)
        let turnOff = devices.powerRequests(on: false)
        let enabled = devices.filter(\.port.enabled)
        if !devices.powerOnTargets.isEmpty {
            Button(devices.powerOnTitle, systemImage: "bolt.fill") {
                model.perform(turnOn)
            }
            .disabled(turnOn.isEmpty)
        }
        if let powerCycle = devices.powerCycle {
            Button("Cycle Power", systemImage: "arrow.trianglehead.clockwise") {
                model.perform([powerCycle])
            }
        }
        if !enabled.isEmpty {
            Button(devices.count > 1 ? "Turn \(enabled.portCount) Off" : "Turn Power Off", systemImage: "bolt.slash") {
                model.perform(turnOff)
            }
            .disabled(turnOff.isEmpty)
        }
    }
}

enum DeviceSymbol {
    static let activity = "clock.arrow.trianglehead.counterclockwise.rotate.90"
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
        case "macOS": "desktopcomputer"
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
        case .usbHub: "cable.connector.horizontal"
        case .iasis: iasis
        }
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
