package app.wm.nativeplayer;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.Service;
import android.content.ComponentName;
import android.content.Context;
import android.content.Intent;
import android.content.pm.ServiceInfo;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.graphics.drawable.Icon;
import android.media.AudioAttributes;
import android.media.AudioFocusRequest;
import android.media.AudioManager;
import android.media.MediaMetadata;
import android.media.session.MediaSession;
import android.media.session.PlaybackState;
import android.net.wifi.WifiManager;
import android.os.Build;
import android.os.Bundle;
import android.os.Handler;
import android.os.IBinder;
import android.os.Looper;
import android.os.PowerManager;
import android.os.SystemClock;
import android.util.Log;
import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.util.concurrent.Executor;
import java.util.concurrent.Executors;

public class WmMediaService extends Service {
    public static final String CHANNEL_ID = "wm_playback";
    public static final int NOTIF_ID = 4107;
    private static final String TAG = "WalkmanMedia";
    private static final String PREFIX = "app.wm.nativeplayer.";
    public static final String ACTION_PLAY = PREFIX + "ACTION_PLAY";
    public static final String ACTION_PAUSE = PREFIX + "ACTION_PAUSE";
    public static final String ACTION_TOGGLE = PREFIX + "ACTION_TOGGLE";
    public static final String ACTION_NEXT = PREFIX + "ACTION_NEXT";
    public static final String ACTION_PREV = PREFIX + "ACTION_PREV";
    public static final String ACTION_SHUFFLE = PREFIX + "ACTION_SHUFFLE";
    public static final String ACTION_REPEAT = PREFIX + "ACTION_REPEAT";
    static final String ACTION_DISMISS = PREFIX + "DISMISS";
    private static final String CUSTOM_SHUFFLE = PREFIX + "CUSTOM_SHUFFLE";
    private static final String CUSTOM_REPEAT = PREFIX + "CUSTOM_REPEAT";
    private static final long PAUSE_GRACE_MS = 30_000L;
    private static final Handler MAIN = new Handler(Looper.getMainLooper());
    private static final Executor IMAGES = Executors.newSingleThreadExecutor();

    // State belongs to the process, like the native audio host. Only the main
    // looper mutates it. An Activity or service can be recreated independently.
    private static WmMediaService instance;
    private static State latest;
    private static Bitmap cover;
    private static boolean cachedCover;
    private static volatile long coverVersion;
    private static boolean showControls;
    private static boolean startPending;

    private static final class State {
        final long trackId, position, duration, measuredAt;
        final String title, artist, album, format;
        final boolean playing, shuffled, isRemote, connectKeepAlive;
        final int repeat;

        State(long id, String title, String artist, String album, String format,
              boolean playing, long position, long duration, boolean shuffled, int repeat,
              boolean isRemote, boolean connectKeepAlive) {
            trackId = id;
            this.title = title == null || title.isEmpty() ? "Walkman" : title;
            this.artist = artist == null || artist.isEmpty() ? "Unknown artist" : artist;
            this.album = album == null ? "" : album;
            this.format = format == null ? "" : format;
            this.playing = playing;
            this.duration = Math.max(0, duration);
            this.position = Math.max(0, Math.min(position, this.duration));
            measuredAt = SystemClock.elapsedRealtime();
            this.shuffled = shuffled;
            this.repeat = Math.max(0, Math.min(2, repeat));
            this.isRemote = isRemote;
            this.connectKeepAlive = connectKeepAlive;
        }

        boolean sameTrack(State old) {
            return old != null && trackId == old.trackId && title.equals(old.title)
                && artist.equals(old.artist) && album.equals(old.album)
                && format.equals(old.format) && duration == old.duration;
        }

        boolean sameControls(State old) {
            return sameTrack(old) && playing == old.playing && shuffled == old.shuffled
                && repeat == old.repeat && isRemote == old.isRemote
                && connectKeepAlive == old.connectKeepAlive;
        }
    }

    private MediaSession session;
    private AudioManager audio;
    private AudioFocusRequest focus;
    private PowerManager.WakeLock wakeLock;
    private WifiManager.WifiLock wifiLock;
    private boolean foreground;
    private boolean posted;
    private boolean haveFocus;
    private boolean resumeOnGain;
    private State displayed;
    private Bitmap displayedCover;

