package ai.premiere.app

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.premiere_ffi.FfiClip
import uniffi.premiere_ffi.FfiTransitionKind
import uniffi.premiere_ffi.ProgressListener
import uniffi.premiere_ffi.ProjectHandle

data class TimelineState(
    val name: String = "",
    val clips: List<FfiClip> = emptyList(),
    val totalDurationMs: ULong = 0uL,
    val progress: Float? = null,
    val error: String? = null,
)

/**
 * Compose-facing wrapper around the Rust [ProjectHandle].
 *
 * Threading rule (docs/mobile.md): cheap accessors run on the main thread;
 * disk access and, later, render / AI director calls go through
 * `Dispatchers.IO`. The handle itself is thread-safe.
 */
class ProjectViewModel : ViewModel() {
    private var handle = ProjectHandle("Project Alpha")
    private val _state = MutableStateFlow(snapshot())
    val state: StateFlow<TimelineState> = _state.asStateFlow()

    private fun snapshot(error: String? = null, progress: Float? = null) = TimelineState(
        name = handle.name(),
        clips = handle.clips(),
        totalDurationMs = handle.durationMs(),
        progress = progress,
        error = error,
    )

    private inline fun edit(block: () -> Unit) {
        try {
            block()
            _state.value = snapshot()
        } catch (e: Exception) { // FfiException
            _state.value = snapshot(error = e.message)
        }
    }

    fun rename(name: String) = edit { handle.setName(name) }

    fun addMedia(path: String, durationMs: ULong = 3000uL) = edit {
        val asset = handle.addAssetFromPath(path)
        handle.appendClip(asset, durationMs)
    }

    fun remove(clipId: String) = edit { handle.removeClip(clipId) }

    fun move(clipId: String, toIndex: Int) = edit { handle.moveClip(clipId, toIndex.toUInt()) }

    fun setCrossfade(clipId: String, durationMs: ULong = 500uL) =
        edit { handle.setClipTransition(clipId, FfiTransitionKind.CROSSFADE, durationMs) }

    fun save(path: String) {
        val h = handle
        viewModelScope.launch {
            val listener = object : ProgressListener {
                // Called on a Rust thread; MutableStateFlow is thread-safe.
                override fun onProgress(fraction: Float, stage: String, message: String) {
                    _state.value = _state.value.copy(progress = if (fraction < 1f) fraction else null)
                }
            }
            try {
                withContext(Dispatchers.IO) { h.saveWithProgress(path, listener) }
            } catch (e: Exception) {
                _state.value = _state.value.copy(error = e.message)
            }
        }
    }

    fun load(path: String) {
        viewModelScope.launch {
            try {
                handle = withContext(Dispatchers.IO) { ProjectHandle.load(path) }
                _state.value = snapshot()
            } catch (e: Exception) {
                _state.value = _state.value.copy(error = e.message)
            }
        }
    }

    // EXTENSION POINT (engine / ai): render(...) and direct(brief) will be exposed on
    // ProjectHandle with a ProgressListener; call them from Dispatchers.IO like save().

    override fun onCleared() {
        handle.close()
    }
}
