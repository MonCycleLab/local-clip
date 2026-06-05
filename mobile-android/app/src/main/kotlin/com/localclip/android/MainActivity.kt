package com.localclip.android

import android.Manifest
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Build
import android.os.Bundle
import android.provider.Settings
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.core.content.ContextCompat
import com.localclip.android.ui.AppScreen

class MainActivity : ComponentActivity() {
    private val requestNotifPermission = registerForActivityResult(
        ActivityResultContracts.RequestPermission()
    ) { /* outcome doesn't gate the service — the OS still grants it */ }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        // Ask for POST_NOTIFICATIONS on Android 13+. The fgs runs either way;
        // this just makes its minimal notification actually visible.
        if (Build.VERSION.SDK_INT >= 33 &&
            ContextCompat.checkSelfPermission(this, Manifest.permission.POST_NOTIFICATIONS)
                != PackageManager.PERMISSION_GRANTED
        ) {
            requestNotifPermission.launch(Manifest.permission.POST_NOTIFICATIONS)
        }
        // Start the foreground service so background clipboard read works
        // even when LocalClip itself is in the background.
        SyncForegroundService.start(this)

        LocalClipController.ensureStarted(applicationContext)
        setContent {
            MaterialTheme {
                Surface {
                    AppScreen(
                        onOpenAccessibilitySettings = {
                            startActivity(Intent(Settings.ACTION_ACCESSIBILITY_SETTINGS))
                        }
                    )
                }
            }
        }
    }

    override fun onResume() {
        super.onResume()
        LocalClipController.refreshAccessibilityState()
        // If the user copied something in another app while we were
        // backgrounded *and* the listener didn't fire (Android 10+ may drop
        // the callback), we still pick it up the moment they return here.
        // The Rust hash guard makes this safe against Mac→Android→Mac echo.
        LocalClipController.readCurrentClipboard()
    }
}
