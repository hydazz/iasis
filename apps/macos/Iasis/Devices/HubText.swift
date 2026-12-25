import SwiftUI

extension View {
    /// Refuses an edit the hub couldn't store, which holds up to 16 printable ASCII characters.
    func limitToHubText(_ text: Binding<String>) -> some View {
        onChange(of: text.wrappedValue) { old, new in
            guard new.count > 16 || !new.unicodeScalars.allSatisfy({ (" " ... "~").contains($0) }) else { return }
            NSSound.beep()
            text.wrappedValue = old
        }
    }
}
