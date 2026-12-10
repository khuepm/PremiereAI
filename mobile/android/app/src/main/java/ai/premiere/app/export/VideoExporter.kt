package ai.premiere.app.export

import android.media.Image
import android.media.MediaCodec
import android.media.MediaCodecInfo
import android.media.MediaExtractor
import android.media.MediaFormat
import android.media.MediaMuxer
import android.os.Build
import uniffi.premiere_ffi.ExportSession
import uniffi.premiere_ffi.FfiMusicTrack
import uniffi.premiere_ffi.FfiPixelFormat
import java.io.File
import java.nio.ByteBuffer
import java.util.concurrent.CancellationException

/** What an export produced, for the Export screen. */
data class ExportResult(val file: File, val frames: Long, val musicNote: String?)

/**
 * Encodes the frames the Rust compositor renders (ExportSession) to H.264
 * with MediaCodec and writes an MP4 with MediaMuxer.
 *
 * Audio: the Rust audio mix needs FFmpeg, which the phone build does not
 * have. The first music track is muxed as-is when it is AAC (.m4a / .aac
 * in MP4); volume, fades and looping are not applied. Other formats
 * (MP3, WAV ...) are left out and reported in [ExportResult.musicNote].
 *
 * Blocking: run on Dispatchers.Default / IO.
 */
