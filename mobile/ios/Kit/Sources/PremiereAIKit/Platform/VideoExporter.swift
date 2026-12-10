import AVFoundation
import CoreVideo
import Foundation
import PremiereFFI

struct ExportResult: Sendable {
    let url: URL
    let frames: UInt64
    let audioNote: String?
}

enum ExportError: LocalizedError {
    case writer(String)

    var errorDescription: String? {
        switch self {
        case let .writer(message): return message
        }
    }
}

/// Encodes an `ExportSession` to H.264 MP4 with AVAssetWriter.
///
/// Rust renders each frame as NV12 (BT.709 limited range), which is copied
/// into the adaptor's pixel buffers. The project music is not mixed by the
/// Rust engine on iOS (decoding audio needs FFmpeg); AVFoundation mixes the
/// original music files instead (volume, fades, looping) and the result is
/// encoded to AAC. Both inputs are fed with `requestMediaDataWhenReady` so the
/// writer can interleave them.
final class VideoExporter: @unchecked Sendable {
    private let session: ExportSession
    private let url: URL
    private let onProgress: @Sendable (Double) -> Void
    private let isCancelled: @Sendable () -> Bool

    init(session: ExportSession, url: URL,
         onProgress: @escaping @Sendable (Double) -> Void,
         isCancelled: @escaping @Sendable () -> Bool) {
        self.session = session
        self.url = url
        self.onProgress = onProgress
        self.isCancelled = isCancelled
    }

    func run() async throws -> ExportResult {
        try? FileManager.default.removeItem(at: url)
        let width = Int(session.width()), height = Int(session.height())
        let fps = Int(session.fps())
        let frames = session.frameCount()

        let writer = try AVAssetWriter(outputURL: url, fileType: .mp4)
        let bitrate = max(2_000_000, width * height * fps / 8)
        let videoInput = AVAssetWriterInput(mediaType: .video, outputSettings: [
            AVVideoCodecKey: AVVideoCodecType.h264,
            AVVideoWidthKey: width,
            AVVideoHeightKey: height,
            AVVideoColorPropertiesKey: [
                AVVideoColorPrimariesKey: AVVideoColorPrimaries_ITU_R_709_2,
                AVVideoTransferFunctionKey: AVVideoTransferFunction_ITU_R_709_2,
                AVVideoYCbCrMatrixKey: AVVideoYCbCrMatrix_ITU_R_709_2,
            ],
            AVVideoCompressionPropertiesKey: [
                AVVideoAverageBitRateKey: bitrate,
                AVVideoExpectedSourceFrameRateKey: fps,
                AVVideoMaxKeyFrameIntervalKey: fps * 2,
            ],
        ])
        videoInput.expectsMediaDataInRealTime = false
        let adaptor = AVAssetWriterInputPixelBufferAdaptor(assetWriterInput: videoInput, sourcePixelBufferAttributes: [
            kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange,
            kCVPixelBufferWidthKey as String: width,
            kCVPixelBufferHeightKey as String: height,
        ])
        guard writer.canAdd(videoInput) else { throw ExportError.writer("The video encoder rejected \(width)x\(height)") }
        writer.add(videoInput)

        let (audio, audioNote) = await MusicMix.make(tracks: session.musicTracks(), durationMs: session.durationMs())
        var audioInput: AVAssetWriterInput?
        if let audio {
            let input = AVAssetWriterInput(mediaType: .audio, outputSettings: [
                AVFormatIDKey: kAudioFormatMPEG4AAC,
                AVSampleRateKey: 44_100,
                AVNumberOfChannelsKey: 2,
                AVEncoderBitRateKey: 160_000,
            ])
            input.expectsMediaDataInRealTime = false
            if writer.canAdd(input) {
                writer.add(input)
                audioInput = input
            }
        }

        guard writer.startWriting() else {
            throw ExportError.writer(writer.error?.localizedDescription ?? "Could not start the writer")
        }
        writer.startSession(atSourceTime: .zero)
        if let audio, audioInput != nil, !audio.reader.startReading() {
            audioInput?.markAsFinished()
            audioInput = nil
        }

        // Both inputs must be fed at the same time: the writer stops asking for
        // video when audio falls behind, and the other way round.
        let audioFeed: (input: AVAssetWriterInput, output: AVAssetReaderOutput)?
        if let audio, let audioInput { audioFeed = (audioInput, audio.output) } else { audioFeed = nil }
        async let videoError = feedVideo(input: videoInput, adaptor: adaptor, frames: frames, width: width, height: height)
        async let audioDone: Void = feedAudio(audioFeed)
        let failure = await videoError
        // On failure the video input is already finished, so the audio input
        // becomes ready again and sees the cancelled reader run dry.
        if failure != nil { audio?.reader.cancelReading() }
        await audioDone

        if let failure {
            writer.cancelWriting()
            try? FileManager.default.removeItem(at: url)
            throw failure
        }
        await writer.finishWriting()
        guard writer.status == .completed else {
            try? FileManager.default.removeItem(at: url)
            throw ExportError.writer(writer.error?.localizedDescription ?? "Encoding failed")
        }
        return ExportResult(url: url, frames: frames, audioNote: audioNote)
    }

