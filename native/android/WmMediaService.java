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
import android.os.IBinder;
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

    private final BroadcastReceiver noisyReceiver = new BroadcastReceiver() {
        @Override
        public void onReceive(Context context, Intent intent) {
            if (AudioManager.ACTION_AUDIO_BECOMING_NOISY.equals(intent.getAction())) {
                WmActivity.enqueueMediaCommand("pause");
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
                        WmActivity.enqueueMediaCommand("pause");
                    }
                } else if (focusChange == AudioManager.AUDIOFOCUS_GAIN) {
                    if (pausedByFocusLoss) {
                        pausedByFocusLoss = false;
                        WmActivity.enqueueMediaCommand("play");
                    }
                }
            }
        };

    @Override
    public void onCreate() {
        super.onCreate();
        createChannel();
        audioManager = (AudioManager) getSystemService(Context.AUDIO_SERVICE);

        PowerManager pm = (PowerManager) getSystemService(Context.POWER_SERVICE);
        if (pm != null) {
            wakeLock = pm.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "wm:playback");
            wakeLock.setReferenceCounted(false);
        }

        mediaSession = new MediaSession(this, "WMMusicSession");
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
                dispatchTransport("stop");
            }

            @Override
            public void onSeekTo(long pos) {
                dispatchTransport("seek:" + pos);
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
        if (!WmActivity.isRunning()) {
            Intent launch = new Intent(this, WmActivity.class);
            launch.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_SINGLE_TOP);
            launch.putExtra(WmActivity.EXTRA_AUTO_CMD, cmd);
            try {
                startActivity(launch);
            } catch (Throwable ignored) {
            }
        }
        WmActivity.enqueueMediaCommand(cmd);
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

        if (intent != null) {
            curTitle = nonEmpty(intent.getStringExtra("title"), curTitle);
            curArtist = nonEmpty(intent.getStringExtra("artist"), curArtist);
            String fmt = intent.getStringExtra("format");
            curFormat = (fmt != null) ? fmt : curFormat;
            curPlaying = intent.getBooleanExtra("playing", curPlaying);
            curPosMs = intent.getLongExtra("pos_ms", curPosMs);
            curDurMs = intent.getLongExtra("dur_ms", curDurMs);
        } else {
            SharedPreferences prefs = getSharedPreferences(WmActivity.PREFS_NAME, Context.MODE_PRIVATE);
            curTitle = prefs.getString("title", curTitle);
            curArtist = prefs.getString("artist", curArtist);
            curFormat = prefs.getString("format", curFormat);
            curPlaying = prefs.getBoolean("playing", false);
            curPosMs = prefs.getLong("pos_ms", 0);
            curDurMs = prefs.getLong("dur_ms", 0);
        }

        updatePowerAndFocus(curPlaying);
        Bitmap cover = loadCoverBitmap(256);
        updateMediaSession(cover);
        Notification notif = buildNotification(cover);

        // Stay in Foreground Service mode both while playing AND while paused/idle so Android & OEM
        // memory managers (HiOS/MIUI/ColorOS/OneUI) never kill WM Music in the background.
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

        WmCassetteWidget.updateAll(this);
        WmStandardWidget.updateAll(this);
        return START_STICKY;
    }

    @Override
    public void onTaskRemoved(Intent rootIntent) {
        // Keep the persistent playback service alive even if the user swipes the recents card.
        try {
            Bitmap cover = loadCoverBitmap(256);
            Notification notif = buildNotification(cover);
            if (Build.VERSION.SDK_INT >= 29) {
                startForeground(NOTIF_ID, notif, ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK);
            } else {
                startForeground(NOTIF_ID, notif);
            }
            inForeground = true;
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
                    // Safety cap of 6 hours; re-acquired cleanly on each track transition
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
        PlaybackState pb = new PlaybackState.Builder()
            .setActions(actions)
            .setState(state, Math.max(0L, curPosMs), speed)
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

        Notification.MediaStyle style = new Notification.MediaStyle()
            .setMediaSession(mediaSession.getSessionToken())
            .setShowActionsInCompactView(0, 1, 2);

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
            .addAction(prevAct)
            .addAction(toggleAct)
            .addAction(nextAct)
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
