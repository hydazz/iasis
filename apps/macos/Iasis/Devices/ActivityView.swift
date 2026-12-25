import SwiftUI

struct ActivityView: View {
    static let windowID = "activity"

    let model: AgentModel
    @State private var selection: UInt64?
    @AppStorage("activity.showsDetails") private var showsDetails = true

    var body: some View {
        let state = model.state
        let jobs = (state?.jobs ?? []).reversed()
        let titles = Dictionary(uniqueKeysWithValues: (state?.hubs ?? []).map { ($0.serial, $0.title) })
        let selected = jobs.first { $0.id == selection }

        ScrollViewReader { proxy in
            Table(jobs, selection: $selection) {
                TableColumn("Started") { job in
                    Text("\(job.startedAt, format: .dateTime.day().month(.abbreviated))  \(job.startedAt, format: .dateTime.hour().minute())")
                        .monospacedDigit()
                        .help(job.startedAt.formatted(date: .numeric, time: .standard))
                }
                .width(min: 118, ideal: 122, max: 126)
                TableColumn("Device") { job in
                    let name = job.device ?? "Apple Device"
                    Text(name).allowsTightening(true).help(name)
                }
                .width(min: 92, ideal: 218)
                TableColumn("Serial") { job in
                    Text(job.serial ?? "").foregroundStyle(.secondary)
                }
                .width(min: 105, ideal: 108, max: 114)
                TableColumn("Hub") { job in
                    let hub = titles[job.hub] ?? job.hub
                    Text(hub).truncationMode(.middle).help(hub)
                }
                .width(min: 84, ideal: 108, max: 117)
                TableColumn("Port") { job in
                    Text(String(job.port))
                }
                .width(32)
                TableColumn("Operations") { job in
                    JobOperations(job: job)
                }
                .width(min: 202, ideal: 220, max: 250)
            }
            .lineLimit(1)
            .contextMenu(forSelectionType: UInt64.self) { ids in
                let job = jobs.first { ids.contains($0.id) }
                if let job, job.canCancel {
                    Button("Cancel Job") { model.perform([.cancelJob(id: job.id)]) }
                }
                if let serial = job?.serial {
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
                    AgentUnavailable(model: model)
                } else if jobs.isEmpty {
                    ContentUnavailableView("No Recent Activity", systemImage: "clock")
                }
            }
            .onChange(of: model.jobToReveal, initial: true) { _, id in
                guard let id else { return }
                model.jobToReveal = nil
                guard jobs.contains(where: { $0.id == id }) else { return }
                selection = id
                showsDetails = true
                proxy.scrollTo(id, anchor: .top)
            }
        }
        .toolbar {
            ToolbarItem {
                Button("Details", systemImage: "sidebar.trailing") { showsDetails.toggle() }
                    .help("Show or hide details")
            }
        }
        .inspector(isPresented: $showsDetails) {
            VStack(spacing: 0) {
                if let selected {
                    JobInspector(job: selected, hub: titles[selected.hub] ?? selected.hub, model: model)
                        .id(selected.id)
                } else {
                    Text("No Selection")
                        .foregroundStyle(.secondary)
                        .frame(maxWidth: .infinity, maxHeight: .infinity)
                }
            }
            .inspectorColumnWidth(min: 280, ideal: 310, max: 360)
        }
        .frame(minWidth: 1120, minHeight: 300)
        .focusedSceneValue(\.detailsVisibility, $showsDetails)
    }
}

private struct JobOperations: View {
    let job: AgentState.RecordedJob

    var body: some View {
        HStack(spacing: 12) {
            ForEach(job.operations, id: \.kind) { operation in
                HStack(spacing: 4) {
                    ProgressMark(mark: job.mark(for: operation), activity: nil)
                        .accessibilityHidden(true)
                    Text(operation.kind.title)
                }
                .help([operation.headline, operation.detail].compactMap(\.self).joined(separator: "\n"))
                .accessibilityElement(children: .combine)
                .accessibilityValue(operation.status)
            }
            if let running = job.operations.first(where: { $0.state == .running }) {
                let step = job.run.steps.first
                let finish = step?.isActiveRestore == true ? step?.estimatedCompletionAt : nil
                ProgressDetail(caption: running.status, finish: finish)
            }
        }
    }
}

private struct JobInspector: View {
    let job: AgentState.RecordedJob
    let hub: String
    let model: AgentModel
    private let durationFormat = Duration.UnitsFormatStyle(allowedUnits: [.hours, .minutes, .seconds], width: .abbreviated)

    var body: some View {
        Form {
            Section {
                LabeledContent("Port", value: "\(hub) · \(job.port)")
                if job.canCancel {
                    Button("Cancel Job") { model.perform([.cancelJob(id: job.id)]) }
                }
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
