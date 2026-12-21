package app.wm.nativeplayer;

import android.app.NativeActivity;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.content.pm.PackageManager;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.os.PowerManager;
import android.provider.DocumentsContract;
import android.provider.Settings;
import java.io.BufferedInputStream;
import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.FileOutputStream;
import java.io.InputStream;
import java.net.HttpURLConnection;
import java.net.URL;
import java.util.ArrayList;
import java.util.concurrent.ConcurrentLinkedQueue;

public class WmActivity extends NativeActivity {
    public static final String PREFS_NAME = "wm_media_state";
    public static final String COVER_FILE = "widget_cover.jpg";
    public static final String EXTRA_AUTO_CMD = "app.wm.nativeplayer.EXTRA_AUTO_CMD";

    private static final int REQ_PICK_TREE = 701;
    private static final int REQ_ONBOARDING_PERMS = 702;
    private static final int REQ_UNKNOWN_SOURCES = 703;
    private static final ConcurrentLinkedQueue<String> PICKED_FOLDERS = new ConcurrentLinkedQueue<>();
    private static final ConcurrentLinkedQueue<String> MEDIA_COMMANDS = new ConcurrentLinkedQueue<>();
    private static volatile boolean RUNNING = false;
    private static volatile boolean FOREGROUND = false;
    private static volatile long UPDATE_DONE_BYTES = 0L;
    private static volatile long UPDATE_TOTAL_BYTES = 0L;
    private static volatile int UPDATE_PHASE = 0; // 0=idle, 1=downloading, 2=launched, 3=error
    private static volatile String UPDATE_ERROR = "";
    private static volatile String PENDING_APK_NAME = null;

    private static native void nativeWakeMediaController();

    public static boolean isRunning() {
        return RUNNING;
    }

    public static boolean isForeground() {
        return FOREGROUND;
    }

    public static String pollPickedFolder() {
        return PICKED_FOLDERS.poll();
    }

    public static void enqueueMediaCommand(String cmd) {
        if (cmd != null && !cmd.isEmpty()) {
            MEDIA_COMMANDS.add(cmd);
            try {
                nativeWakeMediaController();
            } catch (Throwable ignored) {
            }
        }
    }