    /// Renders and appends every frame; returns the error that stopped it, if any.
    private func feedVideo(input: AVAssetWriterInput, adaptor: AVAssetWriterInputPixelBufferAdaptor,
                           frames: UInt64, width: Int, height: Int) async -> Error? {
        let queue = DispatchQueue(label: "premiere.export.video")
        let state = FeedState()
        return await withCheckedContinuation { (continuation: CheckedContinuation<Error?, Never>) in
            input.requestMediaDataWhenReady(on: queue) {
                guard !state.done else { return }
                func finish(_ error: Error?) {
                    state.done = true
                    input.markAsFinished()
                    continuation.resume(returning: error)
                }
                while input.isReadyForMoreMediaData {
                    if self.isCancelled() { return finish(CancellationError()) }
                    if state.index >= frames { return finish(nil) }
                    do {
                        try self.append(index: state.index, adaptor: adaptor, width: width, height: height)
                    } catch {
                        return finish(error)
                    }
                    state.index += 1
                    self.onProgress(Double(state.index) / Double(max(frames, 1)))
                }
            }
        }
    }

    private func append(index: UInt64, adaptor: AVAssetWriterInputPixelBufferAdaptor, width: Int, height: Int) throws {
        let nv12 = try session.renderFrameAs(index: index, format: .nv12)
        let chromaWidth = (width + 1) / 2, chromaHeight = (height + 1) / 2
        let lumaBytes = width * height
        guard nv12.count == lumaBytes + chromaWidth * 2 * chromaHeight else {
            throw ExportError.writer("Frame \(index) has an unexpected size")
        }
        guard let pool = adaptor.pixelBufferPool else { throw ExportError.writer("The encoder has no buffer pool") }
        var buffer: CVPixelBuffer?
        CVPixelBufferPoolCreatePixelBuffer(nil, pool, &buffer)
        guard let buffer else { throw ExportError.writer("Out of pixel buffers") }

        CVPixelBufferLockBaseAddress(buffer, [])
        nv12.withUnsafeBytes { (src: UnsafeRawBufferPointer) in
            guard let base = src.baseAddress else { return }
            let planes: [(offset: Int, rowBytes: Int, rows: Int)] = [
                (0, width, height),
                (lumaBytes, chromaWidth * 2, chromaHeight),
            ]
            for (plane, layout) in planes.enumerated() {
                guard let dst = CVPixelBufferGetBaseAddressOfPlane(buffer, plane) else { continue }
                let stride = CVPixelBufferGetBytesPerRowOfPlane(buffer, plane)
                let rows = min(layout.rows, CVPixelBufferGetHeightOfPlane(buffer, plane))
                let count = min(layout.rowBytes, stride)
                for row in 0..<rows {
                    memcpy(dst + row * stride, base + layout.offset + row * layout.rowBytes, count)
                }
            }
        }
        CVPixelBufferUnlockBaseAddress(buffer, [])

        let time = CMTime(value: CMTimeValue(session.frameTimeUs(index: index)), timescale: 1_000_000)
        guard adaptor.append(buffer, withPresentationTime: time) else {
            throw ExportError.writer("Could not encode frame \(index)")
        }
    }

    /// Copies the mixed music into the writer until the reader runs dry.
    private func feedAudio(_ feed: (input: AVAssetWriterInput, output: AVAssetReaderOutput)?) async {
        guard let feed else { return }
        let input = feed.input, output = feed.output
        let queue = DispatchQueue(label: "premiere.export.audio")
        let state = FeedState()
        await withCheckedContinuation { (continuation: CheckedContinuation<Void, Never>) in
            input.requestMediaDataWhenReady(on: queue) {
                guard !state.done else { return }
                while input.isReadyForMoreMediaData {
                    guard let sample = output.copyNextSampleBuffer(), input.append(sample) else {
                        state.done = true
                        input.markAsFinished()
                        continuation.resume()
                        return
                    }
                }
            }
        }
    }
}

