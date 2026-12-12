//! Background decoding: the wheel never freezes, even with large GIFs.
//!
//! Two threads: one for thumbnails (first frame), one for the animation of
//! the hovered GIF. Results are pushed to a queue and the window is woken up
//! with a message.

use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex, mpsc},
    thread,
};

use windows::Win32::{
    Foundation::{HWND, LPARAM, WPARAM},
    UI::WindowsAndMessaging::PostMessageW,
};

use crate::{
    hook::WM_EMO_DECODED,
    logging,
    media::{self, Frame},
};

/// Decodes without ever killing the thread: files come from the user or
/// from the Internet, and a decoding bug on a single GIF must not leave the
/// wheel without thumbnails until the next restart.
fn decode_safely(path: &Path, first_only: bool) -> Result<Vec<Frame>, String> {
    logging::catch_panic(|| media::decode(path, media::MAX_SIDE, first_only))
        .unwrap_or_else(|| Err("internal decoding error".into()))
}

pub struct Done {
    pub path: PathBuf,
    pub anim: bool,
    pub frames: Result<Vec<Frame>, String>,
}

pub struct Decoder {
    thumbs: mpsc::Sender<PathBuf>,
    anims: mpsc::Sender<PathBuf>,
    /// The animation still wanted: stale requests (fast hovering) are
    /// skipped without being decoded.
    wanted: Arc<Mutex<Option<PathBuf>>>,
    done: Arc<Mutex<Vec<Done>>>,
}

impl Decoder {
    pub fn new(hwnd: HWND) -> Self {
        let done = Arc::new(Mutex::new(Vec::new()));
        let wanted = Arc::new(Mutex::new(None::<PathBuf>));
        let hwnd = hwnd.0 as isize;

        let spawn = |anim: bool| {
            let (tx, rx) = mpsc::channel::<PathBuf>();
            let done = done.clone();
            let wanted = wanted.clone();
            thread::Builder::new()
                .name(if anim { "emogif-anim" } else { "emogif-thumbs" }.into())
                .spawn(move || {
                    for path in rx {
                        if anim && wanted.lock().unwrap().as_ref() != Some(&path) {
                            continue;
                        }
                        let frames = decode_safely(&path, !anim);
                        done.lock().unwrap().push(Done { path, anim, frames });
                        unsafe {
                            let _ = PostMessageW(Some(HWND(hwnd as *mut _)), WM_EMO_DECODED, WPARAM(0), LPARAM(0));
                        }
                    }
                })
                .expect("decoder thread");
            tx
        };
        Self {
            thumbs: spawn(false),
            anims: spawn(true),
            wanted,
            done,
        }
    }

    pub fn thumb(&self, path: PathBuf) {
        let _ = self.thumbs.send(path);
    }

    /// Requests the animation of `path`, or cancels it (None).
    pub fn anim(&self, path: Option<PathBuf>) {
        *self.wanted.lock().unwrap() = path.clone();
        if let Some(p) = path {
            let _ = self.anims.send(p);
        }
    }

    pub fn take(&self) -> Vec<Done> {
        std::mem::take(&mut *self.done.lock().unwrap())
    }
}
