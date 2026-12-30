package io.github.dumblysmart.niripocket

import android.app.Activity
import android.app.Application
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.net.Uri
import android.os.Build
import android.util.Log
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import com.google.mlkit.vision.barcode.common.Barcode
import com.google.mlkit.vision.codescanner.GmsBarcodeScannerOptions
import com.google.mlkit.vision.codescanner.GmsBarcodeScanning
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONException
import org.json.JSONObject

sealed interface Link {
    data object Connecting : Link
    data object Up : Link
    data class Down(val reason: String, val retrying: Boolean) : Link
}

/** What the pairing dialog is working on. */
data class Pairing(
    val name: String?,
    val address: String,
    val code: String = "",
    val busy: Boolean = false,
    val error: String? = null,
)

class AppViewModel(private val app: Application) : AndroidViewModel(app) {
    private val settings = app.getSharedPreferences("settings", Context.MODE_PRIVATE)

    var hosts by mutableStateOf(emptyList<Host>())
        private set
    var searched by mutableStateOf(false)
        private set
    var pairing by mutableStateOf<Pairing?>(null)

    /** The desktop being controlled. */
    var remote by mutableStateOf<Host?>(null)
        private set
    var link by mutableStateOf<Link>(Link.Connecting)
        private set
    var desktop by mutableStateOf(Desktop())
        private set
    var apps by mutableStateOf(emptyList<DesktopApp>())
        private set
    var shortcuts by mutableStateOf(emptyList<Shortcut>())
        private set
    var videoSize by mutableStateOf<Pair<Int, Int>?>(null)
        private set
    var videoError by mutableStateOf<String?>(null)
        private set
    var notice by mutableStateOf<String?>(null)

    var quality by mutableStateOf(
        Quality.entries.find { it.name == settings.getString("quality", null) } ?: Quality.Balanced,
    )
        private set

    private var visible = false
    private var hasSurface = false

    init {
        Core.start(app.filesDir.path, Build.MODEL)
        viewModelScope.launch(Dispatchers.IO) {
            while (isActive) {
                val event = Core.nextEvent() ?: continue
                withContext(Dispatchers.Main) {
                    try {
                        handle(JSONObject(event))
                    } catch (e: JSONException) {
                        Log.e("niri-pocket", "unexpected event", e)
                    }
                }
            }
        }
        viewModelScope.launch {
            while (isActive) {
                if (visible && remote == null) Core.discover()
                delay(4000)
            }
        }
    }

    private fun handle(event: JSONObject) {
        when (event.getString("type")) {
            "hosts" -> {
                hosts = parseHosts(event.getJSONArray("hosts"))
                searched = true
            }
            "paired" -> {
                pairing = null
                hosts.find { it.fingerprint == event.getString("fingerprint") }?.let(::open)
            }
            "pair_failed" ->
                pairing = pairing?.copy(busy = false, code = "", error = event.getString("reason"))
            // Late events of a connection that was just closed must not bring it back.
            else -> if (remote != null) handleRemote(event)
        }
    }

    private fun handleRemote(event: JSONObject) {
        when (event.getString("type")) {
            "connecting" -> if (link !is Link.Down) link = Link.Connecting
            "connected" -> {
                link = Link.Up
                startVideo()
                Core.listApps()
                Core.listShortcuts()
            }
            "lost" -> link = Link.Down(event.getString("reason"), event.getBoolean("retrying"))
            "host" -> {
                val message = event.getJSONObject("message")
                when (message.keys().next()) {
                    "Desktop" -> desktop = parseDesktop(message.getJSONObject("Desktop"))
                    "Apps" -> apps = parseApps(message.getJSONArray("Apps"))
                    "Shortcuts" ->
                        shortcuts = parseShortcuts(message.getJSONArray("Shortcuts"))
                    "Error" -> notice = message.getString("Error")
                    "VideoStarted" -> {
                        val video = message.getJSONObject("VideoStarted")
                        videoSize = video.getInt("width") to video.getInt("height")
                        videoError = null
                    }
                    "VideoStopped" ->
                        videoError = message.getJSONObject("VideoStopped").getString("reason")
                    "Clipboard" -> {
                        val text = message.getString("Clipboard")
                        if (text.isEmpty()) {
                            notice = "The desktop's clipboard has no text."
                        } else {
                            clipboard.setPrimaryClip(ClipData.newPlainText(null, text))
                            // Android 13 and later show their own confirmation.
                            if (Build.VERSION.SDK_INT < 33) notice = "Copied from the desktop."
                        }
                    }
                }
            }
        }
    }

