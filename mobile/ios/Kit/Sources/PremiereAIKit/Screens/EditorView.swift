import PremiereFFI
import SwiftUI

/// Editor: preview, Smart Timeline, inspector for the selected clip, AI prompt bar.
struct EditorView: View {
    @ObservedObject var model: AppModel
    @State private var prompt = ""

    var body: some View {
        VStack(spacing: 0) {
            ScrollView {
                VStack(alignment: .leading, spacing: 16) {
                    PreviewPane(model: model)
                    TimelineStrip(model: model)
                    if let clip = model.selectedClip {
                        Inspector(model: model, clip: clip)
                    } else {
                        MusicCard(model: model)
                    }
                    if !model.activity.isEmpty {
                        TonalCard(color: Obsidian.surfaceLow) {
                            VStack(alignment: .leading, spacing: 4) {
                                SectionLabel("Activity")
                                ForEach(Array(model.activity.suffix(6).enumerated()), id: \.offset) { _, line in
                                    Text(line).font(Obsidian.body(12)).foregroundStyle(
                                        line.hasPrefix("You:") ? Obsidian.onSurface : Obsidian.onSurfaceVariant)
                                }
                            }
                        }
                    }
                }
                .padding(16)
            }
            PromptBar(text: $prompt, placeholder: "Try: \u{201C}Make it black and white\u{201D}",
                      busy: model.promptBusy, actionTitle: "Refine") {
                model.runPrompt(prompt)
                prompt = ""
            }
            .padding(.horizontal, 16)
            .padding(.vertical, 8)
        }
    }
}

private struct PreviewPane: View {
    @ObservedObject var model: AppModel
    @State private var scrub: Double?

    var body: some View {
        VStack(spacing: 8) {
            ZStack {
                Obsidian.surfaceLowest
                if let image = model.preview {
                    Image(uiImage: image).resizable().scaledToFit()
                }
                ZStack {
                    Circle().fill(Color.white.opacity(0.18))
                    Image(systemName: model.playing ? "pause.fill" : "play.fill").font(.title).foregroundStyle(.white)
                }
                .frame(width: 64, height: 64)
                .opacity(model.playing ? 0.35 : 1)
                VStack {
                    HStack {
                        Text("PREVIEW").font(Obsidian.label).foregroundStyle(Obsidian.onSurface)
                            .padding(.horizontal, 12).padding(.vertical, 6)
                            .background(Obsidian.glass, in: Capsule())
                        Spacer()
                        Text(formatMs(model.playheadMs) + " / " + formatMs(model.durationMs))
                            .font(Obsidian.label).monospacedDigit().foregroundStyle(Obsidian.onSurface)
                            .padding(.horizontal, 12).padding(.vertical, 6)
                            .background(Obsidian.glass, in: Capsule())
                    }
                    Spacer()
                }
                .padding(12)
            }
            .aspectRatio(model.aspect.ratio, contentMode: .fit)
            .frame(maxHeight: 420)
            .clipShape(RoundedRectangle(cornerRadius: Obsidian.radiusXl))
            .frame(maxWidth: .infinity)
            .onTapGesture { model.togglePlay() }

            let duration = Double(max(model.durationMs, 1))
            Slider(
                value: Binding(
                    get: { scrub ?? Double(model.playheadMs) / duration },
                    set: { value in
                        scrub = value
                        model.pause()
                        model.seek(UInt64(value * duration))
                    }),
                in: 0...1,
                onEditingChanged: { editing in if !editing { scrub = nil } })
                .tint(Obsidian.primary)
        }
    }
}

private struct TimelineStrip: View {
    @ObservedObject var model: AppModel

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack {
                Image(systemName: "sparkles").foregroundStyle(Obsidian.primary)
                Text("Smart Timeline").font(Obsidian.headline(20)).foregroundStyle(Obsidian.onSurface)
                Spacer()
                SectionLabel("\(model.clips.count) scenes · \(formatMs(model.durationMs))")
            }
            if model.clips.isEmpty {
                Text("The timeline is empty. Create an AI draft or add media from the Ingest tab.")
                    .font(Obsidian.body()).foregroundStyle(Obsidian.onSurfaceVariant)
            } else {
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: 6) {
                        ForEach(model.clips, id: \.id) { clip in
                            ClipCell(clip: clip,
                                     thumbnail: model.thumbnails[clip.assetId],
                                     selected: clip.id == model.selectedClipId) {
                                model.selectClip(clip.id == model.selectedClipId ? nil : clip.id)
                            }
                        }
                    }
                }
            }
            if let track = model.music.first {
                HStack(spacing: 8) {
                    Image(systemName: "waveform").foregroundStyle(Obsidian.tertiary)
                    Text(model.assets.first { $0.id == track.assetId }?.name ?? "Music")
                        .font(Obsidian.body(12)).foregroundStyle(Obsidian.onSurfaceVariant).lineLimit(1)
                }
                .padding(10)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(Obsidian.tertiary.opacity(0.12), in: RoundedRectangle(cornerRadius: Obsidian.radiusMd))
            }
        }
    }
}

