import SwiftUI
import UniformTypeIdentifiers

struct ImageSettings: View {
    let model: AgentModel
    @State private var choosingRelease = false
    @State private var choosingFile = false
    @State private var inspecting: AgentState.Image?

    var body: some View {
        Form {
            if let error = model.state?.images.error {
                Section {
                    Text(error)
                        .textSelection(.enabled)
                }
            } else if let store = model.state?.images {
                Section {
                    ForEach(store.images) { image in
                        ImageRow(image: image, fetch: store.fetch, inspect: { inspecting = image }, cancel: { remove(image) })
                            .contextMenu { menu(for: image) }
                    }
                    if let importing = model.importing {
                        ImportRow(importing: importing)
                    }
                    if store.images.isEmpty, model.importing == nil {
                        Text("No Images")
                            .foregroundStyle(.secondary)
                    }
                } footer: {
                    VStack(alignment: .leading, spacing: 10) {
                        HStack {
                            Text(summary(of: store.images))
                                .monospacedDigit()
                            Spacer()
                            Menu("Add Image") {
                                Button("Download…") { choosingRelease = true }
                                Button("From File…") { choosingFile = true }
                            }
                            .fixedSize()
                        }
                        Text("Missing IPSWs download automatically during restore.")
                    }
                }
            } else {
                Section {
                    Text("Agent Not Running")
                        .foregroundStyle(.secondary)
                }
            }
        }
        .formStyle(.grouped)
        .frame(height: 440)
        .sheet(isPresented: $choosingRelease) {
            ReleasePicker(model: model)
        }
        .sheet(item: $inspecting) { image in
            ImageInfo(image: image) { remove(image) }
        }
        .fileImporter(
            isPresented: $choosingFile,
            allowedContentTypes: [UTType(filenameExtension: "ipsw") ?? .data]
        ) { chosen in
            if case let .success(file) = chosen {
                model.importImage(file)
            }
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
        Button(image.ready ? "Remove Image" : "Cancel Download") { remove(image) }
            .disabled(image.inUse)
    }

    private func remove(_ image: AgentState.Image) {
        guard !image.inUse else { return }
        model.perform([.remove(image: image.id)])
    }

    private func summary(of images: [AgentState.Image]) -> String {
        let held = images.filter(\.ready)
        guard !held.isEmpty else { return "0 images" }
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
    let image: AgentState.Image
    let fetch: AgentState.Fetch?
    let inspect: () -> Void
    let cancel: () -> Void
    @State private var hovering = false
    @FocusState private var focused: Bool

    var body: some View {
        HStack(spacing: 10) {
            Image(systemName: DeviceSymbol.system(image.os))
                .font(.title2)
                .foregroundStyle(.secondary)
                .frame(width: 30)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 2) {
                Text("\(image.title) \(Text("(\(image.build))").foregroundStyle(.secondary))")
                Text(image.subtitle(fetch: fetch))
                    .font(.callout)
                    .foregroundStyle(.secondary)
                    .monospacedDigit()
                if !image.ready, let error = image.error {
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
                Button(action: cancel) {
                    Group {
                        if hovering || focused {
                            Image(systemName: "xmark.circle.fill")
                                .font(.system(size: 16))
                                .foregroundStyle(.secondary)
                        } else {
                            ProgressMark(mark: status.mark, activity: status.text)
                        }
                    }
                    .frame(width: 24, height: 24)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .focused($focused)
                .onHover { hovering = $0 }
                .accessibilityLabel("Cancel Download")
                .accessibilityValue(status.text)
                .help("Cancel this download")
            }
        }
    }

    private var status: (mark: Mark, text: String) {
        if image.error != nil {
            return (.failed, "Not Downloaded")
        }
        if let fetch, fetch.id == image.id {
            return (.progress(fetch.fraction), "Downloading \(fetch.percent)%")
        }
        return (.progress(0), "Waiting to Download")
    }
}

private struct ImageInfo: View {
    let image: AgentState.Image
    let remove: () -> Void
    @State private var search = ""
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        VStack(spacing: 0) {
            Form {
                Section {
                    LabeledContent("Build", value: image.build)
                    LabeledContent("Size", value: image.bytes.formatted(.byteCount(style: .file)))
                } header: {
                    Label(image.title, systemImage: DeviceSymbol.system(image.os))
                        .font(.headline)
                } footer: {
                    if image.inUse {
                        Text("You can remove this image when the restore finishes.")
                    }
                }
                if let path = image.path {
                    Section("File") {
                        Text(path)
                            .font(.callout)
                        Button("Show in Finder") {
                            NSWorkspace.shared.activateFileViewerSelecting([URL(filePath: path)])
                        }
                    }
                }
                Section("Supported Models") {
                    TextField("Search by name or model identifier", text: $search)
                        .textFieldStyle(.roundedBorder)
                    ForEach(image.models.filter { search.isEmpty || $0.localizedStandardContains(search) }, id: \.self) { model in
                        Text(model)
                    }
                }
            }
            .formStyle(.grouped)
            .textSelection(.enabled)
            Divider()
            HStack {
                Button("Remove Image") {
                    remove()
                    dismiss()
                }
                .disabled(image.inUse)
                Spacer()
                Button("Done") { dismiss() }
                    .keyboardShortcut(.defaultAction)
            }
            .padding(12)
        }
        .frame(width: 420, height: 460)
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