    static void onActivityStart(Context ctx) {
        if (latest == null) {
            // A saved "playing" flag is not evidence that a decoder survived.
            clearStalePlayback(ctx);
            ctx.getSystemService(NotificationManager.class).cancel(NOTIF_ID);
        }
        if (instance == null) start(ctx, latest != null && (latest.playing || latest.connectKeepAlive));
    }

    private static void clearStalePlayback(Context ctx) {
        ctx.getSharedPreferences(WmActivity.PREFS_NAME, MODE_PRIVATE).edit()
            .putBoolean("playing", false).apply();
        updateWidgets(ctx, true);
    }

    private static void start(Context ctx, boolean playing) {
        if (startPending) return;
        // A foreground start obliges us to post a real card promptly. During
        // NativeActivity startup the first Rust snapshot supplies that card.
        boolean promote = playing && latest != null;
        Intent intent = new Intent(ctx, WmMediaService.class).putExtra("foreground", promote);
        try {
            ComponentName result = promote ? ctx.startForegroundService(intent) : ctx.startService(intent);
            startPending = result != null;
            if (!startPending && promote) WmActivity.enqueueMediaCommand("pause");
        } catch (RuntimeException denied) {
            startPending = false;
            Log.w(TAG, "Playback service start denied", denied);
            if (promote) WmActivity.enqueueMediaCommand("pause");
        }
    }

    static void publish(Context ctx, long trackId, String title, String artist, String album,
                        String format, boolean playing, long position, long duration,
                        byte[] art, boolean artChanged, boolean shuffled, int repeat,
                        boolean isRemote, boolean connectKeepAlive) {
        State state = new State(trackId, title, artist, album, format, playing,
            position, duration, shuffled, repeat, isRemote, connectKeepAlive);
        MAIN.post(() -> {
            State old = latest;
            latest = state;
            boolean keepAlive = playing || connectKeepAlive;
            if (playing || isRemote) showControls = true;
            boolean replace = artChanged || old == null || old.trackId != trackId
                || old.isRemote != isRemote;
            if (replace) {
                cover = null;
                cachedCover = false;
                long version = ++coverVersion;
                IMAGES.execute(() -> cacheCover(ctx, version, art));
            }
            save(ctx, state);
            if (instance != null) {
                instance.render(false);
            } else if (keepAlive || WmActivity.isForeground()) {
                start(ctx, keepAlive);
            }
            updateWidgets(ctx, replace || !state.sameControls(old));
        });
    }

    private static void save(Context ctx, State s) {
        ctx.getSharedPreferences(WmActivity.PREFS_NAME, MODE_PRIVATE).edit()
            .putString("title", s.title).putString("artist", s.artist)
            .putString("album", s.album).putString("format", s.format)
            .putBoolean("playing", s.playing).putBoolean("shuffled", s.shuffled)
            .putInt("repeat", s.repeat).putLong("pos_ms", s.position)
            .putLong("dur_ms", s.duration).putBoolean("has_art", cachedCover).apply();
    }

    private static void updateWidgets(Context ctx, boolean full) {
        long version = coverVersion;
        IMAGES.execute(() -> {
            if (version != coverVersion) return;
            if (full) {
                WmCassetteWidget.updateAll(ctx);
                WmStandardWidget.updateAll(ctx);
            } else {
                WmStandardWidget.updateProgress(ctx);
            }
        });
    }

    // The single image worker orders file replacement and widget reads. Version
    // checks also prevent an old decode from being published after a rapid skip.
    private static void cacheCover(Context ctx, long version, byte[] bytes) {
        if (version != coverVersion) return;
        File file = new File(ctx.getCacheDir(), WmActivity.COVER_FILE);
        File tmp = new File(ctx.getCacheDir(), WmActivity.COVER_FILE + ".tmp");
        Bitmap decoded = null;
        boolean written = false;
        try {
            if (bytes != null && bytes.length > 0) {
                BitmapFactory.Options opts = new BitmapFactory.Options();
                opts.inJustDecodeBounds = true;
                BitmapFactory.decodeByteArray(bytes, 0, bytes.length, opts);
                int side = Math.max(opts.outWidth, opts.outHeight);
                if (side > 0) {
                    opts.inJustDecodeBounds = false;
                    opts.inSampleSize = 1;
                    while (side / opts.inSampleSize >= 1024) opts.inSampleSize *= 2;
                    decoded = BitmapFactory.decodeByteArray(bytes, 0, bytes.length, opts);
                    if (decoded != null && version == coverVersion) {
                        int w = decoded.getWidth(), h = decoded.getHeight();
                        float scale = 512f / Math.max(w, h);
                        if (scale < 1f) {
                            decoded = Bitmap.createScaledBitmap(decoded, Math.max(1, Math.round(w * scale)),
                                Math.max(1, Math.round(h * scale)), true);
                        }
                        try (FileOutputStream out = new FileOutputStream(tmp)) {
                            if (!decoded.compress(Bitmap.CompressFormat.JPEG, 95, out)) {
                                throw new IOException("Unable to encode widget cover");
                            }
                        }
                        written = tmp.renameTo(file);
                    }
                }
            }
        } catch (IOException | RuntimeException | OutOfMemoryError e) {
            Log.w(TAG, "Cover unavailable", e);
        } finally {
            if (!written) {
                tmp.delete();
                file.delete();
            }
        }
        final Bitmap result = decoded;
        final boolean saved = written;
        MAIN.post(() -> {
            if (version != coverVersion || latest == null) return;
            cover = result;
            cachedCover = saved;
            ctx.getSharedPreferences(WmActivity.PREFS_NAME, MODE_PRIVATE).edit()
                .putBoolean("has_art", saved).apply();
            if (instance != null && result != null) instance.render(false);
            if (saved) updateWidgets(ctx, true);
        });
    }

