package com.localclip.android

import android.accessibilityservice.AccessibilityService
import android.util.Log
import android.view.accessibility.AccessibilityEvent

/**
 * The accessibility binding serves two purposes here:
 *   1. Keeps the app process alive in the background so clipboard sync keeps
 *      running after the UI is closed.
 *   2. Grants background clipboard read access (apps with an active
 *      accessibility service are exempt from the Android 10+ background
 *      clipboard restriction).
 *
 * The actual clipboard monitoring lives in [LocalClipController]; this service
 * just ensures it's started.
 */
class ClipboardAccessibilityService : AccessibilityService() {
    override fun onServiceConnected() {
        super.onServiceConnected()
        Log.i("LocalClip", "accessibility service connected")
        LocalClipController.ensureStarted(applicationContext)
        LocalClipController.refreshAccessibilityState()
    }

    override fun onAccessibilityEvent(event: AccessibilityEvent?) {
        // We don't inspect UI; the binding alone is what we need.
    }

    override fun onInterrupt() {}
}
