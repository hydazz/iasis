import SwiftUI

/// Some observations share a sample. The index keeps them distinct as the trace scrolls.
struct TimedEvent: Identifiable, Equatable {
    struct ID: Hashable {
        let ms: Int
        let index: Int
    }

    let id: ID
    let event: Timeline.Event

    static func events(in samples: [Timeline.Sample]) -> [Self] {
        var events: [Self] = []
        for sample in samples {
            guard let changes = sample.events else { continue }
            for (index, event) in changes.enumerated() {
                events.append(Self(id: ID(ms: sample.ms, index: index), event: event))
            }
        }
        return events
    }
}

struct EventAnnotation: Identifiable {
    let members: ArraySlice<TimedEvent>
    let target: TimedEvent
    let title: String
    let left: CGFloat
    let width: CGFloat

    var id: TimedEvent.ID { target.id }

    static func layout(
        _ events: [TimedEvent], width: CGFloat, x: (Int) -> CGFloat, measure: (String) -> CGFloat
    ) -> [Self] {
        guard width > 0 else { return [] }
        var groups: [Self] = []
        for (last, event) in events.enumerated() {
            var first = last
            // A merged label can overlap its left neighbour too, particularly at a plot edge.
            while true {
                let members = events[first ... last]
                let (target, title) = summary(members)
                let size = min(width, measure(title))
                let center = (x(events[first].id.ms) + x(event.id.ms)) / 2
                let left = min(max(0, center - size / 2), width - size)
                if let previous = groups.last, previous.left + previous.width + 6 > left {
                    first = previous.members.startIndex
                    groups.removeLast()
                } else {
                    groups.append(Self(members: members, target: target, title: title, left: left, width: size))
                    break
                }
            }
        }
        return groups
    }

    private static func summary(_ events: ArraySlice<TimedEvent>) -> (TimedEvent, String) {
        func label(_ event: TimedEvent, _ text: String, count: Int = 1) -> (TimedEvent, String) {
            let extra = events.count - count
            return (event, extra > 0 ? "\(text) +\(extra)" : text)
        }
        var start = events.startIndex
        var best = start ..< start
        for (i, item) in zip(events.indices, events) {
            if item.event.fault { return label(item, item.event.label) }
            guard let mv = item.event.contractMv else {
                start = i + 1
                continue
            }
            if i > start, events[i - 1].event.contractMv == mv { start = i }
            if i + 1 - start > best.count { best = start ..< (i + 1) }
        }
        let target = events[best.lowerBound]
        let volts = events[best].compactMap(\.event.contractMv).map { scaled($0, by: 1000) }
        if (2 ... 5).contains(volts.count) {
            return label(target, "PD \(volts.joined(separator: " → ")) V", count: volts.count)
        }
        return label(target, volts.first.map { "\($0) V contract" } ?? target.event.label)
    }
}

struct EventStrip: View {
    let events: [TimedEvent]
    let selection: TimedEvent.ID?
    let width: CGFloat
    let x: (Int) -> CGFloat
    let select: (TimedEvent.ID) -> Void
    static let height: CGFloat = 46
    private let font = NSFont.systemFont(ofSize: NSFont.smallSystemFontSize)

    var body: some View {
        let labels = EventAnnotation.layout(events, width: width, x: x) {
            ceil(($0 as NSString).size(withAttributes: [.font: font]).width) + 12
        }
        ZStack(alignment: .topLeading) {
            ForEach(labels) { item in
                let selected = item.members.contains { $0.id == selection }
                let mid = item.left + item.width / 2
                leaders(item, mid: mid)
                    .stroke(.secondary, lineWidth: 1)
                    .allowsHitTesting(false)
                Button {
                    select(item.id)
                } label: {
                    Text(item.title)
                        .font(Font(font))
                        .foregroundStyle(item.target.event.fault ? Color.red : Color.primary)
                        .lineLimit(1)
                        .frame(width: item.width, height: 23)
                        .background(.quaternary.opacity(selected ? 1 : 0), in: .rect(cornerRadius: 5))
                        .contentShape(.rect)
                }
                .buttonStyle(.plain)
                .accessibilityAddTraits(selected ? .isSelected : [])
                .position(x: mid, y: 12)
            }
        }
        .frame(width: width, height: Self.height, alignment: .topLeading)
    }

    private func leaders(_ item: EventAnnotation, mid: CGFloat) -> Path {
        Path { path in
            let a = x(item.members[item.members.startIndex].id.ms)
            let b = x(item.members[item.members.endIndex - 1].id.ms)
            path.move(to: CGPoint(x: mid, y: 24))
            path.addLine(to: CGPoint(x: (a + b) / 2, y: 33))
            path.move(to: CGPoint(x: a, y: 33))
            path.addLine(to: CGPoint(x: b, y: 33))
            for event in item.members where event.id.index == 0 {
                let anchor = x(event.id.ms)
                path.move(to: CGPoint(x: anchor, y: 33))
                path.addLine(to: CGPoint(x: anchor, y: Self.height - 2))
            }
        }
    }
}

struct TimelineEvents: View {
    let events: [TimedEvent]
    @Binding var selection: TimedEvent.ID?
    private let time = Date.VerbatimFormatStyle(
        format: "\(hour: .twoDigits(clock: .twentyFourHour, hourCycle: .zeroBased)):\(minute: .twoDigits):\(second: .twoDigits).\(secondFraction: .fractional(3))",
        timeZone: .autoupdatingCurrent,
        calendar: .autoupdatingCurrent
    )

    var body: some View {
        ScrollViewReader { proxy in
            List(selection: $selection) {
                Section {
                    ForEach(events) { item in
                        HStack(alignment: .firstTextBaseline) {
                            Text(Date(timeIntervalSince1970: Double(item.id.ms) / 1000), format: time)
                                .font(.callout)
                                .foregroundStyle(.secondary)
                                .fixedSize()
                            Text(item.event.label)
                                .foregroundStyle(item.event.fault && selection != item.id ? Color.red : Color.primary)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                    }
                } header: {
                    Text("Events").listRowSeparator(.hidden, edges: .bottom)
                }
            }
            .monospacedDigit()
            .overlay {
                if events.isEmpty {
                    Text("No Events in Range").foregroundStyle(.secondary)
                }
            }
            .onChange(of: selection, initial: true) { _, id in
                if let id { proxy.scrollTo(id) }
            }
        }
    }
}

func offsetTime(ms: Int) -> String {
    "\((Double(ms) / 1000).formatted(.number.precision(.fractionLength(3)))) s"
}
