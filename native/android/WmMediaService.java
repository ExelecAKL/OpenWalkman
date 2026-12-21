package app.wm.nativeplayer;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.Service;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
import android.content.SharedPreferences;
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
import android.os.Build;
import android.os.Bundle;
import android.os.Handler;
import android.os.IBinder;
import android.os.Looper;
import android.os.PowerManager;
import java.io.File;

public class WmMediaService extends Service {
    public static final String CHANNEL_ID = "wm_playback";
    public static final int NOTIF_ID = 4107;

    public static final String ACTION_UPDATE = "app.wm.nativeplayer.ACTION_UPDATE";
    public static final String ACTION_PLAY = "app.wm.nativeplayer.ACTION_PLAY";
    public static final String ACTION_PAUSE = "app.wm.nativeplayer.ACTION_PAUSE";
    public static final String ACTION_TOGGLE = "app.wm.nativeplayer.ACTION_TOGGLE";
    public static final String ACTION_NEXT = "app.wm.nativeplayer.ACTION_NEXT";
    public static final String ACTION_PREV = "app.wm.nativeplayer.ACTION_PREV";
    public static final String ACTION_SHUFFLE = "app.wm.nativeplayer.ACTION_SHUFFLE";
    public static final String ACTION_REPEAT = "app.wm.nativeplayer.ACTION_REPEAT";

    private static final String CUSTOM_ACTION_SHUFFLE = "app.wm.nativeplayer.CUSTOM_SHUFFLE";
    private static final String CUSTOM_ACTION_REPEAT = "app.wm.nativeplayer.CUSTOM_REPEAT";

    private static volatile WmMediaService INSTANCE = null;

    private final Handler mainHandler = new Handler(Looper.getMainLooper());
    private MediaSession mediaSession;
    private PowerManager.WakeLock wakeLock;
    private AudioManager audioManager;
    private AudioFocusRequest focusRequest;
    private boolean pausedByFocusLoss = false;
    private boolean noisyRegistered = false;
    private boolean inForeground = false;

    private String curTitle = "Walkman";
    private String curArtist = "High-Resolution Audio";
    private String curFormat = "";
    private boolean curPlaying = false;
    private long curPosMs = 0;
    private long curDurMs = 0;
    private boolean curShuffled = false;
    private int curRepeat = 0; // 0=Off, 1=All, 2=Once

    public static boolean isRunning() {
        return INSTANCE != null;
    }

    /**
     * Direct in-process state push — bypasses Android 12-15 background startForegroundService()
     * restrictions so lock-screen / background Play, Pause, Next, Prev, Shuffle, and Repeat
     * updates ALWAYS apply to MediaSession, Notification, WakeLock, and Widgets in < 1 ms!
     */
    public static boolean updateInProcess(
        final String title,
        final String artist,
        final String format,
        final boolean playing,
        final long posMs,
        final long durMs,
        final boolean shuffled,
        final int repeatMode
    ) {
        final WmMediaService svc = INSTANCE;
        if (svc == null) {
            return false;
        }
        svc.mainHandler.post(new Runnable() {
            @Override
            public void run() {
                svc.applyState(title, artist, format, playing, posMs, durMs, shuffled, repeatMode);
            }
        });
        return true;
    }

    private final BroadcastReceiver noisyReceiver = new BroadcastReceiver() {
        @Override
        public void onReceive(Context context, Intent intent) {
            if (AudioManager.ACTION_AUDIO_BECOMING_NOISY.equals(intent.getAction())) {
                dispatchTransport("pause");
            }
        }
    };

    private final AudioManager.OnAudioFocusChangeListener focusListener =
        new AudioManager.OnAudioFocusChangeListener() {
            @Override
            public void onAudioFocusChange(int focusChange) {
                if (focusChange == AudioManager.AUDIOFOCUS_LOSS
                    || focusChange == AudioManager.AUDIOFOCUS_LOSS_TRANSIENT) {
                    if (curPlaying) {
                        pausedByFocusLoss = (focusChange == AudioManager.AUDIOFOCUS_LOSS_TRANSIENT);
                        dispatchTransport("pause");
                    }
                } else if (focusChange == AudioManager.AUDIOFOCUS_GAIN) {
                    if (pausedByFocusLoss) {
                        pausedByFocusLoss = false;
                        dispatchTransport("play");
                    }
                }
            }
        };

