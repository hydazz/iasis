import ServiceManagement
import SwiftUI

struct SharingApprovalNotice: View {
    let approval: SharingApproval
    let refresh: () -> Void

    var body: some View {
        HStack {
            switch approval {
            case .required:
                Label("Allow Iasis in the Background Items Added notification or in Login Items.", systemImage: "lock")
                    .task {
                        // Approval can happen while Iasis is already active.
                        while !Task.isCancelled {
                            do { try await Task.sleep(for: .seconds(1)) } catch { return }
                            refresh()
                        }
                    }
                Spacer()
                Button("Open Login Items…", action: SMAppService.openSystemSettingsLoginItems)
            case let .failed(message):
                Label("Couldn't register the internet sharing service. \(message)", systemImage: "exclamationmark.triangle")
                    .textSelection(.enabled)
                Spacer()
                Button("Try Again", action: refresh)
            }
        }
    }
}
