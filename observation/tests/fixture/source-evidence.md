# Fixed fixture package classification

The production helper queries only `ru.voboost.tests.launcherfixture`, flags 0, Android user 0. It uses two direct source-backed API28 declarations; it neither creates an ActivityThread nor obtains a Context. The declarations under `observation/stubs` are compile-only. The DEX inventory remains closed to the original helper-owned classes.

API28 primary sources:

- [ActivityThread.java, Android 9 r61](https://raw.githubusercontent.com/aosp-mirror/platform_frameworks_base/android-9.0.0_r61/core/java/android/app/ActivityThread.java): `getPackageManager()` obtains the existing package service Binder; `systemMain()` is not called.
- [IPackageManager.aidl, Android 9 r61](https://raw.githubusercontent.com/aosp-mirror/platform_frameworks_base/android-9.0.0_r61/core/java/android/content/pm/IPackageManager.aidl): exact `getApplicationInfo(String, int, int)` shape.
- [ApplicationInfo.java, Android 9 r61](https://raw.githubusercontent.com/aosp-mirror/platform_frameworks_base/android-9.0.0_r61/core/java/android/content/pm/ApplicationInfo.java): platform UID and independent `FLAG_SYSTEM` / `FLAG_UPDATED_SYSTEM_APP` fields.

Runtime linkage remains probed by the actual direct invocation, with failure closed. Host tests execute production query/formatter against test-only platform boundaries; they do not prove target Binder availability. The root candidate separately binds serial and before/after boot and Enforcing observations. This extension adds no installation or package-removal authority.
