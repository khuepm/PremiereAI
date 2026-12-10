package ai.premiere.app

import ai.premiere.app.export.VideoExporter
import ai.premiere.app.media.AndroidVideoFrames
import ai.premiere.app.media.MediaImporter
import ai.premiere.app.media.toBitmap
import android.app.Application
import android.content.ContentValues
import android.graphics.Bitmap
import android.net.Uri
import android.os.Build
import android.os.Environment
import android.os.SystemClock
import android.provider.MediaStore
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.premiere_ffi.CancelHandle
import uniffi.premiere_ffi.ConfigStore
import uniffi.premiere_ffi.FfiAspectRatio
import uniffi.premiere_ffi.FfiAsset
import uniffi.premiere_ffi.FfiAudioClip
import uniffi.premiere_ffi.FfiClip
import uniffi.premiere_ffi.FfiConfig
import uniffi.premiere_ffi.FfiDecision
import uniffi.premiere_ffi.FfiException
import uniffi.premiere_ffi.FfiExportSettings
import uniffi.premiere_ffi.FfiMediaKind
import uniffi.premiere_ffi.FfiPendingAction
import uniffi.premiere_ffi.FfiProjectSummary
import uniffi.premiere_ffi.FfiResolution
import uniffi.premiere_ffi.FfiTransitionKind
import uniffi.premiere_ffi.ProgressListener
import uniffi.premiere_ffi.ProjectHandle
import uniffi.premiere_ffi.imageThumbnail
import uniffi.premiere_ffi.listProjects
import uniffi.premiere_ffi.setVideoFrameProvider
import java.io.File
import java.util.concurrent.CancellationException
import java.util.concurrent.atomic.AtomicBoolean

enum class Screen { Ingest, Processing, Editor, Export, Settings }

/** A long running job shown with a progress bar and a log. */
data class JobState(
    val title: String,
    val fraction: Float = 0f,
    val stage: String = "",
    val message: String = "",
    val log: List<String> = emptyList(),
    val error: String? = null,
    val finished: Boolean = false,
) {
    val running get() = !finished
}

data class UiState(
    val screen: Screen = Screen.Ingest,
    val projectId: String = "",
    val projectName: String = "",
    val brief: String = "",
    val aspect: FfiAspectRatio = FfiAspectRatio.PORTRAIT9X16,
    val assets: List<FfiAsset> = emptyList(),
    val clips: List<FfiClip> = emptyList(),
    val music: List<FfiAudioClip> = emptyList(),
    val durationMs: Long = 0,
    val selectedClipId: String? = null,
    val playheadMs: Long = 0,
    val playing: Boolean = false,
    val preview: Bitmap? = null,
    val importing: Int = 0,
    val notice: String? = null,
    val draft: JobState? = null,
    val decisions: List<FfiDecision> = emptyList(),
    val activity: List<String> = emptyList(),
    val promptBusy: Boolean = false,
    val export: JobState? = null,
    val exportFile: String? = null,
    val exportSettings: FfiExportSettings = FfiExportSettings(FfiAspectRatio.PORTRAIT9X16, FfiResolution.HD1080, 30u),
    val config: FfiConfig,
    val hasLlmKey: Boolean = false,
    val projects: List<FfiProjectSummary> = emptyList(),
) {
    val selectedClip get() = clips.firstOrNull { it.id == selectedClipId }
    val visualAssets get() = assets.filter { it.kind != FfiMediaKind.AUDIO }
}

/**
 * Owns the Rust [ProjectHandle] and turns its blocking calls into UI state.
 *
 * Threading (docs/mobile.md): cheap accessors and edits run on the main
 * thread; disk, rendering, AI and export run on Dispatchers.IO / Default.
 * Rust progress callbacks arrive on Rust threads and only touch the
 * thread-safe MutableStateFlow.
 */
class PremiereViewModel(app: Application) : AndroidViewModel(app) {
    private val projectsDir = File(app.filesDir, "projects").apply { mkdirs() }
    private val exportsDir = File(app.filesDir, "exports").apply { mkdirs() }
    private val generatedDir = File(app.filesDir, "generated")
    private val configStore = ConfigStore.open(File(app.filesDir, "config.json").path)
    private val importer = MediaImporter(app)
    private val videoFrames = AndroidVideoFrames()

