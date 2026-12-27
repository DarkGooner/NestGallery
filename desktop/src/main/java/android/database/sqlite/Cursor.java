package android.database.sqlite;

import java.io.Closeable;
import java.util.List;

/** A fully read result set. Java, so its getters have the platform types (String!) the shared Kotlin code expects. */
public final class Cursor implements Closeable {
    private final List<Object[]> rows;
    private int i = -1;

    public Cursor(List<Object[]> rows) { this.rows = rows; }

    public int getCount() { return rows.size(); }
    public boolean moveToFirst() { i = 0; return !rows.isEmpty(); }
    public boolean moveToNext() { i++; return i < rows.size(); }
    public boolean isNull(int c) { return rows.get(i)[c] == null; }
    public String getString(int c) { Object v = rows.get(i)[c]; return v == null ? null : v.toString(); }
    public long getLong(int c) {
        Object v = rows.get(i)[c];
        if (v instanceof Number n) return n.longValue();
        try { return v == null ? 0L : Long.parseLong(v.toString()); } catch (NumberFormatException e) { return 0L; }
    }
    public int getInt(int c) { return (int) getLong(c); }
    public double getDouble(int c) { return rows.get(i)[c] instanceof Number n ? n.doubleValue() : 0.0; }
    public float getFloat(int c) { return (float) getDouble(c); }
    public byte[] getBlob(int c) { return (byte[]) rows.get(i)[c]; }
    @Override public void close() {}
}
