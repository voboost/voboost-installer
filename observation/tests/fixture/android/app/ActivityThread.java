package android.app;
import android.content.pm.IPackageManager;
/** Host boundary only; not a packaged platform declaration. */
public final class ActivityThread {
    public static IPackageManager manager;
    public static IPackageManager getPackageManager() { return manager; }
}