    private var handle: ProjectHandle
    private var draftCancel: CancelHandle? = null
    private val exportCancelled = AtomicBoolean(false)
    private var saveJob: Job? = null
    private var playJob: Job? = null
    private val previewRequests = Channel<Long>(Channel.CONFLATED)

    private val _state = MutableStateFlow(UiState(config = configStore.get(), hasLlmKey = configStore.hasLlmKey()))
    val state: StateFlow<UiState> = _state.asStateFlow()

    private val _thumbnails = MutableStateFlow<Map<String, Bitmap>>(emptyMap())
    /** Media bin thumbnails by asset id. */
    val thumbnails: StateFlow<Map<String, Bitmap>> = _thumbnails.asStateFlow()

    init {
        setVideoFrameProvider(videoFrames)
        val recent = listProjects(projectsDir.path).firstOrNull()
        handle = recent?.let { runCatching { ProjectHandle.load(it.path) }.getOrNull() }
            ?: ProjectHandle("My first edit").also { it.setAspect(FfiAspectRatio.PORTRAIT9X16) }
        refresh()
        refreshProjects()
        loadThumbnails()
        viewModelScope.launch(Dispatchers.Default) {
            for (t in previewRequests) renderPreview(t)
        }
        requestPreview()
        if (_state.value.clips.isNotEmpty()) _state.update { it.copy(screen = Screen.Editor) }
    }

    // ------------------------------------------------------------ plumbing

    private fun refresh() {
        val h = handle
        _state.update {
            it.copy(
                projectId = h.id(),
                projectName = h.name(),
                brief = h.brief(),
                aspect = h.aspect(),
                assets = h.assets(),
                clips = h.clips(),
                music = h.music(),
                durationMs = h.durationMs().toLong(),
                selectedClipId = it.selectedClipId?.takeIf { id -> h.clips().any { c -> c.id == id } },
                playheadMs = it.playheadMs.coerceAtMost(h.durationMs().toLong()),
            )
        }
    }

    private fun notice(text: String?) = _state.update { it.copy(notice = text) }

    fun dismissNotice() = notice(null)

    private fun message(e: Throwable): String = when (e) {
        is FfiException -> e.message ?: e.javaClass.simpleName
        else -> e.message ?: e.javaClass.simpleName
    }

    /** Runs a cheap edit on the main thread, then refreshes, re-renders and autosaves. */
    private inline fun edit(block: (ProjectHandle) -> Unit) {
        try {
            block(handle)
        } catch (e: FfiException) {
            notice(message(e))
        }
        refresh()
        requestPreview()
        scheduleSave()
    }

    private fun projectFile(h: ProjectHandle = handle) = File(projectsDir, "${h.id()}.premiere")

    private fun scheduleSave() {
        saveJob?.cancel()
        val h = handle
        saveJob = viewModelScope.launch(Dispatchers.IO) {
            delay(600)
            try {
                h.save(projectFile(h).path)
                withContext(Dispatchers.Main) { refreshProjects() }
            } catch (e: FfiException) {
                notice("Could not save: ${message(e)}")
            }
        }
    }

    // ------------------------------------------------------------ navigation

    fun show(screen: Screen) {
        if (screen != Screen.Editor) pause()
        _state.update { it.copy(screen = screen) }
        if (screen == Screen.Editor) requestPreview()
        if (screen == Screen.Ingest) refreshProjects()
    }

    // ------------------------------------------------------------ projects

    fun refreshProjects() {
        _state.update { it.copy(projects = listProjects(projectsDir.path)) }
    }

    fun newProject() {
        pause()
        handle.close()
        handle = ProjectHandle("Untitled edit").also { it.setAspect(FfiAspectRatio.PORTRAIT9X16) }
        _state.update { it.copy(selectedClipId = null, playheadMs = 0, activity = emptyList(), decisions = emptyList(), exportFile = null) }
        refresh()
        scheduleSave()
        requestPreview()
        show(Screen.Ingest)
    }

    fun openProject(path: String) {
        pause()
        viewModelScope.launch {
            try {
                val loaded = withContext(Dispatchers.IO) { ProjectHandle.load(path) }
                handle.close()
                handle = loaded
                _state.update { it.copy(selectedClipId = null, playheadMs = 0, activity = emptyList(), decisions = emptyList(), exportFile = null) }
                refresh()
                loadThumbnails()
                requestPreview()
                show(if (_state.value.clips.isEmpty()) Screen.Ingest else Screen.Editor)
            } catch (e: FfiException) {
                notice("Could not open: ${message(e)}")
            }
        }
    }

