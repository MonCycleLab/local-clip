package com.localclip.android

import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import com.localclip.android.ui.AppScreen
import com.localclip.android.ui.theme.LocalClipTheme

/**
 * Plan §5.1 / §7.3: node up in onStart, sync on the first window focus
 * (Android 10+ reads the clipboard only with focus), node down in onStop.
 */
class MainActivity : ComponentActivity() {
    private val controller by lazy { (application as LocalClipApp).controller }

    override fun onCreate(savedInstanceState: Bundle?) {
        enableEdgeToEdge()
        super.onCreate(savedInstanceState)
        setContent {
            LocalClipTheme { AppScreen(controller) }
        }
    }

    override fun onStart() {
        super.onStart()
        controller.onStart()
    }

    override fun onWindowFocusChanged(hasFocus: Boolean) {
        super.onWindowFocusChanged(hasFocus)
        controller.onWindowFocusChanged(hasFocus)
    }

    override fun onStop() {
        controller.onStop()
        super.onStop()
    }
}
