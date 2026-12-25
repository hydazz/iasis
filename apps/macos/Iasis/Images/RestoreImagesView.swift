import SwiftUI
import UniformTypeIdentifiers

struct RestoreImagesView: View {
    static let windowID = "restore-images"

    let model: AgentModel
    @State private var choosingRelease = false
    @State private var choosingFile = false
    @State private var inspecting: AgentState.Image?

    var body: some View {
        let available = model.state != nil && model.state?.images.error == nil
        let canImport = available && model.importing == nil
        Group {
            if let store = model.state?.images {
                if let error = store.error {
                    ContentUnavailableView("Images Unavailable", systemImage: "exclamationmark.triangle", description: Text(error))
                        .textSelection(.enabled)
                } else if store.images.isEmpty, model.importing == nil {
                    ContentUnavailableView("No Restore Images", systemImage: "internaldrive", description: Text("Drop IPSW files here or use + to download or import an image."))
                } else {
                    let transfers = store.images.filter { !$0.ready }
                    let stored = store.images.filter(\.ready)
                    let hasTransfers = !transfers.isEmpty || model.importing != nil
                    List {
                        if hasTransfers {
                            Section {
                                if let importing = model.importing {
                                    ImportRow(importing: importing)
                                }
                                rows(transfers)
                            } header: {
                                Text("Transfers").listRowSeparator(.hidden, edges: .bottom)
                            }
                        }
                        if !stored.isEmpty {
                            if hasTransfers {
                                Section { rows(stored) } header: {
                                    Text("Stored").listRowSeparator(.hidden, edges: .bottom)
                                }
                            } else {
                                rows(stored)
                            }
                        }
                    }
                    .navigationSubtitle(summary(of: stored))
                }
            } else {
                AgentUnavailable(model: model)
            }
        }
        .frame(minWidth: 480, minHeight: 300)
        .dropDestination(for: URL.self, isEnabled: canImport) { files, _ in
            model.importImages(files)
        }
        .toolbar {
            Menu("Add Restore Images", systemImage: "plus") {
                Button("Download…", systemImage: "arrow.down.circle") { choosingRelease = true }
                Button("Import…", systemImage: "square.and.arrow.down") { choosingFile = true }
                    .disabled(!canImport)
            }
            .menuIndicator(.hidden)
            .help("Download or import restore images")
            .disabled(!available)
        }
        .sheet(isPresented: $choosingRelease) {
            ReleasePicker(model: model)
        }
        .sheet(item: $inspecting) { image in
            ImageInfo(image: image) { remove(image) }
        }
        .fileImporter(
            isPresented: $choosingFile,
            allowedContentTypes: [UTType(filenameExtension: "ipsw") ?? .data],
            allowsMultipleSelection: true
        ) { chosen in
            switch chosen {
            case let .success(files): model.importImages(files)
            case let .failure(error): model.report(error)
            }
        }
    }

    private func rows(_ images: [AgentState.Image]) -> some View {
        ForEach(images) { image in
            ImageRow(model: model, image: image) { inspecting = image }
                .contextMenu { menu(for: image) }
                .padding(.vertical, 4)
        }
    }

    @ViewBuilder private func menu(for image: AgentState.Image) -> some View {
        if image.ready {
            Button("Show in Finder") {
                NSWorkspace.shared.activateFileViewerSelecting(image.path.map { [URL(filePath: $0)] } ?? [])
            }
            Button("Get Info") { inspecting = image }
            Divider()
        }
        Button(image.ready ? "Remove Image" : image.error == nil ? "Cancel Download" : "Dismiss") { remove(image) }
            .disabled(image.inUse)
    }

    private func remove(_ image: AgentState.Image) {
        guard !image.inUse else { return }
        model.perform([image.ready ? .remove(image: image.id) : .cancelDownload(image: image.id)])
    }

    private func summary(of held: [AgentState.Image]) -> String {
        guard !held.isEmpty else { return "" }
        let size = held.reduce(0) { $0 + $1.bytes }.formatted(.byteCount(style: .file))
        return "\(held.count) image\(held.count == 1 ? "" : "s") · \(size)"
    }
}

extension AgentState.Image {
    func subtitle(fetch: AgentState.Fetch?) -> String {
        let size = bytes.formatted(.byteCount(style: .file))
        let progress = if let fetch, fetch.id == id {
            "\(fetch.done.formatted(.byteCount(style: .file))) of \(size)"
        } else { size }
        return [summary, progress].compactMap(\.self).joined(separator: " · ")
    }
}

private struct ImageRow: View {
    let model: AgentModel
    let image: AgentState.Image
    let inspect: () -> Void

    var body: some View {
        HStack(spacing: 10) {
            Image(systemName: DeviceSymbol.system(image.os))
                .font(.title2)
                .foregroundStyle(.secondary)
                .frame(width: 30)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 2) {
                Text("\(image.title) \(Text("(\(image.build))").foregroundStyle(.secondary))")
                Group {
                    let fetch = model.state?.images.fetch
                    if let fetch, fetch.id == image.id, let date = fetch.estimatedCompletionAt {
                        TimelineView(.periodic(from: .now, by: 1)) { context in
                            Text([image.subtitle(fetch: fetch), TimeEstimate(finish: date).about(at: context.date)].compactMap(\.self).joined(separator: " — "))
                        }
                    } else {
                        Text(image.subtitle(fetch: fetch))
                    }
                }
                .font(.callout)
                .foregroundStyle(.secondary)
                .monospacedDigit()
                if let error = image.error {
                    Text(error)
                        .font(.callout)
                        .foregroundStyle(.secondary)
                        .lineLimit(2)
                        .help(error)
                }
            }
            Spacer(minLength: 4)
            if image.ready {
                Button("Get Info", systemImage: "info.circle", action: inspect)
                    .labelStyle(.iconOnly)
                    .buttonStyle(.borderless)
                    .frame(width: 24, height: 24)
                    .help("Show image details and supported models")
            } else {
                DownloadControl(model: model, image: image)
            }
        }
    }
}

