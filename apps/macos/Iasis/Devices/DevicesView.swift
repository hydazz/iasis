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
            if let state, let fetch = state.images.fetch {
                ToolbarItem {
                    DownloadsButton(image: state.images.fetching, fetch: fetch) {
                        model.perform([.remove(image: fetch.id)])
                    }
                }
                ToolbarSpacer(.fixed)
            }
            ToolbarItem {
                Menu("Actions", systemImage: "ellipsis") {
                    DeviceActionButtons(browser: browser, shortcuts: false)
                }
                .menuIndicator(.hidden)
                .help("Actions for the selected devices")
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
                if let device = inspected, device.port.status != .empty {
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
                    Button(choice.title, role: .destructive) { model.perform([.restore(devices: confirmation.devices(latest: choice.latest), latest: choice.latest)]) }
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
                    if let notice = group.hub.notice ?? group.hub.shortage?.title {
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
                                browser.showsDetails = true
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
            browser.showsDetails = true
        }
    }
}

private struct HubHeader: View {
    let group: HubDevices
    let sharing: AgentState.Sharing?

    var body: some View {
        HStack {
            Text(group.hub.title)
                .help("IasisOS \(group.hub.firmware), serial \(group.hub.serial)")
            Spacer()
            Group {
                if let sharing, sharing.enabled {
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
                    Label("\(wholeWatts(pool.allocatedMw)) / \(wholeWatts(pool.budgetMw)) W", systemImage: "powerplug.portrait")
                        .help("Power reserved for all ports")
                }
            }
            .labelStyle(.titleAndIcon)
            .font(.caption)
            .monospacedDigit()
            .foregroundStyle(.secondary)
        }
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

/// Appears while an image downloads. The icon fills as it downloads and the popover gives the details.
private struct DownloadsButton: View {
    let image: AgentState.Image?
    let fetch: AgentState.Fetch
    let cancel: () -> Void
    @State private var showsDownload = false

    var body: some View {
        Button {
            showsDownload.toggle()
        } label: {
            Label {
                Text("Downloads")
            } icon: {
                DownloadProgressIcon(fraction: fetch.fraction)
            }
        }
        .help("Show the image download")
        .popover(isPresented: $showsDownload, arrowEdge: .bottom) {
            VStack(alignment: .leading, spacing: 6) {
                VStack(alignment: .leading, spacing: 2) {
                    Text(image?.deviceTitle ?? fetch.version)
                        .font(.headline)
                        .lineLimit(2)
                        .help(image?.models.joined(separator: "\n") ?? "")
                    Text("\(image?.title ?? fetch.version) (\(fetch.build))")
                        .font(.callout)
                        .foregroundStyle(.secondary)
                }
                HStack(spacing: 6) {
                    ProgressView(value: fetch.fraction)
                    Button("Cancel Download", systemImage: "xmark.circle.fill", action: cancel)
                        .labelStyle(.iconOnly)
                        .buttonStyle(.borderless)
                        .foregroundStyle(.secondary)
                        .help("Cancel this download")
                }
                TimelineView(.periodic(from: .now, by: 1)) { context in
                    Text(detail(at: context.date))
                }
                .font(.callout)
                .foregroundStyle(.secondary)
                .monospacedDigit()
            }
            .padding()
            .frame(width: 300)
        }
    }

    private func detail(at date: Date) -> String {
        let size = "\(fetch.done.formatted(.byteCount(style: .file))) of \(fetch.bytes.formatted(.byteCount(style: .file)))"
        guard let about = fetch.estimatedCompletionAt.flatMap({ TimeEstimate(finish: $0).about(at: date) }) else {
            return size
        }
        return "\(size) — \(about)"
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
