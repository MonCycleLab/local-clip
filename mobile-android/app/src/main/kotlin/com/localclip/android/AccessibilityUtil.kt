package com.localclip.android

import android.content.Context
import android.provider.Settings
import android.text.TextUtils

/** Helpers for checking whether our AccessibilityService is enabled. */
object AccessibilityUtil {
    private const val SERVICE = "com.localclip.android/.ClipboardAccessibilityService"

    fun isEnabled(context: Context): Boolean {
        val enabled = Settings.Secure.getString(
            context.contentResolver,
            Settings.Secure.ENABLED_ACCESSIBILITY_SERVICES
        ) ?: return false
        val colonSplitter = TextUtils.SimpleStringSplitter(':')
        colonSplitter.setString(enabled)
        val fqn = "com.localclip.android/com.localclip.android.ClipboardAccessibilityService"
        for (component in colonSplitter) {
            if (component.equals(SERVICE, ignoreCase = true) || component.equals(fqn, ignoreCase = true)) {
                return true
            }
        }
        return false
    }
}