class VideoExporter(
    private val session: ExportSession,
    private val output: File,
    private val onProgress: (Float) -> Unit,
    private val isCancelled: () -> Boolean,
) {
    private val width = session.width().toInt()
    private val height = session.height().toInt()
    private val fps = session.fps().toInt()
    private val frames = session.frameCount().toLong()
    private val info = MediaCodec.BufferInfo()

    private lateinit var codec: MediaCodec
    private lateinit var muxer: MediaMuxer
    private var videoTrack = -1
    private var audio: AudioSource? = null
    private var muxerStarted = false

    fun run(): ExportResult {
        output.parentFile?.mkdirs()
        output.delete()
        val music = session.musicTracks().firstOrNull()
        var musicNote: String? = null
        audio = music?.let { track ->
            AudioSource.open(track).also { if (it == null) musicNote = "Music not included: only AAC (.m4a) music can be muxed on Android" }
        }
        if (audio != null && (music!!.volume != 1f || music.fadeInMs > 0uL || music.fadeOutMs > 0uL || music.looped)) {
            musicNote = "Music muxed as-is: volume, fades and looping are not applied on Android"
        }

        codec = MediaCodec.createEncoderByType(MediaFormat.MIMETYPE_VIDEO_AVC)
        muxer = MediaMuxer(output.path, MediaMuxer.OutputFormat.MUXER_OUTPUT_MPEG_4)
        var ok = false
        try {
            codec.configure(videoFormat(), null, null, MediaCodec.CONFIGURE_FLAG_ENCODE)
            codec.start()
            var index = 0L
            while (index < frames) {
                if (isCancelled()) throw CancellationException("Export cancelled")
                val input = codec.dequeueInputBuffer(TIMEOUT_US)
                if (input >= 0) {
                    val yuv = session.renderFrameAs(index.toULong(), FfiPixelFormat.I420)
                    val image = codec.getInputImage(input) ?: error("encoder has no input image")
                    writeI420(image, yuv)
                    val pts = session.frameTimeUs(index.toULong()).toLong()
                    codec.queueInputBuffer(input, 0, width * height * 3 / 2, pts, 0)
                    index++
                    onProgress(index.toFloat() / frames * 0.97f)
                }
                drain(endOfStream = false)
            }
            while (true) {
                val input = codec.dequeueInputBuffer(TIMEOUT_US)
                if (input >= 0) {
                    codec.queueInputBuffer(input, 0, 0, session.frameTimeUs(frames.toULong()).toLong(), MediaCodec.BUFFER_FLAG_END_OF_STREAM)
                    break
                }
                drain(endOfStream = false)
            }
            drain(endOfStream = true)
            audio?.let { a ->
                if (muxerStarted) a.writeTo(muxer, session.durationMs().toLong() * 1000)
            }
            onProgress(1f)
            ok = true
        } finally {
            runCatching { codec.stop() }
            codec.release()
            if (muxerStarted) runCatching { muxer.stop() }
            muxer.release()
            audio?.release()
            if (!ok) output.delete()
        }
        return ExportResult(output, frames, musicNote)
    }

    private fun videoFormat(): MediaFormat =
        MediaFormat.createVideoFormat(MediaFormat.MIMETYPE_VIDEO_AVC, width, height).apply {
            setInteger(MediaFormat.KEY_COLOR_FORMAT, MediaCodecInfo.CodecCapabilities.COLOR_FormatYUV420Flexible)
            setInteger(MediaFormat.KEY_BIT_RATE, bitrate())
            setInteger(MediaFormat.KEY_FRAME_RATE, fps)
            setInteger(MediaFormat.KEY_I_FRAME_INTERVAL, 1)
            if (Build.VERSION.SDK_INT >= 24) {
                // Rust converts with BT.709, limited range.
                setInteger(MediaFormat.KEY_COLOR_STANDARD, MediaFormat.COLOR_STANDARD_BT709)
                setInteger(MediaFormat.KEY_COLOR_RANGE, MediaFormat.COLOR_RANGE_LIMITED)
                setInteger(MediaFormat.KEY_COLOR_TRANSFER, MediaFormat.COLOR_TRANSFER_SDR_VIDEO)
            }
        }

    /** About 0.1 bit per pixel per frame, clamped to 2..40 Mbit/s. */
    private fun bitrate(): Int = (width.toLong() * height * fps / 10).coerceIn(2_000_000, 40_000_000).toInt()

    private fun drain(endOfStream: Boolean) {
        while (true) {
            val out = codec.dequeueOutputBuffer(info, if (endOfStream) TIMEOUT_US else 0)
            when {
                out == MediaCodec.INFO_TRY_AGAIN_LATER -> if (!endOfStream) return
                out == MediaCodec.INFO_OUTPUT_FORMAT_CHANGED -> {
                    check(!muxerStarted) { "encoder format changed twice" }
                    videoTrack = muxer.addTrack(codec.outputFormat)
                    audio?.let { it.track = muxer.addTrack(it.format) }
                    muxer.start()
                    muxerStarted = true
                }
                out >= 0 -> {
                    val buf = codec.getOutputBuffer(out) ?: error("no output buffer")
                    val config = info.flags and MediaCodec.BUFFER_FLAG_CODEC_CONFIG != 0
                    if (!config && info.size > 0 && muxerStarted) {
                        buf.position(info.offset)
                        buf.limit(info.offset + info.size)
                        muxer.writeSampleData(videoTrack, buf, info)
                    }
                    codec.releaseOutputBuffer(out, false)
                    if (info.flags and MediaCodec.BUFFER_FLAG_END_OF_STREAM != 0) return
                }
            }
        }
    }

    /** Copies an I420 frame (Y, U, V planes) into the codec's input image, honouring its strides. */
    private fun writeI420(image: Image, yuv: ByteArray) {
        val planes = image.planes
        val chromaW = (width + 1) / 2
        val chromaH = (height + 1) / 2
        writePlane(planes[0], yuv, 0, width, height)
        writePlane(planes[1], yuv, width * height, chromaW, chromaH)
        writePlane(planes[2], yuv, width * height + chromaW * chromaH, chromaW, chromaH)
    }

    private fun writePlane(plane: Image.Plane, src: ByteArray, offset: Int, w: Int, h: Int) {
        val buf: ByteBuffer = plane.buffer
        val rowStride = plane.rowStride
        val pixelStride = plane.pixelStride
        if (pixelStride == 1) {
            if (rowStride == w) {
                buf.position(0)
                buf.put(src, offset, w * h)
            } else {
                for (y in 0 until h) {
                    buf.position(y * rowStride)
                    buf.put(src, offset + y * w, w)
                }
            }
        } else {
            // Semi-planar layouts: U and V share one interleaved buffer.
            for (y in 0 until h) {
                val row = y * rowStride
                val srcRow = offset + y * w
                for (x in 0 until w) buf.put(row + x * pixelStride, src[srcRow + x])
            }
        }
    }

    /** An AAC track copied from the music file without re-encoding. */
    private class AudioSource(
        private val extractor: MediaExtractor,
        val format: MediaFormat,
        private val music: FfiMusicTrack,
    ) {
        var track = -1

        fun writeTo(muxer: MediaMuxer, videoUs: Long) {
            if (track < 0) return
            val startUs = music.startMs.toLong() * 1000
            val sourceInUs = music.sourceInMs.toLong() * 1000
            val endUs = music.durationMs?.let { minOf(videoUs, startUs + it.toLong() * 1000) } ?: videoUs
            extractor.seekTo(sourceInUs, MediaExtractor.SEEK_TO_CLOSEST_SYNC)
            val buf = ByteBuffer.allocate(1 shl 20)
            val info = MediaCodec.BufferInfo()
            while (true) {
                val size = extractor.readSampleData(buf, 0)
                if (size < 0) break
                val pts = extractor.sampleTime - sourceInUs + startUs
                if (pts >= endUs) break
                if (pts >= startUs) {
                    info.set(0, size, pts, extractor.sampleFlags and MediaCodec.BUFFER_FLAG_KEY_FRAME)
                    muxer.writeSampleData(track, buf, info)
                }
                extractor.advance()
            }
        }

        fun release() = extractor.release()

        companion object {
            fun open(music: FfiMusicTrack): AudioSource? {
                val extractor = MediaExtractor()
                try {
                    extractor.setDataSource(music.path)
                    for (i in 0 until extractor.trackCount) {
                        val format = extractor.getTrackFormat(i)
                        if (format.getString(MediaFormat.KEY_MIME) == MediaFormat.MIMETYPE_AUDIO_AAC) {
                            extractor.selectTrack(i)
                            return AudioSource(extractor, format, music)
                        }
                    }
                } catch (e: Exception) {
                    // Unreadable file: export video only.
                }
                extractor.release()
                return null
            }
        }
    }

    companion object {
        private const val TIMEOUT_US = 10_000L
    }
}
