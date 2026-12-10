import SwiftUI

/// Obsidian Flow tokens (see ui/stitch_video/obsidian_flow/DESIGN.md and
/// crates/app/src/theme.rs). Surfaces are separated by tone, never by lines.
enum Obsidian {
    static let surface = Color(hex: 0x0e0e0e)
    static let surfaceLowest = Color(hex: 0x000000)
    static let surfaceLow = Color(hex: 0x131313)
    static let surfaceContainer = Color(hex: 0x1a1a1a)
    static let surfaceHigh = Color(hex: 0x20201f)
    static let surfaceHighest = Color(hex: 0x262626)
    static let surfaceBright = Color(hex: 0x2c2c2c)
    static let onSurface = Color(hex: 0xf4f4f4)
    static let onSurfaceVariant = Color(hex: 0xadaaaa)
    static let outlineVariant = Color(hex: 0x484847)
    static let primary = Color(hex: 0xb6a0ff)
    static let primaryDim = Color(hex: 0x7e51ff)
    static let onPrimary = Color(hex: 0x340090)
    static let secondary = Color(hex: 0x00e3fd)
    static let tertiary = Color(hex: 0xff96bb)
    static let error = Color(hex: 0xff6e84)

    /// Primary CTA gradient (135 degrees).
    static let primaryGradient = LinearGradient(
        colors: [primary, primaryDim], startPoint: .topLeading, endPoint: .bottomTrailing)
    /// Progress gradient (primary -> secondary).
    static let progressGradient = LinearGradient(
        colors: [primary, secondary], startPoint: .leading, endPoint: .trailing)
    /// Glass for AI surfaces: surface-variant at 60%.
    static let glass = surfaceHighest.opacity(0.6)

    static let radiusMd: CGFloat = 12
    static let radiusLg: CGFloat = 16
    static let radiusXl: CGFloat = 24

    // Manrope / Inter are not bundled yet: the system font stands in.
    static func headline(_ size: CGFloat) -> Font { .system(size: size, weight: .bold, design: .default) }
    static func body(_ size: CGFloat = 14) -> Font { .system(size: size) }
    static let label = Font.system(size: 11, weight: .semibold)
}

extension Color {
    init(hex: UInt32, opacity: Double = 1) {
        self.init(
            .sRGB,
            red: Double((hex >> 16) & 0xff) / 255,
            green: Double((hex >> 8) & 0xff) / 255,
            blue: Double(hex & 0xff) / 255,
            opacity: opacity)
    }
}
