//! Fenêtre de la roue et machine à états.
//!
//! La fenêtre est transparente, toujours au premier plan et ne prend JAMAIS
//! le focus (WS_EX_NOACTIVATE) : l'application cible garde la zone de texte
//! active, et le Ctrl+V simulé y arrive.
//!
//! Geste : maintenir le déclencheur, viser une émotion (sa couronne de GIFs
//! apparaît), continuer vers l'extérieur pour viser un GIF, relâcher.
//! - Relâcher sur un GIF : colle ce GIF.
//! - Relâcher sur une émotion : colle son dernier GIF utilisé.
//! - Revenir vers l'intérieur : on rechoisit l'émotion.
//! - Molette : page suivante/précédente de GIFs (8 par page).
//! - Appui bref sans viser : la roue reste ouverte, on choisit au clic ;
//!   clic au centre, clic droit ou Échap = annuler.
//! - Touches 1 à 8 : GIF n de l'émotion survolée, sinon émotion n.
//!
//! Zone de texte : vérifiée à chaque ouverture, en parallèle (focus.rs).
//! Hors zone de texte, selon `outside_text` : le GIF est copié (centre de
//! la roue en orange), ou la roue ne s'ouvre pas et le bouton est rendu à
//! l'application (« passthrough »).

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, atomic::Ordering::SeqCst},
    time::{Duration, Instant, SystemTime},
};

use windows::{
    Win32::{
        Foundation::{E_FAIL, HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM},
        Graphics::{
            Direct2D::ID2D1Bitmap,
            Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint},
        },
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI},
            Shell::ShellExecuteW,
            WindowsAndMessaging::{
                CreateWindowExW, DefWindowProcW, DispatchMessageW, GetCursorPos, GetMessageW, GetSystemMetrics,
                HWND_TOPMOST, KillTimer, MSG, PostMessageW, PostQuitMessage, RegisterClassW, SM_CXSMICON, SW_HIDE,
                SW_SHOWNOACTIVATE, SW_SHOWNORMAL, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetCursorPos, SetTimer,
                SetWindowPos, ShowWindow, TranslateMessage, WM_LBUTTONUP, WM_RBUTTONUP, WM_TIMER, WNDCLASSW,
                WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
            },
        },
    },
    core::{HSTRING, PCWSTR, Result, w},
};

use crate::{
    config::{self, Config, MouseButton, OutsideText, Trigger},
    decoder::Decoder,
    focus::FocusProbe,
    hook::{
        self, WM_EMO_ADDED, WM_EMO_CANCEL, WM_EMO_CLICK, WM_EMO_DECODED, WM_EMO_DIGIT, WM_EMO_FOCUS, WM_EMO_MOVE,
        WM_EMO_OPEN, WM_EMO_RELEASE, WM_EMO_TRAY, WM_EMO_WHEEL,
    },
    importer::{self, Source},
    lang::{self, tr},
    library::{self, Emotion},
    paste,
    recent::Recent,
    render::{Renderer, Ring, View},
    startup,
    tray::{Item, Tray},
    wheel,
};

/// Un appui plus court que ça, sans rien viser, laisse la roue ouverte.
const TAP: Duration = Duration::from_millis(300);
const ANIM_TIMER: usize = 1;
const TOAST_TIMER: usize = 2;
const FOCUS_TIMER: usize = 3;
/// Mode passthrough : attente max du verdict avant d'ouvrir ou de rendre
/// le bouton.
const PROBE_WAIT_MS: u32 = 400;
/// Un GIF choisi avant le verdict attend au plus ça, puis il est copié.
const COMMIT_WAIT_MS: u32 = 500;
const TOAST_MS: u32 = 1800;
const CONFIG_TIMER: usize = 4;
/// Vérification de emogif.toml (une simple date de modification).
const CONFIG_CHECK_MS: u32 = 2000;

const ID_OPEN_FOLDER: u32 = 1;
const ID_EDIT_CONFIG: u32 = 2;
const ID_STARTUP: u32 = 3;
const ID_QUIT: u32 = 4;
/// + index de l'émotion.
const ID_ADD_TO: u32 = 100;

/// Résultat d'un ajout de GIF : (émotion, fichier) ou message d'erreur.
type Added = std::result::Result<(String, String), String>;

