//! Décodage en arrière-plan : la roue ne gèle jamais, même avec de gros GIFs.
//!
//! Deux threads : un pour les miniatures (première image), un pour
//! l'animation du GIF survolé. Les résultats sont déposés dans une file et la
//! fenêtre est réveillée par un message.

use std::{
    path::PathBuf,
    sync::{Arc, Mutex, mpsc},
    thread,
};

use windows::Win32::{
    Foundation::{HWND, LPARAM, WPARAM},
    UI::WindowsAndMessaging::PostMessageW,
};

use crate::{
    hook::WM_EMO_DECODED,
    media::{self, Frame},
};

pub struct Done {
    pub path: PathBuf,
    pub anim: bool,
    pub frames: Result<Vec<Frame>, String>,
}

pub struct Decoder {
    thumbs: mpsc::Sender<PathBuf>,
    anims: mpsc::Sender<PathBuf>,
    /// L'animation encore voulue : les demandes périmées (survol rapide)
    /// sont sautées sans être décodées.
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
                        let frames = media::decode(&path, media::MAX_SIDE, !anim);
                        done.lock().unwrap().push(Done { path, anim, frames });
                        unsafe {
                            let _ = PostMessageW(Some(HWND(hwnd as *mut _)), WM_EMO_DECODED, WPARAM(0), LPARAM(0));
                        }
                    }
                })
                .expect("thread de décodage");
            tx
        };
        Self { thumbs: spawn(false), anims: spawn(true), wanted, done }
    }

    pub fn thumb(&self, path: PathBuf) {
        let _ = self.thumbs.send(path);
    }

    /// Demande l'animation de `path`, ou annule (None).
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
