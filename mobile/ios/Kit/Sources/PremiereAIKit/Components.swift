import PremiereFFI
import SwiftUI
import UIKit

/// Primary AI action: gradient fill, xl roundedness.
struct GradientButton: View {
    let title: String
    var systemImage: String?
    var enabled = true
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            HStack(spacing: 8) {
                if let systemImage { Image(systemName: systemImage) }
                Text(title).font(.system(size: 15, weight: .bold))
            }
            .foregroundStyle(Obsidian.onPrimary)
            .padding(.horizontal, 24)
            .padding(.vertical, 14)
            .frame(maxWidth: .infinity)
            .background(Obsidian.primaryGradient, in: RoundedRectangle(cornerRadius: Obsidian.radiusXl))
        }
        .buttonStyle(.plain)
        .disabled(!enabled)
        .opacity(enabled ? 1 : 0.45)
    }
}

/// Secondary utility button: glass background.
struct GlassButton: View {
    let title: String
    var systemImage: String?
    var tint: Color = Obsidian.onSurface
    var enabled = true
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            HStack(spacing: 8) {
                if let systemImage { Image(systemName: systemImage) }
                Text(title).font(.system(size: 14, weight: .semibold))
            }
            .foregroundStyle(tint)
            .padding(.horizontal, 18)
            .padding(.vertical, 12)
            .background(Obsidian.glass, in: RoundedRectangle(cornerRadius: Obsidian.radiusXl))
        }
        .buttonStyle(.plain)
        .disabled(!enabled)
        .opacity(enabled ? 1 : 0.45)
    }
}

/// Small uppercase label ("CURRENT TASK", "FRAMERATE").
struct SectionLabel: View {
    let text: String
    var color: Color = Obsidian.onSurfaceVariant

    init(_ text: String, color: Color = Obsidian.onSurfaceVariant) {
        self.text = text
        self.color = color
    }

    var body: some View {
        Text(text.uppercased()).font(Obsidian.label).tracking(1.5).foregroundStyle(color)
    }
}

/// A tonal card: a surface shift instead of a border.
struct TonalCard<Content: View>: View {
    var color: Color = Obsidian.surfaceContainer
    @ViewBuilder let content: () -> Content

    var body: some View {
        content()
            .padding(16)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(color, in: RoundedRectangle(cornerRadius: Obsidian.radiusLg))
    }
}

/// A selectable pill (format, transition, motion ...).
struct Pill: View {
    let title: String
    let selected: Bool
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            Text(title)
                .font(.system(size: 13, weight: .semibold))
                .foregroundStyle(selected ? Obsidian.primary : Obsidian.onSurfaceVariant)
                .padding(.horizontal, 14)
                .padding(.vertical, 8)
                .background(selected ? Obsidian.primary.opacity(0.22) : Obsidian.surfaceHigh, in: Capsule())
        }
        .buttonStyle(.plain)
    }
}

/// A text input on surface-container-highest without an underline.
struct ObsidianField: View {
    let label: String
    @Binding var text: String
    var secure = false
    var axis: Axis = .horizontal

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            SectionLabel(label)
            Group {
                if secure {
                    SecureField("", text: $text)
                } else {
                    TextField("", text: $text, axis: axis)
                }
            }
            .textInputAutocapitalization(.never)
            .autocorrectionDisabled()
            .foregroundStyle(Obsidian.onSurface)
            .padding(12)
            .background(Obsidian.surfaceHighest, in: RoundedRectangle(cornerRadius: Obsidian.radiusMd))
        }
    }
}

/// The AI prompt bar: glass capsule, sparkle badge, action.
struct PromptBar: View {
    @Binding var text: String
    let placeholder: String
    let busy: Bool
    let actionTitle: String
    let onSubmit: () -> Void

    var body: some View {
        HStack(spacing: 10) {
            ZStack {
                RoundedRectangle(cornerRadius: Obsidian.radiusMd).fill(Obsidian.primaryGradient)
                if busy {
                    ProgressView().tint(.white)
                } else {
                    Image(systemName: "sparkles").foregroundStyle(.white)
                }
            }
            .frame(width: 40, height: 40)
            TextField(placeholder, text: $text)
                .foregroundStyle(Obsidian.onSurface)
                .submitLabel(.send)
                .onSubmit(onSubmit)
            Button(action: onSubmit) {
                Text(actionTitle.uppercased())
                    .font(.system(size: 12, weight: .bold))
                    .tracking(1)
                    .foregroundStyle(Obsidian.onPrimary)
                    .padding(.horizontal, 16)
                    .padding(.vertical, 10)
                    .background(Obsidian.primary, in: Capsule())
            }
            .buttonStyle(.plain)
            .disabled(busy || text.trimmingCharacters(in: .whitespaces).isEmpty)
            .opacity(busy || text.trimmingCharacters(in: .whitespaces).isEmpty ? 0.5 : 1)
        }
        .padding(8)
        .background(.ultraThinMaterial, in: RoundedRectangle(cornerRadius: Obsidian.radiusXl))
        .background(Obsidian.glass, in: RoundedRectangle(cornerRadius: Obsidian.radiusXl))
    }
}

/// Gradient progress bar on a recessed track.
struct GradientProgress: View {
    let fraction: Double

    var body: some View {
        GeometryReader { geo in
            ZStack(alignment: .leading) {
                Capsule().fill(Obsidian.surfaceHighest)
                Capsule().fill(Obsidian.progressGradient)
                    .frame(width: geo.size.width * min(max(fraction, 0), 1))
            }
        }
        .frame(height: 6)
    }
}

struct KeyValue: View {
    let label: String
    let value: String

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            SectionLabel(label)
            Text(value).font(.system(size: 16, weight: .semibold)).foregroundStyle(Obsidian.onSurface)
        }
    }
}

func formatMs(_ ms: UInt64) -> String {
    let total = ms / 1000
    return String(format: "%d:%02d.%d", total / 60, total % 60, (ms % 1000) / 100)
}

// MARK: - Frames

extension FfiFrame {
    /// The RGBA frame (straight alpha) as a UIImage.
    func uiImage() -> UIImage? {
        let w = Int(width), h = Int(height)
        guard w > 0, h > 0, rgba.count == w * h * 4,
              let provider = CGDataProvider(data: rgba as CFData),
              let cg = CGImage(
                width: w, height: h, bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: w * 4,
                space: CGColorSpaceCreateDeviceRGB(),
                bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.last.rawValue),
                provider: provider, decode: nil, shouldInterpolate: true, intent: .defaultIntent)
        else { return nil }
        return UIImage(cgImage: cg)
    }
}

extension FfiError {
    /// The message without the Swift enum decoration.
    var userMessage: String {
        switch self {
        case let .Io(message), let .Serialization(message), let .Auth(message), let .Network(message),
             let .NotConfigured(message), let .Unsupported(message), let .Cancelled(message),
             let .Invalid(message), let .NotFound(message), let .Other(message):
            return message
        }
    }
}

func describe(_ error: Error) -> String {
    (error as? FfiError)?.userMessage ?? error.localizedDescription
}