#[derive(PartialEq, Eq, Clone, Copy, Debug)]
enum State {
    Closed,
    /// Mode passthrough : déclencheur enfoncé, verdict attendu avant
    /// d'afficher quoi que ce soit.
    Probing {
        released: bool,
    },
    Held,
    Sticky,
    /// Pas de zone de texte : le bouton a été rendu à l'application.
    Passthrough,
}

#[derive(PartialEq, Eq, Clone, Copy, Debug)]
enum Focus {
    Pending,
    Text,
    NotText,
}

/// Animation du GIF survolé.
struct Anim {
    path: PathBuf,
    frames: Vec<(ID2D1Bitmap, u32)>,
    idx: usize,
}

struct App {
    hwnd: HWND,
    tray: Tray,
    root: PathBuf,
    trigger_text: String,
    config_mtime: Option<SystemTime>,
    /// Contenu du presse-papier au moment où le menu a été ouvert.
    menu_source: Option<Source>,
    added: Arc<Mutex<Vec<Added>>>,
    keyboard_trigger: bool,
    trigger_button: Option<MouseButton>,
    outside: OutsideText,
    probe: FocusProbe,
    focus_gen: usize,
    focus: Focus,
    /// GIF choisi avant que le verdict « zone de texte » soit connu.
    pending_commit: Option<PathBuf>,
    emotions: Vec<Emotion>,
    renderer: Renderer,
    decoder: Decoder,
    recent: Recent,
    thumbs: HashMap<PathBuf, ID2D1Bitmap>,
    thumbs_pending: HashSet<PathBuf>,
    thumbs_failed: HashSet<PathBuf>,
    anim: Option<Anim>,
    state: State,
    center: POINT,
    origin: POINT,
    scale: f32,
    /// Émotion survolée (ou active pendant qu'on vise ses GIFs).
    hover: Option<usize>,
    /// GIF visé dans la page courante de `hover`.
    gif_hover: Option<usize>,
    pages: HashMap<usize, usize>,
    cursor_before: POINT,
    opened_at: Instant,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

pub fn run(root: PathBuf, cfg: Config) -> Result<()> {
    let trigger = cfg.trigger;
    unsafe {
        let hinst = HINSTANCE(GetModuleHandleW(None)?.0);
        let class = w!("EmogifWheel");
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: hinst,
            lpszClassName: class,
            ..Default::default()
        });
        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT,
            class,
            w!("Emogif"),
            WS_POPUP,
            0,
            0,
            1,
            1,
            None,
            None,
            Some(hinst),
            None,
        )?;

        let renderer = Renderer::new()?;
        let icon = renderer.make_icon(GetSystemMetrics(SM_CXSMICON).max(16))?;
        let tray = Tray::new(hinst, icon, Some(tray_wndproc))?;
        let mut app = App {
            hwnd,
            tray,
            config_mtime: config_mtime(&root),
            trigger_text: cfg.trigger_text.clone(),
            menu_source: None,
            added: Arc::new(Mutex::new(Vec::new())),
            emotions: library::load(&root),
            recent: Recent::load(&root),
            root,
            keyboard_trigger: matches!(trigger, Trigger::Key(_)),
            trigger_button: match trigger {
                Trigger::Mouse(b) => Some(b),
                Trigger::Key(_) => None,
            },
            outside: cfg.outside_text,
            probe: FocusProbe::new(hwnd),
            focus_gen: 0,
            focus: Focus::Pending,
            pending_commit: None,
            renderer,
            decoder: Decoder::new(hwnd),
            thumbs: HashMap::new(),
            thumbs_pending: HashSet::new(),
            thumbs_failed: HashSet::new(),
            anim: None,
            state: State::Closed,
            center: POINT::default(),
            origin: POINT::default(),
            scale: 1.0,
            hover: None,
            gif_hover: None,
            pages: HashMap::new(),
            cursor_before: POINT::default(),
            opened_at: Instant::now(),
        };
        // Miniatures préparées dès le démarrage : la 1re ouverture est fluide.
        app.prefetch_thumbs();
        APP.with(|a| *a.borrow_mut() = Some(app));

        hook::OVERLAY.store(hwnd.0 as isize, SeqCst);
        if let Err(e) = hook::start(trigger) {
            // Sans hooks, la roue ne s'ouvrirait jamais : on s'arrête et
            // l'appelant prévient l'utilisateur.
            APP.with(|a| {
                if let Some(app) = a.borrow_mut().as_mut() {
                    app.tray.remove();
                }
            });
            return Err(windows::core::Error::new(E_FAIL, e));
        }
        SetTimer(Some(hwnd), CONFIG_TIMER, CONFIG_CHECK_MS, None);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    Ok(())
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if (WM_EMO_OPEN..=WM_EMO_FOCUS).contains(&msg) || msg == WM_TIMER {
        // try_borrow : pendant le menu de l'icône (boucle modale), l'état est
        // déjà emprunté ; on ignore alors ces messages.
        APP.with(|a| {
            if let Ok(mut app) = a.try_borrow_mut()
                && let Some(app) = app.as_mut()
            {
                app.handle(msg, wp, lp);
            }
        });
        return LRESULT(0);
    }
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

