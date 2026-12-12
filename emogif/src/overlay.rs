//! Wheel window and state machine.
//!
//! The window is transparent, always on top and NEVER takes the focus
//! (WS_EX_NOACTIVATE): the target application keeps its text field active,
//! and the simulated Ctrl+V lands there.
//!
//! Gesture: hold the trigger, point at an emotion (its ring of GIFs shows
//! up), keep moving outwards to point at a GIF, release.
//! - Release on a GIF: pastes that GIF.
//! - Release on an emotion: pastes its last used GIF.
//! - Move back inwards: pick the emotion again.
//! - Mouse wheel: next/previous page of GIFs (8 per page).
//! - Short press without pointing: the wheel stays open, pick with a click;
//!   click in the center, right click or Esc = cancel.
//! - Keys 1 to 8: GIF n of the hovered emotion, otherwise emotion n.
//!
//! Text field: checked on every opening, in parallel (focus.rs). Outside a
//! text field, depending on `outside_text`: the GIF is copied (wheel center
//! turns orange), or the wheel does not open and the button is handed back
//! to the application ("passthrough").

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
                CreateWindowExW, DefWindowProcW, DispatchMessageW, GetCursorPos, GetMessageW, GetSystemMetrics, HICON,
                HWND_TOPMOST, KillTimer, MSG, PostMessageW, PostQuitMessage, RegisterClassW, SM_CXSMICON, SW_HIDE,
                SW_SHOWNOACTIVATE, SW_SHOWNORMAL, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetCursorPos, SetTimer,
                SetWindowPos, ShowWindow, TranslateMessage, WM_LBUTTONUP, WM_RBUTTONUP, WM_SETTINGCHANGE, WM_TIMER,
                WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT,
                WS_POPUP,
            },
        },
    },
    core::{HSTRING, PCWSTR, Result, w},
};

use crate::{
    config::{self, Config, EmotionEntry, MouseButton, OutsideText, Trigger},
    decoder::Decoder,
    focus::FocusProbe,
    hook::{
        self, WM_EMO_ADDED, WM_EMO_CANCEL, WM_EMO_CLICK, WM_EMO_DECODED, WM_EMO_DIGIT, WM_EMO_FOCUS, WM_EMO_MOVE,
        WM_EMO_OPEN, WM_EMO_RELEASE, WM_EMO_TRAY, WM_EMO_WHEEL,
    },
    importer::{self, Source},
    lang::{self, tr},
    library::{self, Emotion},
    media, paste,
    recent::Recent,
    render::{Renderer, Ring, View},
    settings, startup,
    tray::{self, Item, Tray},
    wheel,
};

/// A press shorter than this, without pointing at anything, keeps the wheel open.
const TAP: Duration = Duration::from_millis(300);
const ANIM_TIMER: usize = 1;
const TOAST_TIMER: usize = 2;
const FOCUS_TIMER: usize = 3;
/// Passthrough mode: longest wait for the verdict before opening or handing
/// the button back.
const PROBE_WAIT_MS: u32 = 400;
/// A GIF picked before the verdict waits at most this long, then it is copied.
const COMMIT_WAIT_MS: u32 = 500;
const TOAST_MS: u32 = 1800;
const CONFIG_TIMER: usize = 4;
/// emogif.toml check (just its modification time).
const CONFIG_CHECK_MS: u32 = 2000;

const ID_OPEN_FOLDER: u32 = 1;
const ID_SETTINGS: u32 = 2;
const ID_STARTUP: u32 = 3;
const ID_QUIT: u32 = 4;
const ID_CHECK_UPDATES: u32 = 5;
/// + emotion index.
const ID_ADD_TO: u32 = 100;

/// Result of a GIF import: (emotion, file) or an error message.
type Added = std::result::Result<(String, String), String>;

#[derive(PartialEq, Eq, Clone, Copy, Debug)]
enum State {
    Closed,
    /// Passthrough mode: trigger down, waiting for the verdict before showing
    /// anything.
    Probing {
        released: bool,
    },
    Held,
    Sticky,
    /// No text field: the button was handed back to the application.
    Passthrough,
}

#[derive(PartialEq, Eq, Clone, Copy, Debug)]
enum Focus {
    Pending,
    Text,
    NotText,
}

/// Animation of the hovered GIF.
struct Anim {
    path: PathBuf,
    frames: Vec<(ID2D1Bitmap, u32)>,
    idx: usize,
}

