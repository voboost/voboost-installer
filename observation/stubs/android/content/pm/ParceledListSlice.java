package android.content.pm;

import java.util.List;

/** Compile-only API28 package-list return type; never a D8 input. */
public final class ParceledListSlice<T> {
    public List<T> getList() { throw new AssertionError(); }
}