    @Override
    public void onCreate() {
        super.onCreate();
        INSTANCE = this;
        createChannel();
        audioManager = (AudioManager) getSystemService(Context.AUDIO_SERVICE);

        PowerManager pm = (PowerManager) getSystemService(Context.POWER_SERVICE);
        if (pm != null) {
            wakeLock = pm.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "wm:playback");
            wakeLock.setReferenceCounted(false);
        }

        mediaSession = new MediaSession(this, "WalkmanSession");
        mediaSession.setCallback(new MediaSession.Callback() {
            @Override
            public void onPlay() {
                dispatchTransport("play");
            }

            @Override
            public void onPause() {
                dispatchTransport("pause");
            }

            @Override
            public void onSkipToNext() {
                dispatchTransport("next");
            }

            @Override
            public void onSkipToPrevious() {
                dispatchTransport("prev");
            }

            @Override
            public void onStop() {
                dispatchTransport("pause");
            }

            @Override
            public void onSeekTo(long pos) {
                dispatchTransport("seek:" + pos);
            }

            @Override
            public void onCustomAction(String action, Bundle extras) {
                if (CUSTOM_ACTION_SHUFFLE.equals(action)) {
                    dispatchTransport("shuffle");
                } else if (CUSTOM_ACTION_REPEAT.equals(action)) {
                    dispatchTransport("repeat");
                }
            }
        });
        mediaSession.setActive(true);