    fun rename(name: String) {
        handle.setName(name)
        _state.update { it.copy(projectName = name) }
        scheduleSave()
    }

    fun setBrief(brief: String) {
        handle.setBrief(brief)
        _state.update { it.copy(brief = brief) }
        scheduleSave()
    }

    fun setAspect(aspect: FfiAspectRatio) {
        edit { it.setAspect(aspect) }
        _state.update { it.copy(exportSettings = it.exportSettings.copy(aspect = aspect)) }
    }

    // ------------------------------------------------------------ media

    fun importMedia(uris: List<Uri>, asMusic: Boolean = false) {
        if (uris.isEmpty()) return
        _state.update { it.copy(importing = it.importing + uris.size) }
        val h = handle
        viewModelScope.launch {
            var added = 0
            var failed = 0
            var lastError: String? = null
            for (uri in uris) {
                try {
                    val asset = withContext(Dispatchers.IO) {
                        val file = importer.import(uri)
                        h.importMedia(file.path, file.info)
                    }
                    if (asMusic) {
                        if (asset.kind == FfiMediaKind.AUDIO) {
                            h.music().forEach { h.removeMusic(it.id) }
                            h.addMusic(asset.id)
                        } else {
                            failed++
                            lastError = "${asset.name} is not an audio file"
                        }
                    }
                    added++
                } catch (e: Exception) {
                    failed++
                    lastError = message(e)
                }
                _state.update { it.copy(importing = (it.importing - 1).coerceAtLeast(0)) }
            }
            refresh()
            loadThumbnails()
            scheduleSave()
            requestPreview()
            notice(
                when {
                    failed == 0 -> "Imported $added file(s)"
                    else -> "Imported $added, $failed failed: $lastError"
                },
            )
        }
    }

    fun removeAsset(id: String) = edit { it.removeAsset(id) }

    /** Appends an image / video to the end of the timeline by hand. */
    fun appendToTimeline(asset: FfiAsset) = edit {
        val ms = when (asset.kind) {
            FfiMediaKind.VIDEO -> (asset.durationMs ?: 3000uL).coerceIn(600uL, 15_000uL)
            else -> 3000uL
        }
        val id = it.appendClip(asset.id, ms)
        _state.update { s -> s.copy(selectedClipId = id) }
    }

    private fun loadThumbnails() {
        val assets = _state.value.assets
        viewModelScope.launch(Dispatchers.IO) {
            for (a in assets) {
                if (_thumbnails.value.containsKey(a.id)) continue
                val bitmap = when (a.kind) {
                    FfiMediaKind.IMAGE -> runCatching { imageThumbnail(a.path, 320u).toBitmap() }.getOrNull()
                    FfiMediaKind.VIDEO -> AndroidVideoFrames.thumbnail(a.path, 320)
                    FfiMediaKind.AUDIO -> null
                } ?: continue
                _thumbnails.update { it + (a.id to bitmap) }
            }
        }
    }

    // ------------------------------------------------------------ preview

    fun requestPreview(timeMs: Long = _state.value.playheadMs) {
        previewRequests.trySend(timeMs)
    }

    private fun renderPreview(timeMs: Long) {
        val h = handle
        val size = h.frameSize(PREVIEW_SHORT_SIDE)
        try {
            val bitmap = h.renderFrame(timeMs.toULong(), size.width, size.height).toBitmap()
            _state.update { it.copy(preview = bitmap) }
        } catch (e: FfiException) {
            notice("Preview: ${message(e)}")
        }
    }

    fun seek(timeMs: Long) {
        val t = timeMs.coerceIn(0, _state.value.durationMs)
        _state.update { it.copy(playheadMs = t) }
        requestPreview(t)
    }

    fun togglePlay() {
        if (_state.value.playing) {
            pause()
            return
        }
        if (_state.value.durationMs == 0L) return
        if (_state.value.playheadMs >= _state.value.durationMs) seek(0)
        _state.update { it.copy(playing = true) }
        playJob = viewModelScope.launch {
            var last = SystemClock.elapsedRealtime()
            while (isActive) {
                delay(1000L / PLAYBACK_FPS)
                val now = SystemClock.elapsedRealtime()
                val next = _state.value.playheadMs + (now - last)
                last = now
                if (next >= _state.value.durationMs) {
                    seek(_state.value.durationMs)
                    break
                }
                seek(next)
            }
            _state.update { it.copy(playing = false) }
        }
    }

