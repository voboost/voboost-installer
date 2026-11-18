package ru.voboost.installer.observation;

import android.accessibilityservice.AccessibilityServiceInfo;
import android.app.UiAutomation;
import android.graphics.Rect;
import android.os.Build;
import android.os.Process;
import android.os.SystemClock;
import android.system.ErrnoException;
import android.system.Os;
import android.system.OsConstants;
import android.system.StructStat;
import java.io.FileDescriptor;
import java.io.PrintStream;
import android.view.accessibility.AccessibilityNodeInfo;
import android.view.MotionEvent;
import android.view.InputDevice;
import android.util.Base64;
import android.view.accessibility.AccessibilityWindowInfo;
import com.android.uiautomator.core.UiAutomationShellWrapper;
import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.FileOutputStream;
import java.util.ArrayList;
import java.util.HashSet;
import java.util.List;
import java.util.concurrent.atomic.AtomicBoolean;

/** Closed API28/API30 observation and explicitly identity-guarded primary-display gestures. */
public final class Main {
    private static final int MAX_WINDOWS = 64, MAX_NODES = 12000, MAX_DEPTH = 80;
    private static final int MAX_BYTES = 6 * 1024 * 1024;
    // OEM Settings needs more than 15 seconds with mandatory fresh-node readback.
    // These are process bounds, not a claim of an atomic UI frame.
    private static final long CAPTURE_BUDGET_MS = 30000;
    private static final long HALT_GRACE_MS = 5000;
    private static long deadline;
    private static volatile String pendingIpc = "none";
    private static volatile long pendingIpcStart;
    private static long refreshCalls, refreshMillis, childCalls, childMillis;

    private static boolean refreshNode(AccessibilityNodeInfo node, String phase) {
        long started = SystemClock.uptimeMillis();
        pendingIpcStart = started; pendingIpc = phase;
        try { return node.refresh(); }
        finally { refreshCalls++; refreshMillis += SystemClock.uptimeMillis() - started; pendingIpc = "none"; }
    }

    private static AccessibilityNodeInfo childNode(AccessibilityNodeInfo node, int index) {
        long started = SystemClock.uptimeMillis();
        pendingIpcStart = started; pendingIpc = "get-child";
        try { return node.getChild(index); }
        finally { childCalls++; childMillis += SystemClock.uptimeMillis() - started; pendingIpc = "none"; }
    }
    private static volatile int nodes, windowCount, windowReads;
    private static int activeRootWindowId = -1;
    private static volatile String stage = "platform", reason = "guard";

    private static void diagnostic(String at, String why, Throwable error) {
        String kind = error == null ? "none" : error.getClass().getName();
        Throwable cause = error instanceof ErrnoException ? error : error == null ? null : error.getCause();
        String syscall = "none", errno = "none";
        if (cause instanceof ErrnoException) {
            ErrnoException failure = (ErrnoException) cause;
            String message = ((Throwable) failure).getMessage();
            int end = message == null ? -1 : message.indexOf(" failed:");
            String function = end > 0 && end <= 64 ? message.substring(0, end) : "";
            syscall = function.matches("[A-Za-z0-9_]{1,64}") ? function : "unavailable";
            errno = String.valueOf(failure.errno);
        }
        diagnosticStream.println("ui-observation stage=" + at + " reason=" + why + " kind=" + kind
            + " syscall=" + syscall + " errno=" + errno + " windows=" + windowCount + " window-reads=" + windowReads + " nodes=" + nodes
            + " pending-ipc=" + pendingIpc + " pending-ipc-ms="
            + ("none".equals(pendingIpc) ? 0 : SystemClock.uptimeMillis() - pendingIpcStart)
            + " refresh-calls=" + refreshCalls + " refresh-ms=" + refreshMillis
            + " child-calls=" + childCalls + " child-ms=" + childMillis);
    }
    private static void serviceDiagnostic(String phase, AccessibilityServiceInfo info) {
        diagnosticStream.println("ui-observation service phase=" + phase + " present=" + (info != null)
            + " flags=" + (info == null ? "unavailable" : String.valueOf(info.flags))
            + " capabilities=" + (info == null ? "unavailable" : String.valueOf(info.getCapabilities())));
    }

    private static volatile UiAutomationShellWrapper connection;
    private static final AtomicBoolean disconnected = new AtomicBoolean();

    private static void disconnect() {
        UiAutomationShellWrapper wrapper = connection;
        if (wrapper != null && disconnected.compareAndSet(false, true)) wrapper.disconnect();
    }

    private Main() {}
    private static final PrintStream diagnosticStream = new PrintStream(new FileOutputStream(FileDescriptor.err), true);

    private static void check(boolean condition) { check(condition, "inconsistent"); }

    private static void check(boolean condition, String why) {
        if (!condition || SystemClock.uptimeMillis() > deadline) {
            reason = SystemClock.uptimeMillis() > deadline ? "deadline" : why;
            throw new IllegalStateException("observation rejected");
        }
    }

    private static String value(CharSequence value) {
        String text = value == null ? "" : value.toString();
        check(text.length() <= 16384, "field-limit");
        return text;
    }

    private static String bounds(Rect bounds) {
        return "[" + bounds.left + "," + bounds.top + "][" + bounds.right + "," + bounds.bottom + "]";
    }

    private static void attr(Xml xml, String name, Object value) throws Exception {
        xml.attribute(null, name, String.valueOf(value));
    }

    private static final class Window {
        final AccessibilityWindowInfo info;
        final int id, type, layer;
        final boolean active, focused, accessibilityFocused;
        final String title, bounds;
        final AccessibilityNodeInfo root;
        final String rootPackage;
        Window(AccessibilityWindowInfo info) {
            this.info = info;
            id = info.getId(); type = info.getType(); layer = info.getLayer();
            diagnosticStream.println("ui-observation window id=" + id + " type=" + type + " layer=" + layer);
            check(WindowMetadata.supportedType(type), "window-type-unsupported");
            active = info.isActive(); focused = info.isFocused();
            accessibilityFocused = info.isAccessibilityFocused();
            title = value(info.getTitle());
            Rect rect = new Rect(); info.getBoundsInScreen(rect); bounds = bounds(rect);
            root = info.getRoot();
            rootPackage = root == null ? "" : value(root.getPackageName());
        }
        WindowMetadata identity() {
            return new WindowMetadata(id, type, layer, active, focused, accessibilityFocused,
                bounds, title, root != null, rootPackage);
        }
        void recycle() { try { if (root != null) root.recycle(); } finally { info.recycle(); } }
    }

    private static boolean recycle(List<Window> windows) {
        boolean success = true;
        if (windows != null) for (Window window : windows) {
            try { window.recycle(); } catch (Throwable error) { diagnostic("recycle", "exception", error); success = false; }
        }
        return success;
    }

    private static List<AccessibilityWindowInfo> defaultDisplayWindows(
            android.util.SparseArray<List<AccessibilityWindowInfo>> displays) {
        check(displays != null, "display-list-null");
        List<AccessibilityWindowInfo> windows = displays.get(0);
        check(windows != null, "default-display-unavailable");
        return windows;
    }