    static void dispatch(Context context, String command) {
        Context ctx = context.getApplicationContext();
        if (!WmActivity.isNativeReady() && !WmActivity.isRunning()) {
            // A receiver may be the first component after process death. It
            // cannot bootstrap NativeActivity indirectly on Android 12+.
            clearStalePlayback(ctx);
            if (!"pause".equals(command) && !"stop".equals(command)) offerReopen(ctx, command);
            return;
        }
        boolean play = "play".equals(command) || ("toggle".equals(command)
            && latest != null && !latest.playing);
        showControls = true;
        if (instance != null) {
            if ("pause".equals(command) || "stop".equals(command) || "toggle".equals(command)
                    || "play".equals(command)) {
                instance.resumeOnGain = false;
                if (latest != null && !latest.playing) instance.releaseFocus();
            }
            // Promote while the direct user interaction is still current.
            // The decoder's reply will replace the paused card and request focus.
            if (play && latest != null && !latest.playing && !instance.foreground) {
                instance.render(true);
            }
        } else {
            // A detached service can be collected while the audio host remains
            // alive. Restore the session even for a paused skip or mode change.
            start(ctx, play);
        }
        WmActivity.enqueueMediaCommand(command);
    }

    static void dismissPaused() {
        if (latest == null || latest.playing || latest.connectKeepAlive) return;
        showControls = false;
        if (instance != null) {
            MAIN.removeCallbacks(instance.demote);
            instance.stopForeground(STOP_FOREGROUND_REMOVE);
            instance.foreground = false;
            instance.posted = false;
            instance.stopSelf();
        }
    }

