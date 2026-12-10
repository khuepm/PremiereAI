import PremiereFFI
import SwiftUI
import UniformTypeIdentifiers

/// Ingest: project library, pickers, media bin, brief and "Create AI Draft".
struct IngestView: View {
    @ObservedObject var model: AppModel
    @State private var showPhotos = false
    @State private var showMusic = false
    @State private var showProjects = false

    private let columns = [GridItem(.flexible(), spacing: 12), GridItem(.flexible(), spacing: 12)]

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                projectHeader
                if model.importing > 0 {
                    TonalCard {
                        HStack(spacing: 16) {
                            ProgressView().tint(Obsidian.primary)
                            VStack(alignment: .leading) {
                                Text("Importing \(model.importing) file(s)").font(Obsidian.headline(16)).foregroundStyle(Obsidian.onSurface)
                                Text("Copying into the project library").font(Obsidian.body(12)).foregroundStyle(Obsidian.onSurfaceVariant)
                            }
                        }
                    }
                }
                addMedia
                HStack {
                    Text("Media").font(Obsidian.headline(20)).foregroundStyle(Obsidian.onSurface)
                    Spacer()
                    SectionLabel("\(model.visualAssets.count) visual · \(model.assets.count - model.visualAssets.count) audio")
                }
                if model.assets.isEmpty {
                    Text("Nothing imported yet. Pick a handful of photos or clips and a song: the AI director does the rest.")
                        .font(Obsidian.body()).foregroundStyle(Obsidian.onSurfaceVariant)
                } else {
                    LazyVGrid(columns: columns, spacing: 12) {
                        ForEach(model.assets, id: \.id) { asset in
                            AssetTile(asset: asset, thumbnail: model.thumbnails[asset.id],
                                      onAdd: { model.appendToTimeline(asset) },
                                      onRemove: { model.removeAsset(asset.id) })
                        }
                    }
                }
                BriefCard(model: model)
            }
            .padding(16)
        }
        .sheet(isPresented: $showPhotos) {
            PhotoPicker { urls in model.importMedia(urls) }.ignoresSafeArea()
        }
        .fileImporter(isPresented: $showMusic, allowedContentTypes: [.audio], allowsMultipleSelection: false) { result in
            if case let .success(urls) = result { model.importMedia(urls, asMusic: true) }
        }
    }

    private var projectHeader: some View {
        TonalCard {
            VStack(alignment: .leading, spacing: 12) {
                ObsidianField(label: "Project", text: Binding(get: { model.projectName }, set: { model.rename($0) }))
                HStack {
                    GlassButton(title: showProjects ? "Hide library" : "Projects (\(model.projects.count))",
                                systemImage: "folder") { showProjects.toggle() }
                    Spacer()
                    GlassButton(title: "New", systemImage: "plus", tint: Obsidian.primary) { model.newProject() }
                }
                if showProjects {
                    ForEach(model.projects, id: \.path) { p in
                        Button {
                            model.openProject(p.path)
                            showProjects = false
                        } label: {
                            HStack {
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(p.name).font(Obsidian.body(15)).foregroundStyle(
                                        p.id == model.projectId ? Obsidian.primary : Obsidian.onSurface)
                                    Text("\(p.clipCount) clips · \(p.assetCount) assets · \(formatMs(p.durationMs))")
                                        .font(Obsidian.body(12)).foregroundStyle(Obsidian.onSurfaceVariant)
                                }
                                Spacer()
                                Image(systemName: "chevron.right").foregroundStyle(Obsidian.onSurfaceVariant)
                            }
                            .padding(12)
                            .background(Obsidian.surfaceHigh, in: RoundedRectangle(cornerRadius: Obsidian.radiusMd))
                        }
                        .buttonStyle(.plain)
                    }
                }
            }
        }
    }

    private var addMedia: some View {
        TonalCard(color: Obsidian.surfaceLow) {
            VStack(spacing: 12) {
                ZStack {
                    Circle().fill(Obsidian.surfaceHighest)
                    Image(systemName: "plus").font(.title2).foregroundStyle(Obsidian.primary)
                }
                .frame(width: 64, height: 64)
                Text("Add Media").font(Obsidian.headline(22)).foregroundStyle(Obsidian.onSurface)
                Text("Photos and videos from your library, music from Files")
                    .font(Obsidian.body()).foregroundStyle(Obsidian.onSurfaceVariant).multilineTextAlignment(.center)
                HStack(spacing: 12) {
                    GradientButton(title: "Photos & Videos", systemImage: "photo.on.rectangle") { showPhotos = true }
                    GlassButton(title: "Music", systemImage: "music.note") { showMusic = true }
                }
            }
            .frame(maxWidth: .infinity)
        }
    }
}