    private static List<Window> windows(UiAutomation automation, boolean initial) throws InterruptedException {
        boolean refreshed = false;
        for (;;) {
            check(true);
            List<AccessibilityWindowInfo> infos = Build.VERSION.SDK_INT == 30
                ? defaultDisplayWindows(automation.getWindowsOnAllDisplays()) : automation.getWindows();
            windowReads++;
            windowCount = infos == null ? -1 : infos.size();
            List<Window> result = new ArrayList<>();
            HashSet<Integer> ids = new HashSet<>();
            try {
                check(infos != null, "window-list-null");
                check(initial || !infos.isEmpty(), "window-list-empty");
                check(infos.size() <= MAX_WINDOWS, "window-list-limit");
                for (AccessibilityWindowInfo info : infos) {
                    Window window = new Window(info);
                    result.add(window);
                    check(window.id >= 0 && ids.add(window.id), "window-id-duplicate");
                }
                boolean ready = false;
                for (Window window : result) {
                    if ((window.active || window.focused) && window.root != null) ready = true;
                }
                if (!ready && activeRootWindowId >= 0 && !ids.contains(activeRootWindowId)) {
                    for (Window window : result) {
                        if (window.type == AccessibilityWindowInfo.TYPE_APPLICATION && window.root != null) {
                            diagnostic(stage, "active-root-outside-default-display", null);
                            ready = true;
                            break;
                        }
                    }
                }
                if (ready) return result;
                check(initial, "window-readiness-unavailable");
            } catch (RuntimeException | Error error) {
                recycle(result);
                for (int i = result.size(); infos != null && i < infos.size(); i++) infos.get(i).recycle();
                throw error;
            }
            check(recycle(result), "window-readiness-recycle");
            if (windowReads == 1) diagnostic(stage, "window-readiness-waiting", null);
            if (initial && windowReads > 1 && !refreshed) {
                check(true);
                refreshed = true;
                refreshWindowSubscription(automation);
            }
            long remaining = deadline - SystemClock.uptimeMillis();
            check(remaining > 0, "window-readiness-deadline");
            Thread.sleep(Math.min(100, remaining));
        }
    }

    private static void refreshWindowSubscription(UiAutomation automation) {
        AccessibilityServiceInfo service = automation.getServiceInfo();
        check(service != null, "window-refresh-service-missing");
        int flags = service.flags, capabilities = service.getCapabilities();
        int retrieve = AccessibilityServiceInfo.FLAG_RETRIEVE_INTERACTIVE_WINDOWS;
        check((flags & retrieve) != 0, "window-refresh-subscription-missing");
        // Re-register only this observer's window subscription, within the original deadline.
        service.flags = flags & ~retrieve;
        try { automation.setServiceInfo(service); }
        finally { service.flags = flags; automation.setServiceInfo(service); }
        AccessibilityServiceInfo current = automation.getServiceInfo();
        serviceDiagnostic("window-refresh", current);
        check(current != null && current.flags == flags && current.getCapabilities() == capabilities,
            "window-refresh-service-drift");
        diagnostic(stage, "window-subscription-refreshed", null);
    }

    private static void node(Xml xml, AccessibilityNodeInfo node, int id, int index, int depth,
            ByteArrayOutputStream bytes, List<AccessibilityNodeInfo> identities) throws Exception {
        check(depth <= MAX_DEPTH && ++nodes <= MAX_NODES, "node-depth-count-limit");
        check(node.getWindowId() == id, "node-window-mismatch");
        AccessibilityNodeInfo observed = AccessibilityNodeInfo.obtain(node);
        identities.add(AccessibilityNodeInfo.obtain(node));
        try {
        xml.startTag(null, "node");
        attr(xml, "index", index); attr(xml, "window-id", id);
        attr(xml, "text", value(observed.getText())); attr(xml, "resource-id", value(observed.getViewIdResourceName()));
        attr(xml, "class", value(observed.getClassName())); attr(xml, "package", value(observed.getPackageName()));
        attr(xml, "content-desc", value(observed.getContentDescription()));
        attr(xml, "checkable", observed.isCheckable()); attr(xml, "checked", observed.isChecked());
        attr(xml, "clickable", observed.isClickable()); attr(xml, "enabled", observed.isEnabled());
        attr(xml, "focusable", observed.isFocusable()); attr(xml, "focused", observed.isFocused());
        attr(xml, "scrollable", observed.isScrollable()); attr(xml, "long-clickable", observed.isLongClickable());
        attr(xml, "password", observed.isPassword()); attr(xml, "selected", observed.isSelected());
        attr(xml, "visible-to-user", observed.isVisibleToUser());
        Rect rect = new Rect(); observed.getBoundsInScreen(rect); attr(xml, "bounds", bounds(rect));
        int count = observed.getChildCount(); check(count >= 0 && count <= MAX_NODES);
        for (int i = 0; i < count; i++) {
            AccessibilityNodeInfo child = childNode(observed, i);
            check(child != null);
            try {
                node(xml, child, id, i, depth + 1, bytes, identities);
            } finally { child.recycle(); }
        }
        xml.endTag(null, "node"); xml.flush(); check(bytes.size() <= MAX_BYTES);
        } finally {
            observed.recycle();
        }
    }

    // AOSP 28 caches prefetched descendants process-wide. Clearing both nodes and
    // windows makes the next complete traversal independent of the first cache.
    private static void clearNodeCache() throws Exception {
        check(true, "cache-clear-deadline");
        android.view.accessibility.AccessibilityInteractionClient.getInstance().clearCache();
        check(true, "cache-clear-deadline");
    }

    private static void sameNodes(byte[] first, List<AccessibilityNodeInfo> firstIdentities,
            byte[] second, List<AccessibilityNodeInfo> secondIdentities) {
        check(java.util.Arrays.equals(first, second), "node-anchor-drift");
        check(firstIdentities.size() == secondIdentities.size(), "node-count-drift");
        for (int i = 0; i < firstIdentities.size(); i++) {
            check(((Object) firstIdentities.get(i)).equals(secondIdentities.get(i)), "node-identity-drift");
        }
    }

    private static ByteArrayOutputStream trees(List<Window> windows,
            List<AccessibilityNodeInfo> identities) throws Exception {
        nodes = 0;
        ByteArrayOutputStream bytes = new ByteArrayOutputStream();
        Xml trees = new Xml(bytes);
        trees.startTag(null, "display"); attr(trees, "id", 0);
        for (Window window : windows) {
            trees.startTag(null, "window"); attr(trees, "id", window.id);
            attr(trees, "type", window.type); attr(trees, "layer", window.layer);
            attr(trees, "active", window.active); attr(trees, "input-focused", window.focused);
            attr(trees, "accessibility-focused", window.accessibilityFocused);
            attr(trees, "bounds", window.bounds); attr(trees, "title", window.title);
            attr(trees, "root-status", window.root == null ? "unavailable" : "available");
            attr(trees, "root-package", window.rootPackage);
            if (window.root != null) node(trees, window.root, window.id, 0, 0, bytes, identities);
            trees.endTag(null, "window");
        }
        trees.endTag(null, "display"); trees.flush(); check(bytes.size() <= MAX_BYTES);
        return bytes;
    }

    private static void observeFlags(AccessibilityServiceInfo service) {
        service.flags |= AccessibilityServiceInfo.FLAG_REPORT_VIEW_IDS
            | AccessibilityServiceInfo.FLAG_INCLUDE_NOT_IMPORTANT_VIEWS
            | AccessibilityServiceInfo.FLAG_RETRIEVE_INTERACTIVE_WINDOWS;
    }

    private static void publish(String header, ByteArrayOutputStream bytes) throws Exception {
        publish(header, bytes, "</ui-snapshot>\n");
    }
    private static void publish(String header, ByteArrayOutputStream bytes, String terminal) throws Exception {
        File output = new File("snapshot.xml");
        boolean created = false, complete = false;
        try {
            stage = "publish-open";
            FileDescriptor descriptor = Os.open("snapshot.xml", OsConstants.O_WRONLY | OsConstants.O_CREAT
                | OsConstants.O_EXCL | OsConstants.O_NOFOLLOW | OsConstants.O_CLOEXEC, 0600);
            created = true;
            try (FileOutputStream stream = new FileOutputStream(descriptor)) {
                stage = "publish-fstat"; StructStat file = Os.fstat(descriptor);
                check(file.st_uid == 0 && OsConstants.S_ISREG(file.st_mode));
                stage = "publish-write"; stream.write(header.getBytes("UTF-8")); bytes.writeTo(stream);
                stream.write(terminal.getBytes("UTF-8"));
                stage = "publish-sync"; stream.getFD().sync();
                stage = "publish-close";
            }
            stage = "publish-size"; check(output.length() <= MAX_BYTES);
            complete = true;
        } finally {
            if (created && !complete) output.delete();
        }
    }

