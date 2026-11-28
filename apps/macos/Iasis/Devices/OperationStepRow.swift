import SwiftUI

struct OperationStepRow: View {
    let step: AgentState.OperationStep
    let waitingForImage: Bool

    var body: some View {
        let progress = step.activeRestoreProgress
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            mark
                .frame(width: 16)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 4) {
                Text(step.kind.title)
                    .foregroundStyle(step.state == .pending || step.state == .skipped ? .secondary : .primary)
                if let detail = step.detail {
                    Text(detail).font(.callout).foregroundStyle(.secondary)
                }
                if let progress {
                    ProgressView(value: Double(progress.percent), total: 100)
                        .progressViewStyle(.linear)
                        .controlSize(.mini)
                        .tint(.accentColor)
                        .accessibilityHidden(true)
                }
                if let error = step.error {
                    Text(error).font(.callout).textSelection(.enabled)
                } else if !waitingForImage {
                    if let caption = progress?.activityCaption {
                        Text(caption).font(.callout).foregroundStyle(.secondary)
                    }
                    if step.isActiveRestore, let finish = step.estimatedCompletionAt {
                        RestoreTimeRemaining(estimate: RestoreEstimate(finish: finish))
                    }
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
        case .failed: "Failed"
        case .unconfirmed: "Unconfirmed"
        case .skipped: "Skipped"
        }
    }
}
