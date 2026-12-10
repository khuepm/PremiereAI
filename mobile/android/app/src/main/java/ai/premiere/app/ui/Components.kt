package ai.premiere.app.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Star
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextField
import androidx.compose.material3.TextFieldDefaults
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

/** Primary AI action: gradient fill, xl roundedness. */
@Composable
fun GradientButton(
    text: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    icon: ImageVector? = null,
) {
    Row(
        modifier
            .clip(RoundedCornerShape(Obsidian.RadiusXl))
            .background(Obsidian.PrimaryGradient)
            .alpha(if (enabled) 1f else 0.45f)
            .clickable(enabled = enabled, onClick = onClick)
            .padding(horizontal = 24.dp, vertical = 14.dp),
        horizontalArrangement = Arrangement.Center,
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (icon != null) {
            Icon(icon, contentDescription = null, tint = Obsidian.OnPrimary, modifier = Modifier.size(18.dp))
            Spacer(Modifier.width(8.dp))
        }
        Text(text, color = Obsidian.OnPrimary, fontWeight = FontWeight.Bold, style = MaterialTheme.typography.labelLarge)
    }
}

/** Secondary utility button: glass background. */
@Composable
fun GlassButton(
    text: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    icon: ImageVector? = null,
    tint: Color = Obsidian.OnSurface,
) {
    Row(
        modifier
            .clip(RoundedCornerShape(Obsidian.RadiusXl))
            .background(Obsidian.Glass)
            .alpha(if (enabled) 1f else 0.45f)
            .clickable(enabled = enabled, onClick = onClick)
            .padding(horizontal = 18.dp, vertical = 12.dp),
        horizontalArrangement = Arrangement.Center,
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (icon != null) {
            Icon(icon, contentDescription = null, tint = tint, modifier = Modifier.size(18.dp))
            Spacer(Modifier.width(8.dp))
        }
        Text(text, color = tint, style = MaterialTheme.typography.labelLarge)
    }
}

/** Small uppercase label used above values ("CURRENT TASK", "FRAMERATE"). */
@Composable
fun SectionLabel(text: String, modifier: Modifier = Modifier, color: Color = Obsidian.OnSurfaceVariant) {
    Text(text.uppercase(), modifier = modifier, color = color, style = MaterialTheme.typography.labelSmall)
}

/** A tonal card (surface-container on surface): no borders. */
@Composable
fun TonalCard(
    modifier: Modifier = Modifier,
    color: Color = Obsidian.SurfaceContainer,
    padding: PaddingValues = PaddingValues(16.dp),
    onClick: (() -> Unit)? = null,
    content: @Composable () -> Unit,
) {
    Box(
        modifier
            .clip(RoundedCornerShape(Obsidian.RadiusLg))
            .background(color)
            .let { if (onClick != null) it.clickable(onClick = onClick) else it }
            .padding(padding),
    ) { content() }
}

/** A selectable pill (aspect ratio, transition, motion ...). */
@Composable
fun Pill(text: String, selected: Boolean, onClick: () -> Unit, modifier: Modifier = Modifier) {
    Box(
        modifier
            .clip(RoundedCornerShape(50))
            .background(if (selected) Obsidian.Primary.copy(alpha = 0.22f) else Obsidian.SurfaceHigh)
            .clickable(onClick = onClick)
            .padding(horizontal = 14.dp, vertical = 8.dp),
    ) {
        Text(
            text,
            color = if (selected) Obsidian.Primary else Obsidian.OnSurfaceVariant,
            style = MaterialTheme.typography.labelLarge,
        )
    }
}

/** Text input on surface-container-highest, no underline. */
@Composable
fun ObsidianField(
    value: String,
    onValueChange: (String) -> Unit,
    label: String,
    modifier: Modifier = Modifier,
    singleLine: Boolean = true,
    visualTransformation: VisualTransformation = VisualTransformation.None,
    trailing: (@Composable () -> Unit)? = null,
    minLines: Int = 1,
) {
    TextField(
        value = value,
        onValueChange = onValueChange,
        label = { Text(label) },
        singleLine = singleLine,
        minLines = minLines,
        visualTransformation = visualTransformation,
        trailingIcon = trailing,
        modifier = modifier.fillMaxWidth(),
        shape = RoundedCornerShape(Obsidian.RadiusMd),
        colors = TextFieldDefaults.colors(
            focusedContainerColor = Obsidian.SurfaceHighest,
            unfocusedContainerColor = Obsidian.SurfaceHighest,
            focusedIndicatorColor = Color.Transparent,
            unfocusedIndicatorColor = Color.Transparent,
            focusedLabelColor = Obsidian.Primary,
            unfocusedLabelColor = Obsidian.OnSurfaceVariant,
            cursorColor = Obsidian.Primary,
        ),
    )
}

