package ai.premiere.app.ui

import ai.premiere.app.PremiereViewModel
import ai.premiere.app.UiState
import android.graphics.Bitmap
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.PlayArrow
import androidx.compose.material.icons.filled.Star
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import uniffi.premiere_ffi.FfiAspectRatio
import uniffi.premiere_ffi.FfiAsset
import uniffi.premiere_ffi.FfiMediaKind

/** Ingest: project library, pickers, media bin, brief and "Create AI Draft". */
@Composable
fun IngestScreen(state: UiState, thumbnails: Map<String, Bitmap>, vm: PremiereViewModel) {
    val pickVisual = rememberLauncherForActivityResult(ActivityResultContracts.PickMultipleVisualMedia(50)) { uris ->
        vm.importMedia(uris)
    }
    val pickMusic = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        if (uri != null) vm.importMedia(listOf(uri), asMusic = true)
    }
    var showProjects by remember { mutableStateOf(false) }

    LazyVerticalGrid(
        columns = GridCells.Fixed(2),
        modifier = Modifier.fillMaxSize(),
        contentPadding = PaddingValues(16.dp),
        horizontalArrangement = Arrangement.spacedBy(12.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        item(span = { GridItemSpan(2) }) {
            ProjectHeader(state, vm, showProjects) { showProjects = !showProjects }
        }
        if (state.importing > 0) {
            item(span = { GridItemSpan(2) }) {
                TonalCard {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        CircularProgressIndicator(Modifier.size(36.dp), color = Obsidian.Primary, strokeWidth = 3.dp)
                        Spacer(Modifier.width(16.dp))
                        Column {
                            Text("Importing ${state.importing} file(s)", color = Obsidian.OnSurface, style = MaterialTheme.typography.titleMedium)
                            Text("Copying into the project library", color = Obsidian.OnSurfaceVariant, style = MaterialTheme.typography.bodySmall)
                        }
                    }
                }
            }
        }
        item(span = { GridItemSpan(2) }) {
            TonalCard(color = Obsidian.SurfaceLow) {
                Column(Modifier.fillMaxWidth(), horizontalAlignment = Alignment.CenterHorizontally) {
                    Box(
                        Modifier.size(64.dp).clip(CircleShape).background(Obsidian.SurfaceHighest),
                        contentAlignment = Alignment.Center,
                    ) { Icon(Icons.Filled.Add, null, tint = Obsidian.Primary) }
                    Spacer(Modifier.height(12.dp))
                    Text("Add Media", color = Obsidian.OnSurface, style = MaterialTheme.typography.headlineSmall)
                    Text(
                        "Photos and videos from your library, music from Files",
                        color = Obsidian.OnSurfaceVariant,
                        style = MaterialTheme.typography.bodyMedium,
                    )
                    Spacer(Modifier.height(16.dp))
                    Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                        GradientButton("Photos & Videos", onClick = {
                            pickVisual.launch(PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageAndVideo))
                        })
                        GlassButton("Music", onClick = { pickMusic.launch(arrayOf("audio/*")) })
                    }
                }
            }
        }
        item(span = { GridItemSpan(2) }) {
            Row(Modifier.fillMaxWidth().padding(top = 8.dp), verticalAlignment = Alignment.CenterVertically) {
                Text("Media", color = Obsidian.OnSurface, style = MaterialTheme.typography.titleLarge, modifier = Modifier.weight(1f))
                SectionLabel("${state.visualAssets.size} visual · ${state.assets.size - state.visualAssets.size} audio")
            }
        }
        items(state.assets, key = { it.id }) { asset ->
            AssetTile(asset, thumbnails[asset.id], onAdd = { vm.appendToTimeline(asset) }, onRemove = { vm.removeAsset(asset.id) })
        }
        if (state.assets.isEmpty()) {
            item(span = { GridItemSpan(2) }) {
                Text(
                    "Nothing imported yet. Pick a handful of photos or clips and a song: the AI director does the rest.",
                    color = Obsidian.OnSurfaceVariant,
                    style = MaterialTheme.typography.bodyMedium,
                )
            }
        }
        item(span = { GridItemSpan(2) }) { BriefCard(state, vm) }
    }
}

