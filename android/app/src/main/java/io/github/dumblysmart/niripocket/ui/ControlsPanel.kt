package io.github.dumblysmart.niripocket.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.outlined.VolumeDown
import androidx.compose.material.icons.automirrored.outlined.VolumeOff
import androidx.compose.material.icons.automirrored.outlined.VolumeUp
import androidx.compose.material.icons.outlined.Bedtime
import androidx.compose.material.icons.outlined.BrightnessHigh
import androidx.compose.material.icons.outlined.BrightnessLow
import androidx.compose.material.icons.outlined.ContentCopy
import androidx.compose.material.icons.outlined.ContentPaste
import androidx.compose.material.icons.outlined.Lock
import androidx.compose.material.icons.outlined.PlayArrow
import androidx.compose.material.icons.outlined.SkipNext
import androidx.compose.material.icons.outlined.SkipPrevious
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.unit.dp
import io.github.dumblysmart.niripocket.AppViewModel
import io.github.dumblysmart.niripocket.Core
import io.github.dumblysmart.niripocket.Quality

@Composable
fun ControlsPanel(model: AppViewModel) {
    var confirmSuspend by remember { mutableStateOf(false) }
    Column(
        Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(horizontal = 12.dp)
            .padding(bottom = 16.dp),
    ) {
        Heading("Sound and media")
        Keys {
            SystemKey(Icons.AutoMirrored.Outlined.VolumeDown, "Volume down", "VolumeDown")
            SystemKey(Icons.AutoMirrored.Outlined.VolumeOff, "Mute", "ToggleMute")
            SystemKey(Icons.AutoMirrored.Outlined.VolumeUp, "Volume up", "VolumeUp")
        }
        Keys {
            SystemKey(Icons.Outlined.SkipPrevious, "Previous track", "PreviousTrack")
            SystemKey(Icons.Outlined.PlayArrow, "Play or pause", "PlayPause")
            SystemKey(Icons.Outlined.SkipNext, "Next track", "NextTrack")
        }
        Heading("Brightness")
        Keys {
            SystemKey(Icons.Outlined.BrightnessLow, "Dimmer", "BrightnessDown")
            SystemKey(Icons.Outlined.BrightnessHigh, "Brighter", "BrightnessUp")
        }
        Heading("Clipboard")
        Keys {
            Key(
                Core::getClipboard,
                Modifier.weight(1f),
                Icons.Outlined.ContentCopy,
                "From desktop",
            )
            Key(
                model::sendClipboard,
                Modifier.weight(1f),
                Icons.Outlined.ContentPaste,
                "To desktop",
            )
        }
        Heading("Picture")
        Keys {
            for (quality in Quality.entries) {
                Key(
                    { model.choose(quality) },
                    Modifier.weight(1f),
                    label = quality.label,
                    lit = quality == model.quality,
                )
            }
        }
        Heading("Session")
        Keys {
            Key({ Core.system("Lock") }, Modifier.weight(1f), Icons.Outlined.Lock, "Lock")
            Key({ confirmSuspend = true }, Modifier.weight(1f), Icons.Outlined.Bedtime, "Suspend")
        }
    }
    if (confirmSuspend) {
        AlertDialog(
            onDismissRequest = { confirmSuspend = false },
            title = { Text("Suspend ${model.remote?.name}?") },
            text = { Text("You cannot wake it from this phone.") },
            confirmButton = {
                TextButton(
                    onClick = {
                        confirmSuspend = false
                        Core.system("Suspend")
                    },
                ) { Text("Suspend", color = Ink.danger) }
            },
            dismissButton = {
                TextButton(onClick = { confirmSuspend = false }) { Text("Cancel") }
            },
        )
    }
}

@Composable
private fun Keys(content: @Composable RowScope.() -> Unit) {
    Row(
        Modifier.fillMaxWidth().padding(bottom = 6.dp),
        horizontalArrangement = Arrangement.spacedBy(6.dp),
        content = content,
    )
}

@Composable
private fun RowScope.SystemKey(icon: ImageVector, description: String, action: String) {
    Key({ Core.system(action) }, Modifier.weight(1f), icon, description = description)
}
