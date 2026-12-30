package io.github.dumblysmart.niripocket.ui

import androidx.activity.compose.LocalActivity
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.asPaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Add
import androidx.compose.material.icons.outlined.DesktopWindows
import androidx.compose.material.icons.outlined.MoreVert
import androidx.compose.material.icons.outlined.QrCodeScanner
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import io.github.dumblysmart.niripocket.AppViewModel
import io.github.dumblysmart.niripocket.Host
import io.github.dumblysmart.niripocket.Pairing

@Composable
fun HomeScreen(model: AppViewModel) {
    val activity = LocalActivity.current
    val insets = WindowInsets.safeDrawing.asPaddingValues()
    val (paired, nearby) = model.hosts.partition { it.paired }
    Box(Modifier.fillMaxSize().background(Ink.back)) {
        LazyColumn(
            Modifier.fillMaxSize(),
            contentPadding = PaddingValues(
                start = 20.dp,
                end = 20.dp,
                top = insets.calculateTopPadding() + 32.dp,
                bottom = insets.calculateBottomPadding() + 24.dp,
            ),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            item {
                Text(
                    "Desktops",
                    Modifier.padding(bottom = 12.dp),
                    fontSize = 32.sp,
                    fontWeight = FontWeight.SemiBold,
                )
            }
            items(paired, key = { it.fingerprint }) { host ->
                HostRow(
                    host,
                    status = if (host.online) "Online" else "Not found on this network",
                    onClick = { model.open(host) },
                    onForget = { model.forget(host) },
                )
            }
            if (nearby.isNotEmpty()) {
                item { Heading("Nearby") }
                items(nearby, key = { it.fingerprint }) { host ->
                    HostRow(
                        host,
                        status = if (host.pairing) "Ready to pair" else "Not paired",
                        onClick = { model.pairing = Pairing(host.name, host.address) },
                    )
                }
            }
            if (paired.isEmpty() && nearby.isEmpty()) {
                item {
                    Text(
                        if (model.searched) {
                            "No desktops found yet. On your niri desktop, run niri-pocket serve, " +
                                "then niri-pocket pair, and scan the QR code it shows."
                        } else {
                            "Looking for desktops…"
                        },
                        color = Ink.muted,
                        fontSize = 16.sp,
                        lineHeight = 24.sp,
                    )
                }
            }
            item {
                Row(
                    Modifier.padding(top = 16.dp),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    Key(
                        onClick = { activity?.let(model::scan) },
                        icon = Icons.Outlined.QrCodeScanner,
                        label = "Scan QR code",
                        lit = paired.isEmpty(),
                    )
                    Key(
                        onClick = { model.pairing = Pairing(name = null, address = "") },
                        icon = Icons.Outlined.Add,
                        label = "Add by address",
                    )
                }
            }
        }
    }
    model.pairing?.let { PairDialog(model, it) }
}

@Composable
private fun HostRow(
    host: Host,
    status: String,
    onClick: () -> Unit,
    onForget: (() -> Unit)? = null,
) {
    var menu by remember { mutableStateOf(false) }
    Row(
        Modifier
            .fillMaxWidth()
            .background(Ink.panel)
            .clickable(onClick = onClick)
            .padding(start = 16.dp, top = 14.dp, bottom = 14.dp, end = 4.dp),
        horizontalArrangement = Arrangement.spacedBy(16.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(
            Icons.Outlined.DesktopWindows,
            contentDescription = null,
            Modifier.size(28.dp),
            tint = if (host.online) Ink.accent else Ink.muted,
        )
        Column(Modifier.weight(1f)) {
            Text(
                host.name,
                fontSize = 18.sp,
                fontWeight = FontWeight.Medium,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            Text(status, color = Ink.muted, fontSize = 14.sp)
        }
        if (onForget != null) {
            Box {
                IconButton(onClick = { menu = true }) {
                    Icon(Icons.Outlined.MoreVert, "Options for ${host.name}", tint = Ink.muted)
                }
                DropdownMenu(menu, onDismissRequest = { menu = false }) {
                    DropdownMenuItem(
                        text = { Text("Remove", color = Ink.danger) },
                        onClick = {
                            menu = false
                            onForget()
                        },
                    )
                }
            }
        }
    }
}

@Composable
private fun PairDialog(model: AppViewModel, pairing: Pairing) {
    val focus = remember { FocusRequester() }
    val askAddress = remember { pairing.address.isEmpty() }
    val length = AppViewModel.CODE_LENGTH
    LaunchedEffect(Unit) { focus.requestFocus() }
    AlertDialog(
        onDismissRequest = { model.pairing = null },
        title = { Text(pairing.name?.let { "Pair with $it" } ?: "Pair a desktop") },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                Text(
                    if (pairing.busy) "Pairing…" else "Run niri-pocket pair there and enter the code.",
                    color = Ink.muted,
                )
                if (askAddress) {
                    OutlinedTextField(
                        value = pairing.address,
                        onValueChange = { model.pairing = pairing.copy(address = it, error = null) },
                        modifier = Modifier.fillMaxWidth().focusRequester(focus),
                        enabled = !pairing.busy,
                        label = { Text("Address") },
                        placeholder = { Text("192.168.1.20", color = Ink.muted) },
                        singleLine = true,
                        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri),
                    )
                }
                OutlinedTextField(
                    value = pairing.code,
                    onValueChange = { typed ->
                        val code = typed.filter(Char::isDigit).take(length)
                        model.pairing = pairing.copy(code = code, error = null)
                        if (code.length == length && pairing.address.isNotBlank()) {
                            model.submitCode(code)
                        }
                    },
                    modifier = Modifier
                        .fillMaxWidth()
                        .then(if (askAddress) Modifier else Modifier.focusRequester(focus)),
                    enabled = !pairing.busy,
                    label = { Text("Code") },
                    singleLine = true,
                    isError = pairing.error != null,
                    supportingText = pairing.error?.let { { Text(it) } },
                    textStyle = TextStyle(
                        fontFamily = FontFamily.Monospace,
                        fontSize = 24.sp,
                        letterSpacing = 6.sp,
                    ),
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.NumberPassword),
                )
            }
        },
        confirmButton = {
            TextButton(
                onClick = { model.submitCode(pairing.code) },
                enabled = !pairing.busy && pairing.code.length == length &&
                    pairing.address.isNotBlank(),
            ) { Text("Pair") }
        },
        dismissButton = {
            TextButton(onClick = { model.pairing = null }) { Text("Cancel") }
        },
    )
}
