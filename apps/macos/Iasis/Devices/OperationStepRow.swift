import SwiftUI

struct OperationStepRow: View {
    let step: AgentState.OperationStep
    let waitingForImage: Bool
    var showEraseResult = false

    var body: some View {
        let progress = step.activeRestoreProgress
        let caption = progress?.name
        let finish = step.isActiveRestore ? step.estimatedCompletionAt : nil
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            mark
                .frame(width: 16)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 4) {
                HStack(alignment: .firstTextBaseline, spacing: 6) {
                    Text(step.state == .notStarted ? step.problem ?? step.kind.title : step.kind.title)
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
                if let erase = step.erase, erase.status == .failed || (showEraseResult && step.state != .active) {
                    Text(erase.title)
                        .font(.callout)
                        .foregroundStyle(erase.status == .failed ? Color.red : .secondary)
                        .help(erase.evidence ?? erase.title)
                }
                if let message = step.prompt?.instruction ?? step.error {
                    Text(message).font(.callout).textSelection(.enabled)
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
            let about = finish.flatMap { TimeEstimate(finish: $0).about(at: context.date) }
            HStack(spacing: 0) {
                if let caption {
                    Text(caption).lineLimit(1)
                }
                if let about {
                    Text("\(caption == nil ? "" : " — ")\(about)")
                        .fixedSize()
                }
            }
        }
        .font(.callout)
        .foregroundStyle(.secondary)
        .monospacedDigit()
    }
}

struct TimeRemaining: View {
    let estimate: TimeEstimate

    var body: some View {
        TimelineView(.periodic(from: .now, by: 1)) { context in
            if let remaining = estimate.remaining(at: context.date) {
                Text(remaining)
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
        case .confirmed: "Erase confirmed"
        case .failed: evidence.map { "Erase failed: \($0)" } ?? "Erase failed"
        case .unconfirmed: "Erase not confirmed"
        }
    }
}
