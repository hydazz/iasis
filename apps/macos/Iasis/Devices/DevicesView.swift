import ServiceManagement
import SwiftUI

struct DevicesView: View {
    static let windowID = "devices"

    @Environment(\.openWindow) private var openWindow
    let browser: DeviceBrowser
    private var model: AgentModel {
        browser.model
    }

    var body: some View {
        @Bindable var browser = browser
        let state = model.state
        let hubs = state?.hubDevices ?? []

        ScrollViewReader { proxy in
            portList(hubs)
                .onChange(of: browser.portToReveal, initial: true) { _, id in
                    if let id {
                        proxy.scrollTo(id)
                        browser.portToReveal = nil
                    }
                }
        }
        .onChange(of: hubs.flatMap { $0.devices.map(\.id) }) { _, ports in
            browser.selection.formIntersection(ports)
        }
        .overlay {
            if state == nil, BundledHelper.agent.isBundled, BundledHelper.agent.status == .requiresApproval {
                ContentUnavailableView {
                    Label("Agent Not Running", systemImage: "bolt.slash")
                } description: {
                    Text("Turn Iasis on under Background App Activity in Login Items & Extensions.")
                } actions: {
                    Button("Open System Settings") { SMAppService.openSystemSettingsLoginItems() }
                }
            } else if state == nil {
                ContentUnavailableView(
                    "Agent Unavailable",
                    systemImage: "bolt.slash",
                    description: Text(model.connectionProblem ?? "Connecting to the Iasis agent…")
                )
            } else if hubs.isEmpty {
                ContentUnavailableView(
                    "No Hubs Connected",
                    systemImage: "cable.connector.slash",
                    description: Text("Connect an Iasis hub to this Mac.")
                )
            }
        }
        .safeAreaBar(edge: .bottom, spacing: 0) {
            if let state {
                VStack(spacing: 0) {
                    if let approval = model.sharingApproval {
                        SharingApprovalNotice(approval: approval, refresh: model.refreshSharingApproval)
                            .font(.callout)
                            .padding(.horizontal, 12)
                            .padding(.vertical, 6)
                    }
                    AgentStatusBar(state: state)
                }
            }
        }
        .toolbar {
            let actions = browser.actions
            ToolbarItemGroup {
                Menu("More", systemImage: "ellipsis") {
                    Button("Revive", systemImage: DeviceSymbol.revive) {
                        browser.begin(.revive, on: actions.restore)
                    }
                    .disabled(actions.restore == nil)
                    Divider()
                    Button("Enter DFU", systemImage: DeviceSymbol.dfu) { model.perform(actions.dfu) }
                        .disabled(actions.dfu.isEmpty)
                    Button("Restart", systemImage: DeviceSymbol.restart) { model.perform(actions.restart) }
                        .disabled(actions.restart.isEmpty)
                    Divider()
                    Button("Advance Setup", systemImage: DeviceSymbol.advanceSetup) { model.perform(actions.advanceSetup) }
                        .disabled(actions.advanceSetup.isEmpty)
                }
                .menuIndicator(.hidden)
                .help("More actions for the selected devices")
                Button("Restore…", systemImage: DeviceSymbol.restore) {
                    browser.begin(.restore, on: actions.restore)
                }
                .disabled(actions.restore == nil)
                .help(browser.lacking?.reason ?? "Erase all data and reinstall the system software on the selected devices")
            }
            ToolbarSpacer(.fixed)
            ToolbarItem {
                Button("Activity", systemImage: "clock.arrow.trianglehead.counterclockwise.rotate.90") { openWindow(id: "activity") }
                    .help("Show recent device activity")
            }
            ToolbarItem {
                Button("Inspector", systemImage: "sidebar.trailing") { browser.showsInspector.toggle() }
                    .help("Show or hide device information")
            }
        }
        .inspector(isPresented: $browser.showsInspector) {
            Group {
                if let device = browser.inspected {
                    DeviceInspector(device: device)
                        .id(device.id)
                } else {
                    VStack {
                        if browser.selection.count > 1 {
                            Text("\(browser.selection.count) Ports Selected")
                            if let estimate = ActiveRestores(devices: browser.selected).estimate {
                                RestoreTimeRemaining(estimate: estimate)
                            }
                        } else {
                            Text("No Selection")
                        }
                    }
                    .foregroundStyle(.secondary)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                }
            }
            .inspectorColumnWidth(min: 270, ideal: 280, max: 400)
        }
        .alert(
            browser.restorePrompt?.title ?? "",
            isPresented: Binding { browser.restorePrompt != nil } set: { shown in
                if !shown {
                    browser.restorePrompt = nil
                }
            },
            presenting: browser.restorePrompt
        ) { prompt in
            switch prompt {
            case let .power(_, operation, restore):
                Button("Continue") { browser.proceed(with: operation, on: restore) }
                Button("Cancel", role: .cancel) {}
            case let .restore(confirmation):
                ForEach(confirmation.choices) { choice in
                    Button(choice.title, role: .destructive) { model.perform([.restore(ecids: confirmation.ecids, latest: choice.latest)]) }
                }
                Button(confirmation.choices.isEmpty ? "OK" : "Cancel", role: .cancel) {}
            }
        } message: { prompt in
            Text(prompt.message)
        }
        .focusedSceneValue(\.deviceBrowser, browser)
        .frame(minWidth: 400, minHeight: 260)
    }

