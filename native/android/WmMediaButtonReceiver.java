package app.wm.nativeplayer;

import android.app.PendingIntent;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.view.KeyEvent;

/** Private action endpoint for notifications, widgets and inactive sessions. */
public final class WmMediaButtonReceiver extends BroadcastReceiver {
    static PendingIntent actionIntent(Context context, String action, int request) {
        Intent intent = new Intent(context, WmMediaButtonReceiver.class)
            .setAction(action).addFlags(Intent.FLAG_RECEIVER_FOREGROUND);
        return PendingIntent.getBroadcast(context, request, intent,
            PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_IMMUTABLE);
    }

    static boolean isCommand(String cmd) {
        if (cmd == null) return false;
        switch (cmd) {
            case "play": case "pause": case "toggle": case "stop":
            case "next": case "prev": case "shuffle": case "repeat":
                return true;
            default:
                if (!cmd.startsWith("seek:") || cmd.length() > 24) return false;
                try {
                    return Long.parseLong(cmd.substring(5)) >= 0;
                } catch (NumberFormatException e) {
                    return false;
                }
        }
    }

    // Both entry points consume the up event too. Never run the platform's
    // default play/pause gesture handler after dispatching the same press.
    static boolean mediaButton(Context context, Intent intent) {
        if (intent == null || !Intent.ACTION_MEDIA_BUTTON.equals(intent.getAction())) return false;
        KeyEvent key = intent.getParcelableExtra(Intent.EXTRA_KEY_EVENT);
        if (key == null) return false;
        String cmd;
        switch (key.getKeyCode()) {
            case KeyEvent.KEYCODE_MEDIA_PLAY_PAUSE:
            case KeyEvent.KEYCODE_HEADSETHOOK: cmd = "toggle"; break;
            case KeyEvent.KEYCODE_MEDIA_PLAY: cmd = "play"; break;
            case KeyEvent.KEYCODE_MEDIA_PAUSE: cmd = "pause"; break;
            case KeyEvent.KEYCODE_MEDIA_STOP: cmd = "stop"; break;
            case KeyEvent.KEYCODE_MEDIA_NEXT: cmd = "next"; break;
            case KeyEvent.KEYCODE_MEDIA_PREVIOUS: cmd = "prev"; break;
            default: return false;
        }
        if (key.getAction() == KeyEvent.ACTION_DOWN && key.getRepeatCount() == 0 && !key.isCanceled()) {
            WmMediaService.dispatch(context, cmd);
        }
        return true;
    }

    @Override
    public void onReceive(Context context, Intent intent) {
        if (intent == null || intent.getAction() == null) return;
        String cmd;
        switch (intent.getAction()) {
            case Intent.ACTION_MEDIA_BUTTON: mediaButton(context, intent); return;
            case WmMediaService.ACTION_PLAY: cmd = "play"; break;
            case WmMediaService.ACTION_PAUSE: cmd = "pause"; break;
            case WmMediaService.ACTION_TOGGLE: cmd = "toggle"; break;
            case WmMediaService.ACTION_NEXT: cmd = "next"; break;
            case WmMediaService.ACTION_PREV: cmd = "prev"; break;
            case WmMediaService.ACTION_SHUFFLE: cmd = "shuffle"; break;
            case WmMediaService.ACTION_REPEAT: cmd = "repeat"; break;
            case WmMediaService.ACTION_DISMISS: WmMediaService.dismissPaused(); return;
            default: return;
        }
        WmMediaService.dispatch(context, cmd);
    }
}
