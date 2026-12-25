import SwiftUI

/// A question to put before an action that can damage what's connected.
struct HazardPrompt {
    let hazard: AgentRequest.Hazard
    let title: String
    /// The button that goes ahead.
    let action: String
    let run: () -> Void
}

extension AgentModel {
    /// Runs the action and returns nothing, or returns the question to show first. The CLI and
    /// the other apps share the choice not to be asked.
    func confirm(_ prompt: HazardPrompt) -> HazardPrompt? {
        guard state?.confirmations[prompt.hazard].ask == false else { return prompt }
        prompt.run()
        return nil
    }
}

extension View {
    func hazardConfirmation(_ prompt: Binding<HazardPrompt?>, model: AgentModel) -> some View {
        modifier(HazardConfirmation(prompt: prompt, model: model))
    }
}

private struct HazardConfirmation: ViewModifier {
    @Binding var prompt: HazardPrompt?
    let model: AgentModel
    @State private var suppressed = false

    func body(content: Content) -> some View {
        content
            .alert(
                prompt?.title ?? "",
                isPresented: Binding { prompt != nil } set: { if !$0 { prompt = nil } },
                presenting: prompt
            ) { prompt in
                Button("Cancel", role: .cancel) {}
                Button(prompt.action, role: .destructive) {
                    if suppressed { model.perform([.setConfirmation(hazard: prompt.hazard, ask: false)]) }
                    prompt.run()
                }
            } message: { prompt in
                Text(model.state?.confirmations[prompt.hazard].message ?? "")
            }
            .dialogSuppressionToggle("Remember this choice", isSuppressed: $suppressed)
            .onChange(of: prompt == nil) { suppressed = false }
    }
}
