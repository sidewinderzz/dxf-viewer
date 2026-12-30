package io.github.sidewinderzz.dxfviewer;

import android.Manifest;
import android.app.Activity;
import android.content.ActivityNotFoundException;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.Context;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.graphics.Color;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.os.Environment;
import android.provider.Settings;
import android.view.HapticFeedbackConstants;
import android.view.View;
import android.view.WindowInsets;
import android.webkit.JavascriptInterface;
import android.webkit.RenderProcessGoneDetail;
import android.webkit.WebResourceRequest;
import android.webkit.WebResourceResponse;
import android.webkit.WebSettings;
import android.webkit.WebView;
import android.webkit.WebViewClient;
import android.widget.FrameLayout;

import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

import java.io.ByteArrayInputStream;
import java.io.File;
import java.io.FileInputStream;
import java.io.IOException;
import java.io.InputStream;
import java.nio.charset.StandardCharsets;
import java.util.Collections;

/**
 * DXF Viewer for Android. The screens are a page built into the app (assets/), shown in a web view
 * with no internet access; this class gives it files and the phone's own buttons.
 */
public class MainActivity extends Activity {
    /** A made-up address: every request to it is answered below, from inside the app. */
    private static final String ORIGIN = "https://app.invalid";
    private static final int PICK = 1;

    private FrameLayout root;
    private WebView web;
    /** A drawing from "Open with" that arrived before the page was ready. */
    private JSONObject waiting;
    private boolean pageAsked;
    private volatile boolean opening;

    @Override
    protected void onCreate(Bundle saved) {
        super.onCreate(saved);
        root = new FrameLayout(this);
        setContentView(root);
        // Android 15 draws apps under the status bar; keep the page inside the visible area.
        root.setOnApplyWindowInsetsListener((v, in) -> {
            if (Build.VERSION.SDK_INT >= 30) {
                android.graphics.Insets b = in.getInsets(WindowInsets.Type.systemBars() | WindowInsets.Type.displayCutout() | WindowInsets.Type.ime());
                v.setPadding(b.left, b.top, b.right, b.bottom);
                return WindowInsets.CONSUMED;
            }
            v.setPadding(in.getSystemWindowInsetLeft(), in.getSystemWindowInsetTop(), in.getSystemWindowInsetRight(), in.getSystemWindowInsetBottom());
            return in.consumeSystemWindowInsets();
        });
        if (saved == null) receive(getIntent());
        startPage();
    }

    private void startPage() {
        pageAsked = false;
        web = new WebView(this);
        WebSettings s = web.getSettings();
        s.setJavaScriptEnabled(true);
        s.setDomStorageEnabled(true);
        s.setAllowFileAccess(false);
        s.setAllowContentAccess(false);
        s.setTextZoom(100);
        web.setBackgroundColor(Color.TRANSPARENT);
        web.setOverScrollMode(View.OVER_SCROLL_NEVER);
        web.setLongClickable(false);
        web.setHapticFeedbackEnabled(true);
        web.setWebViewClient(new Client());
        web.addJavascriptInterface(new Bridge(), "Phone");
        root.addView(web, new FrameLayout.LayoutParams(-1, -1));
        web.loadUrl(ORIGIN + "/index.html");
    }

    @Override
    protected void onNewIntent(Intent i) {
        super.onNewIntent(i);
        receive(i);
    }

    @Override
    protected void onResume() {
        super.onResume();
        js("window.appResume&&appResume()"); // new files, or access just allowed in Settings
    }

    @Override
    protected void onDestroy() {
        if (web != null) web.destroy();
        super.onDestroy();
    }

    @Override
    public void onBackPressed() {
        web.evaluateJavascript("!!(window.appBack&&appBack())", r -> { if (!"true".equals(r)) finish(); });
    }

    private void js(String code) {
        if (web != null) web.evaluateJavascript(code, null);
    }

    private void toast(String s) {
        runOnUiThread(() -> js("window.appError&&appError(" + JSONObject.quote(s) + ")"));
    }

    // ---- Files handed over by Android ---------------------------------------------------------

