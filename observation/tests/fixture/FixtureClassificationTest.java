import android.app.ActivityThread;
import android.content.pm.ApplicationInfo;
import java.lang.reflect.InvocationTargetException;
import java.lang.reflect.Method;

/** Executes the production fixed Binder query and formatter against a host-only platform boundary. */
public final class FixtureClassificationTest {
    private static final String PACKAGE = "ru.voboost.tests.launcherfixture";
    private static final String BOOT = "12345678-1234-1234-1234-123456789abc";
    private static Method query, body;
    private static Object call(Method method, Object... args) throws Exception {
        try { return method.invoke(null, args); }
        catch (InvocationTargetException failure) {
            Throwable cause = failure.getCause();
            if (cause instanceof Exception) throw (Exception) cause;
            if (cause instanceof Error) throw (Error) cause;
            throw failure;
        }
    }
    private static void rejected(Method method, Object... args) throws Exception {
        try { call(method, args); throw new AssertionError("accepted unavailable or changed identity"); }
        catch (IllegalStateException expected) { }
    }
    private static ApplicationInfo info(int uid, int flags) {
        ApplicationInfo value = new ApplicationInfo();
        value.packageName = PACKAGE; value.uid = uid; value.flags = flags; return value;
    }
    public static void main(String[] args) throws Exception {
        Class<?> main = Class.forName("ru.voboost.installer.observation.Main");
        java.lang.reflect.Field deadline = main.getDeclaredField("deadline");
        deadline.setAccessible(true); deadline.setLong(null, Long.MAX_VALUE);
        Method display = main.getDeclaredMethod("defaultDisplayWindows", android.util.SparseArray.class); display.setAccessible(true);
        android.util.SparseArray<java.util.List<?>> screens = new android.util.SparseArray<>();
        screens.put(1, java.util.Collections.emptyList());
        rejected(display, screens);
        java.util.List<?> expectedWindows = java.util.Collections.emptyList();
        screens.put(0, expectedWindows);
        if (call(display, screens) != expectedWindows) throw new AssertionError("wrong display");
        rejected(display, (Object) null);
        Method platform = main.getDeclaredMethod("supportedPlatform", int.class); platform.setAccessible(true);
        for (int sdk : new int[] {0, 27, 29, 31, 34})
            if ((Boolean) call(platform, sdk)) throw new AssertionError("unsupported API accepted: " + sdk);
        for (int sdk : new int[] {28, 30})
            if (!(Boolean) call(platform, sdk)) throw new AssertionError("supported API rejected: " + sdk);
        Method basis = main.getDeclaredMethod("snapshotScopeBasis", int.class); basis.setAccessible(true);
        if (!"aosp28-default-window-observer".equals(call(basis, 28))
                || !"aosp30-default-window-observer".equals(call(basis, 30))) throw new AssertionError("scope mismatch");
        try { call(basis, 29); throw new AssertionError("unsupported scope accepted"); }
        catch (IllegalArgumentException expected) { }
        query = main.getDeclaredMethod("fixtureApplication"); query.setAccessible(true);
        body = main.getDeclaredMethod("fixtureBody", String.class, ApplicationInfo.class, ApplicationInfo.class);
        body.setAccessible(true);
        ActivityThread.manager = null; rejected(query);
        ActivityThread.manager = (name, flags, user) -> {
            if (!PACKAGE.equals(name) || flags != 0 || user != 0) throw new AssertionError("query escaped fixed scope");
            return null;
        };
        if (call(query) != null) throw new AssertionError("successful null differs");
        String absent = (String) call(body, BOOT, null, null);
        if (!absent.endsWith("\nstate=absent\n") || absent.contains("uid=")) throw new AssertionError(absent);
        ActivityThread.manager = (name, flags, user) -> { throw new SecurityException("denied"); };
        try { call(query); throw new AssertionError("exception became absence"); }
        catch (SecurityException expected) { }
        ActivityThread.manager = (name, flags, user) -> { throw new NoSuchMethodError("API28 descriptor unavailable"); };
        try { call(query); throw new AssertionError("linkage error became absence"); }
        catch (LinkageError expected) { }
        for (int flags : new int[] {0, 1, 128, 129, 0x80000080}) {
            ApplicationInfo value = info(10123, flags);
            ActivityThread.manager = (name, unused, user) -> value;
            if (call(query) != value) throw new AssertionError("Binder value lost");
            String frame = (String) call(body, BOOT, value, info(10123, flags));
            String expected = "fixture-classification-v1\nbootId=" + BOOT + "\npackage=" + PACKAGE
                + "\nstate=present\nuid=10123\nflags=" + (flags & 0xffffffffL)
                + "\nsystem=" + ((flags & 1) != 0) + "\nupdatedSystem=" + ((flags & 128) != 0) + "\n";
            if (!frame.equals(expected)) throw new AssertionError(frame);
        }
        rejected(body, BOOT, null, info(10123, 0));
        rejected(body, BOOT, info(10123, 0), info(10124, 0));
        rejected(body, BOOT, info(10123, 0), info(10123, 128));
        rejected(body, BOOT, info(100000, 0), info(100000, 0));
        rejected(body, BOOT, info(-1, 0), info(-1, 0));
        ApplicationInfo foreign = info(10123, 0); foreign.packageName = "foreign.package";
        rejected(body, BOOT, foreign, foreign);
        rejected(body, "invalid", null, null);
        System.out.println("fixture classification production behavior PASS");
    }
}
