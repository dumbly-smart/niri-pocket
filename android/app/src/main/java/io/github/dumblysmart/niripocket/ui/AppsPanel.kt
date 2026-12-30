package io.github.dumblysmart.niripocket.ui

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Column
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
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import io.github.dumblysmart.niripocket.AppViewModel
import io.github.dumblysmart.niripocket.Core

@Composable
fun AppsPanel(model: AppViewModel, onLaunch: () -> Unit) {
    var query by rememberSaveable { mutableStateOf("") }
    val shown = remember(query, model.apps) {
        model.apps
            .filter {
                it.name.contains(query, ignoreCase = true) ||
                    it.description.contains(query, ignoreCase = true)
            }
            // Names that start with what was typed come first.
            .sortedBy { !it.name.startsWith(query, ignoreCase = true) }
    }
    Column(Modifier.fillMaxSize()) {
        OutlinedTextField(
            value = query,
            onValueChange = { query = it },
            modifier = Modifier.fillMaxWidth().padding(8.dp),
            placeholder = { Text("Search ${model.apps.size} apps", color = Ink.muted) },
            leadingIcon = { Icon(Icons.Outlined.Search, null, tint = Ink.muted) },
            singleLine = true,
        )
        LazyColumn(Modifier.fillMaxSize()) {
            items(shown, key = { it.id }) { app ->
                Column(
                    Modifier
                        .fillMaxWidth()
                        .clickable {
                            Core.launch(app.id)
                            onLaunch()
                        }
                        .padding(horizontal = 16.dp, vertical = 10.dp),
                ) {
                    Text(app.name, fontSize = 16.sp, maxLines = 1)
                    if (app.description.isNotEmpty()) {
                        Text(
                            app.description,
                            color = Ink.muted,
                            fontSize = 13.sp,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                }
            }
        }
    }
}