    fun pause() {
        playJob?.cancel()
        playJob = null
        _state.update { it.copy(playing = false) }
    }

    // ------------------------------------------------------------ timeline

    fun selectClip(id: String?) {
        _state.update { it.copy(selectedClipId = id) }
        val clip = _state.value.clips.firstOrNull { it.id == id } ?: return
        seek(clip.startMs.toLong() + clip.durationMs.toLong() / 2)
    }

    fun setClipDuration(id: String, ms: Long) = edit { it.setClipDuration(id, ms.toULong()) }

    fun setTransition(id: String, kind: FfiTransitionKind) = edit { it.setClipTransition(id, kind, 600uL) }

    fun setMotion(id: String, preset: String) = edit { it.setClipMotionPreset(id, preset) }

    fun clearFilters(id: String) = edit { it.clearClipFilters(id) }

    fun removeClip(id: String) = edit { it.removeClip(id) }

    fun moveClip(id: String, delta: Int) = edit { h ->
        val clips = h.clips()
        val from = clips.indexOfFirst { it.id == id }
        val to = from + delta
        if (from >= 0 && to in clips.indices) h.moveClip(id, to.toUInt())
    }

    fun setMusicVolume(id: String, volume: Float) = edit { it.setMusicVolume(id, volume) }

    // ------------------------------------------------------------ AI

    private fun progressListener(apply: (UiState, Float, String, String) -> UiState) = object : ProgressListener {
        // Rust worker thread: MutableStateFlow.update is thread-safe.
        override fun onProgress(fraction: Float, stage: String, message: String) {
            _state.update { apply(it, fraction, stage, message) }
        }
    }

    fun startDraft() {
        draftCancel?.cancel()
        pause()
        val cancel = CancelHandle()
        draftCancel = cancel
        val config = _state.value.config
        val h = handle
        _state.update { it.copy(screen = Screen.Processing, draft = JobState("AI Draft"), decisions = emptyList()) }
        val listener = progressListener { s, fraction, stage, msg ->
            val job = s.draft ?: JobState("AI Draft")
            s.copy(draft = job.copy(fraction = fraction, stage = stage, message = msg, log = if (job.log.lastOrNull() == msg) job.log else job.log + msg))
        }
        viewModelScope.launch {
            try {
                val result = withContext(Dispatchers.IO) { h.aiDraft(config, null, listener, cancel) }
                _state.update {
                    it.copy(
                        draft = (it.draft ?: JobState("AI Draft")).let { j ->
                            j.copy(fraction = 1f, stage = "done", finished = true, log = j.log + result.notes)
                        },
                        decisions = result.decisions,
                        selectedClipId = null,
                        playheadMs = 0,
                    )
                }
                refresh()
                scheduleSave()
                requestPreview(0)
            } catch (e: FfiException) {
                val text = if (e is FfiException.Cancelled) "Cancelled" else message(e)
                _state.update { it.copy(draft = (it.draft ?: JobState("AI Draft")).copy(error = text, finished = true)) }
            } finally {
                if (draftCancel === cancel) draftCancel = null
                cancel.close()
            }
        }
    }

    fun cancelDraft() {
        draftCancel?.cancel()
    }

    fun runPrompt(text: String) {
        val trimmed = text.trim()
        if (trimmed.isEmpty() || _state.value.promptBusy) return
        val config = _state.value.config
        val selected = _state.value.selectedClipId
        val h = handle
        _state.update { it.copy(promptBusy = true, activity = it.activity + "You: $trimmed") }
        viewModelScope.launch {
            try {
                val result = withContext(Dispatchers.IO) { h.runPrompt(config, selected, trimmed) }
                _state.update { it.copy(activity = it.activity + result.log.map { line -> "AI: $line" }) }
                refresh()
                requestPreview()
                scheduleSave()
                for (action in result.pending) {
                    when (action) {
                        is FfiPendingAction.Redraft -> startDraft()
                        is FfiPendingAction.GenerateOverlay -> generateOverlay(action.clipId, action.prompt)
                    }
                }
            } catch (e: FfiException) {
                _state.update { it.copy(activity = it.activity + "AI: ${message(e)}") }
            } finally {
                _state.update { it.copy(promptBusy = false) }
            }
        }
    }