    private static void prepareWindowObservation(UiAutomation automation) throws InterruptedException {
        activeRootWindowId = -1;
        AccessibilityServiceInfo service = automation.getServiceInfo();
        serviceDiagnostic("initial", service); check(service != null);
        stage = "active-root-before-windows";
        int rootReads = 0;
        long started = SystemClock.uptimeMillis();
        long initialBudget = deadline - started;
        long activateAfter = started + Math.min(2000, initialBudget / 3);
        boolean flagsActivated = false;
        for (;;) {
            check(true);
            AccessibilityNodeInfo root = automation.getRootInActiveWindow();
            rootReads++;
            if (root != null) {
                try {
                    int id = root.getWindowId();
                    diagnosticStream.println("ui-observation active-root window-id=" + id + " reads=" + rootReads);
                    check(id >= 0, "active-root-window-invalid");
                    activeRootWindowId = id;
                } finally { root.recycle(); }
                break;
            }
            if (rootReads == 1) diagnostic(stage, "active-root-waiting", null);
            long remaining = deadline - SystemClock.uptimeMillis();
            check(remaining > 0, "active-root-deadline");
            if (!flagsActivated && initialBudget >= 600
                    && SystemClock.uptimeMillis() >= activateAfter) {
                stage = "service-flags-root-fallback";
                observeFlags(service);
                automation.setServiceInfo(service);
                serviceDiagnostic("root-fallback", automation.getServiceInfo());
                flagsActivated = true;
                stage = "active-root-after-flags";
            }
            Thread.sleep(Math.min(100, remaining));
        }
        check(true);
        stage = "service-flags";
        if (!flagsActivated) {
            observeFlags(service);
            automation.setServiceInfo(service);
        }
        serviceDiagnostic("after-set", automation.getServiceInfo());
    }

    private static String decoded(String value) throws Exception {
        return new String(Base64.decode(value, Base64.NO_WRAP), "UTF-8");
    }

    private static boolean targetMatches(AccessibilityNodeInfo node, String[] args) throws Exception {
        Rect rect = new Rect(); node.getBoundsInScreen(rect);
        int originX = Integer.parseInt(args[11]), originY = Integer.parseInt(args[12]);
        return originX >= rect.left && originX < rect.right && originY >= rect.top && originY < rect.bottom
                && node.getWindowId() == Integer.parseInt(args[24]) && value(node.getClassName()).equals(decoded(args[23]))
                && node.isVisibleToUser() && node.isEnabled() && bounds(rect).equals(args[5]) && value(node.getPackageName()).equals(decoded(args[8]))
                && value(node.getViewIdResourceName()).equals(decoded(args[6]))
                && value(node.getText()).equals(decoded(args[7]));
    }

    private static boolean target(AccessibilityNodeInfo node, String[] args, int depth) throws Exception {
        check(depth <= MAX_DEPTH && ++windowReads <= 24000, "gesture-target-depth");
        if (targetMatches(node, args)) {
            AccessibilityNodeInfo before = AccessibilityNodeInfo.obtain(node);
            try {
                check(refreshNode(node, "gesture-target-refresh"), "gesture-target-detached");
                check(((Object) node).equals(before) && node.getWindowId() == before.getWindowId(), "gesture-target-identity-drift");
                check(targetMatches(node, args), "gesture-target-live-drift");
                return true;
            } finally { before.recycle(); }
        }
        for (int i = 0; i < node.getChildCount(); i++) {
            AccessibilityNodeInfo child = node.getChild(i);
            if (child != null) try { if (target(child, args, depth + 1)) return true; } finally { child.recycle(); }
        }
        return false;
    }

    private static void input(UiAutomation automation, int action, long down, float x, float y) {
        MotionEvent event = MotionEvent.obtain(down, SystemClock.uptimeMillis(), action, x, y, 0);
        event.setSource(InputDevice.SOURCE_TOUCHSCREEN);
        try { check(automation.injectInputEvent(event, true), "gesture-input-rejected"); } finally { event.recycle(); }
    }

    // The OEM Force EV service uses TYPE_LAUNCHER_SUBSIDIARY, mapped to -1 by AOSP9.
    private static boolean vendorAgree(AccessibilityNodeInfo root, String[] args) throws Exception {
        String owner = "com.qinggan.app.vehiclesetting";
        if (!"tap".equals(args[0]) || !"-1".equals(args[10]) || !"-1".equals(args[17])
                || !owner.equals(decoded(args[2])) || !owner.equals(decoded(args[8]))
                || !owner.equals(decoded(args[22])) || !"android.widget.Button".equals(decoded(args[23]))
                || !(owner + ":id/disclaimer_agree").equals(decoded(args[6]))
                || !"0".equals(args[15]) || !"1".equals(args[16])
                || !args[11].equals(args[13]) || !args[12].equals(args[14])) return false;
        if (root == null || !refreshNode(root, "vendor-dialog-root-refresh")
                || !owner.equals(value(root.getPackageName()))
                || !(owner + ":id/view_bg").equals(root.getViewIdResourceName())
                || !"android.widget.RelativeLayout".equals(value(root.getClassName()))
                || !root.isVisibleToUser() || !root.isEnabled()) return false;
        int dialogs = 0;
        for (int i = 0; i < root.getChildCount(); i++) {
            AccessibilityNodeInfo child = root.getChild(i);
            if (child != null) try {
                if (refreshNode(child, "vendor-dialog-container-refresh") && child.getWindowId() == root.getWindowId()
                        && owner.equals(value(child.getPackageName()))
                        && (owner + ":id/fragment_forceev_dialog").equals(child.getViewIdResourceName())
                        && "android.widget.RelativeLayout".equals(value(child.getClassName()))
                        && child.isVisibleToUser() && child.isEnabled()) dialogs++;
            } finally { child.recycle(); }
        }
        return dialogs == 1;
    }