    private val clipboard get() = app.getSystemService(ClipboardManager::class.java)

    fun sendClipboard() {
        val text = clipboard.primaryClip?.getItemAt(0)?.coerceToText(app)?.toString()
        if (text.isNullOrEmpty()) {
            notice = "This phone's clipboard is empty."
        } else {
            Core.setClipboard(text)
            notice = "Sent to the desktop's clipboard."
        }
    }

    fun open(host: Host) {
        remote = host
        link = Link.Connecting
        desktop = Desktop()
        apps = emptyList()
        shortcuts = emptyList()
        videoSize = null
        videoError = null
        Core.connect(host.fingerprint)
    }

    fun close() {
        remote = null
        Core.disconnect()
        Core.discover()
    }

    fun retry() {
        remote?.let(::open)
    }

    fun forget(host: Host) = Core.forget(host.fingerprint)

    fun onVisible(now: Boolean) {
        if (visible == now) return
        visible = now
        // Nothing runs in the background: the connection returns with the app.
        remote?.let { if (now) open(it) else Core.disconnect() }
        if (now && remote == null) Core.discover()
    }

    fun onSurface(present: Boolean) {
        hasSurface = present
        // A new surface needs a stream that starts with a full picture.
        if (present && link == Link.Up) startVideo()
    }

    fun startVideo() {
        videoError = null
        if (hasSurface) Core.startVideo(quality)
    }

    fun choose(new: Quality) {
        quality = new
        settings.edit().putString("quality", new.name).apply()
        startVideo()
    }

    fun submitCode(code: String) {
        val current = pairing ?: return
        pairing = current.copy(code = code, busy = true, error = null)
        Core.pair(current.address.split(',').filter { it.isNotBlank() }, code)
    }

    /** Read the QR code shown by `niri-pocket pair`. */
    fun scan(activity: Activity) {
        val options = GmsBarcodeScannerOptions.Builder()
            .setBarcodeFormats(Barcode.FORMAT_QR_CODE)
            .enableAutoZoom()
            .build()
        GmsBarcodeScanning.getClient(activity, options).startScan()
            .addOnSuccessListener { code ->
                val link = code.rawValue?.let(Uri::parse)
                if (link == null || !openPairingLink(link)) {
                    notice = "That is not a niri pocket code. Run niri-pocket pair on the desktop."
                }
            }
            .addOnFailureListener {
                Log.w("niri-pocket", "scanner failed", it)
                notice = "The scanner is not available. Use the camera app or type the code."
            }
    }

    /**
     * Pair from `niripocket://pair?c=CODE&a=ADDRESS,ADDRESS`, the desktop's QR code.
     * Returns whether [link] was a pairing link at all.
     */
    fun openPairingLink(link: Uri): Boolean {
        if (link.scheme != "niripocket" || link.host != "pair") return false
        val code = link.getQueryParameter("c").orEmpty().filter(Char::isDigit)
        val addresses = link.getQueryParameter("a").orEmpty()
        if (code.length != CODE_LENGTH || addresses.isBlank()) {
            notice = "That pairing link is incomplete."
            return true
        }
        if (remote != null) close()
        pairing = Pairing(name = null, address = addresses)
        submitCode(code)
        return true
    }

    companion object {
        const val CODE_LENGTH = 6
    }
}