        IntentFilter noisyFilter = new IntentFilter(AudioManager.ACTION_AUDIO_BECOMING_NOISY);
        if (Build.VERSION.SDK_INT >= 33) {
            registerReceiver(noisyReceiver, noisyFilter, Context.RECEIVER_NOT_EXPORTED);
        } else {
            registerReceiver(noisyReceiver, noisyFilter);
        }
        noisyRegistered = true;
    }

    private void dispatchTransport(String cmd) {
        WmActivity.enqueueMediaCommand(cmd);
        if (!WmActivity.isRunning()) {
            Intent launch = new Intent(this, WmActivity.class);
            launch.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_SINGLE_TOP);
            launch.putExtra(WmActivity.EXTRA_AUTO_CMD, cmd);
            try {
                startActivity(launch);
            } catch (Throwable ignored) {
            }
        }
    }

    @Override
    public int onStartCommand(Intent intent, int flags, int startId) {
        String action = (intent != null && intent.getAction() != null)
            ? intent.getAction()
            : ACTION_UPDATE;

        if (ACTION_PREV.equals(action)) {
            dispatchTransport("prev");
            return START_STICKY;
        }
        if (ACTION_NEXT.equals(action)) {
            dispatchTransport("next");
            return START_STICKY;
        }
        if (ACTION_TOGGLE.equals(action)) {
            dispatchTransport("toggle");
            return START_STICKY;
        }
        if (ACTION_PLAY.equals(action)) {
            dispatchTransport("play");
            return START_STICKY;
        }
        if (ACTION_PAUSE.equals(action)) {
            dispatchTransport("pause");
            return START_STICKY;
        }
        if (ACTION_SHUFFLE.equals(action)) {
            dispatchTransport("shuffle");
            return START_STICKY;
        }
        if (ACTION_REPEAT.equals(action)) {
            dispatchTransport("repeat");
            return START_STICKY;
        }

        String title = curTitle;
        String artist = curArtist;
        String format = curFormat;
        boolean playing = curPlaying;
        long posMs = curPosMs;
        long durMs = curDurMs;
        boolean shuffled = curShuffled;
        int repeatMode = curRepeat;

        if (intent != null) {
            title = nonEmpty(intent.getStringExtra("title"), title);
            artist = nonEmpty(intent.getStringExtra("artist"), artist);
            String fmt = intent.getStringExtra("format");
            format = (fmt != null) ? fmt : format;
            playing = intent.getBooleanExtra("playing", playing);
            posMs = intent.getLongExtra("pos_ms", posMs);
            durMs = intent.getLongExtra("dur_ms", durMs);
            shuffled = intent.getBooleanExtra("shuffled", shuffled);
            repeatMode = intent.getIntExtra("repeat", repeatMode);
        } else {
            SharedPreferences prefs = getSharedPreferences(WmActivity.PREFS_NAME, Context.MODE_PRIVATE);
            title = prefs.getString("title", title);
            artist = prefs.getString("artist", artist);
            format = prefs.getString("format", format);
            playing = prefs.getBoolean("playing", false);
            posMs = prefs.getLong("pos_ms", 0);
            durMs = prefs.getLong("dur_ms", 0);
            shuffled = prefs.getBoolean("shuffled", false);
            repeatMode = prefs.getInt("repeat", 0);
        }

        applyState(title, artist, format, playing, posMs, durMs, shuffled, repeatMode);
        return START_STICKY;
    }

    private void applyState(
        String title,
        String artist,
        String format,
        boolean playing,
        long posMs,
        long durMs,
        boolean shuffled,
        int repeatMode
    ) {
        curTitle = nonEmpty(title, curTitle);
        curArtist = nonEmpty(artist, curArtist);
        curFormat = (format != null) ? format : curFormat;
        curPlaying = playing;
        curPosMs = Math.max(0L, posMs);
        curDurMs = Math.max(0L, durMs);
        curShuffled = shuffled;
        curRepeat = Math.max(0, Math.min(2, repeatMode));

        updatePowerAndFocus(curPlaying);
        Bitmap cover = loadCoverBitmap(256);
        updateMediaSession(cover);
        Notification notif = buildNotification(cover);

        if (!inForeground) {
            try {
                if (Build.VERSION.SDK_INT >= 29) {
                    startForeground(NOTIF_ID, notif, ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK);
                } else {
                    startForeground(NOTIF_ID, notif);
                }
                inForeground = true;
            } catch (Throwable ignored) {
                notifyFallback(notif);
            }
        } else {
            // Already running as Foreground Service: NotificationManager.notify updates
            // cleanly from ANY background/locked state without Android 12-15 FGS exceptions!
            notifyFallback(notif);
        }

        WmCassetteWidget.updateAll(this);
        WmStandardWidget.updateAll(this);
    }

    @Override
    public void onTaskRemoved(Intent rootIntent) {
        try {
            Bitmap cover = loadCoverBitmap(256);
            Notification notif = buildNotification(cover);
            if (!inForeground) {
                if (Build.VERSION.SDK_INT >= 29) {
                    startForeground(NOTIF_ID, notif, ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK);
                } else {
                    startForeground(NOTIF_ID, notif);
                }
                inForeground = true;
            } else {
                notifyFallback(notif);
            }
        } catch (Throwable ignored) {
        }
    }

    private void notifyFallback(Notification notif) {
        try {
            NotificationManager nm = (NotificationManager) getSystemService(Context.NOTIFICATION_SERVICE);
            if (nm != null) {
                nm.notify(NOTIF_ID, notif);
            }
        } catch (Throwable ignored) {
        }
    }

    private void updatePowerAndFocus(boolean playing) {
        if (wakeLock != null) {
            try {
                if (playing && !wakeLock.isHeld()) {
                    wakeLock.acquire(6L * 60L * 60L * 1000L);
                } else if (!playing && wakeLock.isHeld()) {
                    wakeLock.release();
                }
            } catch (Throwable ignored) {
            }
        }
        if (audioManager != null && Build.VERSION.SDK_INT >= 26) {
            try {
                if (playing) {
                    if (focusRequest == null) {
                        AudioAttributes attrs = new AudioAttributes.Builder()
                            .setUsage(AudioAttributes.USAGE_MEDIA)
                            .setContentType(AudioAttributes.CONTENT_TYPE_MUSIC)
                            .build();
                        focusRequest = new AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN)
                            .setAudioAttributes(attrs)
                            .setOnAudioFocusChangeListener(focusListener)
                            .build();
                    }
                    audioManager.requestAudioFocus(focusRequest);
                } else if (focusRequest != null && !pausedByFocusLoss) {
                    audioManager.abandonAudioFocusRequest(focusRequest);
                }
            } catch (Throwable ignored) {
            }
        }
    }

    private int shuffleIconRes() {
        return curShuffled ? R.drawable.ic_notif_shuffle_on : R.drawable.ic_notif_shuffle_off;
    }

    private String shuffleLabel() {
        return curShuffled ? "Shuffle on" : "Shuffle off";
    }

    private int repeatIconRes() {
        if (curRepeat == 2) {
            return R.drawable.ic_notif_repeat_one;
        }
        if (curRepeat == 1) {
            return R.drawable.ic_notif_repeat_all;
        }
        return R.drawable.ic_notif_repeat_off;
    }

    private String repeatLabel() {
        if (curRepeat == 2) {
            return "Repeat once";
        }
        if (curRepeat == 1) {
            return "Repeat all";
        }
        return "Repeat off";
    }

    private void updateMediaSession(Bitmap cover) {
        if (mediaSession == null) {
            return;
        }
        MediaMetadata.Builder meta = new MediaMetadata.Builder()
            .putString(MediaMetadata.METADATA_KEY_TITLE, curTitle)
            .putString(MediaMetadata.METADATA_KEY_ARTIST, curArtist)
            .putLong(MediaMetadata.METADATA_KEY_DURATION, Math.max(0L, curDurMs));
        if (cover != null) {
            meta.putBitmap(MediaMetadata.METADATA_KEY_ALBUM_ART, cover);
        }
        mediaSession.setMetadata(meta.build());

        long actions = PlaybackState.ACTION_PLAY
            | PlaybackState.ACTION_PAUSE
            | PlaybackState.ACTION_PLAY_PAUSE
            | PlaybackState.ACTION_SKIP_TO_NEXT
            | PlaybackState.ACTION_SKIP_TO_PREVIOUS
            | PlaybackState.ACTION_STOP
            | PlaybackState.ACTION_SEEK_TO;
        int state = curPlaying ? PlaybackState.STATE_PLAYING : PlaybackState.STATE_PAUSED;
        float speed = curPlaying ? 1.0f : 0.0f;

        PlaybackState.CustomAction shuffleCustom = new PlaybackState.CustomAction.Builder(
            CUSTOM_ACTION_SHUFFLE,
            shuffleLabel(),
            shuffleIconRes()
        ).build();

        PlaybackState.CustomAction repeatCustom = new PlaybackState.CustomAction.Builder(
            CUSTOM_ACTION_REPEAT,
            repeatLabel(),
            repeatIconRes()
        ).build();

        PlaybackState pb = new PlaybackState.Builder()
            .setActions(actions)
            .setState(state, Math.max(0L, curPosMs), speed)
            .addCustomAction(shuffleCustom)
            .addCustomAction(repeatCustom)
            .build();
        mediaSession.setPlaybackState(pb);
    }

    private Notification buildNotification(Bitmap cover) {
        Intent openIntent = new Intent(this, WmActivity.class);
        openIntent.setFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP | Intent.FLAG_ACTIVITY_CLEAR_TOP);
        PendingIntent contentPi = PendingIntent.getActivity(
            this,
            10,
            openIntent,
            PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_IMMUTABLE
        );

        Notification.Action shuffleAct = new Notification.Action.Builder(
            Icon.createWithResource(this, shuffleIconRes()),
            shuffleLabel(),
            serviceActionIntent(ACTION_SHUFFLE, 14)
        ).build();

        Notification.Action prevAct = new Notification.Action.Builder(
            Icon.createWithResource(this, R.drawable.ic_notif_prev),
            "Previous",
            serviceActionIntent(ACTION_PREV, 11)
        ).build();

        Notification.Action toggleAct = new Notification.Action.Builder(
            Icon.createWithResource(
                this,
                curPlaying ? R.drawable.ic_notif_pause : R.drawable.ic_notif_play
            ),
            curPlaying ? "Pause" : "Play",
            serviceActionIntent(ACTION_TOGGLE, 12)
        ).build();

        Notification.Action nextAct = new Notification.Action.Builder(
            Icon.createWithResource(this, R.drawable.ic_notif_next),
            "Next",
            serviceActionIntent(ACTION_NEXT, 13)
        ).build();

        Notification.Action repeatAct = new Notification.Action.Builder(
            Icon.createWithResource(this, repeatIconRes()),
            repeatLabel(),
            serviceActionIntent(ACTION_REPEAT, 15)
        ).build();

        Notification.MediaStyle style = new Notification.MediaStyle()
            .setMediaSession(mediaSession.getSessionToken())
            .setShowActionsInCompactView(1, 2, 3);

        Notification.Builder b = new Notification.Builder(this, CHANNEL_ID)
            .setSmallIcon(R.drawable.ic_notif_walkman)
            .setContentTitle(curTitle)
            .setContentText(curArtist)
            .setContentIntent(contentPi)
            .setVisibility(Notification.VISIBILITY_PUBLIC)
            .setOngoing(true)
            .setOnlyAlertOnce(true)
            .setShowWhen(false)
            .setColor(0xFF14161B)
            .addAction(shuffleAct)
            .addAction(prevAct)
            .addAction(toggleAct)
            .addAction(nextAct)
            .addAction(repeatAct)
            .setStyle(style);

        if (curFormat != null && !curFormat.isEmpty()) {
            b.setSubText(curFormat);
        }
        if (cover != null) {
            b.setLargeIcon(cover);
        }
        return b.build();
    }

    private PendingIntent serviceActionIntent(String action, int reqCode) {
        Intent i = new Intent(this, WmMediaService.class);
        i.setAction(action);
        return PendingIntent.getService(
            this,
            reqCode,
            i,
            PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_IMMUTABLE
        );
    }

    private Bitmap loadCoverBitmap(int maxDim) {
        try {
            File f = new File(getCacheDir(), WmActivity.COVER_FILE);
            if (!f.isFile() || f.length() == 0) {
                return null;
            }
            BitmapFactory.Options bounds = new BitmapFactory.Options();
            bounds.inJustDecodeBounds = true;
            BitmapFactory.decodeFile(f.getAbsolutePath(), bounds);
            int sample = 1;
            int maxSide = Math.max(bounds.outWidth, bounds.outHeight);
            while (maxSide / (sample * 2) >= maxDim) {
                sample *= 2;
            }
            BitmapFactory.Options opts = new BitmapFactory.Options();
            opts.inSampleSize = sample;
            return BitmapFactory.decodeFile(f.getAbsolutePath(), opts);
        } catch (Throwable ignored) {
            return null;
        }
    }

    private void createChannel() {
        if (Build.VERSION.SDK_INT >= 26) {
            NotificationManager nm = (NotificationManager) getSystemService(Context.NOTIFICATION_SERVICE);
            if (nm != null) {
                NotificationChannel ch = new NotificationChannel(
                    CHANNEL_ID,
                    "Walkman Playback",
                    NotificationManager.IMPORTANCE_LOW
                );
                ch.setDescription("Walkman playback controls and now playing status");
                ch.setShowBadge(false);
                ch.setLockscreenVisibility(Notification.VISIBILITY_PUBLIC);
                nm.createNotificationChannel(ch);
            }
        }
    }

    private static String nonEmpty(String s, String fallback) {
        return (s != null && !s.isEmpty()) ? s : fallback;
    }

    @Override
    public void onDestroy() {
        if (INSTANCE == this) {
            INSTANCE = null;
        }
        inForeground = false;
        updatePowerAndFocus(false);
        if (noisyRegistered) {
            try {
                unregisterReceiver(noisyReceiver);
            } catch (Throwable ignored) {
            }
            noisyRegistered = false;
        }
        if (mediaSession != null) {
            mediaSession.setActive(false);
            mediaSession.release();
            mediaSession = null;
        }
        super.onDestroy();
    }

    @Override
    public IBinder onBind(Intent intent) {
        return null;
    }
}
