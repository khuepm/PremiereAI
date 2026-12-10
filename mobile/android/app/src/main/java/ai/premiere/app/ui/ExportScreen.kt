package ai.premiere.app.ui

import ai.premiere.app.PremiereViewModel
import ai.premiere.app.UiState
import android.content.Intent
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Share
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.core.content.FileProvider
import uniffi.premiere_ffi.FfiAspectRatio
import uniffi.premiere_ffi.FfiResolution
import java.io.File

private data class Target(val aspect: FfiAspectRatio, val name: String, val ratio: String)

private val TARGETS = listOf(
    Target(FfiAspectRatio.PORTRAIT9X16, "TikTok", "9:16"),
    Target(FfiAspectRatio.LANDSCAPE16X9, "YouTube", "16:9"),
    Target(FfiAspectRatio.SQUARE, "Instagram", "1:1"),
    Target(FfiAspectRatio.PORTRAIT4X5, "Feed", "4:5"),
)

private val RESOLUTIONS = listOf(FfiResolution.HD720 to "720p", FfiResolution.HD1080 to "1080p", FfiResolution.UHD4K to "4K")

/** Export: format (auto-reframe), resolution, frame rate, progress, share. */
@Composable
fun ExportScreen(state: UiState, vm: PremiereViewModel) {
    val context = LocalContext.current
    val settings = state.exportSettings
    val job = state.export
    Column(
        Modifier
            .fillMaxSize()
            .verticalScroll(rememberScrollState())
            .padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(18.dp),
    ) {
        Box(
            Modifier
                .fillMaxWidth()
                .aspectRatio(16f / 9f)
                .clip(RoundedCornerShape(Obsidian.RadiusLg))
                .background(Obsidian.SurfaceLowest),
        ) {
            state.preview?.let { Image(it.asImageBitmap(), null, contentScale = ContentScale.Fit, modifier = Modifier.fillMaxSize()) }
            Text(
                "FINAL MASTER • ${formatMs(state.durationMs)}",
                color = Obsidian.OnSurface,
                style = MaterialTheme.typography.labelSmall,
                modifier = Modifier
                    .align(Alignment.BottomStart)
                    .padding(12.dp)
                    .clip(RoundedCornerShape(50))
                    .background(Obsidian.Glass)
                    .padding(horizontal = 12.dp, vertical = 6.dp),
            )
        }

        if (job != null) {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                SectionLabel("Current task")
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Text(
                        job.error ?: if (job.finished) "Export finished" else job.message.ifEmpty { "Exporting…" },
                        color = if (job.error != null) Obsidian.Error else Obsidian.OnSurface,
                        style = MaterialTheme.typography.titleMedium,
                        modifier = Modifier.weight(1f),
                    )
                    Text("${(job.fraction * 100).toInt()}%", color = Obsidian.Primary, style = MaterialTheme.typography.titleLarge)
                }
                GradientProgress(job.fraction)
                for (line in job.log) Text(line, color = Obsidian.OnSurfaceVariant, style = MaterialTheme.typography.bodySmall)
            }
        }

        Row(verticalAlignment = Alignment.CenterVertically) {
            Text("Auto-Reframe", color = Obsidian.OnSurface, style = MaterialTheme.typography.titleLarge, modifier = Modifier.weight(1f))
            SectionLabel("Rust compositor", color = Obsidian.Secondary)
        }
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            for (t in TARGETS) {
                val selected = settings.aspect == t.aspect
                TonalCard(
                    Modifier.weight(1f),
                    color = if (selected) Obsidian.SurfaceBright else Obsidian.SurfaceContainer,
                    onClick = { vm.setExportSettings(settings.copy(aspect = t.aspect)) },
                ) {
                    Column(horizontalAlignment = Alignment.CenterHorizontally, modifier = Modifier.fillMaxWidth()) {
                        Text(t.name, color = if (selected) Obsidian.Primary else Obsidian.OnSurface, style = MaterialTheme.typography.labelLarge)
                        Text(t.ratio, color = Obsidian.OnSurfaceVariant, style = MaterialTheme.typography.bodySmall)
                    }
                }
            }
        }
        if (settings.aspect != state.aspect) {
            Text(
                "The project is edited in another format: the frame is re-cropped to fill this one.",
                color = Obsidian.OnSurfaceVariant,
                style = MaterialTheme.typography.bodySmall,
            )
        }

        SectionLabel("Resolution")
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            for ((res, label) in RESOLUTIONS) {
                Pill(label, selected = settings.resolution == res, onClick = { vm.setExportSettings(settings.copy(resolution = res)) })
            }
        }
        SectionLabel("Frame rate")
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            for (fps in listOf(24u, 30u, 60u)) {
                Pill("$fps FPS", selected = settings.fps == fps, onClick = { vm.setExportSettings(settings.copy(fps = fps)) })
            }
        }
        Row(horizontalArrangement = Arrangement.spacedBy(24.dp)) {
            KeyValue("Codec", "H.264 (MediaCodec)")
            KeyValue("Audio", if (state.music.isEmpty()) "None" else "Music track")
        }

        if (job?.running == true) {
            GlassButton("Cancel export", onClick = vm::cancelExport, modifier = Modifier.fillMaxWidth())
        } else {
            GradientButton(
                "Export",
                onClick = vm::startExport,
                enabled = state.clips.isNotEmpty(),
                icon = Icons.Filled.Share,
                modifier = Modifier.fillMaxWidth(),
            )
        }
        state.exportFile?.let { path ->
            Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                GlassButton("Share", onClick = { share(context, File(path)) }, icon = Icons.Filled.Share, modifier = Modifier.weight(1f))
                GlassButton("Save to gallery", onClick = vm::saveExportToGallery, modifier = Modifier.weight(1f))
            }
        }
        Text(
            "Video is rendered by the Rust compositor and encoded on this device.",
            color = Obsidian.OnSurfaceVariant,
            style = MaterialTheme.typography.bodySmall,
            textAlign = TextAlign.Center,
            modifier = Modifier.fillMaxWidth(),
        )
        Spacer(Modifier.height(8.dp))
    }
}

private fun share(context: android.content.Context, file: File) {
    val uri = FileProvider.getUriForFile(context, context.packageName + ".files", file)
    val send = Intent(Intent.ACTION_SEND).apply {
        type = "video/mp4"
        putExtra(Intent.EXTRA_STREAM, uri)
        addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
    }
    context.startActivity(Intent.createChooser(send, "Share video"))
}
