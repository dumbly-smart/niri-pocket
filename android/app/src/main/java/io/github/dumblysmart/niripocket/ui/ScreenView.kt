package io.github.dumblysmart.niripocket.ui

import androidx.compose.foundation.AndroidExternalSurface
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.calculateCentroid
import androidx.compose.foundation.gestures.calculatePan
import androidx.compose.foundation.gestures.calculateZoom
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.requiredSize
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.pointer.PointerEventTimeoutCancellationException
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import io.github.dumblysmart.niripocket.AppViewModel
import io.github.dumblysmart.niripocket.Core
import io.github.dumblysmart.niripocket.Link
import kotlin.math.roundToInt

private const val MAX_ZOOM = 6f

/**
 * The live desktop. One finger acts on what it touches: tap clicks, holding
 * right-clicks and dragging scrolls. Two fingers zoom and move the view.
 *
 * With [asTouchpad], touches move the desktop's pointer instead.
 */
@Composable
fun ScreenView(model: AppViewModel, modifier: Modifier = Modifier, asTouchpad: Boolean = false) {
    BoxWithConstraints(
        modifier.background(androidx.compose.ui.graphics.Color.Black).clipToBounds(),
        contentAlignment = Alignment.Center,
    ) {
        val haptics = LocalHapticFeedback.current
        val area = Size(constraints.maxWidth.toFloat(), constraints.maxHeight.toFloat())
        val output = model.desktop.outputs.firstOrNull()
        val aspect = model.videoSize?.let { (w, h) -> w.toFloat() / h }
            ?: output?.takeIf { it.height > 0 }?.let { it.width.toFloat() / it.height }
            ?: 1.6f
        val fitted = if (area.width / area.height > aspect) {
            Size(area.height * aspect, area.height)
        } else {
            Size(area.width, area.width / aspect)
        }
        var zoom by remember { mutableFloatStateOf(1f) }
        // Where the middle of the picture sits, relative to the middle of the view.
        var shift by remember { mutableStateOf(Offset.Zero) }

        fun clamp(at: Offset, scale: Float): Offset {
            val x = ((fitted.width * scale - area.width) / 2).coerceAtLeast(0f)
            val y = ((fitted.height * scale - area.height) / 2).coerceAtLeast(0f)
            return Offset(at.x.coerceIn(-x, x), at.y.coerceIn(-y, y))
        }

        val shown = clamp(shift, zoom)
        val picture = fitted * zoom

        /** From a position in this view to 0..1 on the desktop. */
        val toDesktop by rememberUpdatedState { at: Offset ->
            val corner = Offset(area.width - picture.width, area.height - picture.height) / 2f + shown
            Offset((at.x - corner.x) / picture.width, (at.y - corner.y) / picture.height)
        }
        val transform by rememberUpdatedState { centroid: Offset, pan: Offset, factor: Float ->
            val next = (zoom * factor).coerceIn(1f, MAX_ZOOM)
            // Keep what is under the fingers under the fingers.
            val fromMiddle = centroid - Offset(area.width, area.height) / 2f
            val moved = fromMiddle - (fromMiddle - shown) * (next / zoom) + pan
            zoom = next
            shift = clamp(moved, next)
        }

        val density = LocalDensity.current
        with(density) {
            AndroidExternalSurface(
                Modifier
                    .offset { IntOffset(shown.x.roundToInt(), shown.y.roundToInt()) }
                    .requiredSize(picture.width.toDp(), picture.height.toDp()),
            ) {
                onSurface { surface, _, _ ->
                    Core.setSurface(surface)
                    model.onSurface(true)
                    surface.onDestroyed {
                        model.onSurface(false)
                        Core.setSurface(null)
                    }
                }
            }
        }

        val touches = if (asTouchpad) {
            Modifier.touchpad()
        } else {
            Modifier.pointerInput(Unit) {
                awaitEachGesture {
                    val down = awaitFirstDown()
                    val start = toDesktop(down.position)
                    val onPicture = start.x in 0f..1f && start.y in 0f..1f
                    var travelled = Offset.Zero
                    var scrolling = false
                    var transforming = false
                    var held = false
                    while (true) {
                        val still = !scrolling && !transforming && !held
                        val event = try {
                            if (still) {
                                val elapsed = currentEvent.changes.first().uptimeMillis -
                                    down.uptimeMillis
                                val left = viewConfiguration.longPressTimeoutMillis - elapsed
                                withTimeout(left.coerceAtLeast(1)) { awaitPointerEvent() }
                            } else {
                                awaitPointerEvent()
                            }
                        } catch (_: PointerEventTimeoutCancellationException) {
                            held = true
                            if (onPicture) {
                                haptics.performHapticFeedback(HapticFeedbackType.LongPress)
                                Core.moveTo(start.x, start.y)
                                Core.click("Right")
                            }
                            continue
                        }
                        val pressed = event.changes.count { it.pressed }
                        if (pressed >= 2 && !scrolling && !held) {
                            transforming = true
                            val centroid = event.calculateCentroid(useCurrent = false)
                            transform(centroid, event.calculatePan(), event.calculateZoom())
                        } else if (pressed == 1 && !transforming && !held && onPicture) {
                            val step = event.calculatePan()
                            travelled += step
                            if (!scrolling && travelled.getDistance() > viewConfiguration.touchSlop) {
                                scrolling = true
                                Core.moveTo(start.x, start.y)
                            }
                            if (scrolling) {
                                // In the desktop's own pixels, so content sticks to the finger.
                                val scale = (output?.width ?: 1920) / picture.width
                                Core.scroll(-step.x * scale, -step.y * scale)
                            }
                        }
                        event.changes.forEach { it.consume() }
                        if (pressed == 0) break
                    }
                    if (scrolling) {
                        Core.scroll(0f, 0f)
                    } else if (!transforming && !held && onPicture) {
                        Core.moveTo(start.x, start.y)
                        Core.click("Left")
                    }
                }
            }
        }
        Box(Modifier.fillMaxSize().then(touches))

        val problem = when (val link = model.link) {
            Link.Connecting -> "Connecting…"
            is Link.Down -> if (link.retrying) "${link.reason} Trying again…" else link.reason
            Link.Up -> model.videoError?.let { "No picture: $it" }
        }
        if (problem != null) {
            Box(
                Modifier.fillMaxSize().background(Ink.back.copy(alpha = 0.85f)),
                contentAlignment = Alignment.Center,
            ) {
                Text(problem, Modifier.padding(24.dp), textAlign = TextAlign.Center)
            }
        }
    }
}
