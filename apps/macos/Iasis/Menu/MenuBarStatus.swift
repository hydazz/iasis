import AppKit

extension AgentState.Overall {
    var label: String {
        switch self {
        case .offline: "Iasis, no hub connected"
        case .ready: "Iasis, ready"
        case .busy: "Iasis, busy"
        case .attention: "Iasis, needs attention"
        }
    }

    var image: NSImage {
        Self.images[self]!
    }

    private static let images = Dictionary(uniqueKeysWithValues: allCases.map { ($0, $0.makeImage()) })

    private func makeImage() -> NSImage {
        let icon = NSImage(resource: .menuBar)
        let badge = badgeSymbol
        let image = NSImage(size: icon.size, flipped: true) { bounds in
            icon.draw(
                in: bounds,
                from: .zero,
                operation: .sourceOver,
                fraction: self == .offline ? 0.42 : 1,
                respectFlipped: true,
                hints: nil
            )
            guard let badge, let context = NSGraphicsContext.current?.cgContext else { return true }
            let corner = CGRect(x: 10.5, y: 6.5, width: 8.5, height: 8.5)
            context.setBlendMode(.clear)
            context.fillEllipse(in: corner.insetBy(dx: -1, dy: -1))
            context.setBlendMode(.normal)
            if self == .attention {
                // The red badge disables template rendering. Apply the menu bar text color to the base icon.
                context.setBlendMode(.sourceIn)
                context.setFillColor(NSColor.labelColor.cgColor)
                context.fill(bounds)
                context.setBlendMode(.normal)
            }
            badge.draw(
                in: corner,
                from: .zero,
                operation: .sourceOver,
                fraction: 1,
                respectFlipped: true,
                hints: nil
            )
            return true
        }
        image.isTemplate = self != .attention
        image.accessibilityDescription = label
        return image
    }

    private var badgeSymbol: NSImage? {
        switch self {
        case .offline, .ready:
            nil
        case .busy:
            NSImage(systemSymbolName: "arrow.trianglehead.2.clockwise.rotate.90", accessibilityDescription: nil)?
                .withSymbolConfiguration(.init(pointSize: 8, weight: .bold))
        case .attention:
            NSImage(systemSymbolName: "exclamationmark.circle.fill", accessibilityDescription: nil)?
                .withSymbolConfiguration(
                    NSImage.SymbolConfiguration(pointSize: 8, weight: .bold)
                        .applying(.init(paletteColors: [.white, .systemRed]))
                )
        }
    }
}
