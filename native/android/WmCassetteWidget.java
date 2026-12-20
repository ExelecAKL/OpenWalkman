package app.wm.nativeplayer;

import android.app.PendingIntent;
import android.appwidget.AppWidgetManager;
import android.appwidget.AppWidgetProvider;
import android.content.ComponentName;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.view.View;
import android.widget.RemoteViews;

public class WmCassetteWidget extends AppWidgetProvider {
    @Override
    public void onUpdate(Context context, AppWidgetManager appWidgetManager, int[] appWidgetIds) {
        for (int id : appWidgetIds) {
            appWidgetManager.updateAppWidget(id, buildViews(context));
        }
    }

    public static void updateAll(Context context) {
        try {
            AppWidgetManager mgr = AppWidgetManager.getInstance(context);
            ComponentName cn = new ComponentName(context, WmCassetteWidget.class);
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

    private static RemoteViews buildViews(Context context) {
        SharedPreferences prefs = context.getSharedPreferences(WmActivity.PREFS_NAME, Context.MODE_PRIVATE);
        String title = prefs.getString("title", "Walkman");
        String artist = prefs.getString("artist", "Tap to open Walkman");
        boolean playing = prefs.getBoolean("playing", false);

        RemoteViews views = new RemoteViews(context.getPackageName(), R.layout.widget_cassette);
        views.setTextViewText(R.id.cassette_title, title);
        views.setTextViewText(R.id.cassette_artist, artist);
        views.setImageViewResource(
            R.id.cassette_play_pause,
            playing ? R.drawable.ic_widget_pause_dark : R.drawable.ic_widget_play_dark
        );

        // Toggle live 3-spoke spinning ViewFlipper reels vs poised resting reels
        views.setViewVisibility(R.id.cassette_reel_l_spin, playing ? View.VISIBLE : View.GONE);
        views.setViewVisibility(R.id.cassette_reel_l_idle, playing ? View.GONE : View.VISIBLE);
        views.setViewVisibility(R.id.cassette_reel_r_spin, playing ? View.VISIBLE : View.GONE);
        views.setViewVisibility(R.id.cassette_reel_r_idle, playing ? View.GONE : View.VISIBLE);

        Intent openIntent = new Intent(context, WmActivity.class);
        openIntent.setFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_SINGLE_TOP);
        PendingIntent openPi = PendingIntent.getActivity(
            context,
            20,
            openIntent,
            PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_IMMUTABLE
        );
        views.setOnClickPendingIntent(R.id.widget_cassette_root, openPi);
        views.setOnClickPendingIntent(R.id.cassette_prev, servicePi(context, WmMediaService.ACTION_PREV, 21));
        views.setOnClickPendingIntent(R.id.cassette_play_pause, servicePi(context, WmMediaService.ACTION_TOGGLE, 22));
        views.setOnClickPendingIntent(R.id.cassette_next, servicePi(context, WmMediaService.ACTION_NEXT, 23));
        return views;
    }

    private static PendingIntent servicePi(Context context, String action, int reqCode) {
        Intent i = new Intent(context, WmMediaService.class);
        i.setAction(action);
        return PendingIntent.getService(
            context,
            reqCode,
            i,
            PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_IMMUTABLE
        );
    }
}
