import SwiftUI
import UniformTypeIdentifiers

/// The agent's restore images. The rows are the form's own, so the pane
/// scrolls as one.
struct ImageSettings: View {
    let model: AgentModel
    @State private var choosingRelease = false
    @State private var choosingFile = false
    @State private var inspecting: AgentState.Image?

    var body: some View {
        Form {
            if let store = model.state?.images {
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
                        Text("Restores use the newest compatible, signed image here or download the latest release. Images stay until you remove them.")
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

    /// A restore reading the image keeps it.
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
    var deviceTitle: String {
        let names = models.map { $0.replacing("WiFi", with: "Wi-Fi") }
        if os == "macOS", names.count != 1 {
            return "Mac"
        }
        guard let first = names.first else { return id }
        guard names.count > 1 else { return first }
        if names.count == 2 {
            if let wifi = names.first(where: { $0.contains("Wi-Fi") }),
               names.contains(wifi.replacing("Wi-Fi", with: "Cellular"))
            {
                let family = wifi.replacing("(Wi-Fi, ", with: "(")
                    .replacing(", Wi-Fi, ", with: ", ")
                    .replacing(", Wi-Fi)", with: ")")
                    .replacing(" (Wi-Fi)", with: "")
                if family != wifi {
                    return family
                }
            }
            return names.formatted(.list(type: .and))
        }
        return "\(first) + \(names.count - 1) more"
    }
}

private struct ImageRow: View {
    let image: AgentState.Image
    let fetch: AgentState.Fetch?
    let inspect: () -> Void
    let cancel: () -> Void

    var body: some View {
        HStack(spacing: 10) {
            Image(systemName: DeviceSymbol.system(image.os))
                .font(.title2)
                .foregroundStyle(.secondary)
                .frame(width: 30)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 2) {
                Text(image.deviceTitle)
                    .lineLimit(2)
                    .help(image.models.joined(separator: "\n"))
                Text("\(image.title) · \(image.build) · \(image.bytes.formatted(.byteCount(style: .file)))")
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
                    .help("Show where the image came from and every model it restores")
            } else {
                ProgressMark(mark: status.mark, activity: status.text)
                Button("Cancel Download", systemImage: "xmark.circle", action: cancel)
                    .labelStyle(.iconOnly)
                    .buttonStyle(.borderless)
                    .help("Do not download this image")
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

/// What an image's row leaves out: where it came from and every model it
/// restores.
private struct ImageInfo: View {
    let image: AgentState.Image
    let remove: () -> Void
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        VStack(spacing: 0) {
            Form {
                Section {
                    LabeledContent("Build", value: image.build)
                    LabeledContent("Size", value: image.bytes.formatted(.byteCount(style: .file)))
                    LabeledContent("Source", value: image.fetched ? "Downloaded from Apple" : "Added from a file")
                } header: {
                    Label(image.title, systemImage: DeviceSymbol.system(image.os))
                        .font(.headline)
                } footer: {
                    if image.inUse {
                        Text("A restore is using this image. It can be removed once the restore ends.")
                    }
                }
                Section("Models") {
                    ForEach(image.models, id: \.self) { model in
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
        .frame(width: 360, height: 420)
    }
}

/// An archive being added from a file: sent to the agent, then checked.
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