/// Messages de l'icône de la zone de notification.
unsafe extern "system" fn tray_wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let with_app = |f: &mut dyn FnMut(&mut App)| {
        APP.with(|a| {
            if let Ok(mut app) = a.try_borrow_mut()
                && let Some(app) = app.as_mut()
            {
                f(app);
            }
        })
    };
    match msg {
        WM_EMO_TRAY if matches!(lp.0 as u32, WM_LBUTTONUP | WM_RBUTTONUP) => {
            // Le menu est une boucle modale : on n'y garde pas l'état emprunté.
            let mut items = Vec::new();
            with_app(&mut |app| items = app.menu_items());
            if let Some(id) = Tray::menu_at(hwnd, &items) {
                with_app(&mut |app| app.on_menu(id));
            }
            LRESULT(0)
        }
        WM_EMO_ADDED => {
            with_app(&mut |app| app.on_added());
            LRESULT(0)
        }
        _ => {
            let mut restarted = false;
            with_app(&mut |app| restarted = msg == app.tray.taskbar_created);
            if restarted {
                with_app(&mut |app| app.tray.add());
            }
            unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
        }
    }
}

fn config_mtime(root: &Path) -> Option<SystemTime> {
    std::fs::metadata(root.join("emogif.toml"))
        .and_then(|m| m.modified())
        .ok()
}

/// Message affiché quand le GIF est copié au lieu d'être collé.
pub fn copied_toast() -> &'static str {
    tr("📋  GIF copied — Ctrl+V to paste", "📋  GIF copié — Ctrl+V pour coller")
}

/// Texte du centre et couronne à partir de l'état de sélection. Partagé
/// avec le mode `--snapshot`.
pub fn build_view<'a>(
    emotions: &'a [Emotion],
    hover: Option<usize>,
    gif_hover: Option<usize>,
    page: usize,
    copy_mode: bool,
    thumb: impl Fn(&Path) -> Option<&'a ID2D1Bitmap>,
) -> View<'a> {
    let emo = hover.and_then(|e| emotions.get(e));
    let ring = emo.filter(|e| !e.gifs.is_empty()).map(|e| Ring {
        emotion: hover.unwrap(),
        slots: e.page(page).iter().map(|p| thumb(p)).collect(),
        hovered: gif_hover,
    });
    let page_info = |e: &Emotion| {
        if e.page_count() > 1 {
            format!(" · page {}/{}", page + 1, e.page_count())
        } else {
            String::new()
        }
    };
    let (title, sub) = match (emo, gif_hover) {
        (Some(e), Some(g)) => {
            let name = e
                .page(page)
                .get(g)
                .and_then(|p| p.file_stem())
                .map(|s| s.to_string_lossy().into_owned());
            (name.unwrap_or_default(), format!("{}{}", e.title(), page_info(e)))
        }
        (Some(e), None) => {
            let count = match e.gifs.len() {
                0 => tr("empty folder", "dossier vide").to_string(),
                1 => "1 GIF".to_string(),
                k => format!("{k} GIFs"),
            };
            (e.title(), format!("{count}{}", page_info(e)))
        }
        (None, _) if emotions.is_empty() => ("Emogif".into(), tr("no emotions", "aucune émotion").into()),
        (None, _) => ("Emogif".into(), tr("pick an emotion", "choisis une émotion").into()),
    };
    let sub = match (copy_mode, hover) {
        (true, Some(_)) => tr("will be copied", "sera copié").into(),
        (true, None) => tr("no text field", "mode copie").into(),
        (false, _) => sub,
    };
    View {
        emotions,
        hover,
        ring,
        title,
        sub,
        copy_mode,
    }
}