    private void receive(Intent i) {
        if (i == null) return;
        Uri uri = null;
        if (Intent.ACTION_VIEW.equals(i.getAction())) uri = i.getData();
        else if (Intent.ACTION_SEND.equals(i.getAction())) uri = i.getParcelableExtra(Intent.EXTRA_STREAM);
        if (uri != null) take(uri);
    }

    private void take(Uri uri) {
        // Another app must not make this one open its own private files.
        if (!"content".equals(uri.getScheme()) && !"file".equals(uri.getScheme())) return;
        if ("file".equals(uri.getScheme()) && String.valueOf(uri.getPath()).contains(getPackageName())) return;
        opening = true;
        new Thread(() -> {
            JSONObject f = new JSONObject();
            try {
                f = Files.take(getApplicationContext(), uri);
            } catch (IOException | JSONException e) {
                try {
                    f.put("error", "too big".equals(e.getMessage()) ? "That file is too big to open." : "That file could not be read.");
                } catch (JSONException impossible) {
                    // A plain string always fits.
                }
            }
            synchronized (this) {
                opening = false;
                if (pageAsked) {
                    final String got = f.toString();
                    runOnUiThread(() -> js("appOpen(" + got + ")"));
                } else {
                    waiting = f; // start() is about to ask for it
                }
                notifyAll();
            }
        }).start();
    }

    @Override
    protected void onActivityResult(int req, int result, Intent data) {
        super.onActivityResult(req, result, data);
        if (req == PICK && result == RESULT_OK && data != null && data.getData() != null) take(data.getData());
    }

    private boolean access() {
        if (Build.VERSION.SDK_INT >= 30) return Environment.isExternalStorageManager();
        return checkSelfPermission(Manifest.permission.READ_EXTERNAL_STORAGE) == PackageManager.PERMISSION_GRANTED;
    }

    @Override
    public void onRequestPermissionsResult(int req, String[] p, int[] r) {
        js("window.appResume&&appResume()");
    }

    // ---- What the page loads ------------------------------------------------------------------

    private class Client extends WebViewClient {
        @Override
        public boolean shouldOverrideUrlLoading(WebView v, WebResourceRequest r) {
            return true; // the page never goes anywhere else
        }

        @Override
        public WebResourceResponse shouldInterceptRequest(WebView v, WebResourceRequest r) {
            Uri u = r.getUrl();
            if (!u.toString().startsWith(ORIGIN + "/")) {
                String s = u.getScheme();
                return "blob".equals(s) || "data".equals(s) ? null : reply(403, "text/plain", null);
            }
            String path = u.getPath() == null ? "/" : u.getPath();
            try {
                switch (path) {
                    case "/api/start":
                        return json(start());
                    case "/api/scan":
                        return json(new JSONObject().put("access", access())
                                .put("files", access() ? Files.scan(MainActivity.this) : new JSONArray()).toString());
                    case "/file": {
                        File f = Files.resolve(MainActivity.this, u.getQueryParameter("id"));
                        return f == null ? reply(404, "text/plain", null) : reply(200, "application/octet-stream", new FileInputStream(f));
                    }
                    default:
                        return reply(200, type(path), getAssets().open(path.substring(1)));
                }
            } catch (IOException | JSONException | RuntimeException e) {
                return reply(404, "text/plain", null);
            }
        }

        /** Android closed the page to free memory (a huge drawing): start again at the list. */
        @Override
        public boolean onRenderProcessGone(WebView v, RenderProcessGoneDetail d) {
            root.removeView(v);
            v.destroy();
            waiting = null;
            startPage();
            return true;
        }
    }

    /** The drawing the app was started with, waiting for its copy to finish. */
    private String start() {
        final String[] out = {"null"};
        synchronized (this) {
            long until = System.currentTimeMillis() + 60_000;
            while (opening && System.currentTimeMillis() < until) {
                try { wait(1000); } catch (InterruptedException e) { break; }
            }
            if (waiting != null) out[0] = waiting.toString();
            waiting = null;
            pageAsked = true;
        }
        return out[0];
    }

