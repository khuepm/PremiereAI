import AVFoundation
import CoreGraphics
import Foundation
import PremiereFFI
import UIKit

/// Decodes video frames for the Rust compositor with AVAssetImageGenerator
/// (there is no FFmpeg on iOS). Installed once with `setVideoFrameProvider`.
///
/// Called from Rust worker threads: generators are cached per file behind a
/// lock. Exact-time extraction is slow but fine for preview and short exports.
final class AppleVideoFrames: VideoFrameProvider, @unchecked Sendable {
    private let lock = NSLock()
    private var generators: [String: AVAssetImageGenerator] = [:]
    private var order: [String] = []
    private let maxOpen = 4

    func frameAt(path: String, timeMs: UInt64, width: UInt32, height: UInt32) -> FfiFrame? {
        lock.lock()
        defer { lock.unlock() }
        let g = cachedGenerator(for: path)
        g.maximumSize = CGSize(width: Int(width), height: Int(height))
        let time = CMTime(value: CMTimeValue(timeMs), timescale: 1000)
        guard let image = try? g.copyCGImage(at: time, actualTime: nil) else { return nil }
        return Self.rgbaFrame(image, width: Int(width), height: Int(height))
    }

    private func cachedGenerator(for path: String) -> AVAssetImageGenerator {
        if let g = generators[path] {
            order.removeAll { $0 == path }
            order.append(path)
            return g
        }
        let g = AVAssetImageGenerator(asset: AVURLAsset(url: URL(fileURLWithPath: path)))
        g.appliesPreferredTrackTransform = true
        g.requestedTimeToleranceBefore = .zero
        g.requestedTimeToleranceAfter = .zero
        generators[path] = g
        order.append(path)
        while order.count > maxOpen {
            generators.removeValue(forKey: order.removeFirst())
        }
        return g
    }

    /// Draws `image` into an RGBA buffer of exactly `width` x `height` (aspect fill).
    static func rgbaFrame(_ image: CGImage, width: Int, height: Int) -> FfiFrame? {
        var data = Data(count: width * height * 4)
        let drawn: Bool = data.withUnsafeMutableBytes { buffer in
            guard let ctx = CGContext(
                data: buffer.baseAddress, width: width, height: height, bitsPerComponent: 8,
                bytesPerRow: width * 4, space: CGColorSpaceCreateDeviceRGB(),
                bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)
            else { return false }
            let scale = max(CGFloat(width) / CGFloat(image.width), CGFloat(height) / CGFloat(image.height))
            let w = CGFloat(image.width) * scale, h = CGFloat(image.height) * scale
            ctx.interpolationQuality = .high
            ctx.draw(image, in: CGRect(x: (CGFloat(width) - w) / 2, y: (CGFloat(height) - h) / 2, width: w, height: h))
            return true
        }
        return drawn ? FfiFrame(width: UInt32(width), height: UInt32(height), rgba: data) : nil
    }

    /// A video thumbnail for the media bin.
    static func thumbnail(path: String, maxSide: CGFloat) -> UIImage? {
        let g = AVAssetImageGenerator(asset: AVURLAsset(url: URL(fileURLWithPath: path)))
        g.appliesPreferredTrackTransform = true
        g.maximumSize = CGSize(width: maxSide, height: maxSide)
        guard let cg = try? g.copyCGImage(at: CMTime(value: 1, timescale: 1), actualTime: nil) else { return nil }
        return UIImage(cgImage: cg)
    }
}
