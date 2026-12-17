import SwiftUI

struct ActivityView: View {
    static let windowID = "activity"

    let browser: DeviceBrowser
    @State private var selection: UInt64?
    @AppStorage("activity.showsDetails") private var showsDetails = true
    @AppStorage("activity.detailsWidth") private var detailsWidth = 310.0
    private static let inspectorWidths: ClosedRange<CGFloat> = 280 ... 460

    var body: some View {
        @Bindable var browser = browser
        let state = browser.model.state
        let jobs = (state?.jobs ?? []).reversed().filter { browser.showsAllJobs || $0.kind == .restore }
        let selected = jobs.first { $0.id == selection }

        ScrollViewReader { proxy in
            Table(jobs, selection: $selection) {
                TableColumn("Started") { job in
                    Text(job.startedAt.formatted(date: .numeric, time: .standard))
                        .monospacedDigit()
                        .lineLimit(1)
                }
                .width(min: 163, ideal: 168, max: 195)
                TableColumn("Device") { job in
                    Label(job.device ?? "Apple Device", systemImage: job.deviceKind.map(DeviceSymbol.kind) ?? DeviceSymbol.unknown)
                }
                .width(min: 168, ideal: 225)
                TableColumn("Serial Number") { job in Text(job.serial ?? "—") }
                    .width(min: 108, ideal: 120, max: 150)
                TableColumn("Port") { job in Text(String(job.port)) }
                    .width(36)
                TableColumn("Operations") { job in
                    JobOperations(job: job)
                }
                .width(min: 221, ideal: 245)
            }
            .contextMenu(forSelectionType: UInt64.self) { ids in
                if let serial = jobs.first(where: { ids.contains($0.id) })?.serial {
                    Button("Copy Serial Number") {
                        NSPasteboard.general.clearContents()
                        NSPasteboard.general.setString(serial, forType: .string)
                    }
                }
            } primaryAction: { ids in
                guard let id = ids.first else { return }
                selection = id
                showsDetails = true
            }
            .overlay {
                if state == nil {
                    ContentUnavailableView("Agent Unavailable", systemImage: "bolt.slash", description: Text(browser.model.connectionProblem ?? "Connecting to the Iasis agent…"))
                } else if state?.jobs.isEmpty == true {
                    ContentUnavailableView("No Recent Activity", systemImage: "clock")
                } else if jobs.isEmpty {
                    ContentUnavailableView("No Recent Restores", systemImage: "clock")
                }
            }
            .onChange(of: browser.jobToReveal, initial: true) { _, id in
                guard let id else { return }
                browser.jobToReveal = nil
                guard jobs.contains(where: { $0.id == id }) else { return }
                selection = id
                showsDetails = true
                // Table estimates offscreen row heights until it lays out both operations.
                proxy.scrollTo(id, anchor: .top)
                DispatchQueue.main.async { proxy.scrollTo(id, anchor: .top) }
            }
        }
        .frame(minWidth: 820, minHeight: 320)
        .toolbar {
            ToolbarItem(placement: .principal) {
                Picker("Show", selection: $browser.showsAllJobs) {
                    Text("Restores").tag(false)
                    Text("All Jobs").tag(true)
                }
                .labelsHidden()
                .pickerStyle(.segmented)
                .fixedSize()
            }
            ToolbarItem {
                Button("Details", systemImage: "sidebar.trailing") { showsDetails.toggle() }
                    .help("Show or hide details")
            }
        }
        .inspector(isPresented: $showsDetails) {
            VStack(spacing: 0) {
                if let selected {
                    let hub = state?.hubs.first { $0.serial == selected.hub }
                    JobInspector(job: selected, hub: hub?.title ?? selected.hub)
                        .id(selected.id)
                } else {
                    Text("No Selection")
                        .foregroundStyle(.secondary)
                        .frame(maxWidth: .infinity, maxHeight: .infinity)
                }
            }
            .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { width in
                if Self.inspectorWidths.contains(width) {
                    detailsWidth = width
                }
            }
            .inspectorColumnWidth(min: Self.inspectorWidths.lowerBound, ideal: detailsWidth, max: Self.inspectorWidths.upperBound)
        }
        .focusedSceneValue(\.detailsVisibility, $showsDetails)
    }
}

private struct JobOperations: View {
    let job: AgentState.RecordedJob

    var body: some View {
        VStack(alignment: .leading, spacing: 3) {
            ForEach(job.operations, id: \.kind) { operation in
                HStack(spacing: 6) {
                    ProgressMark(mark: job.mark(for: operation), activity: nil)
                        .accessibilityHidden(true)
                    Text(operation.kind.title)
                    Spacer(minLength: 4)
                    Text(operation.status).foregroundStyle(.secondary)
                }
                .lineLimit(1)
                .help(operation.detail ?? operation.headline)
                .accessibilityElement(children: .combine)
            }
        }
        .padding(.vertical, 3)
    }
}

private struct JobInspector: View {
    let job: AgentState.RecordedJob
    let hub: String
    private let durationFormat = Duration.UnitsFormatStyle(allowedUnits: [.hours, .minutes, .seconds], width: .abbreviated)

    var body: some View {
        Form {
            Section {
                LabeledContent("Hub", value: hub)
                LabeledContent("Port", value: String(job.port))
            }
            Section {
                LabeledContent("Started", value: job.startedAt.formatted(date: .numeric, time: .standard))
                if let finished = job.finishedAt {
                    LabeledContent("Finished", value: finished.formatted(date: .numeric, time: .standard))
                    LabeledContent("Duration", value: job.duration(at: finished), format: durationFormat)
                } else {
                    TimelineView(.periodic(from: .now, by: 1)) { context in
                        LabeledContent("Elapsed", value: job.duration(at: context.date), format: durationFormat)
                    }
                }
            }
            .monospacedDigit()
            Section("Steps") {
                ForEach(job.run.steps, id: \.kind) { step in
                    OperationStepRow(step: step)
                }
            }
        }
        .formStyle(.grouped)
        .textSelection(.enabled)
    }
}
