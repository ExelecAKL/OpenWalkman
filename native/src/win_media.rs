//! Native Windows System Media Transport Controls (SMTC) bridge.
//! Exposes Walkman track metadata, album art, timeline, Shuffle, Repeat (Off/All/Once),
//! and hardware/lock-screen/flyout controls with instant background wake.

use std::sync::{
    mpsc::{self, Receiver, Sender},
    Arc, Condvar, Mutex,
};
use windows::{
    core::HSTRING,
    Foundation::{TimeSpan, TypedEventHandler},
    Media::{
        AutoRepeatModeChangeRequestedEventArgs, MediaPlaybackAutoRepeatMode, MediaPlaybackStatus,
        MediaPlaybackType, Playback::MediaPlayer, PlaybackPositionChangeRequestedEventArgs,
        ShuffleEnabledChangeRequestedEventArgs, SystemMediaTransportControls,
        SystemMediaTransportControlsButton, SystemMediaTransportControlsButtonPressedEventArgs,
        SystemMediaTransportControlsTimelineProperties,
    },
    Storage::Streams::{DataWriter, InMemoryRandomAccessStream, RandomAccessStreamReference},
    Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(dead_code)]
pub enum MediaCommand {
    Play,
    Pause,
    Toggle,
    Next,
    Prev,
    Stop,
    SetShuffle(bool),
    SetRepeat(u8), // 0 = Off, 1 = All, 2 = Once
    SeekMs(i64),
}

#[derive(Clone, Debug)]
pub struct MediaMeta {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub playing: bool,
    pub position_s: f64,
    pub duration_s: f64,
    pub art_path: std::path::PathBuf,
    pub shuffled: bool,
    pub repeat: u8, // 0 = Off, 1 = All, 2 = Once
}

#[derive(Clone)]
pub struct MediaSender {
    meta_tx: Sender<MediaMeta>,
    taskbar: Option<crate::win_taskbar::Updates>,
    wake: Arc<(Mutex<u64>, Condvar)>,
}

impl MediaSender {
    pub fn send(&self, meta: MediaMeta) {
        // Shell updates remain independent of the WinRT player and its artwork I/O.
        if let Some(taskbar) = &self.taskbar {
            taskbar.publish(&meta);
        }
        let _ = self.meta_tx.send(meta);
    }

    pub fn wake(&self) {
        trigger_wake(&self.wake);
    }
}

pub struct MediaBridge {
    sender: MediaSender,
    cmd_tx: Sender<MediaCommand>,
    cmd_rx: Arc<Mutex<Receiver<MediaCommand>>>,
    taskbar: Option<crate::win_taskbar::Taskbar>,
}

impl MediaBridge {
    pub fn start(wake: Arc<(Mutex<u64>, Condvar)>) -> Option<Self> {
        if std::env::var_os("WM_PREVIEW").is_some() {
            return None;
        }
        let (meta_tx, meta_rx) = mpsc::channel::<MediaMeta>();
        let (cmd_tx, cmd_rx) = mpsc::channel::<MediaCommand>();
        let sender = MediaSender { meta_tx, taskbar: None, wake: wake.clone() };
        let smtc_tx = cmd_tx.clone();
        let _ = std::thread::Builder::new()
            .name("wm-win-smtc".into())
            .spawn(move || run_smtc(meta_rx, smtc_tx, wake));
        Some(Self {
            sender,
            cmd_tx,
            cmd_rx: Arc::new(Mutex::new(cmd_rx)),
            taskbar: None,
        })
    }

    pub fn attach_taskbar(&mut self, hwnd: windows::Win32::Foundation::HWND) {
        let tx = self.cmd_tx.clone();
        let wake = self.sender.wake.clone();
        self.taskbar = crate::win_taskbar::Taskbar::attach(hwnd, move |cmd| {
            if tx.send(cmd).is_ok() {
                trigger_wake(&wake);
            }
        });
        self.sender.taskbar = self.taskbar.as_ref().map(|bar| bar.updates());
    }

    pub fn clone_sender(&self) -> MediaSender {
        self.sender.clone()
    }

    pub fn clone_receiver(&self) -> Arc<Mutex<Receiver<MediaCommand>>> {
        self.cmd_rx.clone()
    }
}

