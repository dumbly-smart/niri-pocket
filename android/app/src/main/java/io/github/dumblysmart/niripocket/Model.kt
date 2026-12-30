package io.github.dumblysmart.niripocket

import org.json.JSONArray
import org.json.JSONObject

data class Host(
    val fingerprint: String,
    val name: String,
    val address: String,
    val paired: Boolean,
    val online: Boolean,
    val pairing: Boolean,
)

data class Output(val name: String, val width: Int, val height: Int)

data class Workspace(
    val id: Long,
    val index: Int,
    val name: String?,
    val output: String?,
    val active: Boolean,
    val focused: Boolean,
    val urgent: Boolean,
) {
    val label get() = name ?: "Workspace $index"
}

data class Window(
    val id: Long,
    val title: String,
    val appId: String,
    val workspace: Long?,
    val focused: Boolean,
    val floating: Boolean,
    val urgent: Boolean,
    /** Column in the scrolling layout; null for floating windows. */
    val column: Int?,
    val width: Int,
)

data class Desktop(
    val outputs: List<Output> = emptyList(),
    val workspaces: List<Workspace> = emptyList(),
    val windows: List<Window> = emptyList(),
)

data class DesktopApp(val id: String, val name: String, val description: String)

/** A key binding from the desktop's niri configuration. */
data class Shortcut(val keys: String, val title: String, val group: String)

enum class Quality(
    val label: String,
    val width: Int,
    val height: Int,
    val fps: Int,
    val kbps: Int,
) {
    Saver("Data saver", 1280, 800, 30, 2_500),
    Balanced("Balanced", 1600, 1000, 60, 8_000),
    Sharp("Sharp", 1920, 1200, 60, 16_000),
}

private fun <T> JSONArray.map(parse: (JSONObject) -> T): List<T> =
    List(length()) { parse(getJSONObject(it)) }

private fun JSONObject.textOrNull(key: String) = if (isNull(key)) null else getString(key)

fun parseHosts(json: JSONArray) = json.map {
    Host(
        fingerprint = it.getString("fingerprint"),
        name = it.getString("name"),
        address = it.getString("address"),
        paired = it.getBoolean("paired"),
        online = it.getBoolean("online"),
        pairing = it.getBoolean("pairing"),
    )
}

fun parseDesktop(json: JSONObject) = Desktop(
    outputs = json.getJSONArray("outputs").map {
        Output(it.getString("name"), it.getInt("width"), it.getInt("height"))
    },
    workspaces = json.getJSONArray("workspaces").map {
        Workspace(
            id = it.getLong("id"),
            index = it.getInt("index"),
            name = it.textOrNull("name"),
            output = it.textOrNull("output"),
            active = it.getBoolean("active"),
            focused = it.getBoolean("focused"),
            urgent = it.getBoolean("urgent"),
        )
    },
    windows = json.getJSONArray("windows").map {
        Window(
            id = it.getLong("id"),
            title = it.getString("title"),
            appId = it.getString("app_id"),
            workspace = if (it.isNull("workspace")) null else it.getLong("workspace"),
            focused = it.getBoolean("focused"),
            floating = it.getBoolean("floating"),
            urgent = it.getBoolean("urgent"),
            column = it.optJSONArray("position")?.getInt(0),
            width = it.getInt("width"),
        )
    },
)

fun parseShortcuts(json: JSONArray) = json.map {
    Shortcut(it.getString("keys"), it.getString("title"), it.getString("group"))
}

fun parseApps(json: JSONArray) = json.map {
    DesktopApp(it.getString("id"), it.getString("name"), it.getString("description"))
}
