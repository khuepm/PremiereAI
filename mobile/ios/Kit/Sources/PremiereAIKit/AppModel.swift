import Foundation
import Photos
import PremiereFFI
import SwiftUI
import UIKit

enum Screen: CaseIterable {
    case ingest, processing, editor, export, settings
}

/// A long running job shown with a progress bar and a log.
struct JobState {
    var title: String
    var fraction: Double = 0
    var stage = ""
    var message = ""
    var log: [String] = []
    var error: String?
    var finished = false

    var running: Bool { !finished }
}

/// Owns the Rust `ProjectHandle` and turns its blocking calls into UI state.
///
/// Threading (docs/mobile.md): cheap accessors and edits run on the main
/// actor; disk, rendering, AI and export run in detached tasks. Rust
/// progress callbacks arrive on Rust threads and hop to the main actor.
@MainActor
public final class AppModel: ObservableObject {
    @Published var screen: Screen = .ingest
    @Published var projectId = ""
    @Published var projectName = ""
    @Published var brief = ""
    @Published var aspect: FfiAspectRatio = .portrait9x16
    @Published var assets: [FfiAsset] = []
    @Published var clips: [FfiClip] = []
    @Published var music: [FfiAudioClip] = []
    @Published var durationMs: UInt64 = 0
    @Published var selectedClipId: String?
    @Published var playheadMs: UInt64 = 0
    @Published var playing = false
    @Published var preview: UIImage?
    @Published var thumbnails: [String: UIImage] = [:]
    @Published var importing = 0
    @Published var notice: String?
    @Published var draft: JobState?
    @Published var decisions: [FfiDecision] = []
    @Published var activity: [String] = []
    @Published var promptBusy = false
    @Published var export: JobState?
    @Published var exportFile: URL?
    @Published var exportSettings = FfiExportSettings(aspect: .portrait9x16, resolution: .hd1080, fps: 30)
    @Published var config: FfiConfig
    @Published var hasLlmKey: Bool
    @Published var projects: [FfiProjectSummary] = []

    var selectedClip: FfiClip? { clips.first { $0.id == selectedClipId } }
    var visualAssets: [FfiAsset] { assets.filter { $0.kind != .audio } }

    private let configStore: ConfigStore
    private let videoFrames = AppleVideoFrames()
    private var handle: ProjectHandle
    private var draftCancel: CancelHandle?
    private let exportCancelled = CancelFlag()
    private var saveTask: Task<Void, Never>?
    private var playTask: Task<Void, Never>?
    private var previewInFlight = false
    private var pendingPreview: UInt64?

    private static let previewShortSide: UInt32 = 360
    private static let playbackFps: UInt64 = 15

    public init() {
        configStore = ConfigStore.open(path: AppPaths.config.path)
        config = configStore.get()
        hasLlmKey = configStore.hasLlmKey()
        if let recent = listProjects(dir: AppPaths.projects.path).first,
           let loaded = try? ProjectHandle.load(path: recent.path) {
            handle = loaded
        } else {
            handle = ProjectHandle(name: "My first edit")
            handle.setAspect(aspect: .portrait9x16)
        }
        setVideoFrameProvider(provider: videoFrames)
        refresh()
        refreshProjects()
        loadThumbnails()
        requestPreview()
        if !clips.isEmpty { screen = .editor }
    }

    // MARK: - Plumbing

    private func refresh() {
        let h = handle
        projectId = h.id()
        projectName = h.name()
        brief = h.brief()
        aspect = h.aspect()
        assets = h.assets()
        clips = h.clips()
        music = h.music()
        durationMs = h.durationMs()
        if let id = selectedClipId, !clips.contains(where: { $0.id == id }) { selectedClipId = nil }
        playheadMs = min(playheadMs, durationMs)
    }

    func dismissNotice() { notice = nil }

    /// Runs a cheap edit on the main actor, then refreshes, re-renders and autosaves.
    private func edit(_ block: (ProjectHandle) throws -> Void) {
        do {
            try block(handle)
        } catch {
            notice = describe(error)
        }
        refresh()
        requestPreview()
        scheduleSave()
    }

    private func projectFile(_ h: ProjectHandle) -> URL {
        AppPaths.projects.appendingPathComponent("\(h.id()).premiere")
    }

