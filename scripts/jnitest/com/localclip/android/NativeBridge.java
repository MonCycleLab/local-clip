package com.localclip.android;

// Host-side mirror of the Android NativeBridge, used to verify the JNI bridge
// (localclip-jni) on the dev machine without an Android device. The native
// symbol names (Java_com_localclip_android_NativeBridge_*) match this class's
// fully-qualified name, so the same .so/.dylib binds here.
public class NativeBridge {
    static {
        System.load(System.getProperty("localclip.lib"));
    }

    public static native void nativeInitLogging();
    public static native String nativeGenerateGroupCode();
    public static native long nativeStart(String deviceId, String deviceName, String groupCode, int port);
    public static native int nativeListenPort(long handle);
    public static native void nativeBroadcastText(long handle, String text);
    public static native void nativeBroadcastImage(long handle, String format, int width, int height, byte[] data);
    public static native String nativePollEvent(long handle);
    public static native String nativePeersJson(long handle);
    public static native void nativeBlockDevice(long handle, String deviceId);
    public static native void nativeUnblockDevice(long handle, String deviceId);
    public static native void nativeFree(long handle);
}