fn trigger_wake(wake: &Arc<(Mutex<u64>, Condvar)>) {
    if let Ok(mut seq) = wake.0.lock() {
        *seq = seq.wrapping_add(1);
        wake.1.notify_all();
    }
}

fn build_thumbnail(bytes: &[u8]) -> windows::core::Result<RandomAccessStreamReference> {
    let stream = InMemoryRandomAccessStream::new()?;
    let writer = DataWriter::CreateDataWriter(&stream)?;
    writer.WriteBytes(bytes)?;
    let _ = writer.StoreAsync()?.join()?;
    let _ = writer.FlushAsync()?.join()?;
    let _ = writer.DetachStream()?;
    stream.Seek(0)?;
    RandomAccessStreamReference::CreateFromStream(&stream)
}

fn secs_to_timespan(s: f64) -> TimeSpan {
    TimeSpan {
        Duration: (s.max(0.0) * 10_000_000.0) as i64,
    }
}

fn repeat_to_win(mode: u8) -> MediaPlaybackAutoRepeatMode {
    match mode {
        1 => MediaPlaybackAutoRepeatMode::List,
        2 => MediaPlaybackAutoRepeatMode::Track,
        _ => MediaPlaybackAutoRepeatMode::None,
    }
}

fn win_to_repeat(mode: MediaPlaybackAutoRepeatMode) -> u8 {
    if mode == MediaPlaybackAutoRepeatMode::Track {
        2
    } else if mode == MediaPlaybackAutoRepeatMode::List {
        1
    } else {
        0
    }
}

fn run_smtc(
    meta_rx: Receiver<MediaMeta>,
    cmd_tx: Sender<MediaCommand>,
    wake: Arc<(Mutex<u64>, Condvar)>,
) {
    let init_ok = unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.is_ok();
    let _ = run_smtc_inner(meta_rx, cmd_tx, wake);
    if init_ok {
        unsafe { RoUninitialize() };
    }
}