@Composable
private fun ProjectHeader(state: UiState, vm: PremiereViewModel, expanded: Boolean, toggle: () -> Unit) {
    var name by remember(state.projectId) { mutableStateOf(state.projectName) }
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            ObsidianField(
                value = name,
                onValueChange = {
                    name = it
                    vm.rename(it)
                },
                label = "Project",
                modifier = Modifier.weight(1f),
            )
            Spacer(Modifier.width(8.dp))
            GlassButton(if (expanded) "Close" else "Projects", onClick = toggle)
        }
        if (expanded) {
            TonalCard(color = Obsidian.SurfaceHigh) {
                Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    GlassButton("New project", onClick = {
                        toggle()
                        vm.newProject()
                    }, icon = Icons.Filled.Add)
                    for (p in state.projects) {
                        Row(
                            Modifier
                                .fillMaxWidth()
                                .clip(RoundedCornerShape(Obsidian.RadiusMd))
                                .background(if (p.id == state.projectId) Obsidian.SurfaceBright else Obsidian.SurfaceContainer)
                                .clickable {
                                    toggle()
                                    vm.openProject(p.path)
                                }
                                .padding(12.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Text(p.name, color = Obsidian.OnSurface, modifier = Modifier.weight(1f), maxLines = 1, overflow = TextOverflow.Ellipsis)
                            Text(
                                "${p.clipCount} clips · ${formatMs(p.durationMs.toLong())}",
                                color = Obsidian.OnSurfaceVariant,
                                style = MaterialTheme.typography.bodySmall,
                            )
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun AssetTile(asset: FfiAsset, thumb: Bitmap?, onAdd: () -> Unit, onRemove: () -> Unit) {
    Column(
        Modifier
            .clip(RoundedCornerShape(Obsidian.RadiusLg))
            .background(Obsidian.SurfaceContainer),
    ) {
        Box(
            Modifier
                .fillMaxWidth()
                .aspectRatio(16f / 10f)
                .background(Obsidian.SurfaceLowest)
                .clickable(enabled = asset.kind != FfiMediaKind.AUDIO, onClick = onAdd),
        ) {
            if (thumb != null) {
                Image(thumb.asImageBitmap(), contentDescription = asset.name, contentScale = ContentScale.Crop, modifier = Modifier.fillMaxSize())
            } else {
                Icon(
                    if (asset.kind == FfiMediaKind.AUDIO) Icons.Filled.Star else Icons.Filled.PlayArrow,
                    contentDescription = null,
                    tint = Obsidian.Tertiary,
                    modifier = Modifier.align(Alignment.Center),
                )
            }
            asset.durationMs?.let {
                Text(
                    formatMs(it.toLong()),
                    color = Obsidian.OnSurface,
                    style = MaterialTheme.typography.labelSmall,
                    modifier = Modifier
                        .align(Alignment.BottomEnd)
                        .padding(6.dp)
                        .clip(RoundedCornerShape(6.dp))
                        .background(Obsidian.SurfaceLowest.copy(alpha = 0.7f))
                        .padding(horizontal = 6.dp, vertical = 2.dp),
                )
            }
            IconButton(onClick = onRemove, modifier = Modifier.align(Alignment.TopEnd).size(32.dp)) {
                Icon(Icons.Filled.Close, contentDescription = "Remove", tint = Obsidian.OnSurface)
            }
        }
        Text(
            asset.name,
            color = Obsidian.OnSurface,
            style = MaterialTheme.typography.bodySmall,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier.padding(10.dp),
        )
    }
}

@Composable
private fun BriefCard(state: UiState, vm: PremiereViewModel) {
    var brief by remember(state.projectId) { mutableStateOf(state.brief) }
    TonalCard {
        Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Text("Direct the AI", color = Obsidian.OnSurface, style = MaterialTheme.typography.titleLarge)
            ObsidianField(
                value = brief,
                onValueChange = {
                    brief = it
                    vm.setBrief(it)
                },
                label = "Brief: mood, pacing, story",
                singleLine = false,
                minLines = 2,
            )
            SectionLabel("Format")
            LazyRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                items(ASPECTS) { (aspect, label) ->
                    Pill(label, selected = state.aspect == aspect, onClick = { vm.setAspect(aspect) })
                }
            }
            if (!state.hasLlmKey) {
                Text(
                    "No API key set: the built-in planner drafts offline. Add a key in Settings for the full AI director.",
                    color = Obsidian.OnSurfaceVariant,
                    style = MaterialTheme.typography.bodySmall,
                )
            }
            GradientButton(
                "Create AI Draft",
                onClick = vm::startDraft,
                enabled = state.visualAssets.isNotEmpty() && state.importing == 0,
                icon = Icons.Filled.Star,
                modifier = Modifier.fillMaxWidth(),
            )
        }
    }
}

val ASPECTS = listOf(
    FfiAspectRatio.PORTRAIT9X16 to "9:16",
    FfiAspectRatio.LANDSCAPE16X9 to "16:9",
    FfiAspectRatio.SQUARE to "1:1",
    FfiAspectRatio.PORTRAIT4X5 to "4:5",
)