    private func scheduleSave() {
        saveTask?.cancel()
        let h = handle
        let path = projectFile(h).path
        saveTask = Task {
            try? await Task.sleep(nanoseconds: 600_000_000)
            if Task.isCancelled { return }
            do {
                try await Task.detached { try h.save(path: path) }.value
                refreshProjects()
            } catch {
                notice = "Could not save: \(describe(error))"
            }
        }
    }

    // MARK: - Navigation

    func show(_ target: Screen) {
        if target != .editor { pause() }
        screen = target
        if target == .editor { requestPreview() }
        if target == .ingest { refreshProjects() }
    }

    // MARK: - Projects

    func refreshProjects() {
        projects = listProjects(dir: AppPaths.projects.path)
    }

    private func resetSession() {
        selectedClipId = nil
        playheadMs = 0
        activity = []
        decisions = []
        exportFile = nil
    }

    func newProject() {
        pause()
        handle = ProjectHandle(name: "Untitled edit")
        handle.setAspect(aspect: .portrait9x16)
        resetSession()
        refresh()
        scheduleSave()
        requestPreview()
        show(.ingest)
    }

    func openProject(_ path: String) {
        pause()
        Task {
            do {
                let loaded = try await Task.detached { try ProjectHandle.load(path: path) }.value
                handle = loaded
                resetSession()
                refresh()
                loadThumbnails()
                requestPreview()
                show(clips.isEmpty ? .ingest : .editor)
            } catch {
                notice = "Could not open: \(describe(error))"
            }
        }
    }

    func rename(_ name: String) {
        handle.setName(name: name)
        projectName = name
        scheduleSave()
    }

    func setBrief(_ text: String) {
        handle.setBrief(brief: text)
        brief = text
        scheduleSave()
    }

    func setAspect(_ value: FfiAspectRatio) {
        edit { $0.setAspect(aspect: value) }
        exportSettings.aspect = value
    }

    // MARK: - Media

    /// Imports files the pickers handed over (temporary or security-scoped URLs).
    func importMedia(_ urls: [URL], asMusic: Bool = false) {
        guard !urls.isEmpty else { return }
        importing += urls.count
        let h = handle
        Task {
            var added = 0, failed = 0
            var lastError: String?
            for url in urls {
                do {
                    let asset = try await Task.detached {
                        let file = try await MediaImporter.importFile(at: url)
                        return try h.importMedia(path: file.path, info: file.info)
                    }.value
                    if asMusic {
                        if asset.kind == .audio {
                            for clip in h.music() { try? h.removeMusic(id: clip.id) }
                            _ = try h.addMusic(assetId: asset.id)
                        } else {
                            failed += 1
                            lastError = "\(asset.name) is not an audio file"
                        }
                    }
                    added += 1
                } catch {
                    failed += 1
                    lastError = describe(error)
                }
                importing = max(0, importing - 1)
            }
            refresh()
            loadThumbnails()
            scheduleSave()
            requestPreview()
            notice = failed == 0
                ? "Imported \(added) file(s)"
                : "Imported \(added), \(failed) failed: \(lastError ?? "")"
        }
    }

    func removeAsset(_ id: String) { edit { try $0.removeAsset(id: id) } }

    /// Appends an image / video to the end of the timeline by hand.
    func appendToTimeline(_ asset: FfiAsset) {
        edit { h in
            let ms: UInt64 = asset.kind == .video ? min(max(asset.durationMs ?? 3000, 600), 15_000) : 3000
            selectedClipId = try h.appendClip(assetId: asset.id, durationMs: ms)
        }
    }

    private func loadThumbnails() {
        let missing = assets.filter { thumbnails[$0.id] == nil && $0.kind != .audio }
        guard !missing.isEmpty else { return }
        Task {
            for asset in missing {
                let image = await Task.detached { () -> UIImage? in
                    switch asset.kind {
                    case .image: return (try? imageThumbnail(path: asset.path, maxSide: 320))?.uiImage()
                    case .video: return AppleVideoFrames.thumbnail(path: asset.path, maxSide: 320)
                    case .audio: return nil
                    }
                }.value
                if let image { thumbnails[asset.id] = image }
            }
        }
    }

    // MARK: - Preview

    /// Renders the frame at `timeMs` off the main actor. Requests made while a
    /// render is running collapse into the latest one.
    func requestPreview(_ timeMs: UInt64? = nil) {
        let t = timeMs ?? playheadMs
        if previewInFlight {
            pendingPreview = t
            return
        }
        previewInFlight = true
        let h = handle
        let side = Self.previewShortSide
        Task {
            let result = await Task.detached { () -> Result<UIImage?, Error> in
                let size = h.frameSize(shortSide: side)
                return Result { try h.renderFrame(timeMs: t, width: size.width, height: size.height).uiImage() }
            }.value
            switch result {
            case let .success(image): preview = image
            case let .failure(error): notice = "Preview: \(describe(error))"
            }
            previewInFlight = false
            if let next = pendingPreview {
                pendingPreview = nil
                requestPreview(next)
            }
        }
    }

