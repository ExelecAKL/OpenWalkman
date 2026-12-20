//! Native Windows System Media Transport Controls (SMTC) bridge.
//! Exposes Walkman track metadata, album art, timeline, and hardware/flyout
//! Play/Pause/Next/Previous controls in Windows Action Center and Lock Screen.

use std::sync::mpsc::{self, Receiver, Sender};
use windows::{
    core::HSTRING,
    Foundation::{TimeSpan, TypedEventHandler},
    Media::{
        MediaPlaybackStatus, MediaPlaybackType, Playback::MediaPlayer,
        SystemMediaTransportControls, SystemMediaTransportControlsButton,
        SystemMediaTransportControlsButtonPressedEventArgs,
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
}

#[derive(Clone, Debug)]
pub struct MediaMeta {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub playing: bool,
    pub position_s: f64,
    pub duration_s: f64,
    pub art_bytes: Option<Vec<u8>>,
}

pub struct MediaBridge {
    meta_tx: Sender<MediaMeta>,
    cmd_rx: Receiver<MediaCommand>,
}

impl MediaBridge {
    pub fn start() -> Option<Self> {
        if std::env::var_os("WM_PREVIEW").is_some() {
            return None;
        }
        let (meta_tx, meta_rx) = mpsc::channel::<MediaMeta>();
        let (cmd_tx, cmd_rx) = mpsc::channel::<MediaCommand>();
        std::thread::Builder::new()
            .name("wm-win-smtc".into())
            .spawn(move || run_smtc(meta_rx, cmd_tx))
            .ok()?;
        Some(Self { meta_tx, cmd_rx })
    }

    pub fn update(&self, meta: MediaMeta) {
        let _ = self.meta_tx.send(meta);
    }

    pub fn poll(&self) -> Option<MediaCommand> {
        self.cmd_rx.try_recv().ok()
    }

    pub fn clone_sender(&self) -> Sender<MediaMeta> {
        self.meta_tx.clone()
    }
}

fn art_fingerprint(bytes: Option<&[u8]>) -> (usize, u64) {
    let Some(b) = bytes else {
        return (0, 0);
    };
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let step = (b.len() / 64).max(1);
    for &x in b.iter().step_by(step) {
        h ^= x as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    (b.len(), h)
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

fn run_smtc(meta_rx: Receiver<MediaMeta>, cmd_tx: Sender<MediaCommand>) {
    let init_ok = unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.is_ok();
    let _ = run_smtc_inner(meta_rx, cmd_tx);
    if init_ok {
        unsafe { RoUninitialize() };
    }
}

fn run_smtc_inner(
    meta_rx: Receiver<MediaMeta>,
    cmd_tx: Sender<MediaCommand>,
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

    let tx_cb = cmd_tx.clone();
    let handler = TypedEventHandler::<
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
                    let _ = tx_cb.send(c);
                }
            }
        }
        Ok(())
    });
    let token = smtc.ButtonPressed(&handler)?;

    let mut last_art: (usize, u64) = (0, 0);
    let mut cached_thumb: Option<RandomAccessStreamReference> = None;

    while let Ok(mut meta) = meta_rx.recv() {
        // Coalesce burst updates (e.g. rapid skips) to latest state.
        while let Ok(newer) = meta_rx.try_recv() {
            meta = newer;
        }
        let status = if meta.playing {
            MediaPlaybackStatus::Playing
        } else {
            MediaPlaybackStatus::Paused
        };
        let _ = smtc.SetPlaybackStatus(status);

        if let Ok(updater) = smtc.DisplayUpdater() {
            let _ = updater.SetType(MediaPlaybackType::Music);
            if let Ok(music) = updater.MusicProperties() {
                let _ = music.SetTitle(&HSTRING::from(meta.title.as_str()));
                let _ = music.SetArtist(&HSTRING::from(meta.artist.as_str()));
                let _ = music.SetAlbumTitle(&HSTRING::from(meta.album.as_str()));
            }
            let fp = art_fingerprint(meta.art_bytes.as_deref());
            if fp != last_art {
                last_art = fp;
                cached_thumb = meta
                    .art_bytes
                    .as_deref()
                    .and_then(|b| build_thumbnail(b).ok());
            }
            if let Some(ref thumb) = cached_thumb {
                let _ = updater.SetThumbnail(thumb);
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
    }

    let _ = smtc.RemoveButtonPressed(token);
    let _ = smtc.SetIsEnabled(false);
    drop(player);
    Ok(())
}
