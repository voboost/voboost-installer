package android.content.pm;

import android.os.RemoteException;

/** Compile-only exact AOSP API28 read signature; never a D8 input. */
public interface IPackageManager {
    default ParceledListSlice<PackageInfo> getInstalledPackages(int flags, int userId) throws RemoteException { throw new AssertionError(); }
    ApplicationInfo getApplicationInfo(String packageName, int flags, int userId) throws RemoteException;
}
