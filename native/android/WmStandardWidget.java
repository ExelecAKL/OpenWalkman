package app.wm.nativeplayer;

import android.app.PendingIntent;
import android.appwidget.AppWidgetManager;
import android.appwidget.AppWidgetProvider;
import android.content.ComponentName;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.graphics.Canvas;
import android.graphics.Color;
import android.graphics.LinearGradient;
import android.graphics.Paint;
import android.graphics.PorterDuff;
import android.graphics.PorterDuffXfermode;
import android.graphics.RadialGradient;
import android.graphics.Rect;
import android.graphics.RectF;
import android.graphics.Shader;
import android.view.View;
import android.widget.RemoteViews;
import java.io.File;

public class WmStandardWidget extends AppWidgetProvider {
    @Override
    public void onUpdate(Context context, AppWidgetManager appWidgetManager, int[] appWidgetIds) {
        for (int id : appWidgetIds) {
            appWidgetManager.updateAppWidget(id, buildViews(context));
        }
    }

    public static void updateAll(Context context) {
        try {
            AppWidgetManager mgr = AppWidgetManager.getInstance(context);
            ComponentName cn = new ComponentName(context, WmStandardWidget.class);
            int[] ids = mgr.getAppWidgetIds(cn);
            if (ids != null && ids.length > 0) {
                RemoteViews rv = buildViews(context);
                for (int id : ids) {
                    mgr.updateAppWidget(id, rv);
                }
            }
        } catch (Throwable ignored) {
        }
    }

    // Timeline corrections do not need to decode the cover or redraw the card.
    static void updateProgress(Context context) {
        try {
            AppWidgetManager manager = AppWidgetManager.getInstance(context);
            int[] ids = manager.getAppWidgetIds(new ComponentName(context, WmStandardWidget.class));
            if (ids.length == 0) return;
            RemoteViews delta = new RemoteViews(context.getPackageName(), R.layout.widget_standard);
            setProgress(delta, context.getSharedPreferences(WmActivity.PREFS_NAME, Context.MODE_PRIVATE));
            manager.partiallyUpdateAppWidget(ids, delta);
        } catch (RuntimeException error) {
            android.util.Log.w("WalkmanMedia", "Cannot refresh widget progress", error);
        }
    }

    private static void setProgress(RemoteViews views, SharedPreferences prefs) {
        long pos = prefs.getLong("pos_ms", 0L);
        long dur = prefs.getLong("dur_ms", 0L);
        int progress = dur <= 0 ? 0 : (int) Math.max(0, Math.min(1000, pos * 1000.0 / dur));
        views.setProgressBar(R.id.std_progress, 1000, progress, false);
    }

