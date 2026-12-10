package ai.premiere.app.ui

import ai.premiere.app.PremiereViewModel
import ai.premiere.app.UiState
import android.graphics.Bitmap
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.KeyboardArrowLeft
import androidx.compose.material.icons.automirrored.filled.KeyboardArrowRight
import androidx.compose.material.icons.filled.Delete
import androidx.compose.material.icons.filled.PlayArrow
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material.icons.filled.Star
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Slider
import androidx.compose.material3.SliderDefaults
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import uniffi.premiere_ffi.FfiAspectRatio
import uniffi.premiere_ffi.FfiClip
import uniffi.premiere_ffi.FfiTransitionKind
import uniffi.premiere_ffi.motionPresets

/** Editor: preview, Smart Timeline, inspector for the selected clip, AI prompt bar. */
@Composable
fun EditorScreen(state: UiState, thumbnails: Map<String, Bitmap>, vm: PremiereViewModel) {
    var prompt by remember { mutableStateOf("") }
    Column(Modifier.fillMaxSize()) {
        Column(
            Modifier
                .weight(1f)
                .verticalScroll(rememberScrollState())
                .padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(16.dp),
        ) {
            Preview(state, vm)
            Timeline(state, thumbnails, vm)
            state.selectedClip?.let { Inspector(it, state, vm) } ?: MusicCard(state, vm)
            if (state.activity.isNotEmpty()) {
                TonalCard(Modifier.fillMaxWidth(), color = Obsidian.SurfaceLow) {
                    Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                        SectionLabel("Activity")
                        for (line in state.activity.takeLast(6)) {
                            Text(
                                line,
                                color = if (line.startsWith("You:")) Obsidian.OnSurface else Obsidian.OnSurfaceVariant,
                                style = MaterialTheme.typography.bodySmall,
                            )
                        }
                    }
                }
            }
        }
        PromptBar(
            value = prompt,
            onValueChange = { prompt = it },
            placeholder = "Try: “Make it black and white”",
            busy = state.promptBusy,
            actionLabel = "Refine",
            onSubmit = {
                vm.runPrompt(prompt)
                prompt = ""
            },
            modifier = Modifier.padding(horizontal = 16.dp, vertical = 8.dp),
        )
    }
}

private fun FfiAspectRatio.ratio() = when (this) {
    FfiAspectRatio.LANDSCAPE16X9 -> 16f / 9f
    FfiAspectRatio.PORTRAIT9X16 -> 9f / 16f
    FfiAspectRatio.SQUARE -> 1f
    FfiAspectRatio.PORTRAIT4X5 -> 4f / 5f
}

@Composable
private fun Preview(state: UiState, vm: PremiereViewModel) {
    Column(horizontalAlignment = Alignment.CenterHorizontally, modifier = Modifier.fillMaxWidth()) {
        Box(
            Modifier
                .heightIn(max = 420.dp)
                .aspectRatio(state.aspect.ratio())
                .clip(RoundedCornerShape(Obsidian.RadiusXl))
                .background(Obsidian.SurfaceLowest)
                .clickable(onClick = vm::togglePlay),
            contentAlignment = Alignment.Center,
        ) {
            state.preview?.let {
                Image(it.asImageBitmap(), contentDescription = "Preview", contentScale = ContentScale.Fit, modifier = Modifier.fillMaxSize())
            }
            Box(
                Modifier.size(64.dp).clip(CircleShape).background(Color.White.copy(alpha = 0.18f)),
                contentAlignment = Alignment.Center,
            ) {
                if (state.playing) PauseGlyph() else Icon(Icons.Filled.PlayArrow, "Play", tint = Color.White, modifier = Modifier.size(36.dp))
            }
            Text(
                "PREVIEW",
                color = Obsidian.OnSurface,
                style = MaterialTheme.typography.labelSmall,
                modifier = Modifier
                    .align(Alignment.TopStart)
                    .padding(12.dp)
                    .clip(RoundedCornerShape(50))
                    .background(Obsidian.Glass)
                    .padding(horizontal = 12.dp, vertical = 6.dp),
            )
        }
        Spacer(Modifier.height(8.dp))
        var scrubbing by remember { mutableStateOf(false) }
        var scrub by remember { mutableFloatStateOf(0f) }
        val duration = state.durationMs.coerceAtLeast(1)
        Slider(
            value = if (scrubbing) scrub else state.playheadMs.toFloat() / duration,
            onValueChange = {
                scrubbing = true
                scrub = it
                vm.pause()
                vm.seek((it * duration).toLong())
            },
            onValueChangeFinished = { scrubbing = false },
            colors = SliderDefaults.colors(thumbColor = Obsidian.Primary, activeTrackColor = Obsidian.Primary, inactiveTrackColor = Obsidian.SurfaceHighest),
        )
    }
}

