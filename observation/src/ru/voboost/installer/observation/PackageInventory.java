package ru.voboost.installer.observation;

import android.content.pm.ActivityInfo;
import android.content.pm.ApplicationInfo;
import android.content.pm.ComponentInfo;
import android.content.pm.PackageInfo;
import android.content.pm.ProviderInfo;
import android.content.pm.ServiceInfo;
import java.util.ArrayList;
import java.util.Collections;
import java.util.List;
import java.util.TreeSet;

/** Fixed API28 package-manager query. A successful frame is an observation, not an exclusion. */
final class PackageInventory {
    private static final int FLAGS = 1 | 2 | 4 | 8 | 512;
    private static final int MAX_PACKAGES = 8192, MAX_PROCESSES = 65536, MAX_BYTES = 4 * 1024 * 1024;
    private PackageInventory() {}

    static String read() throws Exception {
        android.content.pm.IPackageManager manager = android.app.ActivityThread.getPackageManager();
        if (manager == null) throw new IllegalStateException("package manager unavailable");
        android.content.pm.ParceledListSlice<PackageInfo> slice = manager.getInstalledPackages(FLAGS, 0);
        if (slice == null) throw new IllegalStateException("package list unavailable");
        return frame(slice.getList());
    }

    static String frame(List<?> packages) {
        if (packages == null || packages.isEmpty() || packages.size() > MAX_PACKAGES)
            throw new IllegalArgumentException("package count");
        List<String> rows = new ArrayList<>(); TreeSet<String> names = new TreeSet<>(); int total = 0;
        for (Object value : packages) {
            if (!(value instanceof PackageInfo)) throw new IllegalArgumentException("package record");
            PackageInfo info = (PackageInfo) value;
            if (info.packageName == null || !(info.packageName.equals("android") || info.packageName.matches("[A-Za-z0-9_]+(?:[.][A-Za-z0-9_]+)+"))
                    || !names.add(info.packageName) || info.applicationInfo == null)
                throw new IllegalArgumentException("package identity");
            TreeSet<String> processes = new TreeSet<>();
            add(processes, info.applicationInfo.processName);
            addAll(processes, info.activities); addAll(processes, info.receivers);
            addAll(processes, info.services); addAll(processes, info.providers);
            if (processes.isEmpty() || (total += processes.size()) > MAX_PROCESSES)
                throw new IllegalArgumentException("process count");
            for (String process : processes) rows.add(info.packageName + "\t" + process + "\n");
        }
        Collections.sort(rows);
        StringBuilder result = new StringBuilder("package-inventory-v1\n");
        for (String row : rows) {
            result.append(row);
            if (result.length() > MAX_BYTES) throw new IllegalArgumentException("inventory size");
        }
        return result.append("end\n").toString();
    }
    private static void addAll(TreeSet<String> processes, ComponentInfo[] items) {
        if (items == null) return;
        for (ComponentInfo item : items) {
            if (item == null) throw new IllegalArgumentException("component missing");
            add(processes, item.processName);
        }
    }
    private static void add(TreeSet<String> processes, String process) {
        if (process == null || !process.matches("[A-Za-z0-9_.:-]{1,200}"))
            throw new IllegalArgumentException("process identity");
        processes.add(process);
    }
}
