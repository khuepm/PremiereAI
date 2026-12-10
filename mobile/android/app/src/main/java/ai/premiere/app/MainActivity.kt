package ai.premiere.app

import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.viewModels
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import uniffi.premiere_ffi.FfiClip
import uniffi.premiere_ffi.FfiClipRole

/** Obsidian Flow tokens (ui/stitch_video/obsidian_flow/DESIGN.md, crates/app/src/theme.rs). */
object Obsidian {
    val Surface = Color(0xFF0E0E0E)
    val SurfaceContainer = Color(0xFF1A1A1A)
    val OnSurface = Color.White
    val OnSurfaceVariant = Color(0xFFADAAAA)
    val Primary = Color(0xFFB6A0FF)
    val PrimaryDim = Color(0xFF7E51FF)
    val Secondary = Color(0xFF00E3FD)
    val Tertiary = Color(0xFFFF96BB)
}

/** SKELETON activity: shows the Rust-owned timeline as a list of tonal blocks. */
class MainActivity : ComponentActivity() {
    private val viewModel: ProjectViewModel by viewModels()

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setContent { TimelineScreen(viewModel) }
    }
}

@Composable
fun TimelineScreen(viewModel: ProjectViewModel) {
    val state by viewModel.state.collectAsState()
    Column(
        Modifier
            .fillMaxSize()
            .background(Obsidian.Surface)
            .padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
            Text(state.name, color = Obsidian.OnSurface, fontSize = 22.sp, fontWeight = FontWeight.Bold)
            Text(formatMs(state.totalDurationMs), color = Obsidian.OnSurfaceVariant)
        }
        state.progress?.let { LinearProgressIndicator(progress = { it }, color = Obsidian.Primary) }
        state.error?.let { Text(it, color = Color(0xFFFF6E84)) }
        LazyColumn(verticalArrangement = Arrangement.spacedBy(8.dp)) {
            items(state.clips, key = { it.id }) { ClipRow(it) }
        }
    }
}

@Composable
fun ClipRow(clip: FfiClip) {
    Row(
        Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(16.dp))
            .background(Obsidian.SurfaceContainer)
            .padding(12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Spacer(
            Modifier
                .width(8.dp)
                .height(36.dp)
                .clip(RoundedCornerShape(4.dp))
                .background(roleColor(clip.role).copy(alpha = 0.4f)),
        )
        Spacer(Modifier.width(12.dp))
        Column {
            Text(clip.label, color = Obsidian.OnSurface, maxLines = 1)
            Text("${formatMs(clip.startMs)}  ·  ${clip.durationMs} ms", color = Obsidian.OnSurfaceVariant, fontSize = 12.sp)
        }
    }
}

private fun roleColor(role: FfiClipRole): Color = when (role) {
    FfiClipRole.FACE -> Obsidian.Tertiary
    FfiClipRole.AERIAL -> Obsidian.Secondary
    FfiClipRole.TITLE -> Obsidian.Primary
    FfiClipRole.AI_GENERATED -> Obsidian.PrimaryDim
    FfiClipRole.SCENE, FfiClipRole.CLOSE_UP -> Obsidian.OnSurfaceVariant
}

private fun formatMs(ms: ULong): String {
    val s = (ms / 1000uL).toLong()
    return "%d:%02d.%d".format(s / 60, s % 60, ((ms % 1000uL) / 100uL).toLong())
}
