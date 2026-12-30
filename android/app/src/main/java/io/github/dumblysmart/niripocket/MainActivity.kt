package io.github.dumblysmart.niripocket

import android.content.Intent
import android.graphics.Color
import android.os.Bundle
import android.view.WindowManager
import androidx.activity.ComponentActivity
import androidx.activity.SystemBarStyle
import androidx.activity.compose.BackHandler
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.viewModels
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.DisposableEffect
import androidx.compose.ui.Modifier
import io.github.dumblysmart.niripocket.ui.AppTheme
import io.github.dumblysmart.niripocket.ui.HomeScreen
import io.github.dumblysmart.niripocket.ui.Notice
import io.github.dumblysmart.niripocket.ui.RemoteScreen

class MainActivity : ComponentActivity() {
    private val model: AppViewModel by viewModels()

    override fun onCreate(savedInstanceState: Bundle?) {
        enableEdgeToEdge(
            SystemBarStyle.dark(Color.TRANSPARENT),
            SystemBarStyle.dark(Color.TRANSPARENT),
        )
        super.onCreate(savedInstanceState)
        if (savedInstanceState == null) followLink(intent)
        setContent {
            AppTheme {
                Box(Modifier.fillMaxSize()) {
                    if (model.remote == null) {
                        HomeScreen(model)
                    } else {
                        BackHandler { model.close() }
                        DisposableEffect(Unit) {
                            val awake = WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON
                            window.addFlags(awake)
                            onDispose { window.clearFlags(awake) }
                        }
                        RemoteScreen(model)
                    }
                    Notice(model)
                }
            }
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        followLink(intent)
    }

    private fun followLink(intent: Intent) {
        if (intent.action == Intent.ACTION_VIEW) intent.data?.let(model::openPairingLink)
    }

    override fun onStart() {
        super.onStart()
        model.onVisible(true)
    }

    override fun onStop() {
        super.onStop()
        if (!isChangingConfigurations) model.onVisible(false)
    }
}