struct App {
    hwnd: HWND,
    tray: Tray,
    root: PathBuf,
    /// Folder opened by "Open the GIF folder".
    library: PathBuf,
    /// Emotions listed in emogif.toml.
    entries: Vec<EmotionEntry>,
    trigger_text: String,
    config_mtime: Option<SystemTime>,
    /// Clipboard content when the menu was opened.
    menu_source: Option<Source>,
    added: Arc<Mutex<Vec<Added>>>,
    keyboard_trigger: bool,
    trigger_button: Option<MouseButton>,
    outside: OutsideText,
    probe: FocusProbe,
    focus_gen: usize,
    focus: Focus,
    /// GIF picked before the "text field" verdict is known.
    pending_commit: Option<PathBuf>,
    emotions: Vec<Emotion>,
    /// Emotion images, by path (None: unreadable).
    icons: HashMap<PathBuf, Option<ID2D1Bitmap>>,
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
    /// Hovered emotion (or the active one while pointing at its GIFs).
    hover: Option<usize>,
    /// GIF pointed at in the current page of `hover`.
    gif_hover: Option<usize>,
    pages: HashMap<usize, usize>,
    cursor_before: POINT,
    opened_at: Instant,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

pub fn run(root: PathBuf, cfg: Config) -> Result<()> {
    let library = cfg.library_dir(&root);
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
        let icon = tray_icon(&renderer)?;
        let tray = Tray::new(hinst, icon, Some(tray_wndproc))?;
        let mut app = App {
            hwnd,
            tray,
            config_mtime: config_mtime(&root),
            trigger_text: cfg.trigger_text.clone(),
            menu_source: None,
            added: Arc::new(Mutex::new(Vec::new())),
            emotions: library::load(&cfg.emotions, &root),
            entries: cfg.emotions,
            icons: HashMap::new(),
            recent: Recent::load(&root),
            root,
            library,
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
        // Images prepared at startup: the first opening is smooth.
        app.load_icons();
        app.prefetch_thumbs();
        APP.with(|a| *a.borrow_mut() = Some(app));

        hook::OVERLAY.store(hwnd.0 as isize, SeqCst);
        if let Err(e) = hook::start(trigger) {
            // Without hooks the wheel would never open: stop, and the caller
            // tells the user.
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
            // Tab, Enter and Esc in the Settings window.
            if settings::is_dialog_message(&msg) {
                continue;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    Ok(())
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if (WM_EMO_OPEN..=WM_EMO_FOCUS).contains(&msg) || msg == WM_TIMER {
        // try_borrow: while state is already borrowed (re-entrant call from a
        // modal loop), these messages are ignored.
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

/// Messages of the notification area icon.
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
            // The menu is a modal loop: do not keep the state borrowed during it.
            let mut items = Vec::new();
            with_app(&mut |app| items = app.menu_items());
            match Tray::menu_at(hwnd, &items) {
                // A window of its own, which must not run while the state is
                // borrowed.
                Some(ID_SETTINGS) => {
                    let mut root = None;
                    with_app(&mut |app| root = Some(app.root.clone()));
                    if let Some(root) = root {
                        settings::open(&root, settings_saved);
                    }
                }
                Some(id) => with_app(&mut |app| app.on_menu(id)),
                None => {}
            }
            LRESULT(0)
        }
        WM_EMO_ADDED => {
            with_app(&mut |app| app.on_added());
            LRESULT(0)
        }
        // A dialog box (modal loop): the state is not borrowed.
        hook::WM_EMO_UPDATE => {
            crate::update::show_result(hwnd);
            LRESULT(0)
        }
        WM_SETTINGCHANGE
            if lp.0 != 0
                && unsafe { PCWSTR(lp.0 as *const u16).to_string() }.is_ok_and(|s| s == "ImmersiveColorSet") =>
        {
            with_app(&mut |app| app.on_theme_changed());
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

/// The Settings window saved emogif.toml: apply it right away.
fn settings_saved() {
    APP.with(|a| {
        if let Ok(mut app) = a.try_borrow_mut()
            && let Some(app) = app.as_mut()
        {
            app.reload_config(false);
        }
    });
}

/// Notification area icon: a white badge on a dark taskbar, a black one on a
/// light taskbar.
fn tray_icon(renderer: &Renderer) -> Result<HICON> {
    let px = unsafe { GetSystemMetrics(SM_CXSMICON) }.max(16);
    renderer.make_icon(px, tray::taskbar_is_light())
}

fn config_mtime(root: &Path) -> Option<SystemTime> {
    std::fs::metadata(root.join("emogif.toml"))
        .and_then(|m| m.modified())
        .ok()
}

/// Message shown when the GIF is copied instead of pasted.
pub fn copied_toast() -> &'static str {
    tr("📋  GIF copied — Ctrl+V to paste", "📋  GIF copié — Ctrl+V pour coller")
}

/// Center text and ring from the selection state. Shared with the
/// `--snapshot` mode.
pub fn build_view<'a>(
    emotions: &'a [Emotion],
    hover: Option<usize>,
    gif_hover: Option<usize>,
    page: usize,
    copy_mode: bool,
    thumb: impl Fn(&Path) -> Option<&'a ID2D1Bitmap>,
    icon: impl Fn(&Path) -> Option<&'a ID2D1Bitmap>,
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
        icons: emotions.iter().map(|e| e.image.as_deref().and_then(&icon)).collect(),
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
            (WM_EMO_OPEN, State::Sticky) => self.close(), // second press = close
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

    // ---- Decoding ----------------------------------------------------------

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

    /// Starts (or stops) the animation of the hovered GIF.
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
                        log::warn!("Unreadable GIF {}: {e}", d.path.display());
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

    // ---- Tray icon and menu ------------------------------------------------

    fn menu_items(&mut self) -> Vec<Item> {
        self.reload_emotions();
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
            action(tr("Settings…", "Paramètres…"), ID_SETTINGS),
            Item::Action {
                text: tr("Start with Windows", "Lancer au démarrage de Windows").into(),
                id: ID_STARTUP,
                checked: startup::is_enabled(),
                enabled: true,
            },
            action(tr("Check for updates", "Rechercher des mises à jour"), ID_CHECK_UPDATES),
            Item::Separator,
            action(tr("Quit Emogif", "Quitter Emogif"), ID_QUIT),
        ]
    }

    /// Windows switched between light and dark mode: redraw the icon.
    fn on_theme_changed(&mut self) {
        match tray_icon(&self.renderer) {
            Ok(icon) => self.tray.set_icon(icon),
            Err(e) => log::warn!("Tray icon not redrawn: {e}"),
        }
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
            ID_OPEN_FOLDER => open(&HSTRING::from(self.library.as_os_str()), None),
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
            ID_CHECK_UPDATES => crate::update::check_in_background(self.tray.hwnd, hook::WM_EMO_UPDATE),
            ID_QUIT => {
                self.tray.remove();
                unsafe { PostQuitMessage(0) };
            }
            id if id >= ID_ADD_TO => self.add_gif((id - ID_ADD_TO) as usize),
            _ => {}
        }
    }

    /// Adds the copied GIF to emotion `e`, in the background (download).
    fn add_gif(&mut self, e: usize) {
        let (Some(src), Some(emo)) = (self.menu_source.clone(), self.emotions.get(e)) else {
            return;
        };
        let dir = emo.folder.clone();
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
                    log::info!("GIF added: {emotion} ← {file}");
                    self.tray
                        .notify(tr("GIF added", "GIF ajouté"), &format!("{file} → {emotion}"), false);
                }
                Err(e) => {
                    log::warn!("GIF not added: {e}");
                    self.tray.notify(tr("GIF not added", "GIF non ajouté"), &e, true);
                }
            }
        }
        self.reload_emotions();
        self.prefetch_thumbs();
    }

    /// Rereads the GIFs of the emotions, and the images not read yet.
    fn reload_emotions(&mut self) {
        self.emotions = library::load(&self.entries, &self.root);
        self.load_icons();
    }

    fn load_icons(&mut self) {
        let missing: Vec<PathBuf> = self
            .emotions
            .iter()
            .filter_map(|e| e.image.clone())
            .filter(|p| !self.icons.contains_key(p))
            .collect();
        for path in missing {
            let bitmap = media::load_image(&path, media::ICON_SIDE)
                .and_then(|f| self.renderer.bitmap(&f).map_err(|e| e.message()))
                .inspect_err(|e| log::warn!("Unreadable emotion image {}: {e}", path.display()))
                .ok();
            self.icons.insert(path, bitmap);
        }
    }

    /// emogif.toml changed (edited by hand): reload it, trigger included.
    fn check_config(&mut self) {
        if config_mtime(&self.root) != self.config_mtime {
            self.reload_config(true);
        }
    }

    /// Applies emogif.toml; `notify`: say so (it was not changed by the
    /// Settings window).
    fn reload_config(&mut self, notify: bool) {
        self.config_mtime = config_mtime(&self.root);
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
        self.library = cfg.library_dir(&self.root);
        lang::set(cfg.language);
        hook::set_trigger(cfg.trigger);
        // Images read again: one may have been replaced by another file.
        self.entries = cfg.emotions;
        self.icons.clear();
        self.reload_emotions();
        self.prefetch_thumbs();
        log::info!(
            "Settings reloaded: {} · outside text fields: {:?} · {} emotions",
            cfg.trigger_text,
            cfg.outside_text,
            self.emotions.len()
        );
        if !notify {
            return;
        }
        self.tray.notify(
            tr("Settings reloaded", "Configuration rechargée"),
            &tr(
                format!("Shortcut: {}", cfg.trigger_text),
                format!("Raccourci : {}", cfg.trigger_text),
            ),
            false,
        );
    }

    // ---- Text field --------------------------------------------------------

    /// Trigger down: start the detection and open the wheel right away
    /// (except in passthrough mode, which needs the verdict first).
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
            // Too slow (busy application?): play safe, do not paste.
            log::info!("Text field: no answer in time");
            self.focus_gen += 1; // the late verdict will be ignored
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
                // Passthrough: the application gets the button as if nothing happened.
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
            log::error!("Rendering failed: {e}");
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

    // ---- Open / close ------------------------------------------------------

    fn open(&mut self) {
        // Reread the folders on every opening: an added GIF shows up right
        // away, without restarting.
        self.reload_emotions();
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
                log::error!("Rendering failed: {e}");
                return;
            }

            // Wheel centered on the mouse, but fully on screen.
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
            // Pointing starts from the wheel center; the mouse is put back
            // where it was on close.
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
        self.request_anim(); // stops the animation
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
            let _ = SetCursorPos(self.cursor_before.x, self.cursor_before.y);
        }
    }

    // ---- Selection ---------------------------------------------------------

    fn update_hover(&mut self, x: i32, y: i32) {
        let dx = (x - self.center.x) as f32 / self.scale;
        let dy = (y - self.center.y) as f32 / self.scale;
        let n = self.emotions.len();
        let (mut hover, mut gif) = (self.hover, None);
        match self.hover {
            // Beyond the wheel, the pointer selects a GIF of the active emotion.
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
            |p| self.icons.get(p).and_then(Option::as_ref),
        );
        let result = self
            .renderer
            .draw(&view)
            .and_then(|_| self.renderer.present(self.hwnd, self.origin));
        if let Err(e) = result {
            log::error!("Rendering failed: {e}");
        }
    }

    // ---- Paste -------------------------------------------------------------

    /// Pastes what is pointed at; `false` if nothing is.
    fn commit_current(&mut self) -> bool {
        match (self.hover, self.hovered_gif()) {
            (Some(e), Some(p)) => self.commit_gif(e, p),
            (Some(e), None) => self.commit_emotion(e),
            _ => return false,
        }
        true
    }

    /// Last GIF used for this emotion, otherwise the first one.
    fn commit_emotion(&mut self, e: usize) {
        let emo = &self.emotions[e];
        // Before the Settings window, the key was the folder name.
        let recent = self.recent.get(&emo.key()).or_else(|| {
            emo.folder
                .file_name()
                .and_then(|n| self.recent.get(&n.to_string_lossy()))
        });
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
                log::info!("{}: empty folder, nothing to paste.", emo.title());
                self.close();
            }
        }
    }

    fn commit_gif(&mut self, e: usize, path: PathBuf) {
        let emo = &self.emotions[e];
        let file = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        log::info!(
            "GIF picked: {} {} → {file}",
            emo.emoji.as_deref().unwrap_or(""),
            emo.title()
        );
        let key = emo.key();
        self.recent.set(&self.root, &key, &file);
        self.close();
        self.deliver(path);
    }

    /// Pastes (text field) or copies (otherwise); waits for the verdict if it
    /// has not arrived yet.
    fn deliver(&mut self, path: PathBuf) {
        match self.focus {
            Focus::Text => {
                std::thread::spawn(move || {
                    if let Err(e) = paste::paste_file(&path) {
                        log::error!("Paste failed: {e}");
                    }
                });
            }
            Focus::NotText => match paste::copy_file(&path) {
                Ok(()) => self.show_toast(copied_toast()),
                Err(e) => log::error!("Copy failed: {e}"),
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
