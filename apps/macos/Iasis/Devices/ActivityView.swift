import SwiftUI

struct ActivityView: View {
    static let windowID = "activity"

    let browser: DeviceBrowser
    @State private var selection: UInt64?

    var body: some View {
        @Bindable var browser = browser
        let model = browser.model
        if let state = model.state, !state.jobs.isEmpty {
            let jobs = state.jobs.reversed().filter { browser.showsAllJobs || $0.kind == .restore }
            VStack(alignment: .leading, spacing: 0) {
                Picker("Show", selection: $browser.showsAllJobs) {
                    Text("Restores").tag(false)
                    Text("All Jobs").tag(true)
                }
                .labelsHidden()
                .pickerStyle(.segmented)
                .fixedSize()
                .padding(.horizontal)
                .padding(.vertical, 8)

                ScrollViewReader { proxy in
                    Table(jobs, selection: $selection) {
                        TableColumn("Device") { job in
                            Label(job.device ?? "Apple Device", systemImage: job.deviceKind.map(DeviceSymbol.kind) ?? DeviceSymbol.unknown)
                        }
                        .width(min: 170, ideal: 210)
                        TableColumn("Serial Number") { job in Text(job.serial ?? "—") }
                            .width(min: 94, ideal: 115)
                        TableColumn("Port") { job in Text(String(job.port)) }
                            .width(36)
                        TableColumn("Operations") { job in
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
                        .width(min: 221, ideal: 250)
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
                    .onChange(of: browser.jobToReveal, initial: true) { _, id in
                        guard let id else { return }
                        browser.jobToReveal = nil
                        guard jobs.contains(where: { $0.id == id }) else { return }
                        selection = id
                        // Table estimates offscreen row heights until it lays out both operations.
                        proxy.scrollTo(id, anchor: .top)
                        DispatchQueue.main.async { proxy.scrollTo(id, anchor: .top) }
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
                                OperationStepRow(step: step)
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
