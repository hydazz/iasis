import Foundation

extension AgentState.OperationRun {
    var inProgress: Bool {
        steps.contains { $0.state == .active || $0.state == .pending }
    }

    var activity: String? {
        if steps.contains(where: { $0.erase?.status == .failed }) {
            return "Erase Failed"
        }
        if let active = steps.first(where: { $0.state == .active }) {
            if let progress = active.activeRestoreProgress {
                return "\(active.kind.activeTitle) \(progress.percent)%"
            }
            return active.isActiveRestore ? "Preparing to \(active.kind.title)" : active.kind.activeTitle
        }
        if let problem = steps.first(where: { $0.state == .failed || $0.state == .notStarted || $0.state == .unconfirmed }) {
            return problem.stateTitle
        }
        if let pending = steps.first(where: { $0.state == .pending }) {
            return pending.stateTitle
        }
        return nil
    }

    func mark(waitingForImage: Bool) -> Mark {
        if !waitingForImage, let progress = steps.lazy.compactMap(\.activeRestoreProgress).first {
            return .progress(Double(progress.percent) / 100)
        }
        if inProgress {
            return .progress(nil)
        }
        if steps.contains(where: { $0.state == .failed || $0.state == .notStarted || $0.erase?.status == .failed }) {
            return .failed
        }
        if steps.contains(where: { $0.state == .unconfirmed }) {
            return .unconfirmed
        }
        return .none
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

    var stateTitle: String {
        switch state {
        case .pending: "\(kind.title) Pending"
        case .active: kind.activeTitle
        case .complete: kind.completedTitle
        case .onDevice: "Continue on Device"
        case .notStarted: "\(kind.title) Did Not Start"
        case .failed: "\(kind.title) Failed"
        case .unconfirmed: "\(kind.title) Unconfirmed"
        case .skipped: "\(kind.title) Skipped"
        }
    }

    var activeRestoreProgress: AgentState.Progress? {
        isActiveRestore ? progress : nil
    }

    var isActiveRestore: Bool {
        state == .active && (kind == .restore || kind == .revive)
    }
}

struct ActiveRestores {
    let count: Int
    let estimate: TimeEstimate?

    init(devices: [Device]) {
        var finishes: [Date?] = []
        for device in devices {
            let run = device.run
            if let step = run?.steps.first(where: \.isActiveRestore) {
                finishes.append(device.port.awaiting == nil ? step.estimatedCompletionAt : nil)
            } else if run == nil, let job = device.port.job, job.phase == .running || job.phase == .preparing {
                finishes.append(nil)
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

extension AgentState.Progress {
    var activityCaption: String? {
        guard let first = name.first else { return nil }
        return first.uppercased() + name.dropFirst().lowercased()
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

    var activeTitle: String {
        switch self {
        case .restore: "Restoring"
        case .revive: "Reviving"
        case .setRegion: "Setting Language and Region"
        case .activate: "Activating"
        case .requestEnrollment: "Requesting Enrollment"
        }
    }

    fileprivate var completedTitle: String {
        switch self {
        case .restore: "Restore Complete"
        case .revive: "Revive Complete"
        case .setRegion: "Language and Region Set"
        case .activate: "Activated"
        case .requestEnrollment: "Enrollment Requested"
        }
    }
}
