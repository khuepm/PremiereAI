import Foundation
import PremiereFFI

/// SwiftUI-facing wrapper around the Rust `ProjectHandle`.
///
/// Threading rule (docs/mobile.md): cheap accessors may run on the main
/// thread; anything touching disk (`load`, `save`) or, later, rendering and
/// the AI director must run off the main thread. `ProjectHandle` is
/// thread-safe, so we hop to a background queue and publish back on main.
@MainActor
public final class ProjectViewModel: ObservableObject {
    @Published public private(set) var name: String
    @Published public private(set) var clips: [FfiClip] = []
    @Published public private(set) var totalDurationMs: UInt64 = 0
    @Published public private(set) var errorMessage: String?
    @Published public private(set) var progress: Double?

    private var handle: ProjectHandle
    private let io = DispatchQueue(label: "premiere.project.io", qos: .userInitiated)

    public init(name: String = "Untitled") {
        handle = ProjectHandle(name: name)
        self.name = name
        refresh()
    }

    /// Re-reads the (cheap) state from Rust after every mutation.
    private func refresh() {
        name = handle.name()
        clips = handle.clips()
        totalDurationMs = handle.durationMs()
    }

    private func report(_ error: Error) {
        errorMessage = String(describing: error)
    }

    // MARK: Editing (cheap, main thread)

    public func rename(_ newName: String) {
        handle.setName(name: newName)
        refresh()
    }

    public func addMedia(path: String, durationMs: UInt64 = 3000) {
        do {
            let asset = try handle.addAssetFromPath(path: path)
            _ = try handle.appendClip(assetId: asset, durationMs: durationMs)
            refresh()
        } catch { report(error) }
    }

    public func remove(at offsets: IndexSet) {
        do {
            for index in offsets { try handle.removeClip(id: clips[index].id) }
            refresh()
        } catch { report(error) }
    }

    public func move(from source: IndexSet, to destination: Int) {
        guard let from = source.first else { return }
        // SwiftUI's destination is "insert before"; Rust wants the final index.
        let to = destination > from ? destination - 1 : destination
        do {
            try handle.moveClip(id: clips[from].id, toIndex: UInt32(to))
            refresh()
        } catch { report(error) }
    }

    public func setCrossfade(clipId: String, durationMs: UInt64 = 500) {
        do {
            try handle.setClipTransition(id: clipId, kind: .crossfade, durationMs: durationMs)
            refresh()
        } catch { report(error) }
    }

    // MARK: Disk (blocking, background queue)

    public func save(to path: String) {
        let handle = self.handle
        let listener = Listener { [weak self] fraction in
            Task { @MainActor in self?.progress = fraction < 1 ? Double(fraction) : nil }
        }
        io.async { [weak self] in
            do { try handle.saveWithProgress(path: path, listener: listener) }
            catch { Task { @MainActor in self?.report(error) } }
        }
    }

    public func load(from path: String) {
        io.async { [weak self] in
            do {
                let loaded = try ProjectHandle.load(path: path)
                Task { @MainActor in
                    self?.handle = loaded
                    self?.refresh()
                }
            } catch { Task { @MainActor in self?.report(error) } }
        }
    }

    // EXTENSION POINT (engine / ai): `render(...)` and `direct(brief:)` will be
    // exposed on ProjectHandle with a ProgressListener; call them from `io`
    // exactly like `save` above.
}

/// Bridges Rust progress callbacks (any thread) to a Swift closure.
private final class Listener: ProgressListener, @unchecked Sendable {
    private let onFraction: @Sendable (Float) -> Void
    init(_ onFraction: @escaping @Sendable (Float) -> Void) { self.onFraction = onFraction }
    func onProgress(fraction: Float, stage: String, message: String) { onFraction(fraction) }
}