/// Mutable state of one `requestMediaDataWhenReady` loop (only touched on its queue).
private final class FeedState: @unchecked Sendable {
    var index: UInt64 = 0
    var done = false
}

/// The project music as an AVFoundation composition read back as PCM.
struct MusicMix {
    let reader: AVAssetReader
    let output: AVAssetReaderAudioMixOutput

    /// Builds the mix; returns nil with a note when there is nothing to mix.
    static func make(tracks: [FfiMusicTrack], durationMs: UInt64) async -> (MusicMix?, String?) {
        guard !tracks.isEmpty, durationMs > 0 else { return (nil, nil) }
        let composition = AVMutableComposition()
        var params: [AVMutableAudioMixInputParameters] = []
        var compositionTracks: [AVMutableCompositionTrack] = []
        var skipped: [String] = []
        let ms = { (value: UInt64) in CMTime(value: CMTimeValue(value), timescale: 1000) }

        for track in tracks {
            let name = URL(fileURLWithPath: track.path).lastPathComponent
            let asset = AVURLAsset(url: URL(fileURLWithPath: track.path))
            guard let source = try? await asset.loadTracks(withMediaType: .audio).first,
                  let assetDuration = try? await asset.load(.duration),
                  let target = composition.addMutableTrack(withMediaType: .audio, preferredTrackID: kCMPersistentTrackID_Invalid)
            else {
                skipped.append(name)
                continue
            }
            let available = UInt64(max(0, assetDuration.seconds * 1000)).subtractingClamped(track.sourceInMs)
            let segment = min(track.durationMs ?? available, available)
            guard segment > 0, track.startMs < durationMs else {
                skipped.append(name)
                continue
            }
            var at = track.startMs
            do {
                repeat {
                    let length = min(segment, durationMs - at)
                    try target.insertTimeRange(
                        CMTimeRange(start: ms(track.sourceInMs), duration: ms(length)), of: source, at: ms(at))
                    at += length
                } while track.looped && at < durationMs
            } catch {
                composition.removeTrack(target)
                skipped.append(name)
                continue
            }
            let p = AVMutableAudioMixInputParameters(track: target)
            let volume = max(0, track.volume)
            p.setVolume(volume, at: .zero)
            if track.fadeInMs > 0 {
                p.setVolumeRamp(fromStartVolume: 0, toEndVolume: volume,
                                timeRange: CMTimeRange(start: ms(track.startMs), duration: ms(track.fadeInMs)))
            }
            if track.fadeOutMs > 0, at > track.fadeOutMs {
                p.setVolumeRamp(fromStartVolume: volume, toEndVolume: 0,
                                timeRange: CMTimeRange(start: ms(at - track.fadeOutMs), duration: ms(track.fadeOutMs)))
            }
            params.append(p)
            compositionTracks.append(target)
        }

        let skippedNote = skipped.isEmpty ? nil : "Music skipped (unreadable): \(skipped.joined(separator: ", "))"
        guard !compositionTracks.isEmpty, let reader = try? AVAssetReader(asset: composition) else {
            return (nil, skippedNote)
        }
        let output = AVAssetReaderAudioMixOutput(audioTracks: compositionTracks, audioSettings: [
            AVFormatIDKey: kAudioFormatLinearPCM,
            AVSampleRateKey: 44_100,
            AVNumberOfChannelsKey: 2,
            AVLinearPCMBitDepthKey: 16,
            AVLinearPCMIsFloatKey: false,
            AVLinearPCMIsBigEndianKey: false,
            AVLinearPCMIsNonInterleaved: false,
        ])
        let mix = AVMutableAudioMix()
        mix.inputParameters = params
        output.audioMix = mix
        reader.timeRange = CMTimeRange(start: .zero, duration: ms(durationMs))
        guard reader.canAdd(output) else { return (nil, skippedNote) }
        reader.add(output)
        let note = ["Music mixed by AVFoundation; the original audio of video clips is not included.", skippedNote]
            .compactMap { $0 }.joined(separator: " ")
        return (MusicMix(reader: reader, output: output), note)
    }
}

private extension UInt64 {
    func subtractingClamped(_ other: UInt64) -> UInt64 { self > other ? self - other : 0 }
}
