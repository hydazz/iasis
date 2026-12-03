import SwiftUI

struct OperationStepRow: View {
    let step: AgentState.OperationStep
    let waitingForImage: Bool

    var body: some View {
        let progress = step.activeRestoreProgress
        let caption = progress?.activityCaption
        let finish = step.isActiveRestore ? step.estimatedCompletionAt : nil
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            mark
                .frame(width: 16)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 4) {
                HStack(alignment: .firstTextBaseline, spacing: 6) {
                    Text(step.state == .notStarted ? step.stateTitle : step.kind.title)
                        .foregroundStyle(step.state == .pending || step.state == .skipped ? .secondary : .primary)
                        .layoutPriority(1)
                    if let detail = step.detail {
                        Text(detail)
                            .font(.callout)
                            .foregroundStyle(.secondary)
                            .help(detail)
                    }
                }
                .lineLimit(1)
                if let progress {
                    ProgressView(value: Double(progress.percent), total: 100)
                        .progressViewStyle(.linear)
                        .controlSize(.mini)
                        .tint(.accentColor)
                        .accessibilityHidden(true)
                }
                if let erase = step.erase {
                    Text(erase.title)
                        .font(.callout)
                        .foregroundStyle(erase.status == .failed ? Color.red : .secondary)
                        .help(erase.evidence ?? erase.title)
                }
                if let error = step.error {
                    Text(error).font(.callout).textSelection(.enabled)
                } else if !waitingForImage, caption != nil || finish != nil {
                    ProgressDetail(caption: caption, finish: finish)
                }
            }
        }
        .accessibilityElement(children: .combine)
        .accessibilityValue(step.state.title)
    }

    @ViewBuilder private var mark: some View {
        switch step.state {
        case .pending:
            Image(systemName: "circle").foregroundStyle(.tertiary)
        case .active where step.isActiveRestore:
            Image(systemName: step.kind == .restore ? DeviceSymbol.restore : DeviceSymbol.revive)
        case .active:
            ProgressView().controlSize(.small)
        case .complete:
            Image(systemName: "checkmark.circle.fill").foregroundStyle(.green)
        case .notStarted:
            Image(systemName: "exclamationmark.circle").foregroundStyle(.red)
        case .failed:
            Image(systemName: "xmark.circle.fill").foregroundStyle(.red)
        case .unconfirmed:
            Image(systemName: "questionmark.circle.fill").foregroundStyle(.purple)
        case .onDevice:
            Image(systemName: "hand.tap.fill").foregroundStyle(.secondary)
        case .skipped:
            Image(systemName: "minus.circle").foregroundStyle(.secondary)
        }
    }
}

/// Keep the time estimate visible when the phase name is too long.
private struct ProgressDetail: View {
    let caption: String?
    let finish: Date?

    var body: some View {
        TimelineView(.periodic(from: .now, by: 1)) { context in
            let minutes = finish.flatMap { RestoreEstimate(finish: $0).minutesRemaining(at: context.date) }
            HStack(spacing: 0) {
                if let caption {
                    Text(caption).lineLimit(1)
                }
                if let minutes {
                    Text("\(caption == nil ? "" : " — ")\(minutes == 0 ? "Less than a minute" : "About \(minutes) min")")
                        .fixedSize()
                }
            }
        }
        .font(.callout)
        .foregroundStyle(.secondary)
        .monospacedDigit()
    }
}

struct RestoreTimeRemaining: View {
    let estimate: RestoreEstimate

    var body: some View {
        TimelineView(.periodic(from: .now, by: 1)) { context in
            if let minutes = estimate.minutesRemaining(at: context.date) {
                if minutes == 0 {
                    Text("Less than a minute remaining")
                } else {
                    Text("About \(minutes) min remaining")
                }
            }
        }
        .font(.callout)
        .foregroundStyle(.secondary)
        .monospacedDigit()
    }
}

private extension AgentState.StepState {
    var title: String {
        switch self {
        case .pending: "Pending"
        case .active: "In Progress"
        case .complete: "Complete"
        case .onDevice: "Continue on Device"
        case .notStarted: "Did Not Start"
        case .failed: "Failed"
        case .unconfirmed: "Unconfirmed"
        case .skipped: "Skipped"
        }
    }
}

extension AgentState.EraseVerdict {
    var title: String {
        switch status {
        case .confirmed: "Erase Confirmed"
        case .failed: evidence.map { "Erase Failed: \($0)" } ?? "Erase Failed"
        case .unconfirmed: "No Erase Checkpoint Reported"
        }
    }
}
