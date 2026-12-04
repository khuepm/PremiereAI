import PremiereFFI
import SwiftUI

/// Vertical Smart Timeline: one tonal block per clip, colour coded by role.
public struct TimelineView: View {
    @ObservedObject var model: ProjectViewModel

    public init(model: ProjectViewModel) { self.model = model }

    public var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack(alignment: .firstTextBaseline) {
                Text(model.name)
                    .font(.system(.title2, design: .rounded).weight(.bold))
                    .foregroundStyle(Obsidian.onSurface)
                Spacer()
                Text(Self.format(ms: model.totalDurationMs))
                    .font(.callout.monospacedDigit())
                    .foregroundStyle(Obsidian.onSurfaceVariant)
            }
            .padding(.horizontal)

            if let progress = model.progress {
                ProgressView(value: progress).tint(Obsidian.primary).padding(.horizontal)
            }

            List {
                ForEach(model.clips, id: \.id) { clip in
                    ClipRow(clip: clip)
                        .listRowBackground(Obsidian.surfaceContainer)
                        .listRowSeparator(.hidden)
                }
                .onDelete(perform: model.remove)
                .onMove(perform: model.move)
            }
            .listStyle(.plain)
            .scrollContentBackground(.hidden)
        }
        .padding(.top)
        .background(Obsidian.surface.ignoresSafeArea())
    }

    static func format(ms: UInt64) -> String {
        let s = ms / 1000
        return String(format: "%d:%02d.%d", s / 60, s % 60, (ms % 1000) / 100)
    }
}

struct ClipRow: View {
    let clip: FfiClip

    var body: some View {
        HStack(spacing: 12) {
            RoundedRectangle(cornerRadius: 6)
                .fill(Self.color(for: clip.role).opacity(0.4))
                .frame(width: 8)
            VStack(alignment: .leading, spacing: 2) {
                Text(clip.label).foregroundStyle(Obsidian.onSurface).lineLimit(1)
                Text("\(TimelineView.format(ms: clip.startMs))  ·  \(clip.durationMs) ms")
                    .font(.caption)
                    .foregroundStyle(Obsidian.onSurfaceVariant)
            }
            Spacer()
            if clip.transitionKind != nil {
                Image(systemName: "rectangle.on.rectangle").foregroundStyle(Obsidian.secondary)
            }
        }
        .padding(.vertical, 8)
    }

    static func color(for role: FfiClipRole) -> Color {
        switch role {
        case .face: return Obsidian.tertiary
        case .aerial: return Obsidian.secondary
        case .title: return Obsidian.primary
        case .aiGenerated: return Obsidian.primaryDim
        case .scene, .closeUp: return Obsidian.onSurfaceVariant
        }
    }
}
