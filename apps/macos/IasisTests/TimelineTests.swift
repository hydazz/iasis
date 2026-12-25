import Foundation
import Testing

struct TimelineTests {
    private func contract(_ volts: Int) -> Timeline.Event {
        .init(label: "\(volts) V 3 A contract", contractMv: volts * 1000, fault: false, observed: false)
    }

    @Test func zoomSeparatesContractsWithoutInventingTransitions() {
        let events = TimedEvent.events(in: [
            .init(ms: 0, mv: 5000, events: [contract(5)]),
            .init(ms: 10, mv: 15000, events: [contract(15)]),
            .init(ms: 20, mv: 5000, events: [contract(5)]),
        ])
        func layout(_ scale: CGFloat) -> [EventAnnotation] {
            EventAnnotation.layout(events, width: 300, x: { CGFloat($0) * scale }, measure: { CGFloat($0.count * 5) })
        }
        #expect(layout(1).map(\.title) == ["PD 5 → 15 → 5 V"])
        let separate = layout(15)
        #expect(separate.map(\.title) == ["5 V contract", "15 V contract", "5 V contract"])
        #expect(separate.allSatisfy { $0.left >= 0 && $0.left + $0.width <= 300 })
        let repeated = TimedEvent.events(in: [
            .init(ms: 30, mv: 5000, events: [contract(5)]),
            .init(ms: 40, mv: 5000, events: [.init(label: "5 V 2 A contract", contractMv: 5000, fault: false, observed: false)]),
        ])
        let merged = EventAnnotation.layout(repeated, width: 50, x: { CGFloat($0) }, measure: { _ in 90 })
        #expect(merged.map(\.title) == ["5 V contract +1"])
    }

    @Test func aFaultWinsTheLabelWithoutLosingCoincidentEvents() throws {
        let samples: [Timeline.Sample] = [
            .init(ms: 500, mv: 4980, events: [contract(5)]),
            .init(ms: 508, mv: nil, events: [
                .init(label: "USB link down", contractMv: nil, fault: false, observed: true),
                .init(label: "Overcurrent", contractMv: nil, fault: true, observed: true),
            ]),
        ]
        let events = TimedEvent.events(in: samples)
        let layout = EventAnnotation.layout(events, width: 80, x: { CGFloat($0 - 500) }, measure: { _ in 90 })
        let group = try #require(layout.first)
        #expect(group.title == "Overcurrent +2")
        #expect(group.members.count == 3)
        #expect(group.target == events[2])
        #expect(group.target.id != events[1].id)
        #expect(TimedEvent.events(in: Array(samples.suffix(1))).last?.id == group.target.id)
    }
}
