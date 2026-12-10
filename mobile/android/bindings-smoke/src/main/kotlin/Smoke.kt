// JVM smoke test of the generated bindings against the host libpremiere_ffi (see build.gradle.kts).
import uniffi.premiere_ffi.*
import java.awt.image.BufferedImage
import java.io.File
import java.nio.file.Files
import javax.imageio.ImageIO

class GreenFrames : VideoFrameProvider {
    var calls = 0
    override fun frameAt(path: String, timeMs: ULong, width: UInt, height: UInt): FfiFrame? {
        calls++
        val n = (width * height).toInt()
        val bytes = ByteArray(n * 4)
        for (i in 0 until n) { bytes[i * 4 + 1] = 255.toByte(); bytes[i * 4 + 3] = 255.toByte() }
        return FfiFrame(width, height, bytes)
    }
}

fun check(cond: Boolean, msg: String) { if (!cond) error("FAILED: $msg") else println("ok: $msg") }

fun main() {
    val dir = Files.createTempDirectory("smoke").toFile()
    println(coreVersion())
    for (i in 0 until 3) {
        val img = BufferedImage(320, 180, BufferedImage.TYPE_INT_RGB)
        val g = img.createGraphics(); g.color = java.awt.Color(40 * i, 120, 200); g.fillRect(0, 0, 320, 180); g.dispose()
        ImageIO.write(img, "png", File(dir, "p$i.png"))
    }
    File(dir, "clip.mp4").writeText("fake")

    val store = ConfigStore.open(File(dir, "cfg/config.json").path)
    val cfg = store.get().copy(creativity = 0.8f)
    store.set(cfg)
    check(ConfigStore.open(store.path()).get().creativity == 0.8f, "config round trip")
    try {
        store.set(cfg.copy(jevEnabled = true, jevEndpoint = "nope"))
        error("expected exception")
    } catch (e: FfiException.Invalid) { check(true, "invalid jev url -> FfiException.Invalid: ${e.message}") }

    val frames = GreenFrames()
    setVideoFrameProvider(frames)

    val h = ProjectHandle("Smoke")
    h.setAspect(FfiAspectRatio.PORTRAIT9X16)
    for (i in 0 until 3) h.importMedia(File(dir, "p$i.png").path, null)
    val v = h.importMedia(File(dir, "clip.mp4").path, FfiMediaInfo(5000uL, 640u, 360u))
    check(v.kind == FfiMediaKind.VIDEO && v.width == 640u, "video import with platform info")
    try { h.importMedia("/missing.png", null); error("expected") } catch (e: FfiException.Io) { check(true, "missing file -> FfiException.Io") }

    val stages = mutableListOf<String>()
    val listener = object : ProgressListener {
        override fun onProgress(fraction: Float, stage: String, message: String) { stages += "$stage ${"%.2f".format(fraction)} $message" }
    }
    val r = h.aiDraft(defaultConfig(), 8000uL, listener, CancelHandle())
    println(stages.joinToString("\n  ", "  "))
    check(r.clipCount > 0u && h.clips().size == r.clipCount.toInt(), "AI draft offline: ${r.clipCount} clips, ${r.durationMs} ms, ${r.decisions.size} decisions")

    val cancel = CancelHandle(); cancel.cancel()
    try { h.aiDraft(defaultConfig(), null, listener, cancel); error("expected") } catch (e: FfiException.Cancelled) { check(true, "cancelled draft") }

    val size = h.frameSize(180u)
    val f = h.renderFrame(500uL, size.width, size.height)
    check(f.width == 180u && f.height == 320u && f.rgba.size == 180 * 320 * 4, "renderFrame ${f.width}x${f.height}")

    val p = h.runPrompt(defaultConfig(), null, "make it black and white")
    check(p.log.isNotEmpty() && h.clips().all { it.filterNames.contains("color_grade") }, "prompt: ${p.log.first()}")
    val rd = h.runPrompt(defaultConfig(), null, "redraft as a fast party video")
    check(rd.pending.first() is FfiPendingAction.Redraft, "pending redraft")

    // Put the video on the timeline and render through the Kotlin provider.
    val vc = h.appendClip(v.id, 2000uL)
    h.setClipMotionPreset(vc, "static")
    val vt = h.clips().first { it.id == vc }
    h.renderFrame(vt.startMs + 1000uL, 90u, 160u)
    check(frames.calls > 0, "VideoFrameProvider called from Rust (${frames.calls} calls)")

    val s = h.startExport(FfiExportSettings(FfiAspectRatio.PORTRAIT9X16, FfiResolution.HD720, 10u))
    var bytes = 0L
    for (i in 0uL until s.frameCount()) bytes += s.renderFrameAs(i, FfiPixelFormat.I420).size
    check(bytes == s.frameCount().toLong() * 720 * 1280 * 3 / 2, "export session: ${s.frameCount()} I420 frames ${s.width()}x${s.height()}")
    s.close()

    h.save(File(dir, "projects/${h.id()}.premiere").also { it.parentFile.mkdirs() }.path)
    val list = listProjects(File(dir, "projects").path)
    check(list.size == 1 && list[0].name == "Smoke", "listProjects")
    val thumb = imageThumbnail(File(dir, "p0.png").path, 64u)
    check(thumb.width == 64u && thumb.height == 36u, "imageThumbnail")
    check(motionPresets().contains("push_in"), "motionPresets")
    clearVideoFrameProvider()
    h.close()
    println("ALL OK")
}