private struct ClipCell: View {
    let clip: FfiClip
    let thumbnail: UIImage?
    let selected: Bool
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            VStack(alignment: .leading, spacing: 4) {
                Group {
                    if let thumbnail {
                        Image(uiImage: thumbnail).resizable().scaledToFill()
                    } else {
                        Obsidian.surfaceHigh
                    }
                }
                .frame(width: width, height: 64)
                .clipped()
                .clipShape(RoundedRectangle(cornerRadius: Obsidian.radiusMd))
                .overlay(
                    RoundedRectangle(cornerRadius: Obsidian.radiusMd)
                        .stroke(selected ? Obsidian.primary : .clear, lineWidth: 2))
                Text(formatMs(clip.durationMs)).font(Obsidian.label)
                    .foregroundStyle(selected ? Obsidian.primary : Obsidian.onSurfaceVariant)
            }
        }
        .buttonStyle(.plain)
    }

    private var width: CGFloat { CGFloat(min(max(clip.durationMs / 25, 90), 220)) }
}

private struct TransitionChoice {
    let kind: FfiTransitionKind
    let label: String
}

private let transitions = [
    TransitionChoice(kind: .cut, label: "Cut"), TransitionChoice(kind: .crossfade, label: "Crossfade"),
    TransitionChoice(kind: .dipToBlack, label: "Dip"), TransitionChoice(kind: .slideLeft, label: "Slide"),
    TransitionChoice(kind: .zoomIn, label: "Zoom"), TransitionChoice(kind: .wipeRight, label: "Wipe"),
]

private struct Inspector: View {
    @ObservedObject var model: AppModel
    let clip: FfiClip
    @State private var duration: Double = 0
    private static let presets = motionPresets()

    var body: some View {
        let index = model.clips.firstIndex { $0.id == clip.id } ?? 0
        TonalCard {
            VStack(alignment: .leading, spacing: 12) {
                HStack(spacing: 6) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text(clip.label).font(Obsidian.headline(16)).foregroundStyle(Obsidian.onSurface).lineLimit(1)
                        Text(effects).font(Obsidian.body(12)).foregroundStyle(Obsidian.onSurfaceVariant)
                    }
                    Spacer()
                    RoundIcon(systemName: "chevron.left", enabled: index > 0) { model.moveClip(clip.id, by: -1) }
                    RoundIcon(systemName: "chevron.right", enabled: index < model.clips.count - 1) { model.moveClip(clip.id, by: 1) }
                    RoundIcon(systemName: "trash", tint: Obsidian.error) { model.removeClip(clip.id) }
                }
                SectionLabel(String(format: "Duration %.1fs", duration / 1000))
                Slider(value: $duration, in: 600...15_000, onEditingChanged: { editing in
                    if !editing { model.setClipDuration(clip.id, UInt64(duration)) }
                })
                .tint(Obsidian.primary)
                if index > 0 {
                    SectionLabel("Transition in")
                    ScrollView(.horizontal, showsIndicators: false) {
                        HStack {
                            ForEach(transitions, id: \.label) { choice in
                                Pill(title: choice.label, selected: (clip.transitionKind ?? .cut) == choice.kind) {
                                    model.setTransition(clip.id, choice.kind)
                                }
                            }
                        }
                    }
                }
                SectionLabel("Motion")
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack {
                        ForEach(Self.presets, id: \.self) { preset in
                            Pill(title: preset.replacingOccurrences(of: "_", with: " "),
                                 selected: clip.motionName == preset) { model.setMotion(clip.id, preset) }
                        }
                    }
                }
                if !clip.filterNames.isEmpty {
                    GlassButton(title: "Clear filters", systemImage: "arrow.uturn.backward") { model.clearFilters(clip.id) }
                }
            }
        }
        .onAppear { duration = Double(clip.durationMs) }
        .onChange(of: clip.durationMs) { duration = Double($0) }
        .onChange(of: clip.id) { _ in duration = Double(clip.durationMs) }
    }

    private var effects: String {
        var parts: [String] = []
        if let motion = clip.motionName { parts.append(motion) }
        if !clip.filterNames.isEmpty { parts.append(clip.filterNames.joined(separator: ", ")) }
        if clip.overlayCount > 0 { parts.append("\(clip.overlayCount) overlay(s)") }
        return parts.isEmpty ? "No effects" : parts.joined(separator: " · ")
    }
}

private struct MusicCard: View {
    @ObservedObject var model: AppModel
    @State private var volume: Double = 1

    var body: some View {
        if let track = model.music.first {
            TonalCard {
                VStack(alignment: .leading, spacing: 6) {
                    SectionLabel("Music")
                    Text(model.assets.first { $0.id == track.assetId }?.name ?? "Music")
                        .font(Obsidian.headline(16)).foregroundStyle(Obsidian.onSurface).lineLimit(1)
                    Slider(value: $volume, in: 0...1.5, onEditingChanged: { editing in
                        if !editing { model.setMusicVolume(track.id, Float(volume)) }
                    })
                    .tint(Obsidian.tertiary)
                    Text("Select a scene to edit it.").font(Obsidian.body(12)).foregroundStyle(Obsidian.onSurfaceVariant)
                }
            }
            .onAppear { volume = Double(track.volume) }
        }
    }
}

private struct RoundIcon: View {
    let systemName: String
    var enabled = true
    var tint: Color = Obsidian.onSurface
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            Image(systemName: systemName)
                .font(.system(size: 14, weight: .semibold))
                .foregroundStyle(enabled ? tint : tint.opacity(0.3))
                .frame(width: 36, height: 36)
                .background(Obsidian.surfaceHigh, in: Circle())
        }
        .buttonStyle(.plain)
        .disabled(!enabled)
    }
}