    func seek(_ timeMs: UInt64) {
        playheadMs = min(timeMs, durationMs)
        requestPreview(playheadMs)
    }

    func togglePlay() {
        if playing {
            pause()
            return
        }
        guard durationMs > 0 else { return }
        if playheadMs >= durationMs { seek(0) }
        playing = true
        playTask = Task {
            var last = Date()
            while !Task.isCancelled {
                try? await Task.sleep(nanoseconds: 1_000_000_000 / Self.playbackFps)
                let now = Date()
                let next = playheadMs + UInt64(max(0, now.timeIntervalSince(last) * 1000))
                last = now
                if next >= durationMs {
                    seek(durationMs)
                    break
                }
                seek(next)
            }
            playing = false
        }
    }

    func pause() {
        playTask?.cancel()
        playTask = nil
        playing = false
    }

    // MARK: - Timeline

    func selectClip(_ id: String?) {
        selectedClipId = id
        guard let clip = clips.first(where: { $0.id == id }) else { return }
        seek(clip.startMs + clip.durationMs / 2)
    }

    func setClipDuration(_ id: String, _ ms: UInt64) { edit { try $0.setClipDuration(id: id, durationMs: ms) } }

    func setTransition(_ id: String, _ kind: FfiTransitionKind) {
        edit { try $0.setClipTransition(id: id, kind: kind, durationMs: 600) }
    }

    func setMotion(_ id: String, _ preset: String) { edit { try $0.setClipMotionPreset(id: id, preset: preset) } }

    func clearFilters(_ id: String) { edit { try $0.clearClipFilters(id: id) } }

    func removeClip(_ id: String) { edit { try $0.removeClip(id: id) } }

    func moveClip(_ id: String, by delta: Int) {
        edit { h in
            let all = h.clips()
            guard let from = all.firstIndex(where: { $0.id == id }) else { return }
            let to = from + delta
            if all.indices.contains(to) { try h.moveClip(id: id, toIndex: UInt32(to)) }
        }
    }

    func setMusicVolume(_ id: String, _ volume: Float) { edit { try $0.setMusicVolume(id: id, volume: volume) } }

    // MARK: - AI

    func startDraft() {
        draftCancel?.cancel()
        pause()
        let cancel = CancelHandle()
        draftCancel = cancel
        let config = config
        let h = handle
        screen = .processing
        draft = JobState(title: "AI Draft")
        decisions = []
        let listener = ProgressRelay { [weak self] fraction, stage, message in
            Task { @MainActor in
                guard let self, var job = self.draft, job.running else { return }
                job.fraction = Double(fraction)
                job.stage = stage
                job.message = message
                if job.log.last != message { job.log.append(message) }
                self.draft = job
            }
        }
        Task {
            do {
                let result = try await Task.detached {
                    try h.aiDraft(config: config, targetDurationMs: nil, listener: listener, cancel: cancel)
                }.value
                var job = draft ?? JobState(title: "AI Draft")
                job.fraction = 1
                job.stage = "done"
                job.finished = true
                job.log += result.notes
                draft = job
                decisions = result.decisions
                selectedClipId = nil
                playheadMs = 0
                refresh()
                scheduleSave()
                requestPreview(0)
            } catch {
                var job = draft ?? JobState(title: "AI Draft")
                if let ffi = error as? FfiError, case .Cancelled = ffi {
                    job.error = "Cancelled"
                } else {
                    job.error = describe(error)
                }
                job.finished = true
                draft = job
            }
            if draftCancel === cancel { draftCancel = nil }
        }
    }

    func cancelDraft() { draftCancel?.cancel() }

    func runPrompt(_ text: String) {
        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty, !promptBusy else { return }
        let config = config
        let selected = selectedClipId
        let h = handle
        promptBusy = true
        activity.append("You: \(trimmed)")
        Task {
            do {
                let result = try await Task.detached {
                    try h.runPrompt(config: config, selectedClipId: selected, text: trimmed)
                }.value
                activity += result.log.map { "AI: \($0)" }
                refresh()
                requestPreview()
                scheduleSave()
                promptBusy = false
                for action in result.pending {
                    switch action {
                    case .redraft: startDraft()
                    case let .generateOverlay(clipId, prompt): generateOverlay(clipId: clipId, prompt: prompt)
                    }
                }
            } catch {
                activity.append("AI: \(describe(error))")
                promptBusy = false
            }
        }
    }