    private static void gesture(UiAutomation automation, String[] args) throws Exception {
        check("0".equals(args[4]), "gesture-display-unsupported");
        long captured = Long.parseLong(args[3]), now = SystemClock.uptimeMillis();
        check(WindowMetadata.gestureFresh(captured, now, Integer.parseInt(args[4])), "gesture-snapshot-expired");
            int x1 = Integer.parseInt(args[11]), y1 = Integer.parseInt(args[12]);
            int x2 = Integer.parseInt(args[13]), y2 = Integer.parseInt(args[14]);
            int duration = Integer.parseInt(args[15]), repeats = Integer.parseInt(args[16]);
            check(repeats >= 1 && repeats <= 5 && duration >= 0 && duration <= 2000, "gesture-envelope");
            for (int repeat = 0; repeat < repeats; repeat++) {
                List<Window> current = windows(automation, false);
                try {
                    int focusCount = 0, expectedFocus = 0, targetCount = 0;
                    for (Window window : current) {
                        boolean vendor = window.type == -1 && window.active && window.focused && vendorAgree(window.root, args);
                        if (window.active && window.focused) focusCount++;
                        if (window.identity().gestureFocus(Integer.parseInt(args[17]), decoded(args[2]), args[18], decoded(args[19]))
                                || (vendor && window.identity().gestureWindow(Integer.parseInt(args[17]), decoded(args[2]), args[18], decoded(args[19])))) expectedFocus++;
                        if (window.identity().gestureWindow(Integer.parseInt(args[10]), decoded(args[22]), args[20], decoded(args[21]))
                                && (window.type == AccessibilityWindowInfo.TYPE_INPUT_METHOD
                                    || (window.type == -1 && window.rootPackage.equals(decoded(args[2])))
                                    || (Integer.parseInt(args[9]) == Integer.parseInt(args[1])
                                        && window.identity().gestureFocus(Integer.parseInt(args[17]), decoded(args[2]), args[18], decoded(args[19]))))) {
                            String[] currentArgs = java.util.Arrays.copyOf(args, 25);
                            currentArgs[24] = String.valueOf(window.id);
                            if (target(window.root, currentArgs, 0)) targetCount++;
                        }
                    }
                    check(focusCount == 1 && expectedFocus == 1 && targetCount == 1, "gesture-window-or-target-drift");
                // No reconnect, idle wait or host round trip separates authority and input.
                long down = SystemClock.uptimeMillis(); input(automation, MotionEvent.ACTION_DOWN, down, x1, y1);
                try {
                    if ("drag".equals(args[0])) SystemClock.sleep(500);
                    long start = SystemClock.uptimeMillis();
                    while (duration > 0 && SystemClock.uptimeMillis() - start < duration) {
                        float fraction = Math.min(1f, (SystemClock.uptimeMillis() - start) / (float) duration);
                        input(automation, MotionEvent.ACTION_MOVE, down, x1 + (x2 - x1) * fraction, y1 + (y2 - y1) * fraction);
                        SystemClock.sleep(10);
                    }
                } finally { input(automation, MotionEvent.ACTION_UP, down, x2, y2); }
                } finally { recycle(current); }
                if (repeat + 1 < repeats) SystemClock.sleep(50);
            }
    }


    private static final String FIXTURE_PACKAGE = "ru.voboost.tests.launcherfixture";

    private static boolean fixtureMode(String[] args) {
        return args.length == 1 && "fixture-classification".equals(args[0]);
    }

    private static android.content.pm.ApplicationInfo fixtureApplication() throws Exception {
        // Exact source-backed API28 Binder path; no ActivityThread.systemMain or reflection.
        android.content.pm.IPackageManager manager = android.app.ActivityThread.getPackageManager();
        check(manager != null, "package-manager-unavailable");
        return manager.getApplicationInfo(FIXTURE_PACKAGE, 0, 0);
    }

    private static String fixtureBoot() throws Exception {
        String frame = new String(anrRead(new File("/proc/sys/kernel/random/boot_id"), 37), "US-ASCII");
        check(frame.matches("[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}\\n"), "fixture-boot-format");
        return frame.substring(0, 36);
    }

    private static String fixtureBody(String boot, android.content.pm.ApplicationInfo first,
            android.content.pm.ApplicationInfo second) {
        check(boot != null && boot.matches("[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}"), "fixture-boot-format");
        check((first == null) == (second == null), "fixture-presence-changed");
        String prefix = "fixture-classification-v1\nbootId=" + boot + "\npackage=" + FIXTURE_PACKAGE + "\nstate=";
        if (first == null) return prefix + "absent\n";
        check(FIXTURE_PACKAGE.equals(((android.content.pm.PackageItemInfo) first).packageName)
            && FIXTURE_PACKAGE.equals(((android.content.pm.PackageItemInfo) second).packageName), "fixture-package-differs");
        check(first.uid >= 0 && first.uid < 100000 && first.uid == second.uid && first.flags == second.flags,
            "fixture-identity-changed-or-not-user0");
        return prefix + "present\nuid=" + first.uid + "\nflags=" + (first.flags & 0xffffffffL)
            + "\nsystem=" + ((first.flags & android.content.pm.ApplicationInfo.FLAG_SYSTEM) != 0)
            + "\nupdatedSystem=" + ((first.flags & android.content.pm.ApplicationInfo.FLAG_UPDATED_SYSTEM_APP) != 0) + "\n";
    }

    private static String fixtureClassification() throws Exception {
        String before = fixtureBoot();
        android.content.pm.ApplicationInfo first = fixtureApplication();
        android.content.pm.ApplicationInfo second = fixtureApplication();
        check(before.equals(fixtureBoot()), "fixture-boot-changed");
        String body = fixtureBody(before, first, second);
        check(body.length() <= 512, "fixture-body-limit");
        return body;
    }

    private static boolean anrMode(String[] args) {
        return args.length == 1 && "anr-server-stack".equals(args[0]);
    }

    private static final String ANR_TARGET = "com.pateonavi.naviapp";
    private static final String ANR_LAUNCHER = "com.qinggan.app.launcher";

    private static boolean anrTargetAllowed(String target) {
        return ANR_TARGET.equals(target) || ANR_LAUNCHER.equals(target);
    }
    private static final int ANR_TRACE_LIMIT = 512 * 1024;

    private static byte[] anrRead(File file, int limit) throws Exception {
        try (java.io.FileInputStream input = new java.io.FileInputStream(file)) {
            ByteArrayOutputStream bytes = new ByteArrayOutputStream();
            byte[] buffer = new byte[4096];
            for (;;) {
                int count = input.read(buffer, 0, Math.min(buffer.length, limit + 1 - bytes.size()));
                if (count < 0) return bytes.toByteArray();
                bytes.write(buffer, 0, count);
                if (bytes.size() > limit) throw new java.io.IOException("ANR input bound");
            }
        }
    }

    private static String anrStartTime(String stat, int pid) {
        int end = stat.lastIndexOf(") ");
        if (!stat.startsWith(pid + " (") || end < 0) return null;
        String[] fields = stat.substring(end + 2).trim().split(" +");
        return fields.length >= 20 && fields[19].matches("[0-9]{1,20}") ? fields[19] : null;
    }

    private static String anrIdentityReason = "not-read";
    private static int anrCommandBytes = -1, anrCommandTerminator = -1;

    private static String anrCommandReason(byte[] command, String target) {
        if (!anrTargetAllowed(target)) return "target-not-allowed";
        byte[] expected = target.getBytes(java.nio.charset.StandardCharsets.US_ASCII);
        if (command.length <= expected.length) return "cmdline-missing-terminator";
        for (int index = 0; index < expected.length; index++) {
            if (command[index] != expected[index]) return "cmdline-name-differs";
        }
        if (command[expected.length] != 0) return "cmdline-name-differs";
        // Android9 AndroidRuntime::setArgv0 zeros the entire original argument block.
        // Accept only exact argv0 followed by NUL bytes; reject every nonzero extra argument.
        for (int index = expected.length; index < command.length; index++) {
            if (command[index] != 0) return "cmdline-nonzero-tail";
        }
        return "ok";
    }

    private static String anrCommandReason(byte[] command) {
        return anrCommandReason(command, ANR_TARGET);
    }

    private static String anrIdentity(int pid, String target) throws Exception {
        anrIdentityReason = "cmdline-read"; anrCommandBytes = -1; anrCommandTerminator = -1;
        byte[] command = anrRead(new File("/proc/" + pid + "/cmdline"), 256);
        anrCommandBytes = command.length;
        for (int index = 0; index < command.length; index++) {
            if (command[index] == 0) { anrCommandTerminator = index; break; }
        }
        anrIdentityReason = anrCommandReason(command, target);
        if (!"ok".equals(anrIdentityReason)) return null;
        anrIdentityReason = "stat-read";
        String start = anrStartTime(new String(anrRead(new File("/proc/" + pid + "/stat"), 8192), "UTF-8"), pid);
        anrIdentityReason = start == null ? "stat-format-or-starttime-invalid" : "ok";
        return start;
    }

