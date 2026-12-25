package com.localclip.android

import android.app.Application

/** Holds the one [AppController] across activity recreation. */
class LocalClipApp : Application() {
    val controller by lazy { AppController(this) }

    override fun onCreate() {
        super.onCreate()
        NativeBridge.nativeInitLogging()
    }
}
