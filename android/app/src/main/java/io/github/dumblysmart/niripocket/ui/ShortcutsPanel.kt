package io.github.dumblysmart.niripocket.ui

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Search
import androidx.compose.material3.Icon
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import io.github.dumblysmart.niripocket.AppViewModel
import io.github.dumblysmart.niripocket.Core

/** Every key binding the desktop has, to run with a tap. */
@Composable
fun ShortcutsPanel(model: AppViewModel) {
    val haptics = LocalHapticFeedback.current
    var query by rememberSaveable { mutableStateOf("") }
    // The configuration may have changed since the last look.
    LaunchedEffect(Unit) { Core.listShortcuts() }
    val groups = remember(query, model.shortcuts) {
        model.shortcuts
            .filter {
                it.title.contains(query, ignoreCase = true) ||
                    it.keys.contains(query, ignoreCase = true)
            }
            .groupBy { it.group }
    }
    Column(Modifier.fillMaxSize()) {
        OutlinedTextField(
            value = query,
            onValueChange = { query = it },
            modifier = Modifier.fillMaxWidth().padding(8.dp),
            placeholder = { Text("Search ${model.shortcuts.size} shortcuts", color = Ink.muted) },
            leadingIcon = { Icon(Icons.Outlined.Search, null, tint = Ink.muted) },
            singleLine = true,
        )
        LazyColumn(Modifier.fillMaxSize()) {
            for ((group, shortcuts) in groups) {
                item(key = group) { Heading(group, Modifier.padding(horizontal = 16.dp)) }
                items(shortcuts, key = { it.keys }) { shortcut ->
                    Row(
                        Modifier
                            .fillMaxWidth()
                            .clickable {
                                haptics.performHapticFeedback(HapticFeedbackType.KeyboardTap)
                                Core.runShortcut(shortcut.keys)
                            }
                            .padding(horizontal = 16.dp, vertical = 13.dp),
                        horizontalArrangement = Arrangement.spacedBy(12.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text(
                            shortcut.title,
                            Modifier.weight(1f),
                            fontSize = 16.sp,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                        Text(
                            shortcut.keys.replace("+", " + ").replace('_', ' '),
                            color = Ink.accent,
                            fontSize = 13.sp,
                            maxLines = 1,
                        )
                    }
                }
            }
        }
    }
}