    private static boolean anrGenerationSame(String start, String actualStart, String boot, String actualBoot) {
        return start != null && boot != null && start.equals(actualStart) && boot.equals(actualBoot);
    }

    private static boolean anrTraceName(String name) {
        return name.matches("trace_[0-9]{2,3}");
    }

    private static boolean anrTraceOwner(long uid) {
        // Android9 tombstoned.rc and android_filesystem_config.h: AID_TOMBSTONED=1058.
        return uid == 1058 || uid == 1000;
    }

    private static boolean anrTraceFresh(java.util.HashSet<String> old, long device, long inode,
            long uid, long size, boolean regular) {
        return !old.contains(device + ":" + inode) && regular && anrTraceOwner(uid)
            && size > 0 && size <= ANR_TRACE_LIMIT;
    }

    private static boolean anrTraceSame(StructStat first, StructStat second) {
        return first.st_dev == second.st_dev && first.st_ino == second.st_ino
            && first.st_uid == second.st_uid && first.st_mode == second.st_mode
            && first.st_size == second.st_size && first.st_mtime == second.st_mtime
            && first.st_ctime == second.st_ctime;
    }

    private static boolean anrJavaTrace(String text, int pid, String target) {
        return anrTargetAllowed(target) && text.startsWith("\n----- pid " + pid + " at ")
            && text.contains("\nCmd line: " + target + "\n")
            && text.contains("DALVIK THREADS (")
            && text.contains("\n\"main\" ") && text.contains("\n  at ")
            && text.endsWith("----- end " + pid + " -----\n")
            && text.indexOf("----- pid ", 2) < 0;
    }

    private static boolean anrJavaTrace(String text, int pid) {
        return anrJavaTrace(text, pid, ANR_TARGET);
    }

    private static StructStat anrTraceDirectory() throws Exception {
        StructStat info = Os.lstat("/data/anr");
        check(OsConstants.S_ISDIR(info.st_mode) && (info.st_uid == 0 || info.st_uid == 1000), "anr-directory-owner");
        return info;
    }

    private static boolean anrDirectorySame(StructStat first) throws Exception {
        StructStat after = anrTraceDirectory();
        return first.st_dev == after.st_dev && first.st_ino == after.st_ino;
    }

    private static java.util.HashSet<String> anrTraceInodes() throws Exception {
        String[] names = new File("/data/anr").list();
        check(names != null && names.length <= 128, "anr-directory-bound");
        java.util.HashSet<String> inodes = new java.util.HashSet<String>();
        for (String name : names) {
            if (!anrTraceName(name)) continue;
            StructStat info = Os.lstat("/data/anr/" + name);
            inodes.add(info.st_dev + ":" + info.st_ino);
        }
        return inodes;
    }

    private static byte[] anrSignalTrace(int pid, String start, String boot, String target) throws Exception {
        StructStat directory = anrTraceDirectory();
        java.util.HashSet<String> old = anrTraceInodes();
        check(anrDirectorySame(directory), "anr-directory-changed");
        check(anrGenerationSame(start, anrIdentity(pid, target), boot,
            new String(anrRead(new File("/proc/sys/kernel/random/boot_id"), 64), "UTF-8").trim()), "anr-generation-changed-before-signal");
        // Fixed signal only; pid is selected by the closed route and verified immediately above.
        Os.kill(pid, OsConstants.SIGQUIT);
        long until = Math.min(deadline - 500, SystemClock.uptimeMillis() + 1000);
        do {
            check(start.equals(anrIdentity(pid, target)), "anr-target-changed-after-signal");
            check(anrDirectorySame(directory), "anr-directory-changed");
            String[] names = new File("/data/anr").list();
            check(names != null && names.length <= 128, "anr-directory-bound");
            for (String name : names) {
                if (SystemClock.uptimeMillis() >= until) return new byte[0];
                if (!anrTraceName(name)) continue;
                String path = "/data/anr/" + name;
                StructStat entry = Os.lstat(path);
                if (!anrTraceFresh(old, entry.st_dev, entry.st_ino, entry.st_uid, entry.st_size,
                        OsConstants.S_ISREG(entry.st_mode)) || (entry.st_mode & 0022) != 0) continue;
                FileDescriptor fd = Os.open(path, OsConstants.O_RDONLY | OsConstants.O_NOFOLLOW | OsConstants.O_CLOEXEC, 0);
                try (java.io.FileInputStream input = new java.io.FileInputStream(fd)) {
                    StructStat opened = Os.fstat(fd);
                    if (!anrTraceSame(entry, opened)) continue;
                    ByteArrayOutputStream data = new ByteArrayOutputStream(); byte[] buffer = new byte[4096];
                    for (;;) {
                        if (SystemClock.uptimeMillis() >= until) return new byte[0];
                        int count = input.read(buffer, 0, Math.min(buffer.length, ANR_TRACE_LIMIT + 1 - data.size()));
                        if (count < 0) break;
                        data.write(buffer, 0, count);
                        if (data.size() > ANR_TRACE_LIMIT) break;
                    }
                    byte[] bytes = data.toByteArray();
                    if (bytes.length != opened.st_size || bytes.length > ANR_TRACE_LIMIT
                            || !anrTraceSame(opened, Os.fstat(fd))
                            || !anrTraceSame(opened, Os.lstat(path))) continue;
                    if (anrJavaTrace(new String(bytes, "UTF-8"), pid, target)) {
                        check(start.equals(anrIdentity(pid, target)) && anrDirectorySame(directory), "anr-target-changed-after-read");
                        check(anrGenerationSame(start, anrIdentity(pid, target), boot,
                            new String(anrRead(new File("/proc/sys/kernel/random/boot_id"), 64), "UTF-8").trim()), "anr-generation-changed-after-read");
                        return bytes;
                    }
                }
            }
            SystemClock.sleep(100);
        } while (SystemClock.uptimeMillis() < until);
        return new byte[0];
    }

    private static boolean anrArchiveName(String name) {
        return "traces.txt".equals(name) || name.matches("anr_[0-9][0-9_.-]{0,95}");
    }

    private static boolean anrArchiveTrusted(StructStat info) {
        return OsConstants.S_ISREG(info.st_mode) && (info.st_uid == 0 || info.st_uid == 1000)
            && (info.st_mode & 0022) == 0 && info.st_size > 0;
    }

    private static byte[] anrArchiveRead(String name, StructStat directory, StructStat entry, int limit) throws Exception {
        check(anrArchiveName(name) && anrArchiveTrusted(entry) && limit > 0 && limit <= ANR_TRACE_LIMIT, "anr-archive-admission");
        String path = "/data/anr/" + name;
        check(anrDirectorySame(directory) && anrTraceSame(entry, Os.lstat(path)), "anr-archive-selection-changed");
        FileDescriptor fd = Os.open(path, OsConstants.O_RDONLY | OsConstants.O_NOFOLLOW | OsConstants.O_CLOEXEC, 0);
        try (java.io.FileInputStream input = new java.io.FileInputStream(fd)) {
            StructStat opened = Os.fstat(fd);
            check(anrTraceSame(entry, opened), "anr-archive-open-changed");
            int expected = (int)Math.min(entry.st_size, limit);
            ByteArrayOutputStream data = new ByteArrayOutputStream(); byte[] buffer = new byte[4096];
            while (data.size() < expected) {
                check(SystemClock.uptimeMillis() < deadline - 500, "anr-archive-deadline");
                int count = input.read(buffer, 0, Math.min(buffer.length, expected - data.size()));
                if (count < 0) break;
                data.write(buffer, 0, count);
            }
            check(data.size() == expected && anrTraceSame(opened, Os.fstat(fd))
                && anrTraceSame(opened, Os.lstat(path)) && anrDirectorySame(directory), "anr-archive-read-changed");
            return data.toByteArray();
        }
    }

