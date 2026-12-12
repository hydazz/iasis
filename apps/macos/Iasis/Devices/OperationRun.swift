import Foundation

extension AgentState.OperationRun {
    /// The step a partial run left undone.
    var followUp: String? {
        steps.lazy.compactMap(\.problem).first
    }
}

extension AgentState.OperationStep {
    var detail: String? {
        if let system {
            return "\(system.os) \(system.version) (\(system.build))"
        }
        if let language {
            let region = Locale(identifier: language.locale).region.flatMap { Locale.current.localizedString(forRegionCode: $0.identifier) }
            return "\(region ?? language.locale) · \(language.language)"
        }
        return nil
    }

    /// Such as "Set Region Failed", for a step that stopped short.
    var problem: String? {
        switch state {
        case .onDevice: "Continue on Device"
        case .notStarted: "\(kind.title) Did Not Start"
        case .failed: "\(kind.title) Failed"
        case .unconfirmed: "\(kind.title) Unconfirmed"
        case .pending, .active, .complete, .skipped: nil
        }
    }

    var activeRestoreProgress: AgentState.Progress? {
        isActiveRestore ? progress : nil
    }

    var isActiveRestore: Bool {
        state == .active && (kind == .restore || kind == .revive)
    }
}

/// Restores and revives under way, and when the last should finish.
struct ActiveRestores {
    let count: Int
    let estimate: TimeEstimate?

    init(devices: [Device]) {
        var finishes: [Date?] = []
        for device in devices {
            if case let .working(step, _, finishAt) = device.port.status, step == .restore || step == .revive {
                finishes.append(finishAt)
            }
        }
        count = finishes.count
        let known = finishes.compactMap(\.self)
        if known.count == count, let first = known.min(), let last = known.max() {
            estimate = TimeEstimate(finish: last, validUntil: first)
        } else {
            estimate = nil
        }
    }
}

struct TimeEstimate {
    private let firstFinish: Date
    private let lastFinish: Date

    init(finish: Date, validUntil: Date? = nil) {
        firstFinish = validUntil ?? finish
        lastFinish = finish
    }

    /// Nil once the first finish has passed.
    func secondsRemaining(at date: Date) -> TimeInterval? {
        date < firstFinish ? lastFinish.timeIntervalSince(date) : nil
    }

    /// Such as "About 4 min".
    func about(at date: Date) -> String? {
        text(at: date, remaining: false)
    }

    /// Such as "About 4 min remaining".
    func remaining(at date: Date) -> String? {
        text(at: date, remaining: true)
    }

    private func text(at date: Date, remaining: Bool) -> String? {
        guard let seconds = secondsRemaining(at: date) else { return nil }
        // Foundation would say "About 0 min".
        guard seconds >= 60 else { return remaining ? "Less than a minute remaining" : "Less than a minute" }
        let formatter = DateComponentsFormatter()
        formatter.allowedUnits = [.hour, .minute]
        formatter.maximumUnitCount = 1
        formatter.unitsStyle = .short
        formatter.includesApproximationPhrase = true
        formatter.includesTimeRemainingPhrase = remaining
        return formatter.string(from: seconds)
    }
}

extension AgentState.StepKind {
    var title: String {
        switch self {
        case .restore: "Restore"
        case .revive: "Revive"
        case .setRegion: "Set Region"
        case .activate: "Activate"
        case .requestEnrollment: "Request Enrollment"
        }
    }

    /// A step under way, such as `Restoring 43%`.
    func working(percent: Int?) -> String {
        percent.map { "\(activeTitle) \($0)%" } ?? activeTitle
    }

    var activeTitle: String {
        switch self {
        case .restore: "Restoring"
        case .revive: "Reviving"
        case .setRegion: "Setting Language and Region"
        case .activate: "Activating"
        case .requestEnrollment: "Requesting Enrollment"
        }
    }
}