    private static RemoteViews buildViews(Context context) {
        SharedPreferences prefs = context.getSharedPreferences(WmActivity.PREFS_NAME, Context.MODE_PRIVATE);
        String title = prefs.getString("title", "Walkman");
        String artist = prefs.getString("artist", "Tap to open library");
        String format = prefs.getString("format", "");
        boolean playing = prefs.getBoolean("playing", false);
        boolean hasArt = prefs.getBoolean("has_art", false);

        RemoteViews views = new RemoteViews(context.getPackageName(), R.layout.widget_standard);
        views.setTextViewText(R.id.std_title, title);
        views.setTextViewText(R.id.std_artist, artist);
        views.setTextViewText(
            R.id.std_format,
            format.isEmpty() ? "WALKMAN  ·  HI-RES" : format.toUpperCase()
        );
        views.setImageViewResource(
            R.id.std_play_pause,
            playing ? R.drawable.ic_widget_pause_dark : R.drawable.ic_widget_play_dark
        );

        // Toggle live animated golden 4-bar equalizer vs calm Walkman W. mark
        views.setViewVisibility(R.id.std_eq_flipper, playing ? View.VISIBLE : View.GONE);
        views.setViewVisibility(R.id.std_mark_idle, playing ? View.GONE : View.VISIBLE);

        // Update live golden track progress bar
        setProgress(views, prefs);

        Bitmap rawCover = hasArt ? loadRawCover(context, 200) : null;
        int accent = extractAccentColor(rawCover);
        Bitmap adaptiveBg = renderAdaptiveObsidianCard(720, 320, accent, playing);
        if (adaptiveBg != null) {
            views.setImageViewBitmap(R.id.std_bg, adaptiveBg);
        }

        views.setImageViewResource(R.id.std_art, R.mipmap.ic_launcher);
        if (rawCover != null) {
            Bitmap rounded = makeRoundedCover(rawCover, 200, 26f);
            rawCover.recycle();
            if (rounded != null) {
                views.setImageViewBitmap(R.id.std_art, rounded);
            }
        }

        Intent openIntent = new Intent(context, WmActivity.class);
        openIntent.setFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_SINGLE_TOP);
        PendingIntent openPi = PendingIntent.getActivity(
            context,
            30,
            openIntent,
            PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_IMMUTABLE
        );
        views.setOnClickPendingIntent(R.id.widget_standard_root, openPi);
        views.setOnClickPendingIntent(R.id.std_prev, servicePi(context, WmMediaService.ACTION_PREV, 31));
        views.setOnClickPendingIntent(R.id.std_play_pause, servicePi(context, WmMediaService.ACTION_TOGGLE, 32));
        views.setOnClickPendingIntent(R.id.std_next, servicePi(context, WmMediaService.ACTION_NEXT, 33));
        return views;
    }

    private static int extractAccentColor(Bitmap bmp) {
        final int goldFallback = 0xFFF5CE79;
        if (bmp == null) {
            return goldFallback;
        }
        try {
            Bitmap tiny = Bitmap.createScaledBitmap(bmp, 12, 12, true);
            float bestScore = -1f;
            int bestColor = goldFallback;
            float[] hsv = new float[3];
            for (int y = 0; y < 12; y++) {
                for (int x = 0; x < 12; x++) {
                    int px = tiny.getPixel(x, y);
                    Color.colorToHSV(px, hsv);
                    float sat = hsv[1];
                    float val = hsv[2];
                    if (val < 0.22f || val > 0.96f) continue;
                    float score = sat * 1.4f + (1f - Math.abs(val - 0.62f));
                    if (score > bestScore && sat > 0.22f) {
                        bestScore = score;
                        hsv[1] = Math.min(0.78f, Math.max(0.42f, sat));
                        hsv[2] = Math.min(0.92f, Math.max(0.68f, val));
                        bestColor = Color.HSVToColor(hsv);
                    }
                }
            }
            if (tiny != bmp) tiny.recycle();
            return bestColor;
        } catch (Throwable ignored) {
            return goldFallback;
        }
    }

    private static Bitmap renderAdaptiveObsidianCard(int w, int h, int accent, boolean playing) {
        try {
            Bitmap out = Bitmap.createBitmap(w, h, Bitmap.Config.ARGB_8888);
            Canvas canvas = new Canvas(out);
            Paint p = new Paint(Paint.ANTI_ALIAS_FLAG);
            RectF card = new RectF(1.5f, 1.5f, w - 1.5f, h - 1.5f);
            float rad = 42f;

            // Clip to rounded obsidian glass silhouette
            int save = canvas.save();
            android.graphics.Path clipPath = new android.graphics.Path();
            clipPath.addRoundRect(card, rad, rad, android.graphics.Path.Direction.CW);
            canvas.clipPath(clipPath);

            // 1. Deep obsidian base gradient
            p.setShader(new LinearGradient(
                0f, 0f, w, h,
                new int[]{0xFF191C24, 0xFF111319, 0xFF0B0C10},
                new float[]{0f, 0.55f, 1f},
                Shader.TileMode.CLAMP
            ));
            canvas.drawRect(card, p);

            // 2. Soft radial album-art ambient aura glowing behind left cover art
            int r = Color.red(accent);
            int g = Color.green(accent);
            int b = Color.blue(accent);
            int alphaPeak = playing ? 96 : 68;
            p.setShader(new RadialGradient(
                w * 0.18f, h * 0.50f, w * 0.46f,
                new int[]{Color.argb(alphaPeak, r, g, b), Color.argb(alphaPeak / 3, r, g, b), 0x00000000},
                new float[]{0f, 0.52f, 1f},
                Shader.TileMode.CLAMP
            ));
            canvas.drawRect(card, p);

            // 3. Secondary subtle champagne-gold bloom at top-right
            p.setShader(new RadialGradient(
                w * 0.88f, h * 0.16f, w * 0.34f,
                new int[]{0x2CF5CE79, 0x00F5CE79},
                new float[]{0f, 1f},
                Shader.TileMode.CLAMP
            ));
            canvas.drawRect(card, p);

            // 4. Signature Walkman radial dot-matrix sound pulse motif across right side
            p.setShader(null);
            float cx = w * 0.80f;
            float cy = h * 0.46f;
            int step = 22;
            for (int dy = -6; dy <= 6; dy++) {
                for (int dx = -8; dx <= 8; dx++) {
                    float px = cx + dx * step;
                    float py = cy + dy * step;
                    if (px < w * 0.32f || px > w - 16f || py < 16f || py > h - 16f) continue;
                    float dist = (float) Math.hypot(px - cx, py - cy);
                    float ring = 0.5f + 0.5f * (float) Math.cos(dist * 0.048f);
                    float edge = Math.max(0f, Math.min(1f, (210f - dist) / 95f));
                    float k = (0.20f + 0.80f * ring) * edge;
                    if (k < 0.06f) continue;
                    int dotA = (int) (k * (playing ? 62f : 38f));
                    p.setColor(Color.argb(dotA, 245, 212, 138));
                    canvas.drawCircle(px, py, 1.3f + 1.8f * k, p);
                }
            }

            // 5. Frosted glass top reflection sheen
            p.setShader(new LinearGradient(
                0f, 0f, 0f, h * 0.44f,
                0x1AFFFFFF, 0x00FFFFFF,
                Shader.TileMode.CLAMP
            ));
            canvas.drawRect(0f, 0f, w, h * 0.44f, p);

            canvas.restoreToCount(save);

            // 6. Delicate outer champagne-gold + inner frosted specular borders
            p.setShader(null);
            p.setStyle(Paint.Style.STROKE);
            p.setStrokeWidth(2.2f);
            p.setColor(Color.argb(playing ? 102 : 66, 245, 206, 121));
            canvas.drawRoundRect(card, rad, rad, p);

            RectF inner = new RectF(3.5f, 3.5f, w - 3.5f, h - 3.5f);
            p.setStrokeWidth(1.2f);
            p.setColor(0x22FFFFFF);
            canvas.drawRoundRect(inner, rad - 2f, rad - 2f, p);
            return out;
        } catch (Throwable ignored) {
            return null;
        }
    }

    private static Bitmap loadRawCover(Context context, int size) {
        try {
            File f = new File(context.getCacheDir(), WmActivity.COVER_FILE);
            if (!f.isFile() || f.length() == 0) {
                return null;
            }
            BitmapFactory.Options bounds = new BitmapFactory.Options();
            bounds.inJustDecodeBounds = true;
            BitmapFactory.decodeFile(f.getAbsolutePath(), bounds);
            int sample = 1;
            int maxSide = Math.max(bounds.outWidth, bounds.outHeight);
            while (maxSide / (sample * 2) >= size) {
                sample *= 2;
            }
            BitmapFactory.Options opts = new BitmapFactory.Options();
            opts.inSampleSize = sample;
            return BitmapFactory.decodeFile(f.getAbsolutePath(), opts);
        } catch (Throwable ignored) {
            return null;
        }
    }

    private static Bitmap makeRoundedCover(Bitmap raw, int size, float radius) {
        try {
            Bitmap scaled = Bitmap.createScaledBitmap(raw, size, size, true);
            Bitmap out = Bitmap.createBitmap(size, size, Bitmap.Config.ARGB_8888);
            Canvas canvas = new Canvas(out);
            Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);
            Rect rect = new Rect(0, 0, size, size);
            canvas.drawRoundRect(new RectF(rect), radius, radius, paint);
            paint.setXfermode(new PorterDuffXfermode(PorterDuff.Mode.SRC_IN));
            canvas.drawBitmap(scaled, rect, rect, paint);
            if (scaled != raw) scaled.recycle();
            return out;
        } catch (Throwable ignored) {
            return null;
        }
    }

    private static PendingIntent servicePi(Context context, String action, int reqCode) {
        return WmMediaButtonReceiver.actionIntent(context, action, reqCode);
    }
}
