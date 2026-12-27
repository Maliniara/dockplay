//! What Windows says is playing (the session its own volume flyout shows). Events, not polling, on a thread of its own.

use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

use windows::Foundation::TypedEventHandler;
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession as Session, GlobalSystemMediaTransportControlsSessionManager as Manager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
};
use windows::Storage::Streams::{DataReader, IRandomAccessStreamReference};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::core::Result;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Track {
    pub title: String,
    pub artist: String,
    pub playing: bool,
    pub can_previous: bool,
    pub can_toggle: bool,
    pub can_next: bool,
    /// The cover's file as the player gave it (PNG, JPEG...).
    pub art: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Previous,
    PlayPause,
    Next,
}

pub enum Msg {
    Read,
    Press(Button),
}

/// Follows the media session. `tell` runs on the media thread, at every change; `None` means nothing has a session.
pub fn follow(tell: impl Fn(Option<Track>) + Send + 'static) -> Sender<Msg> {
    let (tx, rx) = channel();
    let wake = tx.clone();
    std::thread::spawn(move || {
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let _ = run(&wake, &rx, tell);
    });
    tx
}

fn run(wake: &Sender<Msg>, rx: &Receiver<Msg>, tell: impl Fn(Option<Track>)) -> Result<()> {
    let manager = Manager::RequestAsync()?.join()?;
    let tx = wake.clone();
    manager.CurrentSessionChanged(&TypedEventHandler::new(move |_, _| {
        let _ = tx.send(Msg::Read);
        Ok(())
    }))?;
    let mut current: Option<(Session, i64, i64)> = None;
    let mut last = None;
    let _ = wake.send(Msg::Read);
    while let Ok(msg) = rx.recv() {
        if let Msg::Press(b) = msg {
            press(current.as_ref().map(|c| &c.0), b);
            continue;
        }
        // The events come in bursts with half-filled properties: wait for the burst to end.
        while let Ok(more) = rx.recv_timeout(Duration::from_millis(100)) {
            if let Msg::Press(b) = more {
                press(current.as_ref().map(|c| &c.0), b);
            }
        }
        let session = manager.GetCurrentSession().ok();
        if session.as_ref() != current.as_ref().map(|c| &c.0) {
            if let Some((old, a, b)) = current.take() {
                let _ = old.RemovePlaybackInfoChanged(a);
                let _ = old.RemoveMediaPropertiesChanged(b);
            }
            if let Some(s) = &session {
                let (t1, t2) = (wake.clone(), wake.clone());
                let a = s.PlaybackInfoChanged(&TypedEventHandler::new(move |_, _| {
                    let _ = t1.send(Msg::Read);
                    Ok(())
                }));
                let b = s.MediaPropertiesChanged(&TypedEventHandler::new(move |_, _| {
                    let _ = t2.send(Msg::Read);
                    Ok(())
                }));
                current = Some((s.clone(), a.unwrap_or(0), b.unwrap_or(0)));
            }
        }
        let track = session.and_then(|s| read(&s).ok()).filter(|t| !t.title.is_empty());
        if last.as_ref() != Some(&track) {
            tell(track.clone());
            last = Some(track);
        }
    }
    Ok(())
}

fn press(session: Option<&Session>, b: Button) {
    let Some(s) = session else { return };
    // (the player may refuse; its events say what happened)
    let _ = match b {
        Button::Previous => s.TrySkipPreviousAsync(),
        Button::PlayPause => s.TryTogglePlayPauseAsync(),
        Button::Next => s.TrySkipNextAsync(),
    };
}

fn read(s: &Session) -> Result<Track> {
    let info = s.GetPlaybackInfo()?;
    let c = info.Controls()?;
    let props = s.TryGetMediaPropertiesAsync()?.join()?;
    Ok(Track {
        title: props.Title()?.to_string(),
        artist: props.Artist()?.to_string(),
        playing: info.PlaybackStatus()? == Status::Playing,
        can_previous: c.IsPreviousEnabled()?,
        can_toggle: c.IsPlayPauseToggleEnabled()? || c.IsPlayEnabled()? || c.IsPauseEnabled()?,
        can_next: c.IsNextEnabled()?,
        art: props.Thumbnail().and_then(|t| bytes(&t)).unwrap_or_default(),
    })
}

/// A cover's bytes; nothing for one over 8 MB.
fn bytes(r: &IRandomAccessStreamReference) -> Result<Vec<u8>> {
    let stream = r.OpenReadAsync()?.join()?;
    let size = stream.Size()?;
    if size == 0 || size > 8 << 20 {
        return Ok(Vec::new());
    }
    let reader = DataReader::CreateDataReader(&stream.GetInputStreamAt(0)?)?;
    let got = reader.LoadAsync(size as u32)?.join()?;
    let mut buf = vec![0; got as usize];
    reader.ReadBytes(&mut buf)?;
    Ok(buf)
}
