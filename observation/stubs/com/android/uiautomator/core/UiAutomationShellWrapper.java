package com.android.uiautomator.core;

import android.app.UiAutomation;

/** Compile-only signatures from AOSP android-9.0.0_r1. Never a D8 input. */
public class UiAutomationShellWrapper {
    public UiAutomationShellWrapper() { throw new AssertionError(); }
    public void connect() { throw new AssertionError(); }
    public void disconnect() { throw new AssertionError(); }
    public UiAutomation getUiAutomation() { throw new AssertionError(); }
}
