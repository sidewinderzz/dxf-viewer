package io.github.sidewinderzz.dxfviewer;

import android.content.ContentProvider;
import android.content.ContentValues;
import android.database.Cursor;
import android.database.MatrixCursor;
import android.net.Uri;
import android.os.ParcelFileDescriptor;
import android.provider.OpenableColumns;

import java.io.File;
import java.io.FileNotFoundException;
import java.util.Locale;
import java.util.Map;
import java.util.UUID;
import java.util.concurrent.ConcurrentHashMap;

/** Read-only access to the drawings that were just shared, each under a random address. */
public class ShareProvider extends ContentProvider {
    private static final Map<String, Object[]> SHARED = new ConcurrentHashMap<>();

    static Uri offer(File f, String name) {
        String key = UUID.randomUUID().toString();
        SHARED.put(key, new Object[] {f, name});
        return new Uri.Builder().scheme("content").authority("io.github.sidewinderzz.dxfviewer.share")
                .appendPath(key).appendPath(name).build();
    }

    static String mime(String name) {
        String n = name.toLowerCase(Locale.ROOT);
        return n.endsWith(".dxf") ? "image/vnd.dxf" : n.endsWith(".dwg") ? "image/vnd.dwg"
                : n.endsWith(".svg") || n.endsWith(".svgz") ? "image/svg+xml" : "application/octet-stream";
    }

    private static Object[] find(Uri uri) {
        return uri.getPathSegments().isEmpty() ? null : SHARED.get(uri.getPathSegments().get(0));
    }

    @Override public boolean onCreate() { return true; }

    @Override public ParcelFileDescriptor openFile(Uri uri, String mode) throws FileNotFoundException {
        Object[] s = find(uri);
        if (s == null || !"r".equals(mode)) throw new FileNotFoundException();
        return ParcelFileDescriptor.open((File) s[0], ParcelFileDescriptor.MODE_READ_ONLY);
    }

    @Override public Cursor query(Uri uri, String[] cols, String sel, String[] args, String sort) {
        Object[] s = find(uri);
        if (s == null) return null;
        if (cols == null) cols = new String[] {OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE};
        MatrixCursor c = new MatrixCursor(cols, 1);
        Object[] row = new Object[cols.length];
        for (int i = 0; i < cols.length; i++) {
            if (OpenableColumns.DISPLAY_NAME.equals(cols[i])) row[i] = s[1];
            else if (OpenableColumns.SIZE.equals(cols[i])) row[i] = ((File) s[0]).length();
        }
        c.addRow(row);
        return c;
    }

    @Override public String getType(Uri uri) {
        Object[] s = find(uri);
        return s == null ? null : mime((String) s[1]);
    }

    @Override public Uri insert(Uri uri, ContentValues v) { return null; }
    @Override public int delete(Uri uri, String sel, String[] args) { return 0; }
    @Override public int update(Uri uri, ContentValues v, String sel, String[] args) { return 0; }
}