    private static String type(String p) {
        return p.endsWith(".html") ? "text/html" : p.endsWith(".js") ? "text/javascript" : p.endsWith(".css") ? "text/css"
                : p.endsWith(".json") ? "application/json" : p.endsWith(".wasm") ? "application/wasm" : "font/ttf";
    }

    private static WebResourceResponse json(String s) {
        return reply(200, "application/json", new ByteArrayInputStream(s.getBytes(StandardCharsets.UTF_8)));
    }

    private static WebResourceResponse reply(int code, String type, InputStream body) {
        return new WebResourceResponse(type, type.startsWith("text/") || type.endsWith("json") ? "utf-8" : null, code,
                code == 200 ? "OK" : "No", Collections.singletonMap("Cache-Control", "no-store"),
                body == null ? new ByteArrayInputStream(new byte[0]) : body);
    }

    // ---- What the page can ask the phone to do --------------------------------------------------

    private class Bridge {
        @JavascriptInterface
        public String version() {
            try {
                return getPackageManager().getPackageInfo(getPackageName(), 0).versionName;
            } catch (PackageManager.NameNotFoundException e) {
                return "";
            }
        }

        @JavascriptInterface
        public void pick() {
            runOnUiThread(() -> {
                Intent i = new Intent(Intent.ACTION_OPEN_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE).setType("*/*");
                try {
                    startActivityForResult(i, PICK);
                } catch (ActivityNotFoundException e) {
                    toast("This phone has no file picker.");
                }
            });
        }

        @JavascriptInterface
        public void askStorage() {
            runOnUiThread(() -> {
                if (Build.VERSION.SDK_INT < 30) {
                    requestPermissions(new String[] {Manifest.permission.READ_EXTERNAL_STORAGE}, 2);
                    return;
                }
                try {
                    startActivity(new Intent(Settings.ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION, Uri.parse("package:" + getPackageName())));
                } catch (ActivityNotFoundException e) {
                    startActivity(new Intent(Settings.ACTION_MANAGE_ALL_FILES_ACCESS_PERMISSION));
                }
            });
        }

        @JavascriptInterface
        public void share(String id, String name, boolean view) {
            File f = Files.resolve(MainActivity.this, id);
            if (f == null) { toast("The file is no longer there."); return; }
            Uri uri = ShareProvider.offer(f, name);
            Intent i = view ? new Intent(Intent.ACTION_VIEW).setDataAndType(uri, ShareProvider.mime(name))
                    : new Intent(Intent.ACTION_SEND).setType(ShareProvider.mime(name)).putExtra(Intent.EXTRA_STREAM, uri);
            i.setClipData(ClipData.newRawUri(name, uri));
            i.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION);
            Intent c = Intent.createChooser(i, name);
            c.putExtra(Intent.EXTRA_EXCLUDE_COMPONENTS, new android.content.ComponentName[] {getComponentName()});
            runOnUiThread(() -> startActivity(c));
        }

        @JavascriptInterface
        public void copy(String s) {
            runOnUiThread(() -> ((ClipboardManager) getSystemService(Context.CLIPBOARD_SERVICE)).setPrimaryClip(ClipData.newPlainText("measurement", s)));
        }

        @JavascriptInterface
        public void buzz() {
            runOnUiThread(() -> web.performHapticFeedback(HapticFeedbackConstants.LONG_PRESS));
        }

        @JavascriptInterface
        public void keep(String ids) {
            try {
                Files.keep(MainActivity.this, new JSONArray(ids));
            } catch (JSONException ignored) {
                // Nothing to tidy.
            }
        }

        /** Colours the bars around the page to match the theme. */
        @JavascriptInterface
        public void bars(String top, String bottom, boolean light) {
            runOnUiThread(() -> {
                int t = Color.parseColor(top);
                root.setBackgroundColor(t);
                getWindow().setStatusBarColor(t);
                getWindow().setNavigationBarColor(t);
                getWindow().getDecorView().setSystemUiVisibility(light
                        ? View.SYSTEM_UI_FLAG_LIGHT_STATUS_BAR | View.SYSTEM_UI_FLAG_LIGHT_NAVIGATION_BAR : 0);
            });
        }
    }
}