    private fun generateOverlay(clipId: String, prompt: String) {
        val config = _state.value.config
        val h = handle
        _state.update { it.copy(activity = it.activity + "AI: generating overlay “$prompt”…") }
        viewModelScope.launch {
            try {
                withContext(Dispatchers.IO) { h.generateOverlay(config, clipId, prompt, generatedDir.path) }
                _state.update { it.copy(activity = it.activity + "AI: overlay added") }
                refresh()
                requestPreview()
                scheduleSave()
            } catch (e: FfiException) {
                _state.update { it.copy(activity = it.activity + "AI: could not generate the overlay: ${message(e)}") }
            }
        }
    }

    // ------------------------------------------------------------ export

    fun setExportSettings(settings: FfiExportSettings) = _state.update { it.copy(exportSettings = settings) }

    fun startExport() {
        if (_state.value.export?.running == true) return
        pause()
        exportCancelled.set(false)
        val settings = _state.value.exportSettings
        val h = handle
        val name = _state.value.projectName.replace(Regex("[^A-Za-z0-9_-]"), "_").ifEmpty { "export" }
        val file = File(exportsDir, "$name-${System.currentTimeMillis() / 1000}.mp4")
        _state.update { it.copy(export = JobState("Export", message = "Preparing"), exportFile = null) }
        viewModelScope.launch {
            try {
                val result = withContext(Dispatchers.Default) {
                    h.startExport(settings).use { session ->
                        VideoExporter(
                            session,
                            file,
                            onProgress = { f ->
                                _state.update {
                                    it.copy(export = it.export?.copy(fraction = f, stage = "render", message = "Rendering ${(f * 100).toInt()}%"))
                                }
                            },
                            isCancelled = { exportCancelled.get() },
                        ).run()
                    }
                }
                val log = listOfNotNull("Exported ${result.frames} frames to ${result.file.name}", result.musicNote)
                _state.update {
                    it.copy(
                        export = it.export?.copy(fraction = 1f, stage = "done", message = "Done", finished = true, log = log),
                        exportFile = result.file.path,
                    )
                }
            } catch (e: CancellationException) {
                _state.update { it.copy(export = it.export?.copy(error = "Cancelled", finished = true)) }
            } catch (e: Exception) {
                _state.update { it.copy(export = it.export?.copy(error = message(e), finished = true)) }
            }
        }
    }

    fun cancelExport() = exportCancelled.set(true)

    /** Copies the last export into the shared Movies collection (Android 10+). */
    fun saveExportToGallery() {
        val path = _state.value.exportFile ?: return
        if (Build.VERSION.SDK_INT < 29) {
            notice("Saving to the gallery needs Android 10; use Share instead")
            return
        }
        val resolver = getApplication<Application>().contentResolver
        viewModelScope.launch(Dispatchers.IO) {
            try {
                val values = ContentValues().apply {
                    put(MediaStore.Video.Media.DISPLAY_NAME, File(path).name)
                    put(MediaStore.Video.Media.MIME_TYPE, "video/mp4")
                    put(MediaStore.Video.Media.RELATIVE_PATH, Environment.DIRECTORY_MOVIES + "/PremiereAI")
                }
                val uri = resolver.insert(MediaStore.Video.Media.EXTERNAL_CONTENT_URI, values) ?: error("MediaStore refused the file")
                resolver.openOutputStream(uri).use { out -> File(path).inputStream().use { it.copyTo(requireNotNull(out)) } }
                notice("Saved to Movies/PremiereAI")
            } catch (e: Exception) {
                notice("Could not save: ${message(e)}")
            }
        }
    }

    // ------------------------------------------------------------ settings

    fun saveConfig(config: FfiConfig) {
        try {
            configStore.set(config)
            _state.update { it.copy(config = configStore.get(), hasLlmKey = configStore.hasLlmKey(), notice = "Settings saved") }
        } catch (e: FfiException) {
            notice(message(e))
        }
    }

    override fun onCleared() {
        draftCancel?.cancel()
        exportCancelled.set(true)
        runCatching { handle.save(projectFile().path) }
        handle.close()
        videoFrames.release()
    }

    companion object {
        private const val PREVIEW_SHORT_SIDE = 360u
        private const val PLAYBACK_FPS = 15
    }
}
