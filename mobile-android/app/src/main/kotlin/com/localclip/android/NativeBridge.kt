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
}
