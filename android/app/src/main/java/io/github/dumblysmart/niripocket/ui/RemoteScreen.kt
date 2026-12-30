package io.github.dumblysmart.niripocket.ui

import android.content.res.Configuration
import androidx.activity.compose.BackHandler
import androidx.activity.compose.LocalActivity
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.outlined.ArrowBack
import androidx.compose.material.icons.outlined.Apps
import androidx.compose.material.icons.outlined.Bolt
import androidx.compose.material.icons.outlined.GridView
import androidx.compose.material.icons.outlined.Keyboard
import androidx.compose.material.icons.outlined.KeyboardHide
import androidx.compose.material.icons.outlined.TouchApp
import androidx.compose.material.icons.outlined.Tune
import androidx.compose.material.icons.outlined.ViewColumn
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import io.github.dumblysmart.niripocket.AppViewModel
import io.github.dumblysmart.niripocket.Core
import io.github.dumblysmart.niripocket.Link

private enum class Tab(val label: String, val icon: ImageVector) {
    Windows("Windows", Icons.Outlined.ViewColumn),
    Touchpad("Touchpad", Icons.Outlined.TouchApp),
    Shortcuts("Shortcuts", Icons.Outlined.Bolt),
    Apps("Apps", Icons.Outlined.Apps),
    Controls("Controls", Icons.Outlined.Tune),
}

@Composable
fun RemoteScreen(model: AppViewModel) {
    if (LocalConfiguration.current.orientation == Configuration.ORIENTATION_LANDSCAPE) {
        Landscape(model)
    } else {
        Portrait(model)
    }
}

@Composable
private fun Portrait(model: AppViewModel) {
    var tab by rememberSaveable { mutableStateOf(Tab.Windows) }
    // The keyboard takes the panel's place, whichever tab is open.
    var typing by rememberSaveable { mutableStateOf(false) }
    BackHandler(typing) { typing = false }
    Column(
        Modifier.fillMaxSize().background(Ink.back).statusBarsPadding().imePadding()
            .navigationBarsPadding(),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            IconButton(onClick = model::close) {
                Icon(Icons.AutoMirrored.Outlined.ArrowBack, "Back to desktops")
            }
            Text(
                model.remote?.name.orEmpty(),
                Modifier.weight(1f),
                fontSize = 18.sp,
                fontWeight = FontWeight.Medium,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            IconButton(onClick = { Core.niri("ToggleOverview") }) {
                Icon(Icons.Outlined.GridView, "Overview")
            }
            IconButton(onClick = { typing = !typing }) {
                Icon(
                    if (typing) Icons.Outlined.KeyboardHide else Icons.Outlined.Keyboard,
                    if (typing) "Hide keyboard" else "Type on the desktop",
                    tint = if (typing) Ink.accent else Ink.text,
                )
            }
        }
        ScreenView(model, Modifier.fillMaxWidth().aspectRatio(1.6f))
        val link = model.link
        if (link is Link.Down && !link.retrying) {
            Key(model::retry, Modifier.padding(16.dp), label = "Try again")
        }
        Box(Modifier.weight(1f).fillMaxWidth()) {
            if (typing) {
                KeyboardPanel()
            } else when (tab) {
                Tab.Windows -> WindowsPanel(model)
                Tab.Touchpad -> TouchpadPanel()
                Tab.Shortcuts -> ShortcutsPanel(model)
                Tab.Apps -> AppsPanel(model, onLaunch = { tab = Tab.Windows })
                Tab.Controls -> ControlsPanel(model)
            }
        }
        if (!typing) Row(Modifier.fillMaxWidth().background(Ink.panel)) {
            for (t in Tab.entries) {
                val color = if (t == tab) Ink.accent else Ink.muted
                Column(
                    Modifier
                        .weight(1f)
                        .clickable(role = Role.Tab) { tab = t }
                        .padding(vertical = 10.dp),
                    horizontalAlignment = Alignment.CenterHorizontally,
                    verticalArrangement = Arrangement.spacedBy(4.dp),
                ) {
                    Icon(t.icon, contentDescription = null, Modifier.size(22.dp), tint = color)
                    Text(t.label, color = color, fontSize = 12.sp, maxLines = 1)
                }
            }
        }
    }
}

/** The desktop alone, with a thin strip of controls beside it. */
@Composable
private fun Landscape(model: AppViewModel) {
    var pad by rememberSaveable { mutableStateOf(false) }
    var typing by rememberSaveable { mutableStateOf(false) }
    val window = LocalActivity.current?.window
    DisposableEffect(window) {
        val bars = window?.let { WindowCompat.getInsetsController(it, it.decorView) }
        bars?.systemBarsBehavior =
            WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
        bars?.hide(WindowInsetsCompat.Type.systemBars())
        onDispose { bars?.show(WindowInsetsCompat.Type.systemBars()) }
    }
    Row(Modifier.fillMaxSize().background(Ink.back).imePadding()) {
        Column(Modifier.weight(1f).fillMaxHeight()) {
            ScreenView(model, Modifier.weight(1f).fillMaxWidth(), asTouchpad = pad)
            if (typing) TypingField(Modifier.fillMaxWidth())
        }
        Column(
            Modifier.width(56.dp).fillMaxHeight().padding(4.dp),
            verticalArrangement = Arrangement.spacedBy(4.dp),
        ) {
            val key = Modifier.fillMaxWidth().weight(1f, fill = false)
            Key(
                model::close,
                key,
                Icons.AutoMirrored.Outlined.ArrowBack,
                description = "Back to desktops",
            )
            Key(
                { pad = !pad },
                key,
                Icons.Outlined.TouchApp,
                description = "Use the screen as a touchpad",
                lit = pad,
            )
            Key(
                { typing = !typing },
                key,
                Icons.Outlined.Keyboard,
                description = "Keyboard",
                lit = typing,
            )
            Key(
                { Core.niri("ToggleOverview") },
                key,
                Icons.Outlined.GridView,
                description = "Overview",
            )
        }
    }
}
