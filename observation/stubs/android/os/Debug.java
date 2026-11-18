package android.os;
/** Compile-only declarations: AOSP android-9.0.0_r61 core/jni/android_os_Debug.cpp1146–1165. Never packaged. */
public final class Debug {
    public static native boolean dumpJavaBacktraceToFileTimeout(int pid, String path, int seconds);
    public static native boolean dumpNativeBacktraceToFileTimeout(int pid, String path, int seconds);
}
