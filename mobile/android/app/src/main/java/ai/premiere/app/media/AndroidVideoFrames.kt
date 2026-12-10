package ai.premiere.app.media

import android.graphics.Bitmap
import android.media.MediaMetadataRetriever
import android.os.Build
import uniffi.premiere_ffi.FfiFrame
import uniffi.premiere_ffi.VideoFrameProvider
import java.nio.ByteBuffer

/**
 * Decodes video frames for the Rust compositor (there is no FFmpeg on the
 * phone). Installed once with `setVideoFrameProvider(...)`.
 *
 * MediaMetadataRetriever is not thread-safe and expensive to open, so one
 * retriever per file is kept and every call is serialised. Exact-frame
 * seeks (OPTION_CLOSEST) are slow, which is acceptable for the preview and
 * for export of short videos.
 */
class AndroidVideoFrames : VideoFrameProvider {
    private val retrievers = LinkedHashMap<String, MediaMetadataRetriever>()

    override fun frameAt(path: String, timeMs: ULong, width: UInt, height: UInt): FfiFrame? = synchronized(this) {
        try {
            val r = retriever(path)
            val us = timeMs.toLong() * 1000
            val w = width.toInt()
            val h = height.toInt()
            val raw = if (Build.VERSION.SDK_INT >= 27) {
                r.getScaledFrameAtTime(us, MediaMetadataRetriever.OPTION_CLOSEST, w, h)
            } else {
                r.getFrameAtTime(us, MediaMetadataRetriever.OPTION_CLOSEST)
            } ?: return@synchronized null
            toFrame(raw, w, h)
        } catch (e: Exception) {
            null
        }
    }

    private fun retriever(path: String): MediaMetadataRetriever {
        retrievers.remove(path)?.let { retrievers[path] = it; return it }
        val r = MediaMetadataRetriever().apply { setDataSource(path) }
        retrievers[path] = r
        while (retrievers.size > MAX_OPEN) {
            val oldest = retrievers.keys.first()
            retrievers.remove(oldest)?.release()
        }
        return r
    }

    fun release() = synchronized(this) {
        retrievers.values.forEach { it.release() }
        retrievers.clear()
    }

    companion object {
        private const val MAX_OPEN = 4

        /** RGBA bytes of `bitmap` scaled to exactly `w`x`h` (recycles the input). */
        fun toFrame(bitmap: Bitmap, w: Int, h: Int): FfiFrame {
            var b = bitmap
            if (b.config != Bitmap.Config.ARGB_8888) {
                val copy = b.copy(Bitmap.Config.ARGB_8888, false)
                b.recycle()
                b = copy
            }
            if (b.width != w || b.height != h) {
                val scaled = Bitmap.createScaledBitmap(b, w, h, true)
                if (scaled !== b) b.recycle()
                b = scaled
            }
            // ARGB_8888 is stored as R, G, B, A bytes: exactly what Rust expects.
            val bytes = ByteArray(w * h * 4)
            b.copyPixelsToBuffer(ByteBuffer.wrap(bytes))
            b.recycle()
            return FfiFrame(w.toUInt(), h.toUInt(), bytes)
        }

        /** A video thumbnail fitted within `maxSide`, for the media bin. */
        fun thumbnail(path: String, maxSide: Int): Bitmap? {
            val r = MediaMetadataRetriever()
            return try {
                r.setDataSource(path)
                val frame = r.getFrameAtTime(1_000_000, MediaMetadataRetriever.OPTION_CLOSEST_SYNC) ?: return null
                val scale = maxSide.toFloat() / maxOf(frame.width, frame.height)
                if (scale >= 1f) frame else Bitmap.createScaledBitmap(
                    frame,
                    (frame.width * scale).toInt().coerceAtLeast(1),
                    (frame.height * scale).toInt().coerceAtLeast(1),
                    true,
                )
            } catch (e: Exception) {
                null
            } finally {
                r.release()
            }
        }
    }
}

/** An RGBA frame from Rust as an Android bitmap. */
fun FfiFrame.toBitmap(): Bitmap {
    val bitmap = Bitmap.createBitmap(width.toInt(), height.toInt(), Bitmap.Config.ARGB_8888)
    bitmap.copyPixelsFromBuffer(ByteBuffer.wrap(rgba))
    return bitmap
}