    private static int anrArchiveInsert(String[] selected, StructStat[] metadata, int count, String name, StructStat info) {
        int place = 0;
        while (place < count && (metadata[place].st_mtime > info.st_mtime
            || (metadata[place].st_mtime == info.st_mtime && selected[place].compareTo(name) > 0))) place++;
        if (place >= 8) return count;
        for (int shift = Math.min(count, 7); shift > place; shift--) {
            selected[shift] = selected[shift - 1]; metadata[shift] = metadata[shift - 1];
        }
        selected[place] = name; metadata[place] = info; return Math.min(count + 1, 8);
    }

    private static void anrHistoricalArchive(Xml xml) throws Exception {
        xml.startTag(null, "historical-anr");
        attr(xml, "correlation", "unproven"); attr(xml, "historical-boot-id", "unknown");
        attr(xml, "historical-pid-starttime", "unknown"); attr(xml, "current-health-evidence", false);
        attr(xml, "max-files", 8); attr(xml, "max-file-bytes", ANR_TRACE_LIMIT);
        // Hex plus the independent live server trace must fit the existing6MiB XML ceiling.
        int budget = 1536 * 1024, count = 0;
        attr(xml, "max-total-retained-bytes", budget);
        try {
            StructStat directory = anrTraceDirectory();
            String[] names = new File("/data/anr").list();
            check(names != null && names.length <= 128, "anr-archive-directory-bound");
            String[] selected = new String[8]; StructStat[] metadata = new StructStat[8];
            for (String name : names) {
                if (!anrArchiveName(name)) continue;
                StructStat info;
                try { info = Os.lstat("/data/anr/" + name); } catch (Exception denied) { continue; }
                if (!anrArchiveTrusted(info)) continue;
                count = anrArchiveInsert(selected, metadata, count, name, info);
            }
            check(anrDirectorySame(directory), "anr-archive-directory-changed");
            attr(xml, "selected-files", count);
            for (int index = 0; index < count; index++) {
                xml.startTag(null, "historical-trace"); attr(xml, "name", selected[index]);
                StructStat entry = metadata[index];
                attr(xml, "device", entry.st_dev); attr(xml, "inode", entry.st_ino);
                attr(xml, "uid", entry.st_uid); attr(xml, "mode", entry.st_mode);
                attr(xml, "mtime", entry.st_mtime); attr(xml, "ctime", entry.st_ctime);
                attr(xml, "source-bytes", entry.st_size);
                try {
                    byte[] bytes = anrArchiveRead(selected[index], directory, entry, Math.min(budget, ANR_TRACE_LIMIT));
                    budget -= bytes.length; attr(xml, "state", "retained"); attr(xml, "retained-bytes", bytes.length);
                    attr(xml, "truncated", entry.st_size > bytes.length);
                    final char[] hex = "0123456789abcdef".toCharArray();
                    for (int offset = 0; offset < bytes.length; offset += 4096) {
                        int size = Math.min(4096, bytes.length - offset); StringBuilder encoded = new StringBuilder(size * 2);
                        for (int at = 0; at < size; at++) { int value = bytes[offset + at] & 255; encoded.append(hex[value >>> 4]).append(hex[value & 15]); }
                        xml.startTag(null, "historical-chunk"); attr(xml, "offset", offset); attr(xml, "hex", encoded); xml.endTag(null, "historical-chunk");
                    }
                } catch (Exception unavailable) {
                    attr(xml, "state", "unavailable"); attr(xml, "reason", budget == 0 ? "archive-budget-exhausted" : "denied-or-incoherent");
                    attr(xml, "exception", unavailable.getClass().getName());
                }
                xml.endTag(null, "historical-trace");
            }
        } catch (Exception unavailable) {
            attr(xml, "state", "unavailable"); attr(xml, "exception", unavailable.getClass().getName());
        }
        xml.endTag(null, "historical-anr");
    }

    private static void anrCapture(Xml xml, String boot, String target, String selected, String traceName) throws Exception {
        int pid = 0, matches = 0; String before = null, after = null;
        String state = "unavailable", why = "target-absent", errorKind = "none";
        boolean javaDump = false, nativeDump = false, signalDump = false;
        String beforeReason = "not-read", afterReason = "not-read";
        int beforeCommandBytes = -1, beforeTerminator = -1, afterCommandBytes = -1, afterTerminator = -1;
        long begin = SystemClock.uptimeMillis();
        check(anrTargetAllowed(target), "anr-target-not-allowed");
        if (selected == null) { why = "target-selection-unavailable"; }
        else if (selected.isEmpty()) { why = "target-absent"; }
        else if (!selected.matches("[1-9][0-9]{0,8}")) { why = "multiple-or-invalid-targets"; }
        else {
            pid = Integer.parseInt(selected);
            try {
                before = anrIdentity(pid, target);
                beforeReason = anrIdentityReason; beforeCommandBytes = anrCommandBytes; beforeTerminator = anrCommandTerminator;
                if (before != null) matches = 1;
                else { state = "identity-changed"; why = "target-identity-differs"; }
            } catch (Exception inaccessible) {
                beforeReason = anrIdentityReason; beforeCommandBytes = anrCommandBytes; beforeTerminator = anrCommandTerminator;
                why = "target-identity-unavailable"; errorKind = inaccessible.getClass().getName();
                diagnostic("anr-server", why, inaccessible);
            }
        }
        File trace = new File(traceName); long sourceBytes = 0;
        byte[] retained = new byte[0];
        if (matches > 1) { pid = 0; before = null; why = "multiple-targets"; }
        if (matches == 1) {
            try {
                check(before.equals(anrIdentity(pid, target)), "anr-target-changed-before");
                FileDescriptor fd = Os.open(traceName, OsConstants.O_WRONLY | OsConstants.O_CREAT
                    | OsConstants.O_EXCL | OsConstants.O_NOFOLLOW | OsConstants.O_CLOEXEC, 0600);
                try (FileOutputStream output = new FileOutputStream(fd)) {
                    StructStat info = Os.fstat(fd);
                    check(info.st_uid == 0 && OsConstants.S_ISREG(info.st_mode) && (info.st_mode & 0777) == 0600, "anr-file-owner");
                }
                javaDump = android.os.Debug.dumpJavaBacktraceToFileTimeout(pid, trace.getCanonicalPath(), 2);
                if (!javaDump && before.equals(anrIdentity(pid, target))) {
                    nativeDump = android.os.Debug.dumpNativeBacktraceToFileTimeout(pid, trace.getCanonicalPath(), 1);
                }
                if (!javaDump && before.equals(anrIdentity(pid, target))) {
                    byte[] signalled = anrSignalTrace(pid, before, boot, target);
                    if (signalled.length > 0) {
                        FileDescriptor captured = Os.open(traceName, OsConstants.O_WRONLY | OsConstants.O_TRUNC
                            | OsConstants.O_NOFOLLOW | OsConstants.O_CLOEXEC, 0);
                        try (FileOutputStream output = new FileOutputStream(captured)) {
                            StructStat owned = Os.fstat(captured);
                            check(owned.st_uid == 0 && OsConstants.S_ISREG(owned.st_mode) && (owned.st_mode & 0777) == 0600, "anr-captured-owner");
                            output.write(signalled);
                        }
                        javaDump = true; signalDump = true;
                    }
                }
                after = anrIdentity(pid, target);
                afterReason = anrIdentityReason; afterCommandBytes = anrCommandBytes; afterTerminator = anrCommandTerminator;
                state = before.equals(after) ? (javaDump ? "captured" : "unavailable") : "identity-changed";
                why = before.equals(after) ? (javaDump ? (signalDump ? "java-stack-sigquit" : "java-stack") : nativeDump ? "native-only" : "dump-denied-or-unavailable") : "target-generation-changed";
                StructStat info = Os.lstat(traceName);
                check(info.st_uid == 0 && OsConstants.S_ISREG(info.st_mode) && (info.st_mode & 0777) == 0600, "anr-file-after");
                sourceBytes = trace.length();
                try (java.io.FileInputStream input = new java.io.FileInputStream(trace)) {
                    ByteArrayOutputStream data = new ByteArrayOutputStream(); byte[] buffer = new byte[4096];
                    while (data.size() < ANR_TRACE_LIMIT) {
                        int count = input.read(buffer, 0, Math.min(buffer.length, ANR_TRACE_LIMIT - data.size()));
                        if (count < 0) break;
                        data.write(buffer, 0, count);
                    }
                    retained = data.toByteArray();
                    String prefix = new String(retained, "UTF-8");
                    if (javaDump && (!prefix.contains("Cmd line: " + target + "\n")
                            || !prefix.contains("----- pid " + pid + " at "))) {
                        state = "unavailable"; why = "trace-target-unverified";
                    }
                }
            } catch (Throwable error) {
                if (error instanceof ThreadDeath || error instanceof VirtualMachineError) throw (Error) error;
                state = "unavailable"; why = "capture-exception"; errorKind = error.getClass().getName();
                diagnostic("anr-server", why, error);
                try { after = anrIdentity(pid, target); } catch (Exception ignored) { after = null; }
                afterReason = anrIdentityReason; afterCommandBytes = anrCommandBytes; afterTerminator = anrCommandTerminator;
                if (before != null && !before.equals(after)) state = "identity-changed";
            }
        }
        String bootAfter = new String(anrRead(new File("/proc/sys/kernel/random/boot_id"), 64), "UTF-8").trim();
        check(boot.equals(bootAfter), "anr-boot-changed");
                String element = ANR_LAUNCHER.equals(target) ? "anr-client" : "anr-server";
        xml.startTag(null, element); attr(xml, "target", target); attr(xml, "state", state);
        attr(xml, "capture-start-uptime-ms", begin);
        attr(xml, "capture-end-uptime-ms", SystemClock.uptimeMillis());
        attr(xml, "reason", why); attr(xml, "exception", errorKind); attr(xml, "pid", pid);
        attr(xml, "starttime-before", before == null ? "unavailable" : before);
        attr(xml, "starttime-after", after == null ? "unavailable" : after);
        attr(xml, "identity-before-reason", beforeReason); attr(xml, "identity-after-reason", afterReason);
        attr(xml, "cmdline-before-bytes", beforeCommandBytes); attr(xml, "cmdline-before-terminator", beforeTerminator);
        attr(xml, "cmdline-after-bytes", afterCommandBytes); attr(xml, "cmdline-after-terminator", afterTerminator);
        attr(xml, "java-dump", javaDump); attr(xml, "native-dump", nativeDump); attr(xml, "sigquit-dump", signalDump);
        attr(xml, "source-bytes", sourceBytes); attr(xml, "retained-bytes", retained.length);
        attr(xml, "truncated", sourceBytes > retained.length);
        // Hex avoids a new Android API or reflection surface; each field stays <=16KiB.
        final char[] hex = "0123456789abcdef".toCharArray();
        for (int offset = 0; offset < retained.length; offset += 4096) {
            int size = Math.min(4096, retained.length - offset); StringBuilder encoded = new StringBuilder(size * 2);
            for (int index = 0; index < size; index++) { int value = retained[offset + index] & 255; encoded.append(hex[value >>> 4]).append(hex[value & 15]); }
            xml.startTag(null, "trace-chunk"); attr(xml, "offset", offset); attr(xml, "hex", encoded); xml.endTag(null, "trace-chunk");
        }
        xml.endTag(null, element);
    }

