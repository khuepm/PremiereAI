package ai.premiere.app.ui

import ai.premiere.app.PremiereViewModel
import ai.premiere.app.UiState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.Lock
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Slider
import androidx.compose.material3.SliderDefaults
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.unit.dp
import uniffi.premiere_ffi.FfiLlmProvider
import uniffi.premiere_ffi.coreVersion
import uniffi.premiere_ffi.ffmpegAvailable

/** Settings: LLM provider and keys, creativity, Jev decision service. Stored by the Rust ConfigStore. */
@Composable
fun SettingsScreen(state: UiState, vm: PremiereViewModel) {
    var c by remember(state.config) { mutableStateOf(state.config) }
    Column(
        Modifier
            .fillMaxSize()
            .verticalScroll(rememberScrollState())
            .padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(16.dp),
    ) {
        Text("AI Engine", color = Obsidian.OnSurface, style = MaterialTheme.typography.headlineSmall)
        TonalCard(Modifier.fillMaxWidth()) {
            Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                SectionLabel("Language model")
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    Pill("Claude", selected = c.provider == FfiLlmProvider.ANTHROPIC, onClick = { c = c.copy(provider = FfiLlmProvider.ANTHROPIC) })
                    Pill("ChatGPT", selected = c.provider == FfiLlmProvider.OPEN_AI, onClick = { c = c.copy(provider = FfiLlmProvider.OPEN_AI) })
                }
                SecretField("Anthropic API key", c.anthropicApiKey) { c = c.copy(anthropicApiKey = it) }
                ObsidianField(c.anthropicModel, { c = c.copy(anthropicModel = it) }, "Claude model")
                SecretField("OpenAI API key", c.openaiApiKey) { c = c.copy(openaiApiKey = it) }
                ObsidianField(c.openaiModel, { c = c.copy(openaiModel = it) }, "ChatGPT model")
                ObsidianField(c.openaiImageModel, { c = c.copy(openaiImageModel = it) }, "Image model (overlays)")
                SectionLabel("Creativity ${(c.creativity * 100).toInt()}%")
                Slider(
                    value = c.creativity,
                    onValueChange = { c = c.copy(creativity = it) },
                    colors = SliderDefaults.colors(thumbColor = Obsidian.Primary, activeTrackColor = Obsidian.Primary, inactiveTrackColor = Obsidian.SurfaceHighest),
                )
            }
        }
        TonalCard(Modifier.fillMaxWidth()) {
            Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Column(Modifier.weight(1f)) {
                        Text("Jev decisions", color = Obsidian.OnSurface, style = MaterialTheme.typography.titleMedium)
                        Text(
                            "Ask the Jev service at each creative fork; the LLM and a local heuristic are the fallbacks.",
                            color = Obsidian.OnSurfaceVariant,
                            style = MaterialTheme.typography.bodySmall,
                        )
                    }
                    Switch(
                        checked = c.jevEnabled,
                        onCheckedChange = { c = c.copy(jevEnabled = it) },
                        colors = SwitchDefaults.colors(checkedTrackColor = Obsidian.PrimaryDim, checkedThumbColor = Obsidian.Primary),
                    )
                }
                ObsidianField(c.jevEndpoint, { c = c.copy(jevEndpoint = it) }, "Jev URL (https://…)")
                SecretField("Jev token", c.jevApiToken) { c = c.copy(jevApiToken = it) }
            }
        }
        GradientButton(
            "Save settings",
            onClick = { vm.saveConfig(c) },
            enabled = c != state.config,
            icon = Icons.Filled.Check,
            modifier = Modifier.fillMaxWidth(),
        )
        Text(
            "Keys are stored in this app's private storage (owner-only file) and are only sent to the provider you choose.",
            color = Obsidian.OnSurfaceVariant,
            style = MaterialTheme.typography.bodySmall,
        )
        Text(
            "${coreVersion()} · FFmpeg ${if (ffmpegAvailable()) "available" else "not used on mobile"}",
            color = Obsidian.OnSurfaceVariant,
            style = MaterialTheme.typography.bodySmall,
        )
    }
}

@Composable
private fun SecretField(label: String, value: String, onChange: (String) -> Unit) {
    var visible by remember { mutableStateOf(false) }
    ObsidianField(
        value = value,
        onValueChange = onChange,
        label = label,
        visualTransformation = if (visible) VisualTransformation.None else PasswordVisualTransformation(),
        trailing = {
            IconButton(onClick = { visible = !visible }) {
                Icon(Icons.Filled.Lock, contentDescription = if (visible) "Hide" else "Show", tint = if (visible) Obsidian.Primary else Obsidian.OnSurfaceVariant)
            }
        },
    )
}
