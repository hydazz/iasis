import Foundation

extension AgentState.RecordedJob {
    func duration(at date: Date) -> Duration {
        let elapsed = (finishedAt ?? date).timeIntervalSince(startedAt)
        return .seconds(max(0, elapsed))
    }

    var installedSystem: AgentState.SystemVersion? {
        guard let step = run.steps.first, step.kind == .restore, step.state == .complete else { return nil }
        return step.system
    }

    func mark(for operation: AgentState.OperationSummary) -> Mark {
        guard operation.state == .running, operation.kind != .advanceSetup else { return operation.mark }
        return .progress(run.steps.first?.activeRestoreProgress?.fraction)
    }
}

extension AgentState.Progress {
    var fraction: Double? {
        percent > 0 ? Double(percent) / 100 : nil
    }
}

extension AgentState.PairingPrompt {
    func instruction(for step: AgentState.StepKind) -> String {
        switch self {
        case .trust where step == .restore: "Tap Trust or manually enter recovery mode."
        case .unlock where step == .restore: "Unlock the device or manually enter recovery mode."
        case .trust: "Tap Trust on the device."
        case .unlock: "Unlock the device."
        }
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

    var activeRestoreProgress: AgentState.Progress? {
        isActiveRestore ? progress : nil
    }

    var restarting: Bool {
        state == .active && installedAt != nil
    }

    var isActiveRestore: Bool {
        state == .active && installedAt == nil && prompt == nil && (kind == .restore || kind == .revive)
    }
}

/// Restores and revives under way, and when the last should finish.
struct ActiveRestores {
    let count: Int
    let estimate: TimeEstimate?

    init(devices: [Device]) {
        var finishes: [Date?] = []
        for device in devices {
            if case let .working(step, .some, finishAt) = device.port.status, step == .restore || step == .revive {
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
        case .checkSetup: "Check Setup"
        case .setRegion: "Set Region"
        case .activate: "Activate"
        case .requestEnrollment: "Request Enrollment"
        }
    }

    /// A step under way, such as `Restoring 43%`.
    func working(percent: Int?) -> String {
        if percent == 0 { return activeTitle }
        if let percent { return "\(activeTitle) \(percent)%" }
        return self == .restore || self == .revive ? "Preparing \(title)" : activeTitle
    }

    var activeTitle: String {
        switch self {
        case .restore: "Restoring"
        case .revive: "Reviving"
        case .checkSetup: "Checking Setup"
        case .setRegion: "Setting Language and Region"
        case .activate: "Activating"
        case .requestEnrollment: "Requesting Enrollment"
        }
    }
}