    private func generateOverlay(clipId: String, prompt: String) {
        let config = config
        let h = handle
        let dir = AppPaths.generated.path
        activity.append("AI: generating overlay \u{201C}\(prompt)\u{201D}\u{2026}")
        Task {
            do {
                _ = try await Task.detached {
                    try h.generateOverlay(config: config, clipId: clipId, prompt: prompt, destDir: dir)
                }.value
                activity.append("AI: overlay added")
                refresh()
                requestPreview()
                scheduleSave()
            } catch {
                activity.append("AI: could not generate the overlay: \(describe(error))")
            }
        }
    }

    // MARK: - Export

    func startExport() {
        if export?.running == true { return }
        pause()
        exportCancelled.set(false)
        let settings = exportSettings
        let h = handle
        let safeName = projectName.replacingOccurrences(of: "[^A-Za-z0-9_-]", with: "_", options: .regularExpression)
        let url = AppPaths.exports.appendingPathComponent(
            "\(safeName.isEmpty ? "export" : safeName)-\(Int(Date().timeIntervalSince1970)).mp4")
        export = JobState(title: "Export", message: "Preparing")
        exportFile = nil
        let cancelled = exportCancelled
        Task {
            do {
                let result = try await Task.detached { () -> ExportResult in
                    let session = try h.startExport(settings: settings)
                    let exporter = VideoExporter(
                        session: session, url: url,
                        onProgress: { [weak self] fraction in
                            Task { @MainActor in
                                guard let self, var job = self.export, job.running else { return }
                                job.fraction = fraction
                                job.stage = "render"
                                job.message = "Rendering \(Int(fraction * 100))%"
                                self.export = job
                            }
                        },
                        isCancelled: { cancelled.get() })
                    return try await exporter.run()
                }.value
                var job = export ?? JobState(title: "Export")
                job.fraction = 1
                job.stage = "done"
                job.message = "Done"
                job.finished = true
                job.log = ["Exported \(result.frames) frames to \(result.url.lastPathComponent)"] + [result.audioNote].compactMap { $0 }
                export = job
                exportFile = result.url
            } catch {
                var job = export ?? JobState(title: "Export")
                job.error = error is CancellationError ? "Cancelled" : describe(error)
                job.finished = true
                export = job
            }
        }
    }

    func cancelExport() { exportCancelled.set(true) }

    /// Adds the last export to the photo library (add-only permission).
    func saveExportToPhotos() {
        guard let url = exportFile else { return }
        Task {
            let status = await PHPhotoLibrary.requestAuthorization(for: .addOnly)
            guard status == .authorized || status == .limited else {
                notice = "Photos access was not granted; use Share instead"
                return
            }
            do {
                try await PHPhotoLibrary.shared().performChanges {
                    _ = PHAssetChangeRequest.creationRequestForAssetFromVideo(atFileURL: url)
                }
                notice = "Saved to Photos"
            } catch {
                notice = "Could not save: \(error.localizedDescription)"
            }
        }
    }

    // MARK: - Settings

    func saveConfig(_ value: FfiConfig) {
        do {
            try configStore.set(config: value)
            config = configStore.get()
            hasLlmKey = configStore.hasLlmKey()
            notice = "Settings saved"
        } catch {
            notice = describe(error)
        }
    }
}

/// Forwards Rust progress callbacks (on Rust threads) to a closure.
final class ProgressRelay: ProgressListener, @unchecked Sendable {
    private let handler: @Sendable (Float, String, String) -> Void

    init(_ handler: @escaping @Sendable (Float, String, String) -> Void) {
        self.handler = handler
    }

    func onProgress(fraction: Float, stage: String, message: String) {
        handler(fraction, stage, message)
    }
}

/// A thread-safe cancellation flag polled by the exporter.
final class CancelFlag: @unchecked Sendable {
    private let lock = NSLock()
    private var value = false

    func set(_ newValue: Bool) {
        lock.lock()
        value = newValue
        lock.unlock()
    }

    func get() -> Bool {
        lock.lock()
        defer { lock.unlock() }
        return value
    }
}
