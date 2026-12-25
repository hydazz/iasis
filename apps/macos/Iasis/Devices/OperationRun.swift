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

struct TimeEstimate {
    let finish: Date

    func about(at date: Date) -> String? {
        let seconds = finish.timeIntervalSince(date)
        guard seconds > 0 else { return nil }
        guard seconds >= 60 else { return "Less than a minute" }
        let formatter = DateComponentsFormatter()
        formatter.allowedUnits = [.hour, .minute]
        formatter.maximumUnitCount = 1
        formatter.unitsStyle = .short
        formatter.includesApproximationPhrase = true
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
        case .setRegion: "Setting Language & Region"
        case .activate: "Activating"
        case .requestEnrollment: "Requesting Enrollment"
        }
    }
}
