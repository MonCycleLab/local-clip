package com.localclip.android.core

import com.localclip.android.NativeBridge

/**
 * The core calls the app makes (v0.5.0 plan §4.7). [NativeCore] goes through
 * JNI; unit tests use a fake. Calls marked blocking run on Dispatchers.IO.
 */
interface CoreApi {
    /** Returns a node handle, or 0 on failure. */
    fun start(configJson: String): Long
    /** Blocking: stops the node and frees the handle. */
    fun free(handle: Long)
    fun listenPort(handle: Long): Int
    fun pollEvent(handle: Long): String?
    fun block(handle: Long, deviceId: String)

    fun setLatestLocal(handle: Long, clip: Clip)
    fun setLatestApplied(handle: Long, metaJson: String)
    fun invalidateLatest(handle: Long)

    /** Blocking: PullResult JSON. */
    fun foregroundPull(handle: Long, knownJson: String, deadlineMs: Int): String
    /** Blocking: FetchResult JSON. */
    fun fetchLatest(handle: Long, from: String, source: String, sourceSeq: Long, timeoutMs: Int): String
    /** Pure: DecideInput JSON → Decision JSON. */
    fun decide(inputJson: String): String
    /** Blocking (≈2 s at most): SendReport JSON or an error JSON. */
    fun broadcast(handle: Long, clip: Clip, sensitive: Boolean): String

    fun generateGroupCode(): String
}

/** Clipboard content as it goes on the wire (images always PNG). */
sealed class Clip {
    data class Text(val text: String) : Clip()
    class Image(val png: ByteArray, val width: Int, val height: Int) : Clip()
}

object NativeCore : CoreApi {
    override fun start(configJson: String) = NativeBridge.nativeStartV2(configJson)
    override fun free(handle: Long) = NativeBridge.nativeFree(handle)
    override fun listenPort(handle: Long) = NativeBridge.nativeListenPort(handle)
    override fun pollEvent(handle: Long) = NativeBridge.nativePollEvent(handle)
    override fun block(handle: Long, deviceId: String) = NativeBridge.nativeBlockDevice(handle, deviceId)

    override fun setLatestLocal(handle: Long, clip: Clip) = when (clip) {
        is Clip.Text -> NativeBridge.nativeSetLatestLocalText(handle, clip.text)
        is Clip.Image -> NativeBridge.nativeSetLatestLocalImage(handle, "png", clip.width, clip.height, clip.png)
    }

    override fun setLatestApplied(handle: Long, metaJson: String) = NativeBridge.nativeSetLatestApplied(handle, metaJson)
    override fun invalidateLatest(handle: Long) = NativeBridge.nativeInvalidateLatest(handle)
    override fun foregroundPull(handle: Long, knownJson: String, deadlineMs: Int) =
        NativeBridge.nativeForegroundPull(handle, knownJson, deadlineMs)

    override fun fetchLatest(handle: Long, from: String, source: String, sourceSeq: Long, timeoutMs: Int) =
        NativeBridge.nativeFetchLatest(handle, from, source, sourceSeq, timeoutMs)

    override fun decide(inputJson: String) = NativeBridge.nativeSyncDecide(inputJson)

    override fun broadcast(handle: Long, clip: Clip, sensitive: Boolean) = when (clip) {
        is Clip.Text -> NativeBridge.nativeBroadcastTextV2(handle, clip.text, sensitive)
        is Clip.Image -> NativeBridge.nativeBroadcastImageV2(handle, "png", clip.width, clip.height, clip.png, sensitive)
    }

    override fun generateGroupCode() = NativeBridge.nativeGenerateGroupCode()
}