impl App {
    fn handle(&mut self, msg: u32, wp: WPARAM, lp: LPARAM) {
        match (msg, self.state) {
            (WM_EMO_DECODED, _) => self.on_decoded(),
            (WM_TIMER, _) => match wp.0 {
                ANIM_TIMER => self.on_timer(),
                TOAST_TIMER => self.hide_toast(),
                CONFIG_TIMER => self.check_config(),
                FOCUS_TIMER => self.on_focus_timeout(),
                _ => {}
            },
            (WM_EMO_FOCUS, _) => {
                if wp.0 == self.focus_gen {
                    self.apply_focus(lp.0 != 0);
                }
            }
            (WM_EMO_OPEN, State::Closed) => self.begin(),
            (WM_EMO_OPEN, State::Sticky) => self.close(), // 2e appui = fermer
            (WM_EMO_RELEASE, State::Probing { .. }) => self.state = State::Probing { released: true },
            (WM_EMO_RELEASE, State::Passthrough) => {
                self.replay_trigger(false);
                self.state = State::Closed;
            }
            (WM_EMO_RELEASE, State::Held) => {
                if !self.commit_current() {
                    if self.opened_at.elapsed() < TAP {
                        self.state = State::Sticky;
                    } else {
                        self.close();
                    }
                }
            }
            (_, State::Closed | State::Probing { .. } | State::Passthrough) => {}
            (WM_EMO_MOVE, _) => self.update_hover(wp.0 as isize as i32, lp.0 as i32),
            (WM_EMO_CLICK, _) => {
                if !self.commit_current() {
                    self.close();
                }
            }
            (WM_EMO_CANCEL, _) => self.close(),
            (WM_EMO_DIGIT, _) => self.on_digit(wp.0),
            (WM_EMO_WHEEL, _) => self.on_wheel(lp.0 as i32),
            _ => {}
        }
    }

    fn page(&self, e: usize) -> usize {
        self.pages.get(&e).copied().unwrap_or(0)
    }

    fn page_items(&self, e: usize) -> &[PathBuf] {
        self.emotions.get(e).map(|emo| emo.page(self.page(e))).unwrap_or(&[])
    }

    fn hovered_gif(&self) -> Option<PathBuf> {
        let (e, g) = (self.hover?, self.gif_hover?);
        self.page_items(e).get(g).cloned()
    }

    // ---- Décodage ----------------------------------------------------------

    fn request_thumbs(&mut self, e: usize) {
        let wanted: Vec<PathBuf> = self
            .page_items(e)
            .iter()
            .filter(|p| {
                !self.thumbs.contains_key(*p) && !self.thumbs_failed.contains(*p) && !self.thumbs_pending.contains(*p)
            })
            .cloned()
            .collect();
        for p in wanted {
            self.thumbs_pending.insert(p.clone());
            self.decoder.thumb(p);
        }
    }

    fn prefetch_thumbs(&mut self) {
        for e in 0..self.emotions.len() {
            self.request_thumbs(e);
        }
    }

    /// Lance (ou arrête) l'animation du GIF survolé.
    fn request_anim(&mut self) {
        let target = self.hovered_gif();
        if self.anim.as_ref().map(|a| &a.path) == target.as_ref() {
            return;
        }
        self.anim = None;
        unsafe {
            let _ = KillTimer(Some(self.hwnd), ANIM_TIMER);
        }
        self.decoder.anim(target);
    }

    fn on_decoded(&mut self) {
        let mut changed = false;
        let target = self.hovered_gif();
        for d in self.decoder.take() {
            if !d.anim {
                self.thumbs_pending.remove(&d.path);
                match d
                    .frames
                    .and_then(|f| self.renderer.bitmap(&f[0]).map_err(|e| e.to_string()))
                {
                    Ok(b) => {
                        self.thumbs.insert(d.path, b);
                        changed = true;
                    }
                    Err(e) => {
                        log::warn!("GIF illisible {} : {e}", d.path.display());
                        self.thumbs_failed.insert(d.path);
                    }
                }
            } else if target.as_ref() == Some(&d.path) {
                let Ok(frames) = d.frames else { continue };
                let frames: Vec<(ID2D1Bitmap, u32)> = frames
                    .iter()
                    .filter_map(|f| self.renderer.bitmap(f).ok().map(|b| (b, f.delay_ms)))
                    .collect();
                if frames.len() > 1 {
                    unsafe {
                        SetTimer(Some(self.hwnd), ANIM_TIMER, frames[0].1, None);
                    }
                }
                if !frames.is_empty() {
                    self.anim = Some(Anim {
                        path: d.path,
                        frames,
                        idx: 0,
                    });
                    changed = true;
                }
            }
        }
        if changed && self.state != State::Closed {
            self.redraw();
        }
    }

