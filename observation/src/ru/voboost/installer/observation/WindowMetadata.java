package ru.voboost.installer.observation;

/** Capture-local metadata equality; strings remain data rather than delimiters. */
public final class WindowMetadata {
    private final int id, type, layer;
    private final boolean active, focused, accessibilityFocused, rootAvailable;
    private final String bounds, title, rootPackage;

    public WindowMetadata(int id, int type, int layer, boolean active, boolean focused,
            boolean accessibilityFocused, String bounds, String title, boolean rootAvailable, String rootPackage) {
        this.id = id; this.type = type; this.layer = layer; this.active = active; this.focused = focused;
        this.accessibilityFocused = accessibilityFocused; this.bounds = bounds; this.title = title;
        this.rootAvailable = rootAvailable; this.rootPackage = rootPackage;
    }

    // AOSP9 maps unclassified WindowManager types to -1. Layer is a raw signed
    // Z-order int; the public getter does not promise a nonnegative value.
    public static boolean supportedType(int type) { return type == -1 || (type >= 1 && type <= 5); }

    public boolean gestureWindow(int expectedType, String expectedPackage, String expectedBounds, String expectedTitle) {
        return type == expectedType && rootAvailable && rootPackage.equals(expectedPackage)
            && bounds.equals(expectedBounds) && title.equals(expectedTitle);
    }

    public boolean gestureFocus(int expectedType, String expectedPackage, String expectedBounds, String expectedTitle) {
        return (type == 1 || type == 3) && active && focused
            && gestureWindow(expectedType, expectedPackage, expectedBounds, expectedTitle);
    }

    public static boolean gestureFresh(long captured, long now, int display) {
        return display == 0 && captured > 0 && now >= captured;
    }

    @Override public boolean equals(Object other) {
        if (!(other instanceof WindowMetadata)) return false;
        WindowMetadata value = (WindowMetadata) other;
        return id == value.id && type == value.type && layer == value.layer && active == value.active
            && focused == value.focused && accessibilityFocused == value.accessibilityFocused
            && rootAvailable == value.rootAvailable && bounds.equals(value.bounds)
            && title.equals(value.title) && rootPackage.equals(value.rootPackage);
    }

    @Override public int hashCode() {
        int hash = id; hash = 31 * hash + type; hash = 31 * hash + layer;
        hash = 31 * hash + (active ? 1 : 0); hash = 31 * hash + (focused ? 1 : 0);
        hash = 31 * hash + (accessibilityFocused ? 1 : 0); hash = 31 * hash + (rootAvailable ? 1 : 0);
        hash = 31 * hash + bounds.hashCode(); hash = 31 * hash + title.hashCode();
        return 31 * hash + rootPackage.hashCode();
    }
}
