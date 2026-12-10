package ai.premiere.app.ui

import ai.premiere.app.PremiereViewModel
import ai.premiere.app.Screen
import ai.premiere.app.UiState
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Edit
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp

/** AI Processing: progress ring, stage cards, log, cancel. */
@Composable
fun ProcessingScreen(state: UiState, vm: PremiereViewModel) {
    val job = state.draft
    Column(
        Modifier
            .fillMaxSize()
            .verticalScroll(rememberScrollState())
            .padding(24.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(20.dp),
    ) {
        if (job == null) {
            Text("No AI draft is running.", color = Obsidian.OnSurfaceVariant)
            GradientButton("Create AI Draft", onClick = vm::startDraft, enabled = state.visualAssets.isNotEmpty())
            return@Column
        }
        ProgressRing(job.fraction, running = job.running)
        val title = when {
            job.error != null -> if (job.error == "Cancelled") "Draft cancelled" else "The draft failed"
            job.finished -> "Your draft is ready"
            else -> "AI is analyzing ${state.visualAssets.size} clips…"
        }
        Text(title, color = Obsidian.OnSurface, style = MaterialTheme.typography.headlineMedium, textAlign = TextAlign.Center)
        Text(
            job.error?.takeIf { it != "Cancelled" } ?: job.message.ifEmpty { "Choosing the best moments and the pacing." },
            color = if (job.error != null) Obsidian.Error else Obsidian.OnSurfaceVariant,
            style = MaterialTheme.typography.bodyLarge,
            textAlign = TextAlign.Center,
        )
        Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            StatusCard("Director", stageLabel(job.stage, job.finished), Modifier.weight(1f))
            StatusCard(
                "Beat sync",
                if (state.music.isEmpty()) "No music" else "Unavailable",
                Modifier.weight(1f),
            )
        }
        if (state.decisions.isNotEmpty()) {
            TonalCard(Modifier.fillMaxWidth()) {
                Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    SectionLabel("Decisions")
                    for (d in state.decisions) {
                        Text("${d.optionId} · ${d.decidedBy}", color = Obsidian.OnSurface, style = MaterialTheme.typography.bodyMedium)
                        if (d.rationale.isNotBlank()) {
                            Text(d.rationale, color = Obsidian.OnSurfaceVariant, style = MaterialTheme.typography.bodySmall)
                        }
                    }
                }
            }
        }
        if (job.log.isNotEmpty()) {
            TonalCard(Modifier.fillMaxWidth(), color = Obsidian.SurfaceLow) {
                Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                    for (line in job.log.takeLast(8)) {
                        Text(line, color = Obsidian.OnSurfaceVariant, style = MaterialTheme.typography.bodySmall)
                    }
                }
            }
        }
        when {
            job.running -> GlassButton("Cancel Processing", onClick = vm::cancelDraft)
            job.error == null -> GradientButton("Open Editor", onClick = { vm.show(Screen.Editor) }, icon = Icons.Filled.Edit)
            else -> Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                GlassButton("Back", onClick = { vm.show(Screen.Ingest) })
                GradientButton("Try again", onClick = vm::startDraft, icon = Icons.Filled.Refresh)
            }
        }
    }
}

private fun stageLabel(stage: String, finished: Boolean) = when {
    finished -> "Done"
    stage.isEmpty() -> "Starting"
    else -> stage.replaceFirstChar { it.uppercase() }
}

@Composable
private fun StatusCard(label: String, value: String, modifier: Modifier = Modifier) {
    TonalCard(modifier, color = Obsidian.SurfaceLow) {
        Column {
            SectionLabel(label)
            Spacer(Modifier.height(4.dp))
            Text(value, color = Obsidian.Secondary, style = MaterialTheme.typography.titleMedium)
        }
    }
}

@Composable
private fun ProgressRing(fraction: Float, running: Boolean) {
    val transition = rememberInfiniteTransition(label = "bars")
    val phase by transition.animateFloat(
        initialValue = 0f,
        targetValue = 1f,
        animationSpec = infiniteRepeatable(tween(1200), RepeatMode.Reverse),
        label = "phase",
    )
    Box(Modifier.size(240.dp), contentAlignment = Alignment.Center) {
        Canvas(Modifier.fillMaxSize()) {
            val stroke = 6.dp.toPx()
            val inset = stroke / 2
            val arcSize = Size(size.width - stroke, size.height - stroke)
            drawArc(
                color = Obsidian.SurfaceHighest,
                startAngle = 0f,
                sweepAngle = 360f,
                useCenter = false,
                topLeft = Offset(inset, inset),
                size = arcSize,
                style = Stroke(stroke),
            )
            drawArc(
                brush = Brush.sweepGradient(listOf(Obsidian.PrimaryDim, Obsidian.Primary, Obsidian.Secondary)),
                startAngle = -90f,
                sweepAngle = 360f * fraction.coerceIn(0f, 1f),
                useCenter = false,
                topLeft = Offset(inset, inset),
                size = arcSize,
                style = Stroke(stroke, cap = StrokeCap.Round),
            )
        }
        Row(verticalAlignment = Alignment.Bottom, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            val heights = listOf(0.45f, 0.8f, 0.65f, 1f, 0.55f, 0.3f)
            heights.forEachIndexed { i, h ->
                val wobble = if (running) (0.6f + 0.4f * if (i % 2 == 0) phase else 1f - phase) else 1f
                Box(
                    Modifier
                        .width(8.dp)
                        .height((80 * h * wobble).dp)
                        .clip(RoundedCornerShape(4.dp))
                        .background(if (i == 3) Obsidian.Secondary else Obsidian.Primary.copy(alpha = 0.5f + 0.1f * i)),
                )
            }
        }
    }
}
