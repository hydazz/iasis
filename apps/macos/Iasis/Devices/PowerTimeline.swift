import Charts
import SwiftUI
import UniformTypeIdentifiers

/// Everything since Start, up to about an hour.
nonisolated struct Recording: Equatable {
    static let ranges = [1, 5, 10, 30, 60]
    private static let limit = 360_000

    private(set) var averageMv: Int?
    private(set) var samples: [Timeline.Sample] = []

    mutating func append(_ batch: Timeline) {
        averageMv = batch.averageMv
        samples += batch.samples
        if samples.count > Self.limit {
            samples.removeFirst(Self.limit / 10)
        }
    }

    func latest(seconds: Int) -> [Timeline.Sample] {
        let start = (samples.last?.ms ?? 0) - seconds * 1000
        return samples.reversed().prefix { $0.ms >= start }.reversed()
    }

    var csv: String {
        // ISO8601FormatStyle truncates, so half its milliseconds come out 1 low.
        let style = Date.VerbatimFormatStyle(
            format: """
            \(year: .defaultDigits)-\(month: .twoDigits)-\(day: .twoDigits)T\
            \(hour: .twoDigits(clock: .twentyFourHour, hourCycle: .zeroBased)):\(minute: .twoDigits):\
            \(second: .twoDigits).\(secondFraction: .fractional(3))Z
            """,
            timeZone: .gmt,
            calendar: Calendar(identifier: .gregorian)
        )
        return samples.reduce(into: "time,mv,event\n") { text, sample in
            let time = Date(timeIntervalSince1970: Double(sample.ms) / 1000).formatted(style)
            text += "\(time),\(sample.mv.map(String.init) ?? ""),\(sample.event.map { "\"\($0)\"" } ?? "")\n"
        }
    }
}

nonisolated extension Recording: Transferable {
    static var transferRepresentation: some TransferRepresentation {
        DataRepresentation(exportedContentType: .commaSeparatedText) { Data($0.csv.utf8) }
    }
}

struct PowerTimeline: View {
    let port: Device.ID
    let model: AgentModel
    @State private var recording = Recording()
    @State private var isRecording = true
    @State private var seconds = 10
    @State private var export: Recording?
    @State private var error: String?
    @State private var cursor: Double?

    var body: some View {
        let hub = model.state?.hubs.first { $0.serial == port.hub }
        let samples = recording.latest(seconds: seconds)
        let events = samples.filter { $0.event != nil }
        let now = samples.last?.ms ?? 0
        VStack(spacing: 12) {
            if let error { Label(error, systemImage: "exclamationmark.triangle") }
            plot(samples, events: events)
            if let last = events.last {
                let ms = now + Int((cursor ?? 0) * 1000)
                let nearest = events.min { abs($0.ms - ms) < abs($1.ms - ms) } ?? last
                HStack {
                    Label("Observed", systemImage: "flag.fill")
                    Text("\(Double(nearest.ms - now) / 1000, format: .number.precision(.fractionLength(2))) s")
                    Text(nearest.event ?? "").lineLimit(1).help(nearest.event ?? "")
                    Spacer()
                }
                .foregroundStyle(.secondary)
            }
        }
        .monospacedDigit()
        .padding()
        .frame(minWidth: 440, minHeight: 285)
        .navigationTitle("\(hub?.title ?? port.hub) · Port \(port.port)")
        .toolbar {
            Picker("Time Range", selection: $seconds) {
                ForEach(Recording.ranges, id: \.self) { Text("\($0) s") }
            }
            .pickerStyle(.menu)
            .labelsHidden()
            Button(isRecording ? "Stop" : "Start", systemImage: isRecording ? "stop.fill" : "play.fill") {
                if !isRecording { recording = Recording() }
                cursor = nil
                isRecording.toggle()
            }
            .help(isRecording ? "Stop" : "Start a new recording")
            Button("Export CSV…", systemImage: "square.and.arrow.up") { export = recording }
                .disabled(samples.isEmpty)
                .help("Export the whole recording")
        }
        .fileExporter(
            isPresented: Binding { export != nil } set: { if !$0 { export = nil } },
            item: export,
            contentTypes: [.commaSeparatedText],
            defaultFilename: "\(hub?.title ?? port.hub) Port \(port.port).csv"
        ) { result in
            if case let .failure(error) = result { NSApp.presentError(error) }
        }
        .task(id: isRecording) {
            guard isRecording else { return }
            error = nil
            do {
                for try await batch in model.timeline(hub: port.hub, port: port.port) {
                    recording.append(batch)
                }
            } catch {
                if !Task.isCancelled { self.error = error.localizedDescription }
            }
            if !Task.isCancelled { isRecording = false }
        }
    }