@Composable
private fun Timeline(state: UiState, thumbnails: Map<String, Bitmap>, vm: PremiereViewModel) {
    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Icon(Icons.Filled.Star, null, tint = Obsidian.Primary, modifier = Modifier.size(18.dp))
            Spacer(Modifier.width(8.dp))
            Text("Smart Timeline", color = Obsidian.OnSurface, style = MaterialTheme.typography.titleLarge, modifier = Modifier.weight(1f))
            Text(
                "${formatMs(state.playheadMs)} / ${formatMs(state.durationMs)}",
                color = Obsidian.OnSurfaceVariant,
                fontFamily = FontFamily.Monospace,
                style = MaterialTheme.typography.bodySmall,
                modifier = Modifier.clip(RoundedCornerShape(8.dp)).background(Obsidian.SurfaceLow).padding(horizontal = 10.dp, vertical = 6.dp),
            )
        }
        if (state.clips.isEmpty()) {
            Text(
                "The timeline is empty: create an AI draft, or tap media on the Ingest screen to add it.",
                color = Obsidian.OnSurfaceVariant,
                style = MaterialTheme.typography.bodyMedium,
            )
            GradientButton("Create AI Draft", onClick = vm::startDraft, enabled = state.visualAssets.isNotEmpty())
            return@Column
        }
        LazyRow(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
            itemsIndexed(state.clips, key = { _, c -> c.id }) { i, clip ->
                ClipCard(i, clip, thumbnails[clip.assetId], clip.id == state.selectedClipId) {
                    vm.selectClip(if (clip.id == state.selectedClipId) null else clip.id)
                }
            }
        }
    }
}

@Composable
private fun ClipCard(index: Int, clip: FfiClip, thumb: Bitmap?, selected: Boolean, onClick: () -> Unit) {
    // The active scene is the one place a (primary) outline is used, as in the mockup.
    val outline = if (selected) Modifier.border(BorderStroke(2.dp, Obsidian.Primary), RoundedCornerShape(Obsidian.RadiusMd)) else Modifier
    val width = (60 + clip.durationMs.toLong() / 40).toInt().coerceIn(90, 220)
    Column(Modifier.width(width.dp)) {
        Box(
            Modifier
                .fillMaxWidth()
                .height(72.dp)
                .clip(RoundedCornerShape(Obsidian.RadiusMd))
                .then(outline)
                .background(Obsidian.SurfaceHigh)
                .clickable(onClick = onClick),
        ) {
            thumb?.let { Image(it.asImageBitmap(), null, contentScale = ContentScale.Crop, modifier = Modifier.fillMaxSize()) }
            Text(
                "%.1fs".format(clip.durationMs.toLong() / 1000f),
                color = Obsidian.OnSurface,
                style = MaterialTheme.typography.labelSmall,
                modifier = Modifier
                    .align(Alignment.BottomEnd)
                    .padding(4.dp)
                    .clip(RoundedCornerShape(6.dp))
                    .background(Obsidian.SurfaceLowest.copy(alpha = 0.7f))
                    .padding(horizontal = 5.dp, vertical = 1.dp),
            )
        }
        Spacer(Modifier.height(6.dp))
        SectionLabel(
            if (selected) "Scene ${index + 1} • active" else "Scene ${index + 1}",
            color = if (selected) Obsidian.Primary else Obsidian.OnSurfaceVariant,
        )
    }
}

private val TRANSITIONS = listOf(
    FfiTransitionKind.CUT to "Cut",
    FfiTransitionKind.CROSSFADE to "Crossfade",
    FfiTransitionKind.DIP_TO_BLACK to "Dip",
    FfiTransitionKind.SLIDE_LEFT to "Slide",
    FfiTransitionKind.ZOOM_IN to "Zoom",
    FfiTransitionKind.WIPE_RIGHT to "Wipe",
)