fn run_smtc_inner(
    meta_rx: Receiver<MediaMeta>,
    cmd_tx: Sender<MediaCommand>,
    wake: Arc<(Mutex<u64>, Condvar)>,
) -> windows::core::Result<()> {
    let player = MediaPlayer::new()?;
    let _ = player.CommandManager().and_then(|cm| cm.SetIsEnabled(false));
    let smtc: SystemMediaTransportControls = player.SystemMediaTransportControls()?;
    smtc.SetIsEnabled(true)?;
    smtc.SetIsPlayEnabled(true)?;
    smtc.SetIsPauseEnabled(true)?;
    smtc.SetIsNextEnabled(true)?;
    smtc.SetIsPreviousEnabled(true)?;
    smtc.SetIsStopEnabled(true)?;

    let tx_btn = cmd_tx.clone();
    let wake_btn = wake.clone();
    let btn_handler = TypedEventHandler::<
        SystemMediaTransportControls,
        SystemMediaTransportControlsButtonPressedEventArgs,
    >::new(move |_sender, args| {
        if let Some(args) = args.as_ref() {
            if let Ok(btn) = args.Button() {
                let cmd = match btn {
                    SystemMediaTransportControlsButton::Play => Some(MediaCommand::Play),
                    SystemMediaTransportControlsButton::Pause => Some(MediaCommand::Pause),
                    SystemMediaTransportControlsButton::Next => Some(MediaCommand::Next),
                    SystemMediaTransportControlsButton::Previous => Some(MediaCommand::Prev),
                    SystemMediaTransportControlsButton::Stop => Some(MediaCommand::Stop),
                    _ => None,
                };
                if let Some(c) = cmd {
                    let _ = tx_btn.send(c);
                    trigger_wake(&wake_btn);
                }
            }
        }
        Ok(())
    });
    let btn_token = smtc.ButtonPressed(&btn_handler)?;

    let tx_shuf = cmd_tx.clone();
    let wake_shuf = wake.clone();
    let shuf_handler = TypedEventHandler::<
        SystemMediaTransportControls,
        ShuffleEnabledChangeRequestedEventArgs,
    >::new(move |_sender, args| {
        if let Some(args) = args.as_ref() {
            if let Ok(want) = args.RequestedShuffleEnabled() {
                let _ = tx_shuf.send(MediaCommand::SetShuffle(want));
                trigger_wake(&wake_shuf);
            }
        }
        Ok(())
    });
    let shuf_token = smtc.ShuffleEnabledChangeRequested(&shuf_handler).ok();

    let tx_rep = cmd_tx.clone();
    let wake_rep = wake.clone();
    let rep_handler = TypedEventHandler::<
        SystemMediaTransportControls,
        AutoRepeatModeChangeRequestedEventArgs,
    >::new(move |_sender, args| {
        if let Some(args) = args.as_ref() {
            if let Ok(mode) = args.RequestedAutoRepeatMode() {
                let _ = tx_rep.send(MediaCommand::SetRepeat(win_to_repeat(mode)));
                trigger_wake(&wake_rep);
            }
        }
        Ok(())
    });
    let rep_token = smtc.AutoRepeatModeChangeRequested(&rep_handler).ok();

    let tx_pos = cmd_tx.clone();
    let wake_pos = wake.clone();
    let pos_handler = TypedEventHandler::<
        SystemMediaTransportControls,
        PlaybackPositionChangeRequestedEventArgs,
    >::new(move |_sender, args| {
        if let Some(args) = args.as_ref() {
            if let Ok(ts) = args.RequestedPlaybackPosition() {
                let ms = (ts.Duration / 10_000).max(0);
                let _ = tx_pos.send(MediaCommand::SeekMs(ms));
                trigger_wake(&wake_pos);
            }
        }
        Ok(())
    });
    let pos_token = smtc.PlaybackPositionChangeRequested(&pos_handler).ok();

    let mut previous: Option<MediaMeta> = None;

    while let Ok(mut meta) = meta_rx.recv() {
        while let Ok(newer) = meta_rx.try_recv() {
            meta = newer;
        }
        let status = if meta.playing {
            MediaPlaybackStatus::Playing
        } else {
            MediaPlaybackStatus::Paused
        };
        let _ = smtc.SetPlaybackStatus(status);
        let _ = smtc.SetShuffleEnabled(meta.shuffled);
        let _ = smtc.SetAutoRepeatMode(repeat_to_win(meta.repeat));

        let metadata_changed = previous.as_ref().is_none_or(|old| {
            old.title != meta.title || old.artist != meta.artist ||
            old.album != meta.album || old.art_path != meta.art_path
        });
        if let Some(updater) = metadata_changed.then(|| smtc.DisplayUpdater().ok()).flatten() {
            let _ = updater.ClearAll();
            let _ = updater.SetType(MediaPlaybackType::Music);
            if let Ok(music) = updater.MusicProperties() {
                let _ = music.SetTitle(&HSTRING::from(meta.title.as_str()));
                let _ = music.SetArtist(&HSTRING::from(meta.artist.as_str()));
                let _ = music.SetAlbumTitle(&HSTRING::from(meta.album.as_str()));
            }
            if let Some(thumb) = std::fs::read(&meta.art_path).ok()
                .and_then(|bytes| build_thumbnail(&bytes).ok())
            {
                let _ = updater.SetThumbnail(&thumb);
            }
            let _ = updater.Update();
        }

        if meta.duration_s > 0.0 {
            if let Ok(tl) = SystemMediaTransportControlsTimelineProperties::new() {
                let zero = secs_to_timespan(0.0);
                let end = secs_to_timespan(meta.duration_s);
                let pos = secs_to_timespan(meta.position_s.min(meta.duration_s));
                let _ = tl.SetStartTime(zero);
                let _ = tl.SetMinSeekTime(zero);
                let _ = tl.SetEndTime(end);
                let _ = tl.SetMaxSeekTime(end);
                let _ = tl.SetPosition(pos);
                let _ = smtc.UpdateTimelineProperties(&tl);
            }
        }
        previous = Some(meta);
    }

    let _ = smtc.RemoveButtonPressed(btn_token);
    if let Some(t) = shuf_token {
        let _ = smtc.RemoveShuffleEnabledChangeRequested(t);
    }
    if let Some(t) = rep_token {
        let _ = smtc.RemoveAutoRepeatModeChangeRequested(t);
    }
    if let Some(t) = pos_token {
        let _ = smtc.RemovePlaybackPositionChangeRequested(t);
    }
    let _ = smtc.SetIsEnabled(false);
    drop(player);
    Ok(())
}
