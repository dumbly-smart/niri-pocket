package io.github.dumblysmart.niripocket

import android.view.Surface
import org.json.JSONArray
import org.json.JSONObject

/** The Rust core. Commands go in and events come out as JSON; see `crates/app`. */
object Core {
    init {
        System.loadLibrary("niri_pocket")
    }

    external fun start(dataDir: String, deviceName: String)

    /** Blocks for up to a second; null when nothing happened. */
    external fun nextEvent(): String?
    private external fun command(json: String)

    /** Phases: 0 down, 1 move, 2 up, 3 cancel. Positions are in dp. */
    external fun touch(id: Long, phase: Int, x: Float, y: Float)

    /** Returns once the previous surface is no longer in use. */
    external fun setSurface(surface: Surface?)

    private fun issue(type: String, vararg fields: Pair<String, Any>) {
        val json = JSONObject().put("type", type)
        for ((key, value) in fields) json.put(key, value)
        command(json.toString())
    }

    private fun send(message: Any) = issue("send", "message" to message)

    private fun send(name: String, vararg fields: Pair<String, Any>) {
        val body = JSONObject()
        for ((key, value) in fields) body.put(key, value)
        send(JSONObject().put(name, body))
    }

    fun discover() = issue("discover")
    fun connect(fingerprint: String) = issue("connect", "fingerprint" to fingerprint)
    fun disconnect() = issue("disconnect")
    fun forget(fingerprint: String) = issue("forget", "fingerprint" to fingerprint)
    fun pair(addresses: List<String>, code: String) =
        issue("pair", "addresses" to JSONArray(addresses), "code" to code)

    fun startVideo(quality: Quality) = send(
        "StartVideo",
        "output" to JSONObject.NULL,
        "max_width" to quality.width,
        "max_height" to quality.height,
        "fps" to quality.fps,
        "bitrate_kbps" to quality.kbps,
    )

    fun moveTo(x: Float, y: Float) =
        send("PointerPosition", "x" to x.toDouble(), "y" to y.toDouble())

    fun button(button: String, pressed: Boolean) =
        send("PointerButton", "button" to button, "pressed" to pressed)

    fun click(button: String) {
        button(button, true)
        button(button, false)
    }

    fun scroll(dx: Float, dy: Float) =
        send("Scroll", "dx" to dx.toDouble(), "dy" to dy.toDouble())

    fun key(code: Int, pressed: Boolean) = send("Key", "code" to code, "pressed" to pressed)

    fun tap(code: Int) {
        key(code, true)
        key(code, false)
    }

    fun text(text: String) = send(JSONObject().put("Text", text))

    /** A niri action without arguments. */
    fun niri(action: String) = send(JSONObject().put("Niri", action))
    fun niri(action: String, id: Long) =
        send(JSONObject().put("Niri", JSONObject().put(action, id)))

    fun moveWindow(window: Long, workspace: Long) = send(
        JSONObject().put(
            "Niri",
            JSONObject().put(
                "MoveWindowToWorkspace",
                JSONObject().put("window", window).put("workspace", workspace),
            ),
        ),
    )

    fun system(action: String) = send(JSONObject().put("System", action))
    fun listApps() = send("ListApps" as Any)
    fun launch(id: String) = send(JSONObject().put("LaunchApp", id))
    fun listShortcuts() = send("ListShortcuts" as Any)
    fun runShortcut(keys: String) = send(JSONObject().put("RunShortcut", keys))
    fun getClipboard() = send("GetClipboard" as Any)
    fun setClipboard(text: String) = send(JSONObject().put("SetClipboard", text))
}