    private struct Point {
        let time: Double, volts: Double
        let segment: Int
    }

    private func plot(_ samples: [Timeline.Sample], events: [Timeline.Sample]) -> some View {
        let now = samples.last?.ms ?? 0
        let reading = if let cursor {
            samples.last { $0.ms <= now + Int(cursor * 1000) }?.mv
        } else {
            recording.averageMv
        }
        let points = points(samples)
        return VStack(spacing: 6) {
            HStack {
                Text("Voltage").font(.headline)
                Spacer()
                Text(volts(reading)).foregroundStyle(Color.accentColor)
            }
            Chart {
                LinePlot(points, x: .value("Seconds", \.time), y: .value("Voltage", \.volts), series: .value("Segment", \.segment))
                    .foregroundStyle(Color.accentColor)
                    .lineStyle(StrokeStyle(lineWidth: 1.5))
                ForEach(events, id: \.ms) { event in
                    RuleMark(x: .value("Observed Change", Double(event.ms - now) / 1000))
                        .foregroundStyle(.secondary).lineStyle(StrokeStyle(dash: [3, 3]))
                        .accessibilityLabel(event.event ?? "")
                }
                if let cursor {
                    RuleMark(x: .value("Time", cursor)).foregroundStyle(.secondary)
                }
            }
            .chartXScale(domain: -Double(seconds) ... 0)
            .chartYScale(domain: .automatic(includesZero: true))
            .chartYAxis {
                AxisMarks(position: .leading, values: .automatic(desiredCount: 4)) { tick in
                    AxisGridLine()
                    AxisValueLabel {
                        if let n = tick.as(Double.self) { Text(n, format: .number).frame(width: 38, alignment: .trailing) }
                    }
                }
            }
            .chartXAxis {
                AxisMarks(values: .stride(by: Double(seconds) / 5)) { tick in
                    AxisGridLine()
                    AxisValueLabel { if let s = tick.as(Double.self) { Text("\(s, format: .number.precision(.fractionLength(0 ... 1))) s") } }
                }
            }
            .chartOverlay { proxy in
                GeometryReader { geo in
                    Color.clear.contentShape(.rect)
                        .onContinuousHover { phase in
                            if case let .active(point) = phase, let frame = proxy.plotFrame, geo[frame].contains(point) {
                                cursor = proxy.value(atX: point.x - geo[frame].minX)
                            } else { cursor = nil }
                        }
                }
            }
        }
    }

    /// A missing reading breaks the line.
    private func points(_ samples: [Timeline.Sample]) -> [Point] {
        let now = samples.last?.ms ?? 0
        var segment = 0
        return samples.compactMap { sample in
            guard let mv = sample.mv else {
                segment += 1
                return nil
            }
            return Point(time: Double(sample.ms - now) / 1000, volts: Double(mv) / 1000, segment: segment)
        }
    }
}

/// The port's measured voltage, live while it's on screen.
struct VoltageRow: View {
    let device: Device
    let model: AgentModel
    @State private var millivolts: Int?

    var body: some View {
        let source = Source(port: device.id, session: device.session)
        LabeledContent("Voltage") { Text(volts(millivolts)).monospacedDigit() }
            .task(id: source) {
                millivolts = nil
                guard source.session != nil else { return }
                await Self.watch {
                    model.timeline(hub: source.port.hub, port: source.port.port)
                } update: { millivolts = $0 }
            }
    }

    /// Only the live value can start a new stream without losing part of a recording.
    static func watch(_ stream: () -> AsyncThrowingStream<Timeline, any Error>, update: (Int?) -> Void) async {
        while !Task.isCancelled {
            var batches = stream().makeAsyncIterator()
            while let batch = try? await batches.next() {
                guard !Task.isCancelled else { return }
                update(batch.averageMv)
            }
            guard !Task.isCancelled else { return }
            update(nil)
            try? await Task.sleep(for: .seconds(1))
        }
    }

    private struct Source: Equatable {
        let port: Device.ID
        let session: UInt32?
    }
}

private func volts(_ millivolts: Int?) -> String {
    millivolts.map { "\((Double($0) / 1000).formatted(.number.precision(.fractionLength(2)))) V" } ?? "—"
}
