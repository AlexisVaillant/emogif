//! Interception globale du clavier et de la souris (hooks bas niveau).
//!
//! Les callbacks tournent sur un thread dédié et doivent répondre en quelques
//! millisecondes, sinon Windows ralentit toute la saisie puis retire le hook.
//! Ils ne font donc que décider « avaler ou laisser passer » et poster un
//! message à la fenêtre de la roue, qui fait le vrai travail.

use std::sync::{
    RwLock,
    atomic::{AtomicBool, AtomicIsize, Ordering::SeqCst},
    mpsc,
};

use windows::Win32::{
    Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM},
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        Input::KeyboardAndMouse::{
            GetAsyncKeyState, VIRTUAL_KEY, VK_CONTROL, VK_ESCAPE, VK_LWIN, VK_MENU, VK_RWIN,
            VK_SHIFT,
        },
        WindowsAndMessaging::{
            CallNextHookEx, DispatchMessageW, GetMessageW, KBDLLHOOKSTRUCT, LLKHF_INJECTED,
            LLMHF_INJECTED, MSG, MSLLHOOKSTRUCT, PostMessageW, SetWindowsHookExW,
            UnhookWindowsHookEx, WH_KEYBOARD_LL,
            WH_MOUSE_LL, WM_APP, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN,
            WM_MBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SYSKEYDOWN,
            WM_XBUTTONDOWN, WM_XBUTTONUP,
        },
    },
};

use crate::{
    config::{KeyTrigger, MouseButton, Trigger},
    lang::tr,
};

pub const WM_EMO_OPEN: u32 = WM_APP + 1;
pub const WM_EMO_RELEASE: u32 = WM_APP + 2;
pub const WM_EMO_MOVE: u32 = WM_APP + 3;
pub const WM_EMO_CLICK: u32 = WM_APP + 4;
pub const WM_EMO_CANCEL: u32 = WM_APP + 5;
pub const WM_EMO_DIGIT: u32 = WM_APP + 6;
pub const WM_EMO_DECODED: u32 = WM_APP + 7;
pub const WM_EMO_WHEEL: u32 = WM_APP + 8;
pub const WM_EMO_FOCUS: u32 = WM_APP + 9;
/// Clic sur l'icône de la zone de notification.
pub const WM_EMO_TRAY: u32 = WM_APP + 10;
/// Fin d'un ajout de GIF (téléchargement terminé).
pub const WM_EMO_ADDED: u32 = WM_APP + 11;

/// Fenêtre de la roue, destinataire des messages.
pub static OVERLAY: AtomicIsize = AtomicIsize::new(0);
/// La roue est affichée : on capture clics, Échap et chiffres.
pub static OPEN: AtomicBool = AtomicBool::new(false);

/// Rechargeable à chaud quand emogif.toml change.
static TRIGGER: RwLock<Option<Trigger>> = RwLock::new(None);
/// La touche/le bouton déclencheur est enfoncé (on avale répétitions et relâché).
static HELD: AtomicBool = AtomicBool::new(false);
static SWALLOW_LUP: AtomicBool = AtomicBool::new(false);
static SWALLOW_RUP: AtomicBool = AtomicBool::new(false);

pub fn set_trigger(trigger: Trigger) {
    *TRIGGER.write().unwrap_or_else(|e| e.into_inner()) = Some(trigger);
    HELD.store(false, SeqCst);
}

fn trigger() -> Option<Trigger> {
    TRIGGER.read().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Installe les hooks sur leur thread et attend le résultat : sans eux, la
/// roue ne peut pas s'ouvrir, l'appelant doit le dire à l'utilisateur.
pub fn start(trigger: Trigger) -> Result<(), String> {
    set_trigger(trigger);
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("emogif-hooks".into())
        .spawn(move || {
            let installed = install();
            let ok = installed.is_ok();
            let _ = tx.send(installed);
            if ok {
                // Les hooks sont appelés depuis la boucle de messages de
                // leur thread.
                let mut msg = MSG::default();
                unsafe {
                    while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                        DispatchMessageW(&msg);
                    }
                }
            }
        })
        .map_err(|e| e.to_string())?;
    rx.recv().map_err(|e| e.to_string())?.map_err(|e| {
        tr(
            format!("could not intercept the keyboard and mouse ({})", e.message()),
            format!("impossible d'intercepter le clavier et la souris ({})", e.message()),
        )
    })
}

fn install() -> windows::core::Result<()> {
    unsafe {
        let hinst = HINSTANCE(GetModuleHandleW(None)?.0);
        let kb = SetWindowsHookExW(WH_KEYBOARD_LL, Some(kb_proc), Some(hinst), 0)?;
        if let Err(e) = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_proc), Some(hinst), 0) {
            let _ = UnhookWindowsHookEx(kb);
            return Err(e);
        }
    }
    Ok(())
}