    public static String pollMediaCommand() {
        return MEDIA_COMMANDS.poll();
    }

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        RUNNING = true;
        handleLaunchIntent(getIntent());
        ensurePersistentService();
    }

    private void ensurePersistentService() {
        if (WmMediaService.isRunning()) {
            return;
        }
        try {
            Context ctx = getApplicationContext();
            SharedPreferences prefs = ctx.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE);
            Intent svc = new Intent(ctx, WmMediaService.class);
            svc.setAction(WmMediaService.ACTION_UPDATE);
            svc.putExtra("title", prefs.getString("title", "Walkman"));
            svc.putExtra("artist", prefs.getString("artist", "Ready to play"));
            svc.putExtra("format", prefs.getString("format", "WALKMAN"));
            svc.putExtra("playing", prefs.getBoolean("playing", false));
            svc.putExtra("pos_ms", prefs.getLong("pos_ms", 0L));
            svc.putExtra("dur_ms", prefs.getLong("dur_ms", 0L));
            svc.putExtra("shuffled", prefs.getBoolean("shuffled", false));
            svc.putExtra("repeat", prefs.getInt("repeat", 0));
            if (Build.VERSION.SDK_INT >= 26) {
                ctx.startForegroundService(svc);
            } else {
                ctx.startService(svc);
            }
        } catch (Throwable ignored) {
        }
    }

    public boolean isIgnoringBatteryOptimizations() {
        try {
            PowerManager pm = (PowerManager) getSystemService(Context.POWER_SERVICE);
            return pm != null && pm.isIgnoringBatteryOptimizations(getPackageName());
        } catch (Throwable ignored) {
            return false;
        }
    }

    public void requestIgnoreBatteryOptimizations() {
        runOnUiThread(new Runnable() {
            @Override
            public void run() {
                try {
                    if (isIgnoringBatteryOptimizations()) {
                        return;
                    }
                    Intent intent = new Intent(Settings.ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS);
                    intent.setData(Uri.parse("package:" + getPackageName()));
                    startActivity(intent);
                } catch (Throwable ignored) {
                    try {
                        Intent fallback = new Intent(Settings.ACTION_IGNORE_BATTERY_OPTIMIZATION_SETTINGS);
                        startActivity(fallback);
                    } catch (Throwable ignored2) {
                    }
                }
            }
        });
    }

    @Override
    protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        setIntent(intent);
        handleLaunchIntent(intent);
    }

    @Override
    protected void onResume() {
        super.onResume();
        FOREGROUND = true;
    }

    @Override
    protected void onPause() {
        FOREGROUND = false;
        super.onPause();
    }

    @Override
    protected void onDestroy() {
        FOREGROUND = false;
        RUNNING = false;
        super.onDestroy();
    }

    private void handleLaunchIntent(Intent intent) {
        if (intent == null) {
            return;
        }
        String cmd = intent.getStringExtra(EXTRA_AUTO_CMD);
        if (cmd != null && !cmd.isEmpty()) {
            enqueueMediaCommand(cmd);
            intent.removeExtra(EXTRA_AUTO_CMD);
        }
    }

    public void updateMediaNotification(
        final String title,
        final String artist,
        final String format,
        final boolean playing,
        final long posMs,
        final long durMs,
        final byte[] artBytes,
        final boolean shuffled,
        final int repeatMode
    ) {
        try {
            final Context ctx = getApplicationContext();
            String safeTitle = (title == null || title.isEmpty()) ? "Walkman" : title;
            String safeArtist = (artist == null || artist.isEmpty()) ? "Unknown artist" : artist;
            String safeFormat = (format == null) ? "" : format;

            if (artBytes != null && artBytes.length > 0) {
                File cover = new File(ctx.getCacheDir(), COVER_FILE);
                File tmp = new File(ctx.getCacheDir(), COVER_FILE + ".tmp");
                try (FileOutputStream fos = new FileOutputStream(tmp)) {
                    fos.write(artBytes);
                }
                if (!tmp.renameTo(cover)) {
                    try (FileOutputStream fos = new FileOutputStream(cover)) {
                        fos.write(artBytes);
                    }
                    tmp.delete();
                }
            }

            SharedPreferences prefs = ctx.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE);
            prefs.edit()
                .putString("title", safeTitle)
                .putString("artist", safeArtist)
                .putString("format", safeFormat)
                .putBoolean("playing", playing)
                .putLong("pos_ms", posMs)
                .putLong("dur_ms", durMs)
                .putBoolean("shuffled", shuffled)
                .putInt("repeat", repeatMode)
                .putBoolean("has_art", artBytes != null && artBytes.length > 0)
                .apply();

            if (!WmMediaService.updateInProcess(
                safeTitle,
                safeArtist,
                safeFormat,
                playing,
                posMs,
                durMs,
                shuffled,
                repeatMode
            )) {
                Intent svc = new Intent(ctx, WmMediaService.class);
                svc.setAction(WmMediaService.ACTION_UPDATE);
                svc.putExtra("title", safeTitle);
                svc.putExtra("artist", safeArtist);
                svc.putExtra("format", safeFormat);
                svc.putExtra("playing", playing);
                svc.putExtra("pos_ms", posMs);
                svc.putExtra("dur_ms", durMs);
                svc.putExtra("shuffled", shuffled);
                svc.putExtra("repeat", repeatMode);

                try {
                    if (Build.VERSION.SDK_INT >= 26) {
                        ctx.startForegroundService(svc);
                    } else {
                        ctx.startService(svc);
                    }
                } catch (Throwable ignored) {
                    try {
                        ctx.startService(svc);
                    } catch (Throwable ignored2) {
                    }
                }
                WmCassetteWidget.updateAll(ctx);
                WmStandardWidget.updateAll(ctx);
            }
        } catch (Throwable ignored) {
        }
    }

    public void pickFolder() {
        runOnUiThread(new Runnable() {
            @Override
            public void run() {
                try {
                    Intent intent = new Intent(Intent.ACTION_OPEN_DOCUMENT_TREE);
                    intent.addFlags(
                        Intent.FLAG_GRANT_READ_URI_PERMISSION
                            | Intent.FLAG_GRANT_PERSISTABLE_URI_PERMISSION
                            | Intent.FLAG_GRANT_PREFIX_URI_PERMISSION
                    );
                    if (Build.VERSION.SDK_INT >= 26) {
                        Uri initial = Uri.parse(
                            "content://com.android.externalstorage.documents/document/primary%3AMusic"
                        );
                        intent.putExtra(DocumentsContract.EXTRA_INITIAL_URI, initial);
                    }
                    startActivityForResult(intent, REQ_PICK_TREE);
                } catch (Throwable ignored) {
                }
            }
        });
    }

    public void requestAllPermissions() {
        runOnUiThread(new Runnable() {
            @Override
            public void run() {
                try {
                    ArrayList<String> needed = new ArrayList<>();
                    String audioPerm = Build.VERSION.SDK_INT >= 33
                        ? "android.permission.READ_MEDIA_AUDIO"
                        : "android.permission.READ_EXTERNAL_STORAGE";
                    if (checkSelfPermission(audioPerm) != PackageManager.PERMISSION_GRANTED) {
                        needed.add(audioPerm);
                    }
                    if (Build.VERSION.SDK_INT >= 31) {
                        String btPerm = "android.permission.BLUETOOTH_CONNECT";
                        if (checkSelfPermission(btPerm) != PackageManager.PERMISSION_GRANTED) {
                            needed.add(btPerm);
                        }
                    }
                    if (Build.VERSION.SDK_INT >= 33) {
                        String notifPerm = "android.permission.POST_NOTIFICATIONS";
                        if (checkSelfPermission(notifPerm) != PackageManager.PERMISSION_GRANTED) {
                            needed.add(notifPerm);
                        }
                    }
                    if (!needed.isEmpty()) {
                        requestPermissions(needed.toArray(new String[0]), REQ_ONBOARDING_PERMS);
                    } else if (!isIgnoringBatteryOptimizations()) {
                        requestIgnoreBatteryOptimizations();
                    }
                } catch (Throwable ignored) {
                }
            }
        });
    }

    @Override
    public void onRequestPermissionsResult(int requestCode, String[] permissions, int[] grantResults) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults);
        if (requestCode == REQ_ONBOARDING_PERMS && !isIgnoringBatteryOptimizations()) {
            requestIgnoreBatteryOptimizations();
        }
    }

    @Override
    protected void onActivityResult(int requestCode, int resultCode, Intent data) {
        super.onActivityResult(requestCode, resultCode, data);
        if (requestCode == REQ_UNKNOWN_SOURCES) {
            String apkName = PENDING_APK_NAME;
            if (apkName != null) {
                PENDING_APK_NAME = null;
                launchApkInstaller(apkName);
            }
            return;
        }
        if (requestCode == REQ_PICK_TREE && resultCode == RESULT_OK && data != null) {
            Uri uri = data.getData();
            if (uri != null) {
                try {
                    getContentResolver().takePersistableUriPermission(
                        uri,
                        Intent.FLAG_GRANT_READ_URI_PERMISSION
                    );
                } catch (Throwable ignored) {
                }
                String resolved = resolveTreeUri(uri);
                if (resolved != null && !resolved.isEmpty()) {
                    PICKED_FOLDERS.add(resolved);
                }
            }
        }
    }

    private static String resolveTreeUri(Uri uri) {
        try {
            String docId = DocumentsContract.getTreeDocumentId(uri);
            if (docId == null || docId.isEmpty()) {
                return null;
            }
            if (docId.startsWith("raw:")) {
                return docId.substring(4);
            }
            int colon = docId.indexOf(':');
            if (colon < 0) {
                return "/storage/emulated/0/" + docId;
            }
            String volume = docId.substring(0, colon);
            String rel = docId.substring(colon + 1);
            while (rel.startsWith("/")) {
                rel = rel.substring(1);
            }
            if ("primary".equalsIgnoreCase(volume)) {
                return rel.isEmpty() ? "/storage/emulated/0" : "/storage/emulated/0/" + rel;
            }
            if ("home".equalsIgnoreCase(volume)) {
                return rel.isEmpty()
                    ? "/storage/emulated/0/Documents"
                    : "/storage/emulated/0/Documents/" + rel;
            }
            return rel.isEmpty() ? "/storage/" + volume : "/storage/" + volume + "/" + rel;
        } catch (Throwable ignored) {
            return null;
        }
    }

    public static String httpsGetText(String urlStr) {
        HttpURLConnection conn = null;
        try {
            URL url = new URL(urlStr);
            conn = (HttpURLConnection) url.openConnection();
            conn.setInstanceFollowRedirects(true);
            conn.setConnectTimeout(12000);
            conn.setReadTimeout(15000);
            conn.setRequestProperty("User-Agent", "OpenWalkman/1.5.0");
            conn.setRequestProperty("Accept", "application/vnd.github+json");
            int code = conn.getResponseCode();
            if (code < 200 || code >= 300) {
                return "ERR:GitHub Releases returned HTTP " + code;
            }
            try (InputStream is = new BufferedInputStream(conn.getInputStream());
                 ByteArrayOutputStream baos = new ByteArrayOutputStream()) {
                byte[] buf = new byte[8192];
                int n;
                while ((n = is.read(buf)) > 0) {
                    baos.write(buf, 0, n);
                    if (baos.size() > 2 * 1024 * 1024) break;
                }
                return "OK:" + baos.toString("UTF-8");
            }
        } catch (Throwable t) {
            return "ERR:" + (t.getMessage() != null ? t.getMessage() : t.getClass().getSimpleName());
        } finally {
            if (conn != null) conn.disconnect();
        }
    }

    public static byte[] httpsGetBytes(String urlStr, String accept, int maxBytes) {
        HttpURLConnection conn = null;
        try {
            URL url = new URL(urlStr);
            conn = (HttpURLConnection) url.openConnection();
            conn.setInstanceFollowRedirects(true);
            conn.setConnectTimeout(6000);
            conn.setReadTimeout(8000);
            conn.setRequestProperty("User-Agent", "OpenWalkman/1.5.0");
            if (accept != null && !accept.isEmpty()) {
                conn.setRequestProperty("Accept", accept);
            }
            int code = conn.getResponseCode();
            if (code < 200 || code >= 300) {
                return null;
            }
            int cap = Math.max(4096, Math.min(maxBytes, 4 * 1024 * 1024));
            try (InputStream is = new BufferedInputStream(conn.getInputStream());
                 ByteArrayOutputStream baos = new ByteArrayOutputStream()) {
                byte[] buf = new byte[8192];
                int n;
                while ((n = is.read(buf)) > 0) {
                    baos.write(buf, 0, n);
                    if (baos.size() > cap) return null;
                }
                return baos.toByteArray();
            }
        } catch (Throwable t) {
            return null;
        } finally {
            if (conn != null) conn.disconnect();
        }
    }

    public static long getUpdateDownloadBytes() {
        return UPDATE_DONE_BYTES;
    }

    public static long getUpdateDownloadTotal() {
        return UPDATE_TOTAL_BYTES;
    }

    public static int getUpdateDownloadPhase() {
        return UPDATE_PHASE;
    }

    public static String getUpdateDownloadError() {
        return UPDATE_ERROR != null ? UPDATE_ERROR : "";
    }

    public void startApkUpdateDownload(final String urlStr, final long expectedTotal) {
        UPDATE_DONE_BYTES = 0L;
        UPDATE_TOTAL_BYTES = expectedTotal;
        UPDATE_ERROR = "";
        UPDATE_PHASE = 1;
        new Thread(new Runnable() {
            @Override
            public void run() {
                HttpURLConnection conn = null;
                try {
                    String currentUrl = urlStr;
                    for (int hops = 0; hops < 6; hops++) {
                        URL url = new URL(currentUrl);
                        conn = (HttpURLConnection) url.openConnection();
                        conn.setInstanceFollowRedirects(false);
                        conn.setConnectTimeout(15000);
                        conn.setReadTimeout(30000);
                        conn.setRequestProperty("User-Agent", "OpenWalkman/1.0.0");
                        conn.setRequestProperty("Accept", "application/octet-stream");
                        int code = conn.getResponseCode();
                        if (code == 301 || code == 302 || code == 303 || code == 307 || code == 308) {
                            String loc = conn.getHeaderField("Location");
                            conn.disconnect();
                            conn = null;
                            if (loc == null || loc.isEmpty()) {
                                throw new RuntimeException("Redirect missing location");
                            }
                            currentUrl = loc;
                            continue;
                        }
                        if (code < 200 || code >= 300) {
                            throw new RuntimeException("Download failed with HTTP " + code);
                        }
                        break;
                    }
                    if (conn == null) {
                        throw new RuntimeException("Too many redirects");
                    }
                    long cl = conn.getContentLengthLong();
                    if (cl > 0) {
                        UPDATE_TOTAL_BYTES = cl;
                    }
                    File dir = new File(getApplicationContext().getCacheDir(), "updates");
                    if (!dir.exists()) {
                        dir.mkdirs();
                    }
                    final String apkName = "Walkman-update.apk";
                    File tmp = new File(dir, apkName + ".part");
                    File dst = new File(dir, apkName);
                    try (InputStream is = new BufferedInputStream(conn.getInputStream());
                         FileOutputStream fos = new FileOutputStream(tmp)) {
                        byte[] buf = new byte[32768];
                        int n;
                        long done = 0L;
                        while ((n = is.read(buf)) > 0) {
                            fos.write(buf, 0, n);
                            done += n;
                            UPDATE_DONE_BYTES = done;
                        }
                        fos.flush();
                    }
                    if (dst.exists()) {
                        dst.delete();
                    }
                    if (!tmp.renameTo(dst)) {
                        throw new RuntimeException("Could not finalize update APK");
                    }
                    UPDATE_TOTAL_BYTES = Math.max(UPDATE_TOTAL_BYTES, UPDATE_DONE_BYTES);
                    UPDATE_PHASE = 2;
                    runOnUiThread(new Runnable() {
                        @Override
                        public void run() {
                            promptInstallApk(apkName);
                        }
                    });
                } catch (Throwable t) {
                    UPDATE_ERROR = t.getMessage() != null ? t.getMessage() : "APK download failed";
                    UPDATE_PHASE = 3;
                } finally {
                    if (conn != null) conn.disconnect();
                }
            }
        }, "wm-apk-update").start();
    }

    private void promptInstallApk(String apkName) {
        try {
            if (Build.VERSION.SDK_INT >= 26 && !getPackageManager().canRequestPackageInstalls()) {
                PENDING_APK_NAME = apkName;
                Intent perm = new Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES);
                perm.setData(Uri.parse("package:" + getPackageName()));
                startActivityForResult(perm, REQ_UNKNOWN_SOURCES);
                return;
            }
            launchApkInstaller(apkName);
        } catch (Throwable t) {
            UPDATE_ERROR = "Could not open Android installer: " + t.getMessage();
            UPDATE_PHASE = 3;
        }
    }

    private void launchApkInstaller(String apkName) {
        try {
            Uri uri = Uri.parse("content://" + WmApkProvider.AUTHORITY + "/updates/" + apkName);
            Intent install = new Intent(Intent.ACTION_VIEW);
            install.setDataAndType(uri, "application/vnd.android.package-archive");
            install.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION | Intent.FLAG_ACTIVITY_NEW_TASK);
            startActivity(install);
        } catch (Throwable t) {
            UPDATE_ERROR = "Installer failed: " + t.getMessage();
            UPDATE_PHASE = 3;
        }
    }
}