/** The AI prompt bar: glass pill, sparkle badge, send action. */
@Composable
fun PromptBar(
    value: String,
    onValueChange: (String) -> Unit,
    placeholder: String,
    busy: Boolean,
    actionLabel: String,
    onSubmit: () -> Unit,
    modifier: Modifier = Modifier,
) {
    Row(
        modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(Obsidian.RadiusXl))
            .background(Obsidian.Glass)
            .padding(8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(
            Modifier
                .size(40.dp)
                .clip(RoundedCornerShape(Obsidian.RadiusMd))
                .background(Obsidian.PrimaryGradient),
            contentAlignment = Alignment.Center,
        ) {
            if (busy) {
                CircularProgressIndicator(Modifier.size(20.dp), color = Obsidian.OnPrimary, strokeWidth = 2.dp)
            } else {
                Icon(Icons.Filled.Star, contentDescription = null, tint = Color.White, modifier = Modifier.size(20.dp))
            }
        }
        TextField(
            value = value,
            onValueChange = onValueChange,
            placeholder = { Text(placeholder, color = Obsidian.OnSurfaceVariant, maxLines = 1) },
            singleLine = true,
            modifier = Modifier.weight(1f),
            keyboardOptions = KeyboardOptions(imeAction = ImeAction.Send),
            keyboardActions = KeyboardActions(onSend = { onSubmit() }),
            colors = TextFieldDefaults.colors(
                focusedContainerColor = Color.Transparent,
                unfocusedContainerColor = Color.Transparent,
                focusedIndicatorColor = Color.Transparent,
                unfocusedIndicatorColor = Color.Transparent,
                cursorColor = Obsidian.Primary,
            ),
        )
        Box(
            Modifier
                .clip(RoundedCornerShape(Obsidian.RadiusXl))
                .background(Obsidian.Primary)
                .alpha(if (busy || value.isBlank()) 0.5f else 1f)
                .clickable(enabled = !busy && value.isNotBlank(), onClick = onSubmit)
                .padding(horizontal = 16.dp, vertical = 10.dp),
        ) {
            Text(actionLabel.uppercase(), color = Obsidian.OnPrimary, fontWeight = FontWeight.Bold, fontSize = 12.sp, letterSpacing = 1.sp)
        }
    }
}

/** A gradient progress bar (primary -> secondary) on a recessed track. */
@Composable
fun GradientProgress(fraction: Float, modifier: Modifier = Modifier) {
    Box(
        modifier
            .fillMaxWidth()
            .height(6.dp)
            .clip(CircleShape)
            .background(Obsidian.SurfaceHighest),
    ) {
        Box(
            Modifier
                .fillMaxWidth(fraction.coerceIn(0f, 1f))
                .height(6.dp)
                .clip(CircleShape)
                .background(Obsidian.ProgressGradient),
        )
    }
}

/** A two-bar pause glyph (material-icons-core has no Pause icon). */
@Composable
fun PauseGlyph(color: Color = Color.White) {
    Row(horizontalArrangement = Arrangement.spacedBy(5.dp)) {
        repeat(2) { Box(Modifier.width(5.dp).height(20.dp).clip(RoundedCornerShape(2.dp)).background(color)) }
    }
}

@Composable
fun KeyValue(label: String, value: String, modifier: Modifier = Modifier) {
    Column(modifier) {
        SectionLabel(label)
        Spacer(Modifier.height(4.dp))
        Text(value, color = Obsidian.OnSurface, style = MaterialTheme.typography.titleMedium)
    }
}

fun formatMs(ms: Long): String {
    val total = ms / 1000
    return "%d:%02d.%d".format(total / 60, total % 60, (ms % 1000) / 100)
}
