import SwiftUI

struct ActivityView: View {
    let model: AgentModel
    @State private var allJobs = true
    @State private var selection: UInt64?

    var body: some View {
        if let state = model.state, !state.jobs.isEmpty {
            let jobs = state.jobs.reversed().filter { allJobs || $0.kind == .restore }
            VStack(alignment: .leading, spacing: 0) {
                Picker("Show", selection: $allJobs) {
                    Text("Restores").tag(false)
                    Text("All Jobs").tag(true)
                }
                .labelsHidden()
                .pickerStyle(.segmented)
                .fixedSize()
                .padding(.horizontal)
                .padding(.vertical, 8)

                Table(jobs, selection: $selection) {
                    TableColumn("Device") { job in
                        Label(job.device ?? "Apple Device", systemImage: job.deviceKind.map(DeviceSymbol.kind) ?? DeviceSymbol.unknown)
                    }
                    .width(min: 170, ideal: 210)
                    TableColumn("Serial Number") { job in Text(job.serial ?? "—") }
                        .width(min: 94, ideal: 115)
                    TableColumn("Port") { job in Text(String(job.port)) }
                        .width(36)
                    TableColumn("Result") { job in
                        let result = job.result
                        Text(result.text)
                            .lineLimit(1)
                            .help(result.detail ?? result.text)
                    }
                    .width(min: 122, ideal: 190)
                }
                .contextMenu(forSelectionType: UInt64.self) { ids in
                    if let serial = jobs.first(where: { ids.contains($0.id) })?.serial {
                        Button("Copy Serial Number") {
                            NSPasteboard.general.clearContents()
                            NSPasteboard.general.setString(serial, forType: .string)
                        }
                    }
                }
                .overlay {
                    if jobs.isEmpty {
                        ContentUnavailableView("No Recent Restores", systemImage: "clock")
                    }
                }

                if let job = jobs.first(where: { $0.id == selection }) {
                    Divider()
                    ScrollView {
                        VStack(alignment: .leading, spacing: 8) {
                            let hub = state.hubs.first { $0.serial == job.hub }
                            Text("\(hub?.title ?? job.hub) · Port \(job.port)")
                                .font(.headline)
                            ForEach(job.run.steps, id: \.kind) { step in
                                OperationStepRow(step: step, waitingForImage: false, showEraseResult: true)
                            }
                        }
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding()
                    }
                    .id(job.id)
                    .frame(maxHeight: 210)
                }
            }
        } else if model.state == nil {
            ContentUnavailableView("Agent Unavailable", systemImage: "bolt.slash", description: Text(model.connectionProblem ?? "Connecting to the Iasis agent…"))
        } else {
            ContentUnavailableView("No Recent Activity", systemImage: "clock")
        }
    }
}

extension AgentState.RecordedJob {
    var result: Note {
        if let outcome {
            let result = kind.result(outcome, run: run)
            return Note(result.summary, detail: outcome == .succeeded && run.noChanges ? "No changes were needed." : run.steps.lazy.compactMap(\.error).first)
        }
        let step = run.steps.first { $0.state == .active || $0.state == .pending }
        return Note(step.map { $0.prompt?.title ?? $0.kind.working(percent: $0.progress.map { Int($0.percent) }) } ?? "In Progress")
    }
}