@Composable
private fun Inspector(clip: FfiClip, state: UiState, vm: PremiereViewModel) {
    val index = state.clips.indexOfFirst { it.id == clip.id }
    TonalCard(Modifier.fillMaxWidth()) {
        Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Column(Modifier.weight(1f)) {
                    Text(clip.label, color = Obsidian.OnSurface, style = MaterialTheme.typography.titleMedium, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    Text(
                        listOfNotNull(clip.motionName, clip.filterNames.joinToString().ifEmpty { null }, if (clip.overlayCount > 0u) "${clip.overlayCount} overlay(s)" else null)
                            .joinToString(" · ").ifEmpty { "No effects" },
                        color = Obsidian.OnSurfaceVariant,
                        style = MaterialTheme.typography.bodySmall,
                    )
                }
                IconButtonSmall(Icons.AutoMirrored.Filled.KeyboardArrowLeft, "Move left", enabled = index > 0) { vm.moveClip(clip.id, -1) }
                IconButtonSmall(Icons.AutoMirrored.Filled.KeyboardArrowRight, "Move right", enabled = index < state.clips.size - 1) { vm.moveClip(clip.id, 1) }
                IconButtonSmall(Icons.Filled.Delete, "Delete", tint = Obsidian.Error) { vm.removeClip(clip.id) }
            }
            var duration by remember(clip.id, clip.durationMs) { mutableFloatStateOf(clip.durationMs.toFloat()) }
            SectionLabel("Duration %.1fs".format(duration / 1000f))
            Slider(
                value = duration,
                onValueChange = { duration = it },
                onValueChangeFinished = { vm.setClipDuration(clip.id, duration.toLong()) },
                valueRange = 600f..15_000f,
                colors = SliderDefaults.colors(thumbColor = Obsidian.Primary, activeTrackColor = Obsidian.Primary, inactiveTrackColor = Obsidian.SurfaceHighest),
            )
            if (index > 0) {
                SectionLabel("Transition in")
                LazyRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    items(TRANSITIONS.size) { i ->
                        val (kind, label) = TRANSITIONS[i]
                        val current = clip.transitionKind ?: FfiTransitionKind.CUT
                        Pill(label, selected = current == kind, onClick = { vm.setTransition(clip.id, kind) })
                    }
                }
            }
            SectionLabel("Motion")
            val presets = remember { motionPresets() }
            LazyRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                items(presets.size) { i ->
                    val p = presets[i]
                    Pill(p.replace('_', ' '), selected = clip.motionName == p, onClick = { vm.setMotion(clip.id, p) })
                }
            }
            if (clip.filterNames.isNotEmpty()) {
                GlassButton("Clear filters", onClick = { vm.clearFilters(clip.id) }, icon = Icons.Filled.Refresh)
            }
        }
    }
}

@Composable
private fun MusicCard(state: UiState, vm: PremiereViewModel) {
    val music = state.music.firstOrNull() ?: return
    val name = state.assets.firstOrNull { it.id == music.assetId }?.name ?: "Music"
    TonalCard(Modifier.fillMaxWidth()) {
        Column {
            SectionLabel("Music")
            Text(name, color = Obsidian.OnSurface, style = MaterialTheme.typography.titleMedium, maxLines = 1, overflow = TextOverflow.Ellipsis)
            var volume by remember(music.id, music.volume) { mutableFloatStateOf(music.volume) }
            Slider(
                value = volume,
                onValueChange = { volume = it },
                onValueChangeFinished = { vm.setMusicVolume(music.id, volume) },
                valueRange = 0f..1.5f,
                colors = SliderDefaults.colors(thumbColor = Obsidian.Tertiary, activeTrackColor = Obsidian.Tertiary, inactiveTrackColor = Obsidian.SurfaceHighest),
            )
            Text("Select a scene to edit it.", color = Obsidian.OnSurfaceVariant, style = MaterialTheme.typography.bodySmall)
        }
    }
}

@Composable
private fun IconButtonSmall(
    icon: androidx.compose.ui.graphics.vector.ImageVector,
    description: String,
    enabled: Boolean = true,
    tint: Color = Obsidian.OnSurface,
    onClick: () -> Unit,
) {
    Box(
        Modifier
            .size(36.dp)
            .clip(CircleShape)
            .background(Obsidian.SurfaceHigh)
            .clickable(enabled = enabled, onClick = onClick),
        contentAlignment = Alignment.Center,
    ) {
        Icon(icon, description, tint = if (enabled) tint else tint.copy(alpha = 0.3f), modifier = Modifier.size(20.dp))
    }
    Spacer(Modifier.width(6.dp))
}
