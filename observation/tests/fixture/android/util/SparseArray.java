package android.util;
public final class SparseArray<T> {
    private final java.util.Map<Integer, T> values = new java.util.HashMap<>();
    public void put(int key, T value) { values.put(key, value); }
    public T get(int key) { return values.get(key); }
}