private struct AssetTile: View {
    let asset: FfiAsset
    let thumbnail: UIImage?
    let onAdd: () -> Void
    let onRemove: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            ZStack(alignment: .topTrailing) {
                Group {
                    if let thumbnail {
                        Image(uiImage: thumbnail).resizable().scaledToFill()
                    } else {
                        ZStack {
                            Obsidian.surfaceHigh
                            Image(systemName: asset.kind == .audio ? "music.note" : "photo")
                                .font(.title).foregroundStyle(Obsidian.onSurfaceVariant)
                        }
                    }
                }
                .frame(height: 120)
                .frame(maxWidth: .infinity)
                .clipped()
                .clipShape(RoundedRectangle(cornerRadius: Obsidian.radiusMd))
                Button(action: onRemove) {
                    Image(systemName: "xmark").font(.caption.bold()).foregroundStyle(.white)
                        .padding(6).background(.black.opacity(0.5), in: Circle())
                }
                .padding(6)
            }
            HStack {
                VStack(alignment: .leading, spacing: 2) {
                    Text(asset.name).font(Obsidian.body(12)).foregroundStyle(Obsidian.onSurface).lineLimit(1)
                    SectionLabel(kindLabel)
                }
                Spacer()
                if asset.kind != .audio {
                    Button(action: onAdd) {
                        Image(systemName: "plus.circle.fill").foregroundStyle(Obsidian.primary)
                    }
                    .accessibilityLabel("Add to timeline")
                }
            }
        }
    }

    private var kindLabel: String {
        switch asset.kind {
        case .image: return "Photo"
        case .video: return "Video \(asset.durationMs.map(formatMs) ?? "")"
        case .audio: return "Audio \(asset.durationMs.map(formatMs) ?? "")"
        }
    }
}

private struct BriefCard: View {
    @ObservedObject var model: AppModel

    var body: some View {
        TonalCard {
            VStack(alignment: .leading, spacing: 14) {
                Text("Direct the AI").font(Obsidian.headline(20)).foregroundStyle(Obsidian.onSurface)
                ObsidianField(label: "Brief: mood, pacing, story",
                              text: Binding(get: { model.brief }, set: { model.setBrief($0) }), axis: .vertical)
                SectionLabel("Format")
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack {
                        ForEach(FfiAspectRatio.all, id: \.self) { a in
                            Pill(title: a.label, selected: model.aspect == a) { model.setAspect(a) }
                        }
                    }
                }
                if !model.hasLlmKey {
                    Text("No API key set: the draft uses the offline director. Add a key in Settings for AI decisions.")
                        .font(Obsidian.body(12)).foregroundStyle(Obsidian.tertiary)
                }
                GradientButton(title: "Create AI Draft", systemImage: "sparkles", enabled: !model.visualAssets.isEmpty) {
                    model.startDraft()
                }
            }
        }
    }
}

extension FfiAspectRatio {
    static let all: [FfiAspectRatio] = [.portrait9x16, .landscape16x9, .square, .portrait4x5]

    var label: String {
        switch self {
        case .landscape16x9: return "16:9"
        case .portrait9x16: return "9:16"
        case .square: return "1:1"
        case .portrait4x5: return "4:5"
        }
    }

    /// Width / height.
    var ratio: CGFloat {
        switch self {
        case .landscape16x9: return 16.0 / 9.0
        case .portrait9x16: return 9.0 / 16.0
        case .square: return 1
        case .portrait4x5: return 4.0 / 5.0
        }
    }
}