    fn on_timer(&mut self) {
        let Some(a) = self.anim.as_mut() else { return };
        a.idx = (a.idx + 1) % a.frames.len();
        let delay = a.frames[a.idx].1;
        unsafe {
            SetTimer(Some(self.hwnd), ANIM_TIMER, delay, None);
        }
        if self.state != State::Closed {
            self.redraw();
        }
    }

    // ---- Icône et menu -----------------------------------------------------

    fn menu_items(&mut self) -> Vec<Item> {
        self.emotions = library::load(&self.root);
        self.menu_source = importer::from_clipboard();
        let add = match &self.menu_source {
            Some(src) if !self.emotions.is_empty() => Item::Sub {
                text: tr(
                    format!("Add the copied GIF ({}) to", src.describe()),
                    format!("Ajouter le GIF copié ({}) dans", src.describe()),
                ),
                items: self
                    .emotions
                    .iter()
                    .enumerate()
                    .map(|(i, e)| Item::Action {
                        text: format!("{} {}", e.emoji.as_deref().unwrap_or(""), e.label)
                            .trim()
                            .to_string(),
                        id: ID_ADD_TO + i as u32,
                        checked: false,
                        enabled: true,
                    })
                    .collect(),
            },
            _ => Item::Action {
                text: tr(
                    "Add a GIF: first copy a GIF or its address",
                    "Ajouter un GIF : copie d'abord un GIF ou son adresse",
                )
                .into(),
                id: 0,
                checked: false,
                enabled: false,
            },
        };
        let action = |text: &str, id| Item::Action {
            text: text.into(),
            id,
            checked: false,
            enabled: true,
        };
        vec![
            Item::Title(tr(
                format!("Emogif · hold {}", self.trigger_text),
                format!("Emogif · maintiens {}", self.trigger_text),
            )),
            Item::Separator,
            action(tr("Open the GIF folder", "Ouvrir le dossier des GIFs"), ID_OPEN_FOLDER),
            add,
            action(tr("Edit settings", "Modifier la configuration"), ID_EDIT_CONFIG),
            Item::Action {
                text: tr("Start with Windows", "Lancer au démarrage de Windows").into(),
                id: ID_STARTUP,
                checked: startup::is_enabled(),
                enabled: true,
            },
            Item::Separator,
            action(tr("Quit Emogif", "Quitter Emogif"), ID_QUIT),
        ]
    }

    fn on_menu(&mut self, id: u32) {
        let open = |file: &HSTRING, params: Option<&HSTRING>| unsafe {
            ShellExecuteW(
                None,
                w!("open"),
                file,
                params.map_or(PCWSTR::null(), |p| PCWSTR(p.as_ptr())),
                PCWSTR::null(),
                SW_SHOWNORMAL,
            );
        };
        match id {
            ID_OPEN_FOLDER => open(&HSTRING::from(self.root.as_os_str()), None),
            ID_EDIT_CONFIG => {
                let toml = self.root.join("emogif.toml");
                open(
                    &HSTRING::from("notepad.exe"),
                    Some(&HSTRING::from(format!("\"{}\"", toml.display()))),
                );
            }
            ID_STARTUP => {
                let enable = !startup::is_enabled();
                match startup::set(enable) {
                    Ok(()) if enable => self.tray.notify(
                        "Emogif",
                        tr(
                            "Emogif will start with Windows.",
                            "Emogif se lancera au démarrage de Windows.",
                        ),
                        false,
                    ),
                    Ok(()) => self.tray.notify(
                        "Emogif",
                        tr(
                            "Emogif will no longer start with Windows.",
                            "Emogif ne se lancera plus au démarrage.",
                        ),
                        false,
                    ),
                    Err(e) => self.tray.notify(
                        "Emogif",
                        &tr(
                            format!("Could not change the setting: {e}"),
                            format!("Réglage impossible : {e}"),
                        ),
                        true,
                    ),
                }
            }
            ID_QUIT => {
                self.tray.remove();
                unsafe { PostQuitMessage(0) };
            }
            id if id >= ID_ADD_TO => self.add_gif((id - ID_ADD_TO) as usize),
            _ => {}
        }
    }

