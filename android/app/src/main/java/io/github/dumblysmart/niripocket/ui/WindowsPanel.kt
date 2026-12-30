package io.github.dumblysmart.niripocket.ui

import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.relocation.BringIntoViewRequester
import androidx.compose.foundation.relocation.bringIntoViewRequester
import androidx.compose.foundation.rememberScrollState
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.outlined.KeyboardArrowLeft
import androidx.compose.material.icons.automirrored.outlined.KeyboardArrowRight
import androidx.compose.material.icons.outlined.AspectRatio
import androidx.compose.material.icons.outlined.Close
import androidx.compose.material.icons.outlined.KeyboardArrowDown
import androidx.compose.material.icons.outlined.KeyboardArrowUp
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import io.github.dumblysmart.niripocket.AppViewModel
import io.github.dumblysmart.niripocket.Core
import io.github.dumblysmart.niripocket.Desktop
import io.github.dumblysmart.niripocket.Window
import io.github.dumblysmart.niripocket.Workspace

/** A map of the desktop: workspaces downwards, each a strip of columns, as in niri. */
@Composable
fun WindowsPanel(model: AppViewModel) {
    val desktop = model.desktop
    Column(Modifier.fillMaxSize()) {
        Row(
            Modifier.fillMaxWidth().padding(8.dp),
            horizontalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            val key = Modifier.weight(1f)
            val left = Icons.AutoMirrored.Outlined.KeyboardArrowLeft
            val right = Icons.AutoMirrored.Outlined.KeyboardArrowRight
            Key({ Core.niri("FocusColumnLeft") }, key, left, description = "Column to the left")
            Key({ Core.niri("FocusColumnRight") }, key, right, description = "Column to the right")
            Key(
                { Core.niri("FocusWorkspaceUp") },
                key,
                Icons.Outlined.KeyboardArrowUp,
                description = "Workspace above",
            )
            Key(
                { Core.niri("FocusWorkspaceDown") },
                key,
                Icons.Outlined.KeyboardArrowDown,
                description = "Workspace below",
            )
            Key(
                { Core.niri("SwitchPresetColumnWidth") },
                key,
                Icons.Outlined.AspectRatio,
                description = "Change column width",
            )
            Key(
                { desktop.windows.find { it.focused }?.let { Core.niri("CloseWindow", it.id) } },
                key,
                Icons.Outlined.Close,
                description = "Close the focused window",
                tint = Ink.danger,
            )
        }
        LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(bottom = 16.dp)) {
            items(desktop.workspaces, key = { it.id }) { workspace ->
                WorkspaceStrip(workspace, desktop)
            }
        }
    }
}

@Composable
private fun WorkspaceStrip(workspace: Workspace, desktop: Desktop) {
    val windows = desktop.windows.filter { it.workspace == workspace.id }
    val screenWidth = desktop.outputs.find { it.name == workspace.output }?.width ?: 1920
    val title = if (desktop.outputs.size > 1 && workspace.output != null) {
        "${workspace.label} on ${workspace.output}"
    } else {
        workspace.label
    }
    Column {
        Row(
            Modifier
                .fillMaxWidth()
                .clickable { Core.niri("FocusWorkspace", workspace.id) }
                .padding(horizontal = 12.dp, vertical = 12.dp),
            horizontalArrangement = Arrangement.SpaceBetween,
        ) {
            Text(
                title,
                color = if (workspace.focused) Ink.accent else Ink.text,
                fontSize = 15.sp,
                fontWeight = FontWeight.Medium,
            )
            if (windows.isEmpty()) Text("Empty", color = Ink.muted, fontSize = 14.sp)
        }
        if (windows.isNotEmpty()) {
            Row(
                Modifier.horizontalScroll(rememberScrollState()).padding(horizontal = 12.dp),
                horizontalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                // Floating windows have no column and each get their own card at the end.
                val columns = windows.groupBy { it.column?.toLong() ?: -it.id }
                    .toSortedMap(compareBy({ it < 0 }, { it }))
                for (column in columns.values) {
                    val share = column.maxOf { it.width }.toFloat() / screenWidth
                    Column(
                        Modifier.width((260 * share).coerceIn(110f, 260f).dp).height(104.dp),
                        verticalArrangement = Arrangement.spacedBy(4.dp),
                    ) {
                        for (window in column) {
                            WindowCard(window, desktop.workspaces, Modifier.weight(1f))
                        }
                    }
                }
            }
        }
    }
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun WindowCard(window: Window, workspaces: List<Workspace>, modifier: Modifier) {
    val haptics = LocalHapticFeedback.current
    var menu by remember { mutableStateOf(false) }
    val inView = remember { BringIntoViewRequester() }
    LaunchedEffect(window.focused) { if (window.focused) inView.bringIntoView() }
    Box(modifier.bringIntoViewRequester(inView)) {
        Column(
            Modifier
                .fillMaxSize()
                .background(if (window.focused) Ink.raised else Ink.panel)
                .border(1.dp, if (window.focused) Ink.accent else Ink.line)
                .combinedClickable(
                    onLongClickLabel = "Window options",
                    onLongClick = {
                        haptics.performHapticFeedback(HapticFeedbackType.LongPress)
                        menu = true
                    },
                    onClick = { Core.niri("FocusWindow", window.id) },
                )
                .padding(horizontal = 10.dp, vertical = 6.dp),
            verticalArrangement = Arrangement.Center,
        ) {
            Text(
                window.title.ifEmpty { window.appId },
                fontSize = 14.sp,
                lineHeight = 18.sp,
                maxLines = 2,
                overflow = TextOverflow.Ellipsis,
            )
            Text(
                window.appId.substringAfterLast('.') + if (window.floating) ", floating" else "",
                color = Ink.muted,
                fontSize = 12.sp,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
        DropdownMenu(menu, onDismissRequest = { menu = false }) {
            @Composable
            fun Option(label: String, danger: Boolean = false, action: () -> Unit) {
                DropdownMenuItem(
                    text = { Text(label, color = if (danger) Ink.danger else Ink.text) },
                    onClick = {
                        menu = false
                        action()
                    },
                )
            }
            Option("Fullscreen") { Core.niri("FullscreenWindow", window.id) }
            Option(if (window.floating) "Tile" else "Float") {
                Core.niri("ToggleFloating", window.id)
            }
            Option("Close", danger = true) { Core.niri("CloseWindow", window.id) }
            val others = workspaces.filter { it.id != window.workspace }
            if (others.isNotEmpty()) HorizontalDivider()
            for (workspace in others) {
                Option("Move to ${workspace.label}") { Core.moveWindow(window.id, workspace.id) }
            }
        }
    }
}
