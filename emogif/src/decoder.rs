//! Décodage en arrière-plan : la roue ne gèle jamais, même avec de gros GIFs.
//!
//! Deux threads : un pour les miniatures (première image), un pour
//! l'animation du GIF survolé. Les résultats sont déposés dans une file et la
//! fenêtre est réveillée par un message.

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

/// Décode sans jamais tuer le thread : les fichiers viennent de l'utilisateur
/// ou d'Internet, et un bug de décodage sur un seul GIF ne doit pas priver
/// la roue de miniatures jusqu'au redémarrage.
fn decode_safely(path: &Path, first_only: bool) -> Result<Vec<Frame>, String> {
    logging::catch_panic(|| media::decode(path, media::MAX_SIDE, first_only))
        .unwrap_or_else(|| Err("erreur interne de décodage".into()))
}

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
                        let frames = decode_safely(&path, !anim);
                        done.lock().unwrap().push(Done { path, anim, frames });
                        unsafe {
                            let _ = PostMessageW(Some(HWND(hwnd as *mut _)), WM_EMO_DECODED, WPARAM(0), LPARAM(0));
                        }
                    }
                })
                .expect("thread de décodage");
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