    /// Ajoute le GIF copié à l'émotion `e`, en arrière-plan (téléchargement).
    fn add_gif(&mut self, e: usize) {
        let (Some(src), Some(emo)) = (self.menu_source.clone(), self.emotions.get(e)) else {
            return;
        };
        let dir = self.root.join(&emo.dir_name);
        let title = format!("{} {}", emo.emoji.as_deref().unwrap_or(""), emo.title())
            .trim()
            .to_string();
        let added = self.added.clone();
        let tray = self.tray.hwnd.0 as isize;
        std::thread::spawn(move || {
            let r = importer::add(&src, &dir)
                .map(|p| (title, p.file_name().unwrap_or_default().to_string_lossy().into_owned()));
            added.lock().unwrap().push(r);
            unsafe {
                let _ = PostMessageW(Some(HWND(tray as *mut _)), WM_EMO_ADDED, WPARAM(0), LPARAM(0));
            }
        });
    }

    fn on_added(&mut self) {
        let results = std::mem::take(&mut *self.added.lock().unwrap());
        for r in results {
            match r {
                Ok((emotion, file)) => {
                    log::info!("GIF ajouté : {emotion} ← {file}");
                    self.tray
                        .notify(tr("GIF added", "GIF ajouté"), &format!("{file} → {emotion}"), false);
                }
                Err(e) => {
                    log::warn!("Ajout impossible : {e}");
                    self.tray.notify(tr("GIF not added", "GIF non ajouté"), &e, true);
                }
            }
        }
        self.emotions = library::load(&self.root);
        self.prefetch_thumbs();
    }

    /// emogif.toml modifié : on recharge, raccourci compris.
    fn check_config(&mut self) {
        let mtime = config_mtime(&self.root);
        if mtime == self.config_mtime {
            return;
        }
        self.config_mtime = mtime;
        let cfg = config::load(&self.root);
        if self.state != State::Closed {
            self.close();
        }
        self.keyboard_trigger = matches!(cfg.trigger, Trigger::Key(_));
        self.trigger_button = match cfg.trigger {
            Trigger::Mouse(b) => Some(b),
            Trigger::Key(_) => None,
        };
        self.outside = cfg.outside_text;
        self.trigger_text = cfg.trigger_text.clone();
        lang::set(cfg.language);
        hook::set_trigger(cfg.trigger);
        log::info!(
            "Configuration rechargée : {} · hors zone de texte : {:?}",
            cfg.trigger_text,
            cfg.outside_text
        );
        self.tray.notify(
            tr("Settings reloaded", "Configuration rechargée"),
            &tr(
                format!("Shortcut: {}", cfg.trigger_text),
                format!("Raccourci : {}", cfg.trigger_text),
            ),
            false,
        );
    }

    // ---- Zone de texte ----------------------------------------------------

    /// Déclencheur enfoncé : on lance la détection, et on ouvre la roue tout
    /// de suite (sauf en passthrough, où il faut d'abord le verdict).
    fn begin(&mut self) {
        self.focus_gen += 1;
        self.pending_commit = None;
        if self.outside == OutsideText::Paste {
            self.focus = Focus::Text;
        } else {
            self.focus = Focus::Pending;
            self.probe.request(self.focus_gen);
        }
        if self.outside == OutsideText::Passthrough && self.focus == Focus::Pending {
            self.state = State::Probing { released: false };
            unsafe {
                SetTimer(Some(self.hwnd), FOCUS_TIMER, PROBE_WAIT_MS, None);
            }
        } else {
            self.open();
        }
    }

    fn on_focus_timeout(&mut self) {
        unsafe {
            let _ = KillTimer(Some(self.hwnd), FOCUS_TIMER);
        }
        if self.focus == Focus::Pending {
            // Trop lent (application occupée ?) : prudence, pas de collage.
            log::info!("Zone de texte : pas de réponse à temps");
            self.focus_gen += 1; // le verdict tardif sera ignoré
            self.apply_focus(false);
        }
    }

