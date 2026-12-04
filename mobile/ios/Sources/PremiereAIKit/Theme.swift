import SwiftUI

/// Obsidian Flow tokens (see ui/stitch_video/obsidian_flow/DESIGN.md and
/// crates/app/src/theme.rs). Surfaces are separated by tone, never by lines.
public enum Obsidian {
    public static let surface = Color(hex: 0x0e0e0e)
    public static let surfaceLow = Color(hex: 0x131313)
    public static let surfaceContainer = Color(hex: 0x1a1a1a)
    public static let surfaceHigh = Color(hex: 0x20201f)
    public static let onSurface = Color.white
    public static let onSurfaceVariant = Color(hex: 0xadaaaa)
    public static let primary = Color(hex: 0xb6a0ff)
    public static let primaryDim = Color(hex: 0x7e51ff)
    public static let secondary = Color(hex: 0x00e3fd)
    public static let tertiary = Color(hex: 0xff96bb)
    public static let error = Color(hex: 0xff6e84)

    public static let primaryGradient = LinearGradient(
        colors: [primary, primaryDim], startPoint: .topLeading, endPoint: .bottomTrailing)

    public static let radius: CGFloat = 16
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
