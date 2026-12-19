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
                ContentUnavailableView("No Hubs Connected", systemImage: "cable.connector.slash")
            }
        }
        .safeAreaBar(edge: .top, spacing: 0) {
            if state != nil, let approval = model.sharingApproval {
                SharingApprovalNotice(approval: approval, refresh: model.refreshSharingApproval)
                    .font(.callout)
                    .padding(.horizontal, 12)
                    .padding(.vertical, 6)
            }
        }
        .background {
            if let state {
                RestoreSubtitle(restores: ActiveRestores(devices: state.devices))
            }
        }
        .toolbar {
            if let state, state.images.images.contains(where: { !$0.ready }) {
                ToolbarItem {
                    DownloadsButton(model: model)
                }
                ToolbarSpacer(.fixed)
            }
            ToolbarItem {
                Menu("Actions", systemImage: "ellipsis") {
                    DeviceActionButtons(browser: browser, shortcuts: false)
                }
                .menuIndicator(.hidden)
                .help("Actions for the selected ports")
            }
            ToolbarSpacer(.fixed)
            ToolbarItem {
                Button("Activity", systemImage: DeviceSymbol.activity) { openWindow(id: ActivityView.windowID) }
                    .help("Show recent device activity")
            }
            ToolbarItem {
                Button("Details", systemImage: "sidebar.trailing") { browser.showsDetails.toggle() }
                    .help("Show or hide details")
            }
        }
        .inspector(isPresented: $browser.showsDetails) {
            Group {
                let inspected = browser.inspected
                if let device = inspected, !device.port.enabled, device.port.fault == nil {
                    let requests = [device].powerRequests(on: true)
                    Button("Turn On Port \(device.port.number)", systemImage: "bolt.fill") {
                        model.perform(requests)
                    }
                    .disabled(requests.isEmpty)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                } else if let device = inspected, device.port.status != .empty {
                    DeviceInspector(device: device)
                        .id(device.id)
                } else {
                    VStack {
                        if inspected != nil {
                            Text("No Device Connected")
                        } else if browser.selection.count > 1 {
                            Text("\(browser.selection.count) Ports Selected")
                            if let estimate = ActiveRestores(devices: browser.selected).estimate {
                                TimeRemaining(estimate: estimate)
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
        .sheet(isPresented: Binding { browser.preparation != nil } set: { shown in
            if !shown { browser.cancelPreparation() }
        }) {
            VStack(alignment: .leading, spacing: 16) {
                HStack(spacing: 12) {
                    ProgressView().controlSize(.small)
                    Text("Preparing Devices…").font(.headline)
                }
                if let message = browser.preparation, !message.isEmpty {
                    Text(message).fixedSize(horizontal: false, vertical: true)
                }
                Button("Cancel", role: .cancel) { browser.cancelPreparation() }
                    .keyboardShortcut(.cancelAction)
                    .frame(maxWidth: .infinity, alignment: .trailing)
            }
            .padding(24)
            .frame(width: 340)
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
            case .failure:
                Button("OK") {}
            case let .restore(confirmation):
                ForEach(confirmation.choices) { choice in
                    Button(choice.title, role: .destructive) { model.perform([.restore(devices: confirmation.devices(latest: choice.latest), latest: choice.latest)]) }
                }
                Button("Cancel", role: .cancel) {}
            }
        } message: { prompt in
            Text(prompt.message)
        }
        .focusedSceneValue(\.deviceBrowser, browser)
        .focusedSceneValue(\.detailsVisibility, $browser.showsDetails)
        .frame(minWidth: 400, minHeight: 260)
    }

    private func portList(_ hubs: [HubDevices]) -> some View {
        @Bindable var browser = browser
        return List(selection: $browser.selection) {
            ForEach(hubs) { group in
                Section {
                    if let notice = group.hub.notice ?? group.hub.shortage?.title {
                        Label(notice, systemImage: "exclamationmark.triangle")
                            .foregroundStyle(.secondary)
                            .selectionDisabled()
                    }
                    if group.hub.update?.required == true {
                        Label("Update IasisOS to use this hub", systemImage: "arrow.down.circle")
                            .foregroundStyle(.secondary)
                            .selectionDisabled()
                    }
                    ForEach(group.devices) { device in
                        DeviceRowView(device: device)
                            .contentShape(.rect)
                            .simultaneousGesture(TapGesture().onEnded {
                                browser.showsDetails = true
                            })
                    }
                } header: {
                    HubHeader(group: group, model: model)
                        .listRowSeparator(.hidden, edges: .bottom)
                }
            }
        }
        .contextMenu(forSelectionType: Device.ID.self) { ids in
            DeviceActionButtons(browser: browser, contextSelection: ids)
        } primaryAction: { ids in
            browser.selection = ids
            browser.showsDetails = true
        }
    }
}

private struct HubHeader: View {
    let group: HubDevices
    let model: AgentModel
    @State private var showsPower = false

    var body: some View {
        HStack {
            let hub = group.hub
            Text(hub.title)
                .lineLimit(1)
                .help("IasisOS \(hub.firmware), serial \(hub.serial.uppercased())")
            if let update = hub.update, !model.updating.contains(hub.serial) {
                Button("Update Available") { model.updateFirmware(of: hub.serial) }
                    .buttonStyle(.link)
                    .fontWeight(.regular)
                    .fixedSize()
                    .help("Installed: IasisOS \(hub.firmware)\nAvailable: IasisOS \(update.version)")
                    .accessibilityHint("Install IasisOS \(update.version) on \(hub.title)")
            }
            Spacer()
            Group {
                if model.sharingApproval == nil, let sharing = model.state?.sharing, sharing.enabled {
                    if let problem = sharing.problem {
                        Image(systemName: "exclamationmark.triangle")
                            .foregroundStyle(.orange)
                            .help(problem)
                            .accessibilityLabel("USB internet sharing. \(problem)")
                    } else if sharing.ready {
                        Image(systemName: DeviceSymbol.lan)
                            .help("Sharing internet over USB")
                            .accessibilityLabel("Sharing internet over USB")
                    }
                }
                if let speed = group.hub.upstreamMbps {
                    let link: AgentState.USBLink = speed >= 5000 ? .usb3 : .usb2
                    let detail = "Connected at \(link.title(mbps: speed))"
                    Image(systemName: "cable.connector")
                        .symbolRenderingMode(.palette)
                        .foregroundStyle(Color.secondary, link == .usb3 ? Color.accentColor : Color.secondary)
                        .help(detail)
                        .accessibilityLabel(detail)
                }
                if let pool = group.hub.pool {
                    Button {
                        showsPower.toggle()
                    } label: {
                        Label("\(wholeWatts(pool.allocatedMw)) / \(wholeWatts(pool.budgetMw)) W", systemImage: "powerplug.portrait")
                    }
                    .buttonStyle(.plain)
                    .help("Show power allocation by port")
                    .popover(isPresented: $showsPower) {
                        PowerBreakdown(hub: group.hub, pool: pool)
                    }
                }
            }
            .labelStyle(.titleAndIcon)
            .font(.caption)
            .monospacedDigit()
            .foregroundStyle(.secondary)
        }
    }
}

private struct PowerBreakdown: View {
    let hub: AgentState.Hub
    let pool: AgentState.Pool

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("\(allocatedPower(pool.allocatedMw)) allocated of \(allocatedPower(pool.budgetMw))")
                .font(.headline)
            Grid(alignment: .leading, horizontalSpacing: 20, verticalSpacing: 8) {
                GridRow {
                    Text("Port")
                    Text("Agreement")
                    Text("Allocated")
                }
                .foregroundStyle(.secondary)
                ForEach(hub.ports) { port in
                    GridRow {
                        Text(port.number.formatted())
                        VStack(alignment: .leading) {
                            Text(port.enabled ? port.power?.reading ?? "—" : "Off")
                            if let watts = port.priorityW {
                                Text("Priority \(watts) W").foregroundStyle(.secondary)
                            } else if let watts = port.limitW {
                                Text("Limit \(watts) W").foregroundStyle(.secondary)
                            }
                        }
                        Text(allocatedPower(port.allocatedMw)).gridColumnAlignment(.trailing)
                    }
                }
            }
        }
        .font(.body)
        .foregroundStyle(.primary)
        .monospacedDigit()
        .padding()
    }
}

/// Shows the batch's progress in the window subtitle while restores run.
private struct RestoreSubtitle: View {
    let restores: ActiveRestores

    var body: some View {
        TimelineView(.periodic(from: .now, by: 1)) { context in
            Color.clear.navigationSubtitle(subtitle(at: context.date))
        }
    }

    private func subtitle(at date: Date) -> String {
        guard restores.count > 0 else { return "" }
        let count = restores.count == 1 ? "1 restore" : "\(restores.count) restores"
        guard let remaining = restores.estimate?.remaining(at: date) else { return "\(count) in progress" }
        return "\(count) — \(remaining)"
    }
}

private struct DownloadsButton: View {
    let model: AgentModel
    @State private var showsDownloads = false

    var body: some View {
        Button {
            showsDownloads.toggle()
        } label: {
            Label {
                Text("Downloads")
            } icon: {
                DownloadProgressIcon(fraction: model.state?.images.fetch?.fraction ?? 0)
            }
        }
        .help("Show downloads")
        .popover(isPresented: $showsDownloads, arrowEdge: .bottom) {
            ScrollView {
                VStack(spacing: 10) {
                    ForEach(model.state?.images.images.filter { !$0.ready } ?? []) { image in
                        ImageRow(model: model, image: image)
                    }
                }
                .padding()
            }
            .frame(width: 340)
            .frame(maxHeight: 400)
            .scrollBounceBehavior(.basedOnSize)
            .fixedSize(horizontal: false, vertical: true)
        }
    }
}

private struct DownloadProgressIcon: View {
    let fraction: Double

    var body: some View {
        ZStack {
            Circle()
                .stroke(.tertiary, lineWidth: 1.5)
            Circle()
                .trim(from: 0, to: fraction)
                .stroke(.primary, style: StrokeStyle(lineWidth: 1.5, lineCap: .round))
                .rotationEffect(.degrees(-90))
            Image(systemName: "arrow.down")
                .font(.system(size: 8, weight: .bold))
        }
        .frame(width: 16, height: 16)
    }
}

#Preview("Five Ports") {
    DevicesView(browser: .preview { $0.hubs = [$0.hubs[0]] })
}

#Preview("Unavailable Hubs") {
    DevicesView(browser: .preview { $0.hubs.removeAll { $0.session != nil } })
}
