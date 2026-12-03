import SwiftUI

struct ActivityView: View {
    let model: AgentModel
    @State private var allJobs = false
    @State private var selection: UInt64?

    var body: some View {
        if let state = model.state, !state.jobs.isEmpty {
            let jobs = state.jobs.reversed().filter { allJobs || $0.run.steps.first?.kind == .restore }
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
                        let name = job.device ?? "Apple Device"
                        Label(name, systemImage: DeviceSymbol.kind(of: name))
                    }
                    .width(min: 170, ideal: 235)
                    TableColumn("Serial Number") { job in Text(job.serial ?? "—") }
                        .width(min: 94, ideal: 115)
                    TableColumn("Port") { job in Text(String(job.port)) }
                        .width(36)
                    TableColumn("Result") { job in
                        VStack(alignment: .leading) {
                            Text(job.result)
                            if let detail = job.followUp {
                                Text(detail).font(.callout).foregroundStyle(.secondary)
                            }
                        }
                    }
                    .width(min: 122, ideal: 165)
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
                            Text("\(hub.map(state.title(for:)) ?? job.hub) · Port \(job.port)")
                                .font(.headline)
                            ForEach(job.run.steps, id: \.kind) { step in
                                OperationStepRow(step: step, waitingForImage: false)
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
    private var completedInstallation: AgentState.OperationStep? {
        guard let step = run.steps.first, step.state == .complete, step.kind == .restore || step.kind == .revive else { return nil }
        return step
    }

    var result: String {
        if let install = completedInstallation {
            return install.kind == .restore ? "Restored" : "Revived"
        }
        return run.activity ?? (run.steps.last { $0.state != .skipped } ?? run.steps.first)?.stateTitle ?? "—"
    }

    var followUp: String? {
        guard let install = completedInstallation else { return nil }
        if let activity = run.activity {
            return activity
        }
        if let handoff = run.steps.first(where: { $0.state == .onDevice }) {
            return handoff.stateTitle
        }
        return install.erase?.status == .unconfirmed ? install.erase?.title : nil
    }
}
