package ai.premiere.app.media

import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.media.MediaMetadataRetriever
import android.net.Uri
import android.provider.OpenableColumns
import android.webkit.MimeTypeMap
import uniffi.premiere_ffi.FfiMediaInfo
import java.io.File
import java.util.UUID

/** A picked file copied into app storage, ready for `ProjectHandle.importMedia`. */
data class ImportedFile(val path: String, val info: FfiMediaInfo?)

/**
 * Copies picker results into the app's private storage (the picker grants
 * only temporary access) and reads video / audio metadata with
 * MediaMetadataRetriever. Images the Rust core cannot decode (HEIC, GIF ...)
 * are converted to JPEG first. Blocking: call from Dispatchers.IO.
 */
class MediaImporter(private val context: Context) {
    private val mediaDir = File(context.filesDir, "media").apply { mkdirs() }

    fun import(uri: Uri): ImportedFile {
        val resolver = context.contentResolver
        val mime = resolver.getType(uri) ?: ""
        val name = displayName(uri) ?: "media"
        val ext = extensionFor(name, mime)
        val base = sanitize(name.substringBeforeLast('.', name))
        val dest = File(mediaDir, "${UUID.randomUUID().toString().take(8)}-$base.$ext")
        resolver.openInputStream(uri).use { input ->
            requireNotNull(input) { "Cannot open $uri" }
            dest.outputStream().use { input.copyTo(it) }
        }
        return when {
            mime.startsWith("image/") && ext !in RUST_IMAGE_EXTENSIONS -> ImportedFile(convertToJpeg(dest), null)
            mime.startsWith("video/") || ext in VIDEO_EXTENSIONS -> ImportedFile(dest.path, probe(dest.path, video = true))
            mime.startsWith("audio/") || ext in AUDIO_EXTENSIONS -> ImportedFile(dest.path, probe(dest.path, video = false))
            else -> ImportedFile(dest.path, null)
        }
    }

    private fun displayName(uri: Uri): String? =
        context.contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { c ->
            if (c.moveToFirst()) c.getString(0) else null
        }

    private fun extensionFor(name: String, mime: String): String {
        val fromName = name.substringAfterLast('.', "").lowercase()
        if (fromName.isNotEmpty() && fromName.length <= 5) return fromName
        return MimeTypeMap.getSingleton().getExtensionFromMimeType(mime)?.lowercase()
            ?: when {
                mime.startsWith("video/") -> "mp4"
                mime.startsWith("audio/") -> "m4a"
                else -> "jpg"
            }
    }

    private fun convertToJpeg(file: File): String {
        val bitmap = BitmapFactory.decodeFile(file.path) ?: return file.path
        val jpeg = File(file.parentFile, file.nameWithoutExtension + ".jpg")
        jpeg.outputStream().use { bitmap.compress(Bitmap.CompressFormat.JPEG, 92, it) }
        bitmap.recycle()
        file.delete()
        return jpeg.path
    }

    companion object {
        private val RUST_IMAGE_EXTENSIONS = setOf("jpg", "jpeg", "png", "webp")
        private val VIDEO_EXTENSIONS = setOf("mp4", "mov", "m4v", "mkv", "webm")
        private val AUDIO_EXTENSIONS = setOf("mp3", "m4a", "aac", "wav", "flac", "ogg", "opus")

        private fun sanitize(s: String) = s.replace(Regex("[^A-Za-z0-9._-]"), "_").take(40).ifEmpty { "media" }

        /** Duration and display size (rotation applied) of a video or audio file. */
        fun probe(path: String, video: Boolean): FfiMediaInfo? {
            val r = MediaMetadataRetriever()
            return try {
                r.setDataSource(path)
                val duration = r.extractMetadata(MediaMetadataRetriever.METADATA_KEY_DURATION)?.toLongOrNull()
                var width: Int? = null
                var height: Int? = null
                if (video) {
                    width = r.extractMetadata(MediaMetadataRetriever.METADATA_KEY_VIDEO_WIDTH)?.toIntOrNull()
                    height = r.extractMetadata(MediaMetadataRetriever.METADATA_KEY_VIDEO_HEIGHT)?.toIntOrNull()
                    val rotation = r.extractMetadata(MediaMetadataRetriever.METADATA_KEY_VIDEO_ROTATION)?.toIntOrNull() ?: 0
                    if (rotation % 180 != 0) {
                        val w = width
                        width = height
                        height = w
                    }
                }
                FfiMediaInfo(duration?.toULong(), width?.toUInt(), height?.toUInt())
            } catch (e: Exception) {
                null
            } finally {
                r.release()
            }
        }
    }
}
