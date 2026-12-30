package io.github.sidewinderzz.dxfviewer;

import android.content.Context;
import android.database.Cursor;
import android.net.Uri;
import android.os.Environment;
import android.provider.OpenableColumns;

import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.util.ArrayDeque;
import java.util.HashSet;
import java.util.Locale;
import java.util.Set;

/**
 * The drawings the page may read. An id is "p:" + a path in shared storage, or "c:" + the name of
 * a copy this app made of a file another app handed over (those can't be read again later).
 */
final class Files {
    private static final long MAX_COPY = 300L << 20;

    static boolean isDrawing(String name) {
        String n = name.toLowerCase(Locale.ROOT);
        return n.endsWith(".dxf") || n.endsWith(".dwg") || n.endsWith(".svg") || n.endsWith(".svgz");
    }

    /** The file behind an id, or null when it isn't a drawing the app may show. */
    static File resolve(Context c, String id) {
        if (id == null || id.length() < 3) return null;
        String rest = id.substring(2);
        File f;
        if (id.startsWith("c:") && !rest.contains("/")) f = new File(copies(c), rest);
        else if (id.startsWith("p:") && isDrawing(rest)) f = new File(rest);
        else return null;
        return f.isFile() ? f : null;
    }

    static File copies(Context c) {
        File d = new File(c.getFilesDir(), "opened");
        d.mkdirs();
        return d;
    }

    static JSONObject describe(String id, String name, String folder, File f) throws JSONException {
        return new JSONObject().put("id", id).put("name", name).put("folder", folder)
                .put("size", f.length()).put("time", f.lastModified());
    }

    /** Every drawing in shared storage and on memory cards. */
    static JSONArray scan(Context c) throws JSONException {
        JSONArray out = new JSONArray();
        Set<String> roots = new HashSet<>();
        roots.add(Environment.getExternalStorageDirectory().getAbsolutePath());
        for (File f : c.getExternalFilesDirs(null)) {
            int cut = f == null ? -1 : f.getAbsolutePath().indexOf("/Android/data/");
            if (cut > 0) roots.add(f.getAbsolutePath().substring(0, cut));
        }
        for (String root : roots) {
            ArrayDeque<File> dirs = new ArrayDeque<>();
            dirs.add(new File(root));
            while (!dirs.isEmpty() && out.length() < 20000) {
                File[] list = dirs.poll().listFiles();
                if (list == null) continue;
                for (File f : list) {
                    String n = f.getName();
                    if (n.startsWith(".")) continue; // caches and trash
                    if (isDrawing(n)) {
                        if (f.isFile()) out.put(describe("p:" + f.getAbsolutePath(), n, folder(root, f), f));
                    } else if (f.isDirectory() && !f.getAbsolutePath().equals(root + "/Android")) {
                        dirs.add(f);
                    }
                }
            }
        }
        return out;
    }

    private static String folder(String root, File f) {
        String p = f.getParent();
        return p.length() > root.length() ? p.substring(root.length() + 1) : "Phone storage";
    }

    /** Copies a file handed over by another app, because the permission to read it soon ends. */
    static JSONObject take(Context c, Uri uri) throws IOException, JSONException {
        String name = null;
        if ("content".equals(uri.getScheme())) {
            try (Cursor q = c.getContentResolver().query(uri, new String[] {OpenableColumns.DISPLAY_NAME}, null, null, null)) {
                if (q != null && q.moveToFirst()) name = q.getString(0);
            } catch (RuntimeException ignored) {
                // Some file managers don't answer; the address usually ends in the name.
            }
        }
        if (name == null) name = uri.getLastPathSegment();
        if (name == null) name = "drawing";
        name = name.substring(name.lastIndexOf('/') + 1);
        File out = new File(copies(c), Integer.toHexString(uri.toString().hashCode()) + "-" + name.replaceAll("[^A-Za-z0-9._ -]", "_"));
        File part = new File(out.getPath() + ".part");
        try (InputStream in = c.getContentResolver().openInputStream(uri); OutputStream to = new FileOutputStream(part)) {
            if (in == null) throw new IOException("no data");
            byte[] buf = new byte[1 << 16];
            long total = 0;
            for (int n; (n = in.read(buf)) > 0; ) {
                total += n;
                if (total > MAX_COPY) throw new IOException("too big");
                to.write(buf, 0, n);
            }
        } catch (IOException | RuntimeException e) {
            part.delete();
            throw e instanceof IOException ? (IOException) e : new IOException(e);
        }
        if (!part.renameTo(out)) throw new IOException("cannot save");
        return describe("c:" + out.getName(), name, "Opened from another app", out);
    }

    /** Deletes copies that are no longer in the page's Recent list. */
    static void keep(Context c, JSONArray ids) {
        Set<String> want = new HashSet<>();
        for (int i = 0; i < ids.length(); i++) want.add(ids.optString(i));
        File[] all = copies(c).listFiles();
        if (all != null) for (File f : all) if (!want.contains("c:" + f.getName()) && !f.getName().endsWith(".part")) f.delete();
    }
}
