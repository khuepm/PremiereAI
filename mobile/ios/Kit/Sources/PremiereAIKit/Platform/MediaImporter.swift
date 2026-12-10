import AVFoundation
import Foundation
import PremiereFFI
import UIKit
import UniformTypeIdentifiers

/// A picked file copied into app storage, ready for `ProjectHandle.importMedia`.
struct ImportedFile: Sendable {
    let path: String
    let info: FfiMediaInfo?
}

/// Copies picker results into the app's Application Support directory (the
/// pickers only lend temporary URLs) and reads video / audio metadata with
/// AVFoundation. Images the Rust core cannot decode (HEIC, GIF ...) are
/// converted to JPEG (orientation kept in EXIF).
enum MediaImporter {
    static let mediaDir: URL = {
        let dir = AppPaths.root.appendingPathComponent("media", isDirectory: true)
        try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        return dir
    }()

    private static let rustImageExtensions: Set<String> = ["jpg", "jpeg", "png", "webp"]

    /// Copies `source` (a temporary or security-scoped URL) and probes it.
    static func importFile(at source: URL) async throws -> ImportedFile {
        let scoped = source.startAccessingSecurityScopedResource()
        defer { if scoped { source.stopAccessingSecurityScopedResource() } }
        let ext = source.pathExtension.lowercased()
        let base = source.deletingPathExtension().lastPathComponent
            .replacingOccurrences(of: "[^A-Za-z0-9._-]", with: "_", options: .regularExpression)
        let dest = mediaDir.appendingPathComponent("\(UUID().uuidString.prefix(8))-\(base.prefix(40)).\(ext)")
        try FileManager.default.copyItem(at: source, to: dest)
        if source.path.hasPrefix(FileManager.default.temporaryDirectory.path) {
            try? FileManager.default.removeItem(at: source) // staged by PhotoPicker
        }

        let type = UTType(filenameExtension: ext)
        if type?.conforms(to: .image) == true, !rustImageExtensions.contains(ext) {
            return ImportedFile(path: try convertToJpeg(dest), info: nil)
        }
        if type?.conforms(to: .movie) == true || type?.conforms(to: .video) == true {
            return ImportedFile(path: dest.path, info: await probe(dest, video: true))
        }
        if type?.conforms(to: .audio) == true {
            return ImportedFile(path: dest.path, info: await probe(dest, video: false))
        }
        return ImportedFile(path: dest.path, info: nil)
    }

    private static func convertToJpeg(_ url: URL) throws -> String {
        guard let image = UIImage(contentsOfFile: url.path), let data = image.jpegData(compressionQuality: 0.92) else {
            return url.path
        }
        let jpeg = url.deletingPathExtension().appendingPathExtension("jpg")
        try data.write(to: jpeg)
        try? FileManager.default.removeItem(at: url)
        return jpeg.path
    }

    /// Duration and display size (preferred transform applied).
    static func probe(_ url: URL, video: Bool) async -> FfiMediaInfo? {
        let asset = AVURLAsset(url: url)
        guard let duration = try? await asset.load(.duration) else { return nil }
        let ms = UInt64(max(0, duration.seconds * 1000))
        guard video, let track = try? await asset.loadTracks(withMediaType: .video).first,
              let loaded = try? await track.load(.naturalSize, .preferredTransform)
        else {
            return FfiMediaInfo(durationMs: ms, width: nil, height: nil)
        }
        let display = loaded.0.applying(loaded.1)
        return FfiMediaInfo(durationMs: ms, width: UInt32(abs(display.width)), height: UInt32(abs(display.height)))
    }
}

/// Where the app keeps its files.
enum AppPaths {
    static let root: URL = {
        let base = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
        let dir = base.appendingPathComponent("PremiereAI", isDirectory: true)
        try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        return dir
    }()

    static func dir(_ name: String) -> URL {
        let dir = root.appendingPathComponent(name, isDirectory: true)
        try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        return dir
    }

    static var projects: URL { dir("projects") }
    static var exports: URL { dir("exports") }
    static var generated: URL { dir("generated") }
    static var config: URL { root.appendingPathComponent("config.json") }
}
