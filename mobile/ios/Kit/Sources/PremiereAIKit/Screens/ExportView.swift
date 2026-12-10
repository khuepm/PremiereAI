import PremiereFFI
import SwiftUI

private struct Target {
    let aspect: FfiAspectRatio
    let name: String
}

private let targets = [
    Target(aspect: .portrait9x16, name: "TikTok"),
    Target(aspect: .landscape16x9, name: "YouTube"),
    Target(aspect: .square, name: "Instagram"),
    Target(aspect: .portrait4x5, name: "Feed"),
]

private extension FfiResolution {
    static let all: [FfiResolution] = [.hd720, .hd1080, .uhd4k]

    var label: String {
        switch self {
        case .hd720: return "720p"
        case .hd1080: return "1080p"
        case .uhd4k: return "4K"
        }
    }
}

/// Export: format (auto-reframe), resolution, frame rate, progress, share / save.
struct ExportView: View {
    @ObservedObject var model: AppModel

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 18) {
                ZStack(alignment: .bottomLeading) {
                    Obsidian.surfaceLowest
                    if let image = model.preview {
                        Image(uiImage: image).resizable().scaledToFit().frame(maxWidth: .infinity, maxHeight: .infinity)
                    }
                    Text("FINAL MASTER \u{2022} \(formatMs(model.durationMs))")
                        .font(Obsidian.label).foregroundStyle(Obsidian.onSurface)
                        .padding(.horizontal, 12).padding(.vertical, 6)
                        .background(Obsidian.glass, in: Capsule())
                        .padding(12)
                }
                .aspectRatio(16.0 / 9.0, contentMode: .fit)
                .clipShape(RoundedRectangle(cornerRadius: Obsidian.radiusLg))

                if let job = model.export { progress(job) }

                HStack {
                    Text("Auto-Reframe").font(Obsidian.headline(20)).foregroundStyle(Obsidian.onSurface)
                    Spacer()
                    SectionLabel("Rust compositor", color: Obsidian.secondary)
                }
                HStack(spacing: 8) {
                    ForEach(targets, id: \.name) { t in
                        let selected = model.exportSettings.aspect == t.aspect
                        Button { model.exportSettings.aspect = t.aspect } label: {
                            VStack(spacing: 2) {
                                Text(t.name).font(.system(size: 12, weight: .semibold))
                                    .foregroundStyle(selected ? Obsidian.primary : Obsidian.onSurface)
                                Text(t.aspect.label).font(Obsidian.body(11)).foregroundStyle(Obsidian.onSurfaceVariant)
                            }
                            .frame(maxWidth: .infinity)
                            .padding(.vertical, 12)
                            .background(selected ? Obsidian.surfaceBright : Obsidian.surfaceContainer,
                                        in: RoundedRectangle(cornerRadius: Obsidian.radiusLg))
                        }
                        .buttonStyle(.plain)
                    }
                }
                if model.exportSettings.aspect != model.aspect {
                    Text("The project is edited in another format: the frame is re-cropped to fill this one.")
                        .font(Obsidian.body(12)).foregroundStyle(Obsidian.onSurfaceVariant)
                }

                SectionLabel("Resolution")
                HStack(spacing: 8) {
                    ForEach(FfiResolution.all, id: \.self) { res in
                        Pill(title: res.label, selected: model.exportSettings.resolution == res) {
                            model.exportSettings.resolution = res
                        }
                    }
                }
                SectionLabel("Frame rate")
                HStack(spacing: 8) {
                    ForEach([UInt32(24), 30, 60], id: \.self) { fps in
                        Pill(title: "\(fps) FPS", selected: model.exportSettings.fps == fps) {
                            model.exportSettings.fps = fps
                        }
                    }
                }
                HStack(spacing: 24) {
                    KeyValue(label: "Codec", value: "H.264 (AVFoundation)")
                    KeyValue(label: "Audio", value: model.music.isEmpty ? "None" : "Music (AAC)")
                }

                if model.export?.running == true {
                    GlassButton(title: "Cancel export", systemImage: "xmark") { model.cancelExport() }
                        .frame(maxWidth: .infinity)
                } else {
                    GradientButton(title: "Export", systemImage: "square.and.arrow.up", enabled: !model.clips.isEmpty) {
                        model.startExport()
                    }
                }
                if let url = model.exportFile {
                    HStack(spacing: 12) {
                        ShareLink(item: url) {
                            Label("Share", systemImage: "square.and.arrow.up")
                                .font(.system(size: 14, weight: .semibold))
                                .foregroundStyle(Obsidian.onSurface)
                                .frame(maxWidth: .infinity)
                                .padding(.vertical, 12)
                                .background(Obsidian.glass, in: RoundedRectangle(cornerRadius: Obsidian.radiusXl))
                        }
                        GlassButton(title: "Save to Photos", systemImage: "photo") { model.saveExportToPhotos() }
                    }
                }
                Text("Video is rendered by the Rust compositor and encoded on this device.")
                    .font(Obsidian.body(12)).foregroundStyle(Obsidian.onSurfaceVariant)
                    .frame(maxWidth: .infinity)
                    .multilineTextAlignment(.center)
            }
            .padding(16)
        }
    }

    @ViewBuilder
    private func progress(_ job: JobState) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            SectionLabel("Current task")
            HStack {
                Text(job.error ?? (job.finished ? "Export finished" : (job.message.isEmpty ? "Exporting\u{2026}" : job.message)))
                    .font(Obsidian.headline(16))
                    .foregroundStyle(job.error != nil ? Obsidian.error : Obsidian.onSurface)
                Spacer()
                Text("\(Int(job.fraction * 100))%").font(Obsidian.headline(20)).foregroundStyle(Obsidian.primary)
            }
            GradientProgress(fraction: job.fraction)
            ForEach(Array(job.log.enumerated()), id: \.offset) { _, line in
                Text(line).font(Obsidian.body(12)).foregroundStyle(Obsidian.onSurfaceVariant)
            }
        }
    }
}
