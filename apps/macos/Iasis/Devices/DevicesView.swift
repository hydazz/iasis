import ServiceManagement
import SwiftUI

struct DevicesView: View {
    static let windowID = "devices"

    @Environment(\.openWindow) private var openWindow
    @SceneStorage("showsPower") private var showsPower = false
    let browser: DeviceBrowser
    private var model: AgentModel {
        browser.model
    }

    var body: some View {
        @Bindable var browser = browser
        content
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
                "Which software do you want to use?",
                isPresented: Binding { browser.software != nil } set: { shown in
                    if !shown { browser.software = nil }
                },
                presenting: browser.software
            ) { software in
                Button(software.choice.local) { browser.restorePrompt = .restore(software.plan, latest: false) }
                Button(software.choice.latest) { browser.restorePrompt = .restore(software.plan, latest: true) }
                Button("Cancel", role: .cancel) {}
            } message: { software in
                Text(software.choice.message)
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
                case let .restore(confirmation, latest):
                    Button("Restore", role: .destructive) { model.perform([confirmation.request(latest: latest)]) }
                    Button("Cancel", role: .cancel) {}
                }
            } message: { prompt in
                Text(prompt.message)
            }
            .alert(
                "Label for Port \(browser.labelledPort?.port.number ?? 0)",
                isPresented: Binding { browser.labelledPort != nil } set: { shown in
                    if !shown { browser.labelledPort = nil }
                },
                presenting: browser.labelledPort
            ) { device in
                TextField("Label", text: Bindable(browser).label)
                Button("Save") {
                    model.perform([.setPortLabel(hub: device.serial, port: device.port.number, label: browser.label)])
                }
                Button("Cancel", role: .cancel) {}
            }
            .limitToHubText($browser.label)
            .focusedSceneValue(\.deviceBrowser, browser)
            .focusedSceneValue(\.detailsVisibility, $browser.showsDetails)
    }

    private var content: some View {
        @Bindable var browser = browser
        let state = model.state
        let hubs = state?.hubDevices ?? []

        return ScrollViewReader { proxy in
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
        .onChange(of: hubs.map(\.id)) { _, serials in
            browser.retainHubs(serials)
        }
        .overlay {
            if state == nil {
                AgentUnavailable(model: model)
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
        .toolbar {
            ToolbarItem(placement: .principal) {
                Picker("View", selection: $showsPower) {
                    Text("Devices").tag(false)
                    Text("Power").tag(true)
                }
                .pickerStyle(.segmented)
                .labelsHidden()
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
                Button {
                    openWindow(id: RestoreImagesView.windowID)
                } label: {
                    Label {
                        Text("Restore Images")
                    } icon: {
                        if let fetch = state?.images.fetch {
                            DownloadProgressIcon(fraction: fetch.fraction)
                        } else {
                            Image(systemName: DeviceSymbol.download)
                        }
                    }
                }
                .help("Show restore images and downloads")
            }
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
            selectionDetails
                .inspectorColumnWidth(min: 270, ideal: 280, max: 360)
        }
        // A minimum on the list makes AppKit widen the window when Details opens.
        .frame(minWidth: 900, minHeight: 300)
    }

    @ViewBuilder
    private var selectionDetails: some View {
        let selected = browser.selected
        if let hub = model.state?.hubs.first(where: { $0.serial == browser.selectedHub }) {
            HubDetails(hub: hub, model: model)
                .id(hub.serial)
        } else if selected.count > 1 {
            SelectionInspector(devices: selected, model: model, showsPower: showsPower)
                .id(selected.map(\.id))
        } else if let device = selected.first, showsPower || device.port.status != .empty {
            DeviceInspector(device: device, model: model, showsPower: showsPower)
                .id(device.id)
        } else {
            Text(selected.isEmpty ? "No Selection" : "No Device Connected")
                .foregroundStyle(.secondary)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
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
                    ForEach(group.devices) { device in
                        DeviceRowView(device: device, showsPower: showsPower, selected: browser.selection.contains(device.id))
                            .contentShape(.rect)
                            .simultaneousGesture(TapGesture().onEnded {
                                browser.showsDetails = true
                            })
                    }
                } header: {
                    HubHeader(group: group, browser: browser)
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

struct AgentUnavailable: View {
    let model: AgentModel

    var body: some View {
        if model.agentNeedsApproval {
            ContentUnavailableView {
                Label("Agent Not Running", systemImage: "bolt.slash")
            } description: {
                Text("Turn Iasis on under Background App Activity in Login Items & Extensions.")
            } actions: {
                Button("Open System Settings") { SMAppService.openSystemSettingsLoginItems() }
            }
        } else if let problem = model.registrationProblem {
            ContentUnavailableView {
                Label("Agent Registration Failed", systemImage: "bolt.slash")
            } description: {
                Text(problem).textSelection(.enabled)
            } actions: {
                Button("Retry", action: model.registerAgent)
            }
        } else {
            ContentUnavailableView(
                "Agent Unavailable",
                systemImage: "bolt.slash",
                description: Text(model.connectionProblem ?? "Connecting to the agent…")
            )
        }
    }
}

private struct HubHeader: View {
    let group: HubDevices
    let browser: DeviceBrowser

    var body: some View {
        let hub = group.hub
        let model = browser.model
        let selected = hub.serial == browser.selectedHub
        HStack {
            Button {
                browser.openHub(hub.serial)
            } label: {
                HStack(spacing: 6) {
                    Text(hub.title)
                        .lineLimit(1)
                    Image(systemName: selected ? "info.circle.fill" : "info.circle")
                }
                .foregroundStyle(selected ? AnyShapeStyle(.tint) : AnyShapeStyle(.primary))
            }
            .buttonStyle(.plain)
            .help("Hub Details")
            .accessibilityLabel("\(hub.title) Details")
            .accessibilityAddTraits(selected ? .isSelected : [])
            if let update = hub.update, !model.updating.contains(hub.serial) {
                Button(update.required ? "Update Required" : "Update Available") { browser.openHub(hub.serial) }
                    .buttonStyle(.link)
                    .fontWeight(.regular)
                    .fixedSize()
                    .help("Show IasisOS \(update.version) in Hub Details")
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
                    Label("\(wholeWatts(pool.reservedMw)) / \(wholeWatts(pool.budgetMw)) W", systemImage: "powerplug.portrait")
                        .help("\(watts(pool.reservedMw)) of \(watts(pool.budgetMw)) reserved")
                }
            }
            .labelStyle(.titleAndIcon)
            .font(.caption)
            .monospacedDigit()
            .foregroundStyle(.secondary)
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
