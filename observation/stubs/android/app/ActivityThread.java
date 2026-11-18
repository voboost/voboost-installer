package android.app;

import android.content.pm.IPackageManager;

/** Compile-only API28 package Binder accessor; never a D8 input. No Context bootstrap. */
public final class ActivityThread {
    private ActivityThread() {}
    public static IPackageManager getPackageManager() { throw new AssertionError(); }
}
