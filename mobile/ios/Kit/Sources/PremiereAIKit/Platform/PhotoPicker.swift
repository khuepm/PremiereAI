import PhotosUI
import SwiftUI
import UniformTypeIdentifiers

/// PHPickerViewController for photos and videos. It needs no photo library
/// permission. Each pick is copied to a temporary file inside the provider
/// callback (the provider deletes its own file afterwards); the URLs are
/// handed to `onPicked` on the main thread.
struct PhotoPicker: UIViewControllerRepresentable {
    let onPicked: ([URL]) -> Void
    @Environment(\.dismiss) private var dismiss

    func makeUIViewController(context: Context) -> PHPickerViewController {
        var config = PHPickerConfiguration()
        config.filter = .any(of: [.images, .videos])
        config.selectionLimit = 0
        config.preferredAssetRepresentationMode = .current
        let picker = PHPickerViewController(configuration: config)
        picker.delegate = context.coordinator
        return picker
    }

    func updateUIViewController(_ controller: PHPickerViewController, context: Context) {}

    func makeCoordinator() -> Coordinator { Coordinator(self) }

    final class Coordinator: NSObject, PHPickerViewControllerDelegate {
        private let parent: PhotoPicker

        init(_ parent: PhotoPicker) { self.parent = parent }

        func picker(_ picker: PHPickerViewController, didFinishPicking results: [PHPickerResult]) {
            parent.dismiss()
            guard !results.isEmpty else { return }
            let staging = FileManager.default.temporaryDirectory.appendingPathComponent("picks", isDirectory: true)
            try? FileManager.default.createDirectory(at: staging, withIntermediateDirectories: true)
            let group = DispatchGroup()
            let picked = PickedFiles()
            for (index, result) in results.enumerated() {
                let provider = result.itemProvider
                let type: UTType? = provider.hasItemConformingToTypeIdentifier(UTType.movie.identifier) ? .movie
                    : provider.hasItemConformingToTypeIdentifier(UTType.image.identifier) ? .image : nil
                guard let type else { continue }
                group.enter()
                provider.loadFileRepresentation(forTypeIdentifier: type.identifier) { url, _ in
                    defer { group.leave() }
                    guard let url else { return }
                    let dest = staging.appendingPathComponent("\(UUID().uuidString)-\(url.lastPathComponent)")
                    guard (try? FileManager.default.copyItem(at: url, to: dest)) != nil else { return }
                    picked.add(index, dest)
                }
            }
            let onPicked = parent.onPicked
            group.notify(queue: .main) {
                onPicked(picked.sorted())
            }
        }
    }
}

/// Picks collected from provider callbacks on arbitrary threads.
private final class PickedFiles: @unchecked Sendable {
    private let lock = NSLock()
    private var items: [(Int, URL)] = []

    func add(_ index: Int, _ url: URL) {
        lock.lock()
        items.append((index, url))
        lock.unlock()
    }

    func sorted() -> [URL] {
        lock.lock()
        defer { lock.unlock() }
        return items.sorted { $0.0 < $1.0 }.map(\.1)
    }
}
