package ai.premiere.app

import ai.premiere.app.ui.EditorScreen
import ai.premiere.app.ui.ExportScreen
import ai.premiere.app.ui.IngestScreen
import ai.premiere.app.ui.Obsidian
import ai.premiere.app.ui.PremiereTheme
import ai.premiere.app.ui.ProcessingScreen
import ai.premiere.app.ui.SettingsScreen
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.BackHandler
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.viewModels
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.systemBarsPadding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.Edit
import androidx.compose.material.icons.filled.Settings
import androidx.compose.material.icons.filled.Share
import androidx.compose.material.icons.filled.Star
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.compose.collectAsStateWithLifecycle

class MainActivity : ComponentActivity() {
    private val vm: PremiereViewModel by viewModels()

    override fun onCreate(savedInstanceState: Bundle?) {
        enableEdgeToEdge()
        super.onCreate(savedInstanceState)
        setContent { PremiereTheme { App(vm) } }
    }
}

private data class Tab(val screen: Screen, val icon: ImageVector, val label: String)

private val TABS = listOf(
    Tab(Screen.Ingest, Icons.Filled.Add, "Ingest"),
    Tab(Screen.Processing, Icons.Filled.Star, "AI"),
    Tab(Screen.Editor, Icons.Filled.Edit, "Editor"),
    Tab(Screen.Export, Icons.Filled.Share, "Export"),
    Tab(Screen.Settings, Icons.Filled.Settings, "Settings"),
)

/** The chrome: brand bar, the current screen, notices and the bottom navigation. */
@Composable
private fun App(vm: PremiereViewModel) {
    val state by vm.state.collectAsStateWithLifecycle()
    val thumbnails by vm.thumbnails.collectAsStateWithLifecycle()
    BackHandler(enabled = state.screen != Screen.Ingest) { vm.show(Screen.Ingest) }
    Column(
        Modifier
            .fillMaxSize()
            .background(Obsidian.Surface)
            .systemBarsPadding()
            .imePadding(),
    ) {
        Row(Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 14.dp), verticalAlignment = Alignment.CenterVertically) {
            Text(
                "PREMIEREAI",
                color = Obsidian.Primary,
                fontWeight = FontWeight.ExtraBold,
                fontSize = 22.sp,
                letterSpacing = 3.sp,
                modifier = Modifier.weight(1f),
            )
            if (state.screen == Screen.Editor) {
                Text(
                    "Export",
                    color = Obsidian.OnSurface,
                    style = MaterialTheme.typography.titleMedium,
                    modifier = Modifier.clickable { vm.show(Screen.Export) }.padding(8.dp),
                )
            }
        }
        state.notice?.let { text ->
            Row(
                Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 16.dp)
                    .clip(RoundedCornerShape(Obsidian.RadiusMd))
                    .background(Obsidian.SurfaceHigh)
                    .padding(start = 14.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(text, color = Obsidian.OnSurface, style = MaterialTheme.typography.bodySmall, modifier = Modifier.weight(1f))
                IconButton(onClick = vm::dismissNotice) { Icon(Icons.Filled.Close, "Dismiss", tint = Obsidian.OnSurfaceVariant) }
            }
        }
        Box(Modifier.weight(1f)) {
            when (state.screen) {
                Screen.Ingest -> IngestScreen(state, thumbnails, vm)
                Screen.Processing -> ProcessingScreen(state, vm)
                Screen.Editor -> EditorScreen(state, thumbnails, vm)
                Screen.Export -> ExportScreen(state, vm)
                Screen.Settings -> SettingsScreen(state, vm)
            }
        }
        BottomNav(state.screen, onSelect = vm::show)
    }
}

@Composable
private fun BottomNav(current: Screen, onSelect: (Screen) -> Unit) {
    Row(
        Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(topStart = Obsidian.RadiusXl, topEnd = Obsidian.RadiusXl))
            .background(Obsidian.SurfaceContainer)
            .padding(horizontal = 12.dp, vertical = 10.dp),
        horizontalArrangement = Arrangement.SpaceEvenly,
    ) {
        for (tab in TABS) {
            val selected = tab.screen == current
            Box(
                Modifier
                    .size(52.dp)
                    .clip(RoundedCornerShape(Obsidian.RadiusLg))
                    .background(if (selected) Obsidian.PrimaryGradient else Obsidian.SurfaceContainer.let { androidx.compose.ui.graphics.SolidColor(it) })
                    .clickable { onSelect(tab.screen) },
                contentAlignment = Alignment.Center,
            ) {
                Icon(tab.icon, tab.label, tint = if (selected) Obsidian.OnPrimary else Obsidian.OnSurfaceVariant)
            }
        }
    }
}