fn post(msg: u32, w: usize, l: isize) {
    let h = OVERLAY.load(SeqCst);
    if h != 0 {
        unsafe {
            let _ = PostMessageW(Some(HWND(h as *mut _)), msg, WPARAM(w), LPARAM(l));
        }
    }
}

fn is_down(vk: VIRTUAL_KEY) -> bool {
    unsafe { GetAsyncKeyState(vk.0 as i32) < 0 }
}

/// Les modificateurs enfoncés sont exactement ceux du raccourci (sinon
/// AltGr = Ctrl+Alt ou d'autres combinaisons déclencheraient la roue).
fn mods_match(t: &KeyTrigger) -> bool {
    is_down(VK_CONTROL) == t.ctrl
        && is_down(VK_SHIFT) == t.shift
        && is_down(VK_MENU) == t.alt
        && (is_down(VK_LWIN) || is_down(VK_RWIN)) == t.win
}

unsafe extern "system" fn kb_proc(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code >= 0 {
        let k = unsafe { &*(lp.0 as *const KBDLLHOOKSTRUCT) };
        // Nos propres frappes simulées (Ctrl+V, touche de masquage) passent.
        if k.flags.0 & LLKHF_INJECTED.0 == 0 && on_key(k.vkCode, wp.0 as u32) {
            return LRESULT(1);
        }
    }
    unsafe { CallNextHookEx(None, code, wp, lp) }
}

/// Renvoie `true` pour avaler l'événement.
fn on_key(vk: u32, msg: u32) -> bool {
    let down = msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN;
    if let Some(Trigger::Key(t)) = trigger()
        && vk == t.vk
    {
        if down {
            if HELD.load(SeqCst) {
                return true; // répétition automatique
            }
            if mods_match(&t) {
                HELD.store(true, SeqCst);
                post(WM_EMO_OPEN, 0, 0);
                return true;
            }
        } else if HELD.swap(false, SeqCst) {
            post(WM_EMO_RELEASE, 0, 0);
            return true;
        }
    }
    if down && OPEN.load(SeqCst) {
        if vk == VK_ESCAPE.0 as u32 {
            post(WM_EMO_CANCEL, 0, 0);
            return true;
        }
        let digit = match vk {
            0x31..=0x39 => Some(vk - 0x31), // 1..9
            0x61..=0x69 => Some(vk - 0x61), // pavé numérique 1..9
            _ => None,
        };
        if let Some(d) = digit {
            post(WM_EMO_DIGIT, d as usize, 0);
            return true;
        }
    }
    false
}

unsafe extern "system" fn mouse_proc(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code >= 0 {
        let m = unsafe { &*(lp.0 as *const MSLLHOOKSTRUCT) };
        if m.flags & LLMHF_INJECTED == 0 && on_mouse(wp.0 as u32, m) {
            return LRESULT(1);
        }
    }
    unsafe { CallNextHookEx(None, code, wp, lp) }
}

fn on_mouse(msg: u32, m: &MSLLHOOKSTRUCT) -> bool {
    let button = match msg {
        WM_XBUTTONDOWN | WM_XBUTTONUP => Some(if (m.mouseData >> 16) & 0xFFFF == 1 {
            MouseButton::X1
        } else {
            MouseButton::X2
        }),
        WM_MBUTTONDOWN | WM_MBUTTONUP => Some(MouseButton::Middle),
        _ => None,
    };
    if let (Some(b), Some(Trigger::Mouse(tb))) = (button, trigger())
        && b == tb
    {
        if msg == WM_XBUTTONDOWN || msg == WM_MBUTTONDOWN {
            if !HELD.swap(true, SeqCst) {
                post(WM_EMO_OPEN, 0, 0);
            }
        } else if HELD.swap(false, SeqCst) {
            post(WM_EMO_RELEASE, 0, 0);
        }
        return true;
    }

    let open = OPEN.load(SeqCst);
    match msg {
        WM_MOUSEMOVE if open => {
            post(WM_EMO_MOVE, m.pt.x as isize as usize, m.pt.y as isize);
            false
        }
        WM_LBUTTONDOWN if open => {
            SWALLOW_LUP.store(true, SeqCst);
            post(WM_EMO_CLICK, 0, 0);
            true
        }
        WM_RBUTTONDOWN if open => {
            SWALLOW_RUP.store(true, SeqCst);
            post(WM_EMO_CANCEL, 0, 0);
            true
        }
        WM_MOUSEWHEEL if open => {
            // Molette vers le bas = page suivante.
            let delta = (m.mouseData >> 16) as u16 as i16;
            post(WM_EMO_WHEEL, 0, if delta < 0 { 1 } else { -1 });
            true
        }
        WM_LBUTTONUP => SWALLOW_LUP.swap(false, SeqCst),
        WM_RBUTTONUP => SWALLOW_RUP.swap(false, SeqCst),
        _ => false,
    }
}