    private static boolean anrPairSame(String launcherBefore, String launcherAfter, String serverBefore,
            String serverAfter, String bootBefore, String bootAfter) {
        return anrGenerationSame(launcherBefore, launcherAfter, bootBefore, bootAfter)
            && anrGenerationSame(serverBefore, serverAfter, bootBefore, bootAfter);
    }

    private static String anrSelectedIdentity(String selected, String target) {
        if (selected == null || !selected.matches("[1-9][0-9]{0,8}")) return null;
        try { return anrIdentity(Integer.parseInt(selected), target); }
        catch (Exception unavailable) { return null; }
    }

    private static void anrServerStack() throws Exception {
        long begin = SystemClock.uptimeMillis();
        String boot = new String(anrRead(new File("/proc/sys/kernel/random/boot_id"), 64), "UTF-8").trim();
        check(boot.matches("[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}"), "anr-boot");
        ByteArrayOutputStream bytes = new ByteArrayOutputStream(); Xml xml = new Xml(bytes);
        String launcherPid = System.getenv("VOBOOST_ANR_LAUNCHER_PID"), serverPid = System.getenv("VOBOOST_ANR_TARGET_PID");
        String launcherBefore = anrSelectedIdentity(launcherPid, ANR_LAUNCHER);
        String serverBefore = anrSelectedIdentity(serverPid, ANR_TARGET);
        anrCapture(xml, boot, ANR_LAUNCHER, launcherPid, "launcher-trace.txt");
        anrCapture(xml, boot, ANR_TARGET, serverPid, "server-trace.txt");
        String launcherAfter = anrSelectedIdentity(launcherPid, ANR_LAUNCHER);
        String serverAfter = anrSelectedIdentity(serverPid, ANR_TARGET);
        xml.startTag(null, "pair-identity");
        attr(xml, "state", anrPairSame(launcherBefore, launcherAfter, serverBefore, serverAfter, boot,
            new String(anrRead(new File("/proc/sys/kernel/random/boot_id"), 64), "UTF-8").trim()) ? "same-lifetimes" : "unavailable-or-changed");
        attr(xml, "simultaneous", false);
        attr(xml, "launcher-starttime-before", launcherBefore == null ? "unavailable" : launcherBefore);
        attr(xml, "launcher-starttime-after", launcherAfter == null ? "unavailable" : launcherAfter);
        attr(xml, "server-starttime-before", serverBefore == null ? "unavailable" : serverBefore);
        attr(xml, "server-starttime-after", serverAfter == null ? "unavailable" : serverAfter);
        xml.endTag(null, "pair-identity");
        anrHistoricalArchive(xml); xml.flush();
        check(boot.equals(new String(anrRead(new File("/proc/sys/kernel/random/boot_id"), 64), "UTF-8").trim()), "anr-boot-changed");
        publish("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<ui-snapshot schema=\"voboost-anr-server-v1\" sdk=\"28\" boot-id=\"" + boot
            + "\" capture-start-uptime-ms=\"" + begin + "\" capture-end-uptime-ms=\"" + SystemClock.uptimeMillis() + "\">", bytes);
    }

    private static final class Capture {
        final ByteArrayOutputStream bytes;
        final long start, end;
        Capture(ByteArrayOutputStream bytes, long start, long end) {
            this.bytes = bytes; this.start = start; this.end = end;
        }
    }

    private interface Preflight { Capture capture() throws Exception; }
    private interface Gesture { void dispatch() throws Exception; }

    // The retry scope ends before dispatch. Input or publication can never replay.
    private static Capture observeThenGesture(Preflight observation, Gesture gesture) throws Exception {
        Capture captured = null;
        for (int attempt = 0; attempt < 2; attempt++) {
            check(true, "preflight-deadline");
            try { captured = observation.capture(); break; }
            catch (IllegalStateException drift) {
                boolean retry = "nodes-fresh".equals(stage)
                    && ("node-anchor-drift".equals(reason) || "node-count-drift".equals(reason)
                        || "node-identity-drift".equals(reason));
                if (!retry || attempt != 0 || SystemClock.uptimeMillis() >= deadline) throw drift;
                diagnostic("preflight-retry", reason, null);
                clearNodeCache();
            }
        }
        check(captured != null, "preflight-missing");
        if (gesture != null) { stage = "gesture"; gesture.dispatch(); }
        return captured;
    }

