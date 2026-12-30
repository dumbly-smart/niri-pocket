package io.github.dumblysmart.niripocket.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.waitForUpOrCancellation
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.pointer.PointerEventType
import androidx.compose.ui.input.pointer.changedToDown
import androidx.compose.ui.input.pointer.changedToUp
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import io.github.dumblysmart.niripocket.Core

/** Hands raw touches to the Rust core, which recognises the gestures. */
fun Modifier.touchpad() = pointerInput(Unit) {
    val down = mutableSetOf<Long>()
    try {
        awaitPointerEventScope {
            while (true) {
                val event = awaitPointerEvent()
                for (change in event.changes) {
                    val id = change.id.value
                    val x = change.position.x / density
                    val y = change.position.y / density
                    when {
                        change.changedToDown() -> {
                            down += id
                            Core.touch(id, 0, x, y)
                        }
                        change.changedToUp() -> {
                            down -= id
                            Core.touch(id, 2, x, y)
                        }
                        event.type == PointerEventType.Move && change.pressed -> {
                            // Android batches moves; the skipped ones keep motion smooth.
                            for (past in change.historical) {
                                Core.touch(id, 1, past.position.x / density, past.position.y / density)
                            }
                            Core.touch(id, 1, x, y)
                        }
                    }
                    change.consume()
                }
            }
        }
    } finally {
        // Also reached when the panel closes under a finger.
        for (id in down) Core.touch(id, 3, 0f, 0f)
    }
}

@Composable
fun TouchpadPanel() {
    Column(
        Modifier.fillMaxSize().padding(8.dp),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        Box(
            Modifier
                .weight(1f)
                .fillMaxWidth()
                .background(Ink.panel)
                .border(1.dp, Ink.line)
                .semantics { contentDescription = "Touchpad" }
                .touchpad(),
            contentAlignment = Alignment.Center,
        ) {
            Text(
                "Tap to click, two fingers to scroll\nSwipe three fingers to change window or workspace",
                Modifier.padding(24.dp),
                color = Ink.muted.copy(alpha = 0.7f),
                fontSize = 14.sp,
                lineHeight = 22.sp,
                textAlign = TextAlign.Center,
            )
        }
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            MouseKey("Left", Modifier.weight(2f))
            MouseKey("Middle", Modifier.weight(1f))
            MouseKey("Right", Modifier.weight(2f))
        }
    }
}

/** Stays pressed for as long as the finger does. */
@Composable
private fun MouseKey(button: String, modifier: Modifier) {
    Box(
        modifier
            .height(56.dp)
            .background(Ink.raised)
            .semantics { contentDescription = "$button mouse button" }
            .pointerInput(button) {
                awaitEachGesture {
                    awaitFirstDown().consume()
                    Core.button(button, true)
                    try {
                        waitForUpOrCancellation()
                    } finally {
                        Core.button(button, false)
                    }
                }
            },
        contentAlignment = Alignment.Center,
    ) {
        Text(button, color = Ink.muted, fontSize = 14.sp)
    }
}
