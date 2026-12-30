package io.github.dumblysmart.niripocket.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Shapes
import androidx.compose.material3.Text
import androidx.compose.material3.darkColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import io.github.dumblysmart.niripocket.AppViewModel
import kotlinx.coroutines.delay

object Ink {
    val back = Color(0xFF0A0C11)
    val panel = Color(0xFF12151D)
    val raised = Color(0xFF1A1F2B)
    val line = Color(0xFF2A3142)
    val text = Color(0xFFE8EBF4)
    val muted = Color(0xFF949DB3)
    val accent = Color(0xFFADC6FF)
    val onAccent = Color(0xFF0A1A3A)
    val danger = Color(0xFFFFA3B8)
}

private val sharp = RoundedCornerShape(2.dp)

@Composable
fun AppTheme(content: @Composable () -> Unit) {
    MaterialTheme(
        colorScheme = darkColorScheme(
            primary = Ink.accent,
            onPrimary = Ink.onAccent,
            background = Ink.back,
            onBackground = Ink.text,
            surface = Ink.panel,
            onSurface = Ink.text,
            onSurfaceVariant = Ink.muted,
            surfaceContainer = Ink.raised,
            surfaceContainerHigh = Ink.panel,
            surfaceContainerHighest = Ink.raised,
            outline = Ink.line,
            outlineVariant = Ink.line,
            error = Ink.danger,
        ),
        shapes = Shapes(sharp, sharp, sharp, sharp, sharp),
    ) {
        CompositionLocalProvider(LocalContentColor provides Ink.text, content = content)
    }
}

/** A flat key-like button. Give it an icon, a label, or both. */
@Composable
fun Key(
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    icon: ImageVector? = null,
    label: String? = null,
    /** What the icon does, for screen readers, when there is no label. */
    description: String? = null,
    lit: Boolean = false,
    tint: Color = Ink.text,
) {
    val haptics = LocalHapticFeedback.current
    val color = if (lit) Ink.onAccent else tint
    Row(
        modifier
            .heightIn(min = 48.dp)
            .background(if (lit) Ink.accent else Ink.raised, sharp)
            .clickable(role = Role.Button) {
                haptics.performHapticFeedback(HapticFeedbackType.KeyboardTap)
                onClick()
            }
            .padding(horizontal = 10.dp),
        horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.CenterHorizontally),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (icon != null) Icon(icon, description, Modifier.size(20.dp), tint = color)
        if (label != null) Text(label, color = color, fontSize = 14.sp, maxLines = 1)
    }
}

@Composable
fun Heading(text: String, modifier: Modifier = Modifier) {
    Text(
        text,
        modifier.padding(top = 20.dp, bottom = 8.dp),
        color = Ink.muted,
        fontSize = 13.sp,
        fontWeight = FontWeight.Medium,
    )
}

/** Short messages that go away by themselves. */
@Composable
fun BoxScope.Notice(model: AppViewModel) {
    val text = model.notice ?: return
    LaunchedEffect(text) {
        delay(3500)
        model.notice = null
    }
    Box(Modifier.align(Alignment.TopCenter).safeDrawingPadding().padding(12.dp)) {
        Text(
            text,
            Modifier
                .fillMaxWidth()
                .background(Ink.raised, sharp)
                .border(1.dp, Ink.line, sharp)
                .clickable { model.notice = null }
                .padding(14.dp),
            fontSize = 14.sp,
        )
    }
}