    private static boolean recycleIdentities(List<AccessibilityNodeInfo> identities) {
        boolean clean = true;
        for (AccessibilityNodeInfo identity : identities) {
            try { identity.recycle(); }
            catch (Throwable error) { diagnostic("preflight-recycle", "exception", error); clean = false; }
        }
        return clean;
    }

    private static void recycleCapture(List<AccessibilityNodeInfo> first, List<AccessibilityNodeInfo> second,
            List<Window> fresh, List<Window> after, List<Window> before) {
        boolean clean = recycleIdentities(first);
        clean = recycleIdentities(second) && clean;
        clean = recycle(fresh) && clean;
        clean = recycle(after) && clean;
        clean = recycle(before) && clean;
        if (!clean) {
            stage = "preflight-recycle";
            reason = "preflight-recycle";
            throw new IllegalStateException("capture cleanup rejected");
        }
    }

    private static Capture captureOnce(UiAutomation automation) throws Exception {
        List<Window> before = null, after = null, freshWindows = null;
        List<AccessibilityNodeInfo> firstIdentities = new ArrayList<>(), secondIdentities = new ArrayList<>();
        try {
            long start = SystemClock.uptimeMillis(); stage = "windows-before"; before = windows(automation, true);
            stage = "nodes";
            ByteArrayOutputStream bytes = trees(before, firstIdentities);
            stage = "cache-clear"; clearNodeCache();
            stage = "windows-fresh"; freshWindows = windows(automation, false);
            stage = "nodes-fresh";
            ByteArrayOutputStream fresh = trees(freshWindows, secondIdentities);
            sameNodes(bytes.toByteArray(), firstIdentities, fresh.toByteArray(), secondIdentities);
            diagnostic("nodes-complete", "timing", null);
            stage = "metadata-after"; after = windows(automation, false); check(before.size() == after.size(), "window-count-drift");
            for (Window first : before) {
                boolean matched = false;
                for (Window last : after) if (first.id == last.id) {
                    check(first.identity().equals(last.identity()), "window-metadata-drift"); matched = true;
                }
                check(matched, "window-missing");
                if (first.root != null) check(first.root.refresh() && first.root.getWindowId() == first.id
                    && first.rootPackage.equals(value(first.root.getPackageName())));
            }
            long end = SystemClock.uptimeMillis();
            return new Capture(bytes, start, end);
        } finally {
            recycleCapture(firstIdentities, secondIdentities, freshWindows, after, before);
        }
    }

    private static boolean supportedPlatform(int sdk) {
        return sdk == 28 || sdk == 30;
    }

    private static String snapshotScopeBasis(int sdk) {
        if (sdk == 28) return "aosp28-default-window-observer";
        if (sdk == 30) return "aosp30-default-window-observer";
        throw new IllegalArgumentException("unsupported observation platform");
    }

    public static void main(String[] args) {
        deadline = SystemClock.uptimeMillis() + CAPTURE_BUDGET_MS;
        Runtime.getRuntime().addShutdownHook(new Thread(new Runnable() { public void run() {
            try { disconnect(); } catch (Throwable ignored) { /* Binder death remains the final fallback. */ }
        } }, "observation-disconnect"));
        Thread watchdog = new Thread(new Runnable() { public void run() {
            try { Thread.sleep(CAPTURE_BUDGET_MS); } catch (InterruptedException done) { return; }
            diagnostic("deadline", "elapsed", null);
            System.exit(1);
        } }, "observation-deadline");
        watchdog.setDaemon(true); watchdog.start();
        Thread halt = new Thread(new Runnable() { public void run() {
            try { Thread.sleep(CAPTURE_BUDGET_MS + HALT_GRACE_MS); } catch (InterruptedException done) { return; }
            diagnostic("deadline", "hard-halt", null); Runtime.getRuntime().halt(1);
        } }, "observation-halt");
        halt.setDaemon(true); halt.start();
        UiAutomationShellWrapper wrapper = null;
        File partial = new File("snapshot.partial"), output = new File("snapshot.xml");
        int status = 1;
        boolean publishedOutput = false;
        try {
            boolean anr = anrMode(args), fixture = fixtureMode(args);
            boolean inventory = args.length == 1 && "package-inventory".equals(args[0]);
            check(args.length == 0 || args.length == 24 || anr || fixture || inventory, "argument-count-or-mode");
            check(Process.myUid() == 0, "uid=" + Process.myUid() + "; expected=0");
            check(supportedPlatform(Build.VERSION.SDK_INT),
                "api=" + Build.VERSION.SDK_INT + "; expected=28-or-30");
            String directory = new File(".").getCanonicalPath();
            check(directory.matches("/data/local/tmp/voboost-ui[.][A-Za-z0-9]{8}"));
            StructStat owner = Os.lstat(directory);
            check(owner.st_uid == 0 && OsConstants.S_ISDIR(owner.st_mode) && (owner.st_mode & 0777) == 0700);
            check(!output.exists() && !partial.exists());
            if (inventory) {
                stage = "package-inventory";
                String boot = fixtureBoot(), first = PackageInventory.read(), second = PackageInventory.read();
                check(boot.equals(fixtureBoot()) && first.equals(second), "package-inventory-changed");
                publish("bootId=" + boot + "\n" + first, new ByteArrayOutputStream(), "");
                publishedOutput = true; status = 0;
            } else if (fixture) {
                stage = "fixture-package-manager"; publish(fixtureClassification(), new ByteArrayOutputStream(), ""); publishedOutput = true; status = 0;
            } else if (anr) {
                stage = "anr-server"; anrServerStack(); publishedOutput = true; status = 0;
            } else {
            stage = "wrapper-connect";
            wrapper = new UiAutomationShellWrapper(); connection = wrapper; wrapper.connect();
            stage = "service-flags";
            UiAutomation automation = wrapper.getUiAutomation();
            prepareWindowObservation(automation);
            stage = "idle"; automation.waitForIdle(100, 2000);
            final UiAutomation observed = automation;
            final String[] request = args;
            Capture captured = observeThenGesture(new Preflight() {
                public Capture capture() throws Exception { return captureOnce(observed); }
            }, args.length == 0 ? null : new Gesture() {
                public void dispatch() throws Exception { gesture(observed, request); }
            });
            ByteArrayOutputStream bytes = captured.bytes;
            long start = captured.start, end = captured.end;
            String header = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n"
                + "<ui-snapshot schema=\"voboost-ui-windows-v1\" sdk=\"" + Build.VERSION.SDK_INT + "\" scope=\"default-display\" "
                + "scope-basis=\"" + snapshotScopeBasis(Build.VERSION.SDK_INT) + "\" capture-start-uptime-ms=\"" + start
                + "\" capture-end-uptime-ms=\"" + end + "\" window-metadata-stable=\"true\">";
            publish(header, bytes); publishedOutput = true; status = 0;
            }
        } catch (Throwable error) {
            diagnostic(stage, error instanceof LinkageError ? "linkage" : error instanceof IllegalStateException
                ? reason : error instanceof java.util.concurrent.TimeoutException ? "idle-timeout" : "exception", error);
        } finally {
            if (wrapper != null) try { disconnect(); } catch (Throwable error) { diagnostic("disconnect", "exception", error); status = 1; }
            if (status != 0 && publishedOutput) output.delete();
            watchdog.interrupt(); halt.interrupt();
        }
        System.exit(status);
    }
}