struct DownloadControl: View {
    let model: AgentModel
    let image: AgentState.Image
    @State private var hovering = false
    @FocusState private var focused: Bool

    var body: some View {
        Group {
            if image.ready {
                Image(systemName: "checkmark")
                    .help("Downloaded")
                    .accessibilityLabel("Downloaded")
            } else if let error = image.error {
                Button("Retry Download", systemImage: "arrow.clockwise") {
                    model.perform([.retryDownload(image: image.id)])
                }
                .labelStyle(.iconOnly)
                .help("Retry Download\n\(error)")
                .accessibilityHint(error)
                .disabled(image.inUse)
            } else {
                let fetch = model.state?.images.fetch.flatMap { $0.id == image.id ? $0 : nil }
                let status = fetch.map { "Downloading \($0.percent)%" } ?? "Queued"
                Button {
                    model.perform([.cancelDownload(image: image.id)])
                } label: {
                    Group {
                        if !image.inUse, hovering || focused {
                            Image(systemName: "xmark.circle.fill")
                        } else if let fetch {
                            ProgressView(value: fetch.fraction)
                                .progressViewStyle(.circular)
                                .controlSize(.small)
                        } else {
                            Image(systemName: "clock")
                        }
                    }
                    .frame(width: 24, height: 24)
                    .contentShape(Rectangle())
                }
                .focused($focused)
                .onHover { hovering = $0 }
                .disabled(image.inUse)
                .accessibilityLabel(image.inUse ? image.title : "Cancel Download")
                .accessibilityValue(status)
                .help(image.inUse ? "\(status) · Required by a restore" : "\(status) · Cancel Download")
            }
        }
        .buttonStyle(.plain)
        .font(.title3)
        .foregroundStyle(.secondary)
        .frame(width: 24, height: 24)
    }
}

extension AgentState.CatalogModel {
    func matches(_ text: String) -> Bool {
        text.isEmpty || name.localizedStandardContains(text) || identifier.localizedStandardContains(text)
    }
}

struct ModelName: View {
    let entry: AgentState.CatalogModel

    var body: some View {
        HStack {
            Text(entry.name)
            if entry.ambiguous {
                Spacer()
                Text(entry.identifier).foregroundStyle(.secondary)
            }
        }
        .help(entry.identifier)
    }
}

private struct ImageInfo: View {
    let image: AgentState.Image
    let remove: () -> Void
    @State private var search = ""
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        VStack(spacing: 0) {
            VStack(alignment: .leading, spacing: 10) {
                HStack {
                    Image(systemName: DeviceSymbol.system(image.os)).font(.largeTitle).foregroundStyle(.secondary)
                    VStack(alignment: .leading) {
                        Text("\(image.title) \(Text("(\(image.build))").foregroundStyle(.secondary))").font(.headline)
                        Text(image.bytes.formatted(.byteCount(style: .file))).foregroundStyle(.secondary)
                    }
                    Spacer()
                    if let path = image.path {
                        Button("Show in Finder") {
                            NSWorkspace.shared.activateFileViewerSelecting([URL(filePath: path)])
                        }
                    }
                }
                if let path = image.path {
                    Text(URL(filePath: path).lastPathComponent).foregroundStyle(.secondary).help(path)
                }
            }
            .padding()
            Divider()
            VStack(alignment: .leading) {
                Text("Supported Models").font(.headline)
                TextField("Search by name or model identifier", text: $search)
                    .textFieldStyle(.roundedBorder)
            }
            .padding()
            List(image.models.filter { $0.matches(search) }) { entry in
                ModelName(entry: entry)
            }
            .listStyle(.plain)
            Divider()
            HStack {
                Button("Remove Image") {
                    remove()
                    dismiss()
                }
                .disabled(image.inUse)
                .help(image.inUse ? "You can remove this image when the restore finishes." : "Remove Image")
                Spacer()
                Button("Done") { dismiss() }
                    .keyboardShortcut(.defaultAction)
            }
            .padding(12)
        }
        .textSelection(.enabled)
        .frame(width: 456, height: 460)
    }
}

private struct ImportRow: View {
    let importing: AgentModel.Importing

    var body: some View {
        HStack(spacing: 10) {
            Image(systemName: "doc.zipper")
                .font(.title2)
                .foregroundStyle(.secondary)
                .frame(width: 30)
                .accessibilityHidden(true)
            Text(importing.name)
                .lineLimit(1)
                .truncationMode(.middle)
            Spacer(minLength: 4)
            ProgressMark(mark: status.mark, activity: status.text)
        }
    }

    private var status: (mark: Mark, text: String) {
        guard importing.sent < importing.bytes else {
            return (.progress(nil), "Checking")
        }
        let percent = importing.fraction.formatted(.percent.precision(.fractionLength(0)))
        return (.progress(importing.fraction), "Adding \(percent)")
    }
}