    private func portList(_ hubs: [HubDevices]) -> some View {
        @Bindable var browser = browser
        return List(selection: $browser.selection) {
            ForEach(hubs) { group in
                Section {
                    if let notice = group.hub.notice {
                        Label(notice, systemImage: "exclamationmark.triangle")
                            .foregroundStyle(.secondary)
                            .selectionDisabled()
                    }
                    if group.hub.update?.required == true {
                        HStack {
                            Label("Update IasisOS to use this hub", systemImage: "arrow.down.circle")
                                .foregroundStyle(.secondary)
                            Spacer()
                            Button("Update") { model.updateFirmware(of: group.hub.serial) }
                                .disabled(model.updating.contains(group.hub.serial))
                        }
                        .selectionDisabled()
                    }
                    ForEach(group.devices) { device in
                        DeviceRowView(device: device)
                            .contentShape(.rect)
                            .simultaneousGesture(TapGesture().onEnded {
                                browser.showsInspector = true
                            })
                    }
                } header: {
                    HubHeader(group: group, sharing: model.sharingApproval == nil ? model.state?.sharing : nil)
                        .listRowSeparator(.hidden, edges: .bottom)
                }
            }
        }
        .contextMenu(forSelectionType: Device.ID.self) { ids in
            DeviceActionButtons(browser: browser, contextSelection: ids)
        } primaryAction: { ids in
            browser.selection = ids
            browser.showsInspector = true
        }
    }
}

private struct HubHeader: View {
    let group: HubDevices
    let sharing: AgentState.Sharing?

    var body: some View {
        HStack {
            Text(group.title)
                .help("IasisOS \(group.hub.firmware), serial \(group.hub.serial)")
            Spacer()
            Group {
                if let sharing, sharing.enabled {
                    if let problem = sharing.problem {
                        Image(systemName: "exclamationmark.triangle")
                            .foregroundStyle(.orange)
                            .help(problem)
                            .accessibilityLabel("USB internet sharing. \(problem)")
                    } else {
                        Image(systemName: DeviceSymbol.lan)
                            .help("Sharing internet over USB")
                            .accessibilityLabel("Sharing internet over USB")
                    }
                }
                if let speed = group.hub.upstreamMbps {
                    let rate = speed >= 1000 ? "\(speed / 1000) Gbit/s" : "\(speed) Mbit/s"
                    let detail = "Host USB \(speed >= 5000 ? "3" : "2") connection at \(rate)"
                    Label(rate, systemImage: "cable.connector")
                        .help(detail)
                        .accessibilityLabel(detail)
                }
                if let pool = group.hub.pool {
                    Label("\(wholeWatts(pool.allocatedMw)) W of \(wholeWatts(pool.budgetMw)) W", systemImage: "powerplug.portrait")
                        .help("Power reserved for all ports, including conversion loss")
                }
            }
            .labelStyle(.titleAndIcon)
            .font(.caption)
            .monospacedDigit()
            .foregroundStyle(.secondary)
        }
    }
}

private struct AgentStatusBar: View {
    let state: AgentState

    var body: some View {
        let restores = ActiveRestores(devices: state.devices)
        if restores.count > 0 || state.images.fetch != nil {
            VStack(alignment: .leading, spacing: 4) {
                if restores.count > 0 {
                    HStack {
                        Text(restores.count == 1 ? "1 restore in progress" : "\(restores.count) restores in progress")
                        Spacer()
                        if let estimate = restores.estimate {
                            RestoreTimeRemaining(estimate: estimate)
                        }
                    }
                    .accessibilityElement(children: .combine)
                }
                if let fetch = state.images.fetch {
                    HStack(spacing: 8) {
                        Label("Downloading \(state.images.fetching?.title ?? "Image")", systemImage: DeviceSymbol.download)
                        ProgressView(value: fetch.fraction)
                            .frame(maxWidth: 160)
                        Text("\(fetch.percent)%")
                        switch state.waitingForDownload {
                        case 0: EmptyView()
                        case 1: Text("1 device waiting")
                        case let waiting: Text("\(waiting) devices waiting")
                        }
                        Spacer(minLength: 0)
                    }
                }
            }
            .font(.callout)
            .monospacedDigit()
            .foregroundStyle(.secondary)
            .lineLimit(1)
            .padding(.horizontal, 12)
            .padding(.vertical, 6)
        }
    }
}