    fn apply_focus(&mut self, is_text: bool) {
        unsafe {
            let _ = KillTimer(Some(self.hwnd), FOCUS_TIMER);
        }
        self.focus = if is_text { Focus::Text } else { Focus::NotText };
        match self.state {
            State::Probing { released } if is_text => {
                self.open();
                if released {
                    self.state = State::Sticky;
                }
            }
            State::Probing { released } => {
                // Passthrough : l'application reçoit le bouton comme si de rien.
                self.replay_trigger(true);
                if released {
                    self.replay_trigger(false);
                    self.state = State::Closed;
                } else {
                    self.state = State::Passthrough;
                }
            }
            State::Held | State::Sticky => self.redraw(),
            _ => {}
        }
        if let Some(path) = self.pending_commit.take() {
            self.deliver(path);
        }
    }

    fn replay_trigger(&self, down: bool) {
        if let Some(b) = self.trigger_button {
            paste::send_mouse_button(b, down);
        }
    }

    fn copy_mode(&self) -> bool {
        self.focus == Focus::NotText && self.outside == OutsideText::Copy
    }

    fn show_toast(&mut self, text: &str) {
        let result = self
            .renderer
            .draw_toast(text)
            .and_then(|_| self.renderer.present(self.hwnd, self.origin));
        if let Err(e) = result {
            log::error!("Rendu impossible : {e}");
            return;
        }
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            SetTimer(Some(self.hwnd), TOAST_TIMER, TOAST_MS, None);
        }
    }

    fn hide_toast(&mut self) {
        unsafe {
            let _ = KillTimer(Some(self.hwnd), TOAST_TIMER);
            if self.state == State::Closed {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
        }
    }

    // ---- Ouverture / fermeture --------------------------------------------

    fn open(&mut self) {
        // Relire les dossiers à chaque ouverture : un GIF ajouté est visible
        // tout de suite, sans redémarrer.
        self.emotions = library::load(&self.root);
        self.pages.clear();
        self.prefetch_thumbs();
        unsafe {
            let mut pt = POINT::default();
            let _ = KillTimer(Some(self.hwnd), TOAST_TIMER);
            let _ = GetCursorPos(&mut pt);
            self.cursor_before = pt;

            let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            let _ = GetMonitorInfoW(mon, &mut info);
            let (mut dpi_x, mut dpi_y) = (96, 96);
            let _ = GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y);
            self.scale = dpi_x as f32 / 96.0;
            if let Err(e) = self.renderer.ensure_size(self.scale) {
                log::error!("Rendu impossible : {e}");
                return;
            }

            // Roue centrée sur la souris, mais entièrement dans l'écran.
            let half = self.renderer.px / 2;
            let work = info.rcWork;
            let clamp = |v: i32, lo: i32, hi: i32| v.clamp(lo + half, (hi - half).max(lo + half));
            self.center = POINT {
                x: clamp(pt.x, work.left, work.right),
                y: clamp(pt.y, work.top, work.bottom),
            };
            self.origin = POINT {
                x: self.center.x - half,
                y: self.center.y - half,
            };
            // On vise depuis le centre de la roue ; la souris est remise à sa
            // place à la fermeture.
            let _ = SetCursorPos(self.center.x, self.center.y);

            self.hover = None;
            self.gif_hover = None;
            self.state = State::Held;
            self.opened_at = Instant::now();
            hook::OPEN.store(true, SeqCst);
            if self.keyboard_trigger {
                paste::send_mask_key();
            }
            self.redraw();
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            let _ = SetWindowPos(
                self.hwnd,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }

    fn close(&mut self) {
        hook::OPEN.store(false, SeqCst);
        self.state = State::Closed;
        self.hover = None;
        self.gif_hover = None;
        self.request_anim(); // arrête l'animation
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
            let _ = SetCursorPos(self.cursor_before.x, self.cursor_before.y);
        }
    }

    // ---- Sélection ---------------------------------------------------------

    fn update_hover(&mut self, x: i32, y: i32) {
        let dx = (x - self.center.x) as f32 / self.scale;
        let dy = (y - self.center.y) as f32 / self.scale;
        let n = self.emotions.len();
        let (mut hover, mut gif) = (self.hover, None);
        match self.hover {
            // Au-delà de la roue, on vise un GIF de l'émotion active.
            Some(e) if dx.hypot(dy) > wheel::SUB_R && !self.page_items(e).is_empty() => {
                gif = Some(wheel::hit_slot(
                    self.page_items(e).len(),
                    wheel::mid_angle(n, e),
                    dy.atan2(dx),
                ));
            }
            _ => hover = wheel::hit(n, dx, dy),
        }
        if hover != self.hover || gif != self.gif_hover {
            self.hover = hover;
            self.gif_hover = gif;
            if let Some(e) = hover {
                self.request_thumbs(e);
            }
            self.request_anim();
            self.redraw();
        }
    }

    fn on_wheel(&mut self, dir: i32) {
        let Some(e) = self.hover else { return };
        let count = self.emotions[e].page_count() as i32;
        if count < 2 {
            return;
        }
        let page = (self.page(e) as i32 + dir).rem_euclid(count) as usize;
        self.pages.insert(e, page);
        let len = self.page_items(e).len();
        self.gif_hover = self.gif_hover.map(|g| g.min(len - 1));
        self.request_thumbs(e);
        self.request_anim();
        self.redraw();
    }

    fn on_digit(&mut self, d: usize) {
        if let Some(e) = self.hover
            && let Some(p) = self.page_items(e).get(d).cloned()
        {
            self.commit_gif(e, p);
        } else if d < self.emotions.len() {
            self.commit_emotion(d);
        }
    }

    fn redraw(&mut self) {
        let page = self.hover.map(|e| self.page(e)).unwrap_or(0);
        let hovered = self.hovered_gif();
        let anim_frame = self
            .anim
            .as_ref()
            .filter(|a| Some(&a.path) == hovered.as_ref())
            .map(|a| &a.frames[a.idx].0);
        let view = build_view(
            &self.emotions,
            self.hover,
            self.gif_hover,
            page,
            self.copy_mode(),
            |p| {
                if Some(p) == hovered.as_deref() && anim_frame.is_some() {
                    anim_frame
                } else {
                    self.thumbs.get(p)
                }
            },
        );
        let result = self
            .renderer
            .draw(&view)
            .and_then(|_| self.renderer.present(self.hwnd, self.origin));
        if let Err(e) = result {
            log::error!("Rendu impossible : {e}");
        }
    }

    // ---- Collage -----------------------------------------------------------

    /// Colle ce qui est visé ; `false` s'il n'y a rien.
    fn commit_current(&mut self) -> bool {
        match (self.hover, self.hovered_gif()) {
            (Some(e), Some(p)) => self.commit_gif(e, p),
            (Some(e), None) => self.commit_emotion(e),
            _ => return false,
        }
        true
    }

    /// Dernier GIF utilisé pour cette émotion, sinon le premier.
    fn commit_emotion(&mut self, e: usize) {
        let emo = &self.emotions[e];
        let recent = self.recent.get(&emo.dir_name);
        let gif = emo
            .gifs
            .iter()
            .find(|p| {
                p.file_name()
                    .is_some_and(|n| Some(n.to_string_lossy().as_ref()) == recent)
            })
            .or(emo.gifs.first())
            .cloned();
        match gif {
            Some(p) => self.commit_gif(e, p),
            None => {
                log::info!("{} : dossier vide, rien à coller.", emo.title());
                self.close();
            }
        }
    }

    fn commit_gif(&mut self, e: usize, path: PathBuf) {
        let emo = &self.emotions[e];
        let file = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        log::info!(
            "GIF choisi : {} {} → {file}",
            emo.emoji.as_deref().unwrap_or(""),
            emo.title()
        );
        let dir = emo.dir_name.clone();
        self.recent.set(&self.root, &dir, &file);
        self.close();
        self.deliver(path);
    }

    /// Colle (zone de texte) ou copie (sinon) ; attend le verdict s'il
    /// n'est pas encore arrivé.
    fn deliver(&mut self, path: PathBuf) {
        match self.focus {
            Focus::Text => {
                std::thread::spawn(move || {
                    if let Err(e) = paste::paste_file(&path) {
                        log::error!("Collage impossible : {e}");
                    }
                });
            }
            Focus::NotText => match paste::copy_file(&path) {
                Ok(()) => self.show_toast(copied_toast()),
                Err(e) => log::error!("Copie impossible : {e}"),
            },
            Focus::Pending => {
                self.pending_commit = Some(path);
                unsafe {
                    SetTimer(Some(self.hwnd), FOCUS_TIMER, COMMIT_WAIT_MS, None);
                }
            }
        }
    }
}