    private static PendingIntent open(Context ctx, String command) {
        Intent intent = new Intent(ctx, WmActivity.class)
            .addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP | Intent.FLAG_ACTIVITY_CLEAR_TOP);
        if (command != null) intent.putExtra(WmActivity.EXTRA_AUTO_CMD, command);
        return PendingIntent.getActivity(ctx, command == null ? 10 : 16, intent,
            PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_IMMUTABLE);
    }

    private static void offerReopen(Context ctx, String cmd) {
        createChannel(ctx);
        Notification notice = new Notification.Builder(ctx, CHANNEL_ID)
            .setSmallIcon(R.drawable.ic_notif_walkman).setContentTitle("Walkman")
            .setContentText("Tap to reopen Walkman and resume controls")
            .setContentIntent(open(ctx, "toggle".equals(cmd) ? "play" : cmd))
            .setAutoCancel(true).setOnlyAlertOnce(true).build();
        notify(ctx, notice);
    }

    private final AudioManager.OnAudioFocusChangeListener focusListener = change -> {
        if (instance != this) return;
        if (change == AudioManager.AUDIOFOCUS_GAIN) {
            if (resumeOnGain) {
                resumeOnGain = false;
                haveFocus = true;
                WmActivity.enqueueMediaCommand("play");
            }
        } else if (change == AudioManager.AUDIOFOCUS_LOSS
                || change == AudioManager.AUDIOFOCUS_LOSS_TRANSIENT) {
            // Ignore AUDIOFOCUS_LOSS_TRANSIENT_CAN_DUCK and output route changes
            // (Bluetooth connect/disconnect, 3.5mm plug/unplug, USB DAC switch)
            // so playback continues seamlessly without unwanted pauses.
            if (!haveFocus && !resumeOnGain) return;
            boolean active = latest != null && latest.playing;
            resumeOnGain = change != AudioManager.AUDIOFOCUS_LOSS && (active || resumeOnGain);
            if (active) WmActivity.enqueueMediaCommand("pause");
            if (!resumeOnGain) releaseFocus();
        }
    };

    @Override public void onCreate() {
        super.onCreate();
        createChannel(this);
        audio = getSystemService(AudioManager.class);
        focus = new AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN)
            .setAudioAttributes(new AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_MEDIA)
                .setContentType(AudioAttributes.CONTENT_TYPE_MUSIC).build())
            .setOnAudioFocusChangeListener(focusListener, MAIN).build();
        PowerManager power = getSystemService(PowerManager.class);
        if (power != null) {
            wakeLock = power.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "wm:playback");
            wakeLock.setReferenceCounted(false);
        }
        WifiManager wifi = (WifiManager) getApplicationContext().getSystemService(Context.WIFI_SERVICE);
        if (wifi != null) {
            int mode = Build.VERSION.SDK_INT >= 29
                ? WifiManager.WIFI_MODE_FULL_LOW_LATENCY
                : WifiManager.WIFI_MODE_FULL_HIGH_PERF;
            wifiLock = wifi.createWifiLock(mode, "wm:connect_wifi");
            wifiLock.setReferenceCounted(false);
        }
        session = new MediaSession(this, "WalkmanSession");
        session.setFlags(MediaSession.FLAG_HANDLES_MEDIA_BUTTONS
            | MediaSession.FLAG_HANDLES_TRANSPORT_CONTROLS);
        session.setSessionActivity(open(this, null));
        ComponentName receiver = new ComponentName(this, WmMediaButtonReceiver.class);
        if (Build.VERSION.SDK_INT >= 31) {
            session.setMediaButtonBroadcastReceiver(receiver);
        } else {
            // On API 26–30 Android fills EXTRA_KEY_EVENT into this explicit
            // broadcast. Only this legacy system pending intent needs fill-in.
            Intent button = new Intent(Intent.ACTION_MEDIA_BUTTON).setComponent(receiver);
            session.setMediaButtonReceiver(PendingIntent.getBroadcast(this, 17, button,
                PendingIntent.FLAG_UPDATE_CURRENT));
        }
        session.setCallback(new MediaSession.Callback() {
            private void send(String cmd) { dispatch(WmMediaService.this, cmd); }
            @Override public boolean onMediaButtonEvent(Intent intent) {
                return WmMediaButtonReceiver.mediaButton(WmMediaService.this, intent)
                    || super.onMediaButtonEvent(intent);
            }
            @Override public void onPlay() { send("play"); }
            @Override public void onPause() { send("pause"); }
            @Override public void onSkipToNext() { send("next"); }
            @Override public void onSkipToPrevious() { send("prev"); }
            @Override public void onStop() { send("stop"); }
            @Override public void onSeekTo(long pos) { send("seek:" + Math.max(0, pos)); }
            @Override public void onCustomAction(String action, Bundle extras) {
                if (CUSTOM_SHUFFLE.equals(action)) send("shuffle");
                if (CUSTOM_REPEAT.equals(action)) send("repeat");
            }
        }, MAIN);
        instance = this;
    }

    @Override public int onStartCommand(Intent intent, int flags, int startId) {
        startPending = false;
        if (latest == null) {
            if (intent == null) {
                // Sticky restart with no Rust engine. Do not resurrect old audio.
                clearStalePlayback(this);
                stopSelf(startId);
                return START_NOT_STICKY;
            }
            return START_NOT_STICKY;
        }
        render(intent != null && intent.getBooleanExtra("foreground", false));
        return foreground && (latest.playing || latest.connectKeepAlive) ? START_STICKY : START_NOT_STICKY;
    }

    @Override public void onTaskRemoved(Intent intent) {
        // stopWithTask=false keeps the live audio host & Walkman Connect alive when withdrawn!
        if (latest != null && (latest.playing || latest.connectKeepAlive) && !foreground) render(true);
        super.onTaskRemoved(intent);
    }

    private final Runnable demote = () -> {
        if (instance == this && foreground && latest != null && !latest.playing && !latest.connectKeepAlive) {
            stopForeground(STOP_FOREGROUND_DETACH);
            foreground = false;
        }
    };

    private void render(boolean foregroundStart) {
        State s = latest;
        if (s == null) return;
        boolean metadataChanged = !s.sameTrack(displayed) || displayedCover != cover;
        boolean controlsChanged = !s.sameControls(displayed);
        if (metadataChanged) {
            MediaMetadata.Builder meta = new MediaMetadata.Builder()
                .putString(MediaMetadata.METADATA_KEY_TITLE, s.title)
                .putString(MediaMetadata.METADATA_KEY_ARTIST, s.artist)
                .putString(MediaMetadata.METADATA_KEY_ALBUM, s.album)
                .putString(MediaMetadata.METADATA_KEY_DISPLAY_TITLE, s.title)
                .putString(MediaMetadata.METADATA_KEY_DISPLAY_SUBTITLE, s.artist)
                .putString(MediaMetadata.METADATA_KEY_DISPLAY_DESCRIPTION, s.album)
                .putLong(MediaMetadata.METADATA_KEY_DURATION, s.duration);
            if (cover != null) meta.putBitmap(MediaMetadata.METADATA_KEY_ALBUM_ART, cover);
            session.setMetadata(meta.build());
        }
        long actions = (s.playing ? PlaybackState.ACTION_PAUSE : PlaybackState.ACTION_PLAY)
            | PlaybackState.ACTION_PLAY_PAUSE | PlaybackState.ACTION_STOP
            | PlaybackState.ACTION_SKIP_TO_PREVIOUS | PlaybackState.ACTION_SKIP_TO_NEXT;
        if (s.duration > 0) actions |= PlaybackState.ACTION_SEEK_TO;
        // Use the time of the meter sample, including when an artwork decode
        // finishes later. Rebuilding a card must never rewind its clock.
        PlaybackState playback = new PlaybackState.Builder()
            .setActions(actions)
            .setState(s.playing ? PlaybackState.STATE_PLAYING : PlaybackState.STATE_PAUSED,
                s.position, s.playing ? 1f : 0f, s.measuredAt)
            .addCustomAction(new PlaybackState.CustomAction.Builder(
                CUSTOM_SHUFFLE, shuffleLabel(s), shuffleIcon(s)).build())
            .addCustomAction(new PlaybackState.CustomAction.Builder(
                CUSTOM_REPEAT, repeatLabel(s), repeatIcon(s)).build())
            .build();
        session.setPlaybackState(playback);
        if (!session.isActive()) session.setActive(true);
        displayed = s;
        displayedCover = cover;

        boolean keepAlive = s.playing || s.connectKeepAlive;
        if ((keepAlive || foregroundStart) && !foreground) {
            try {
                Notification card = notification(s);
                if (Build.VERSION.SDK_INT >= 29) {
                    startForeground(NOTIF_ID, card, ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK);
                } else {
                    startForeground(NOTIF_ID, card);
                }
                foreground = true;
                posted = true;
            } catch (RuntimeException denied) {
                Log.w(TAG, "Cannot enter media playback foreground", denied);
                if (s.playing && !s.isRemote) WmActivity.enqueueMediaCommand("pause");
                if (foregroundStart) stopSelf();
                return;
            }
        } else if ((showControls || foreground) && (!posted || metadataChanged || controlsChanged)) {
            posted = notify(this, notification(s));
        }

        if (keepAlive) {
            MAIN.removeCallbacks(demote);
            if (s.playing && !s.isRemote) {
                // targetSdk 35 requires a visible app or foreground service first.
                if (!haveFocus && !resumeOnGain) {
                    try {
                        haveFocus = audio != null && audio.requestAudioFocus(focus)
                            == AudioManager.AUDIOFOCUS_REQUEST_GRANTED;
                    } catch (RuntimeException failure) {
                        Log.w(TAG, "Audio focus unavailable", failure);
                    }
                    if (!haveFocus) {
                        WmActivity.enqueueMediaCommand("pause");
                        return;
                    }
                }
            } else {
                // In Remote Controller Mode (or paused Connect standby), never steal phone AudioFocus!
                if (!resumeOnGain) releaseFocus();
            }
            if (wakeLock != null && !wakeLock.isHeld()) wakeLock.acquire(6L * 60 * 60 * 1000);
            if (wifiLock != null && !wifiLock.isHeld()) wifiLock.acquire();
        } else {
            if (wakeLock != null && wakeLock.isHeld()) wakeLock.release();
            if (wifiLock != null && wifiLock.isHeld()) wifiLock.release();
            if (!resumeOnGain) releaseFocus();
            if (foreground && (controlsChanged || foregroundStart)) {
                MAIN.removeCallbacks(demote);
                MAIN.postDelayed(demote, PAUSE_GRACE_MS);
            }
        }
    }

    private void releaseFocus() {
        if (haveFocus && audio != null) {
            haveFocus = false;
            audio.abandonAudioFocusRequest(focus);
        }
        resumeOnGain = false;
    }

    private static int shuffleIcon(State s) {
        return s.shuffled ? R.drawable.ic_notif_shuffle_on : R.drawable.ic_notif_shuffle_off;
    }

    private static String shuffleLabel(State s) {
        return s.shuffled ? "Shuffle on" : "Shuffle off";
    }

    private static int repeatIcon(State s) {
        return s.repeat == 2 ? R.drawable.ic_notif_repeat_one :
            s.repeat == 1 ? R.drawable.ic_notif_repeat_all : R.drawable.ic_notif_repeat_off;
    }

    private static String repeatLabel(State s) {
        return s.repeat == 2 ? "Repeat one" : s.repeat == 1 ? "Repeat all" : "Repeat off";
    }

    private Notification.Action action(int icon, String label, String command, int code) {
        return new Notification.Action.Builder(Icon.createWithResource(this, icon), label,
            WmMediaButtonReceiver.actionIntent(this, command, code)).build();
    }

    private Notification notification(State s) {
        Notification.Builder builder = new Notification.Builder(this, CHANNEL_ID)
            .setSmallIcon(R.drawable.ic_notif_walkman)
            .setContentTitle(s.title).setContentText(s.artist)
            .setContentIntent(open(this, null))
            .setDeleteIntent(WmMediaButtonReceiver.actionIntent(this, ACTION_DISMISS, 18))
            .setCategory(Notification.CATEGORY_TRANSPORT)
            .setVisibility(Notification.VISIBILITY_PUBLIC)
            .setOngoing(s.playing || s.connectKeepAlive).setOnlyAlertOnce(true).setShowWhen(false)
            .setColor(0xFFE5C486)
            .addAction(action(shuffleIcon(s), shuffleLabel(s), ACTION_SHUFFLE, 14))
            .addAction(action(R.drawable.ic_notif_prev, "Previous", ACTION_PREV, 11))
            .addAction(action(s.playing ? R.drawable.ic_notif_pause : R.drawable.ic_notif_play,
                s.playing ? "Pause" : "Play", ACTION_TOGGLE, 12))
            .addAction(action(R.drawable.ic_notif_next, "Next", ACTION_NEXT, 13))
            .addAction(action(repeatIcon(s), repeatLabel(s), ACTION_REPEAT, 15))
            .setStyle(new Notification.MediaStyle().setMediaSession(session.getSessionToken())
                .setShowActionsInCompactView(1, 2, 3));
        if (Build.VERSION.SDK_INT >= 31) {
            builder.setForegroundServiceBehavior(Notification.FOREGROUND_SERVICE_IMMEDIATE);
        }
        if (!s.format.isEmpty()) builder.setSubText(s.format);
        if (cover != null) builder.setLargeIcon(cover);
        return builder.build();
    }

    private static void createChannel(Context ctx) {
        NotificationChannel channel = new NotificationChannel(CHANNEL_ID, "Walkman Playback",
            NotificationManager.IMPORTANCE_LOW);
        channel.setDescription("Walkman playback controls and now playing status");
        channel.setShowBadge(false);
        channel.setLockscreenVisibility(Notification.VISIBILITY_PUBLIC);
        ctx.getSystemService(NotificationManager.class).createNotificationChannel(channel);
    }

    private static boolean notify(Context ctx, Notification notification) {
        try {
            ctx.getSystemService(NotificationManager.class).notify(NOTIF_ID, notification);
            return true;
        } catch (RuntimeException error) {
            Log.w(TAG, "Cannot post playback notification", error);
            return false;
        }
    }

    @Override public void onDestroy() {
        MAIN.removeCallbacks(demote);
        if (instance == this) instance = null;
        startPending = false;
        releaseFocus();
        if (wakeLock != null && wakeLock.isHeld()) wakeLock.release();
        if (wifiLock != null && wifiLock.isHeld()) wifiLock.release();
        if (session != null) {
            session.setActive(false);
            session.release();
        }
        super.onDestroy();
    }

    @Override public IBinder onBind(Intent intent) { return null; }
}
