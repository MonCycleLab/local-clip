package com.localclip.android

/**
 * Thin Kotlin facade over the Rust JNI bridge (`localclip-jni`).
 *
 * Mirrors the C-ABI in `localclip-ffi`: a node handle is a `Long`, events are
 * pulled as JSON strings, peers are a JSON array.
 */
object NativeBridge {
    init {
        System.loadLibrary("localclip_jni")
    }

    external fun nativeInitLogging()
    external fun nativeGenerateGroupCode(): String
    external fun nativeStart(deviceId: String, deviceName: String, groupCode: String, port: Int): Long
    external fun nativeListenPort(handle: Long): Int
    external fun nativeBroadcastText(handle: Long, text: String)
    external fun nativeBroadcastImage(handle: Long, format: String, width: Int, height: Int, data: ByteArray)
    external fun nativePollEvent(handle: Long): String?
    external fun nativePeersJson(handle: Long): String
    external fun nativeBlockDevice(handle: Long, deviceId: String)
    external fun nativeUnblockDevice(handle: Long, deviceId: String)
    external fun nativeFree(handle: Long)

    // v0.5.0 (docs/v0.5.0/plan.md §4.7). JSON shapes as in the C header;
    // the blocking ones (pull, fetch, broadcast*V2) run on Dispatchers.IO.
    external fun nativeStartV2(configJson: String): Long
    external fun nativeSetLatestLocalText(handle: Long, text: String)
    external fun nativeSetLatestLocalImage(handle: Long, format: String, width: Int, height: Int, data: ByteArray)
    external fun nativeSetLatestApplied(handle: Long, metaJson: String)
    external fun nativeInvalidateLatest(handle: Long)
    external fun nativeForegroundPull(handle: Long, knownJson: String, deadlineMs: Int): String
    external fun nativeFetchLatest(handle: Long, from: String, source: String, sourceSeq: Long, timeoutMs: Int): String
    external fun nativeSyncDecide(inputJson: String): String
    external fun nativeBroadcastTextV2(handle: Long, text: String, sensitive: Boolean): String
    external fun nativeBroadcastImageV2(handle: Long, format: String, width: Int, height: Int, data: ByteArray, sensitive: Boolean): String

    /** Test builds only: exported by the test-support library that CI's
     *  emulator tests package; the committed release library lacks it, so
     *  calling it there throws UnsatisfiedLinkError. */
    external fun nativeAddTestPeer(handle: Long, addr: String): Boolean
}
