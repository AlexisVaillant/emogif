//! Collage d'un GIF dans l'application qui a le focus (méthode validée par le
//! prototype `paste-spike`) : le GIF est mis dans le presse-papier comme
//! fichier (CF_HDROP), on simule Ctrl+V, puis on restaure le presse-papier.

use std::{path::Path, sync::Mutex, thread, time::Duration};

use windows::{
    Win32::{
        Foundation::{HANDLE, HGLOBAL},
        System::{
            DataExchange::{
                CloseClipboard, EmptyClipboard, EnumClipboardFormats, GetClipboardData, OpenClipboard,
                RegisterClipboardFormatW, SetClipboardData,
            },
            Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock},
        },
        UI::Input::KeyboardAndMouse::{
            GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBD_EVENT_FLAGS, KEYBDINPUT,
            KEYEVENTF_KEYUP, MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP,
            MOUSEINPUT, SendInput, VIRTUAL_KEY, VK_CONTROL, VK_LCONTROL, VK_LMENU, VK_LSHIFT, VK_LWIN, VK_RCONTROL,
            VK_RMENU, VK_RSHIFT, VK_RWIN, VK_V,
        },
    },
    core::{HSTRING, PCWSTR},
};

use crate::config::MouseButton;

const CF_HDROP: u32 = 15;
const XBUTTON1: u16 = 1;
const XBUTTON2: u16 = 2;
/// Code de touche non attribué, utilisé pour « masquer » Alt et Win : sans
/// lui, relâcher Alt seul active la barre de menus, Win ouvre Démarrer, et
/// Ctrl+Maj seuls peuvent changer la disposition du clavier.
const VK_MASK: VIRTUAL_KEY = VIRTUAL_KEY(0xE8);

/// Formats dont le handle n'est pas un bloc mémoire : non copiables.
const NON_HGLOBAL_FORMATS: &[u32] = &[2, 3, 9, 14, 0x80, 0x82, 0x83, 0x8E];

/// Un seul collage à la fois.
static PASTE_LOCK: Mutex<()> = Mutex::new(());

pub fn paste_file(file: &Path) -> Result<(), String> {
    let _guard = PASTE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let saved = save_clipboard()?;
    set_clipboard_file(file, true)?;
    release_modifiers();
    send(&[
        key(VK_CONTROL, false),
        key(VK_V, false),
        key(VK_V, true),
        key(VK_CONTROL, true),
    ]);
    // L'application lit le presse-papier en réponse au Ctrl+V, de façon
    // asynchrone : on lui laisse le temps avant de restaurer.
    thread::sleep(Duration::from_millis(800));
    restore_clipboard(&saved)
}

/// Met le GIF dans le presse-papier, sans coller : l'utilisateur fera
/// Ctrl+V lui-même. Il reste visible dans l'historique Win+V.
pub fn copy_file(file: &Path) -> Result<(), String> {
    let _guard = PASTE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    set_clipboard_file(file, false)
}

/// Rejoue le bouton de souris déclencheur (mode « passthrough ») pour que
/// l'application le reçoive normalement. Nos hooks ignorent les événements
/// simulés : pas de boucle.
pub fn send_mouse_button(button: MouseButton, down: bool) {
    let (flags, data) = match (button, down) {
        (MouseButton::X1, true) => (MOUSEEVENTF_XDOWN, XBUTTON1),
        (MouseButton::X1, false) => (MOUSEEVENTF_XUP, XBUTTON1),
        (MouseButton::X2, true) => (MOUSEEVENTF_XDOWN, XBUTTON2),
        (MouseButton::X2, false) => (MOUSEEVENTF_XUP, XBUTTON2),
        (MouseButton::Middle, true) => (MOUSEEVENTF_MIDDLEDOWN, 0),
        (MouseButton::Middle, false) => (MOUSEEVENTF_MIDDLEUP, 0),
    };
    let input = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx: 0,
                dy: 0,
                mouseData: data as u32,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    send(&[input]);
}

/// Tape la touche de masquage (voir `VK_MASK`).
pub fn send_mask_key() {
    send(&[key(VK_MASK, false), key(VK_MASK, true)]);
}

/// Relâche (logiquement) les modificateurs encore tenus par l'utilisateur,
/// pour que Ctrl+V ne devienne pas Ctrl+Maj+V (« coller sans mise en forme »).
fn release_modifiers() {
    let mods = [
        VK_LSHIFT,
        VK_RSHIFT,
        VK_LCONTROL,
        VK_RCONTROL,
        VK_LMENU,
        VK_RMENU,
        VK_LWIN,
        VK_RWIN,
    ];
    let held: Vec<VIRTUAL_KEY> = mods
        .into_iter()
        .filter(|v| unsafe { GetAsyncKeyState(v.0 as i32) } < 0)
        .collect();
    if held.is_empty() {
        return;
    }
    let mut inputs = Vec::new();
    if held.iter().any(|v| [VK_LMENU, VK_RMENU, VK_LWIN, VK_RWIN].contains(v)) {
        inputs.extend([key(VK_MASK, false), key(VK_MASK, true)]);
    }
    inputs.extend(held.into_iter().map(|v| key(v, true)));
    send(&inputs);
}

fn key(vk: VIRTUAL_KEY, up: bool) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: 0,
                dwFlags: if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) },
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn send(inputs: &[INPUT]) {
    unsafe {
        SendInput(inputs, size_of::<INPUT>() as i32);
    }
}

pub fn open_clipboard() -> Result<(), String> {
    for _ in 0..20 {
        if unsafe { OpenClipboard(None) }.is_ok() {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(25));
    }
    Err("impossible d'ouvrir le presse-papier".into())
}

fn register_format(name: &str) -> u32 {
    unsafe { RegisterClipboardFormatW(PCWSTR(HSTRING::from(name).as_ptr())) }
}

fn save_clipboard() -> Result<Vec<(u32, Vec<u8>)>, String> {
    open_clipboard()?;
    let mut saved = Vec::new();
    unsafe {
        let mut fmt = 0;
        loop {
            fmt = EnumClipboardFormats(fmt);
            if fmt == 0 {
                break;
            }
            if NON_HGLOBAL_FORMATS.contains(&fmt) {
                continue;
            }
            let Ok(h) = GetClipboardData(fmt) else { continue };
            let hg = HGLOBAL(h.0);
            let size = GlobalSize(hg);
            let ptr = GlobalLock(hg) as *const u8;
            if ptr.is_null() {
                continue;
            }
            saved.push((fmt, std::slice::from_raw_parts(ptr, size).to_vec()));
            let _ = GlobalUnlock(hg);
        }
        let _ = CloseClipboard();
    }
    Ok(saved)
}

/// Le presse-papier doit être ouvert ; il devient propriétaire du bloc.
unsafe fn put(fmt: u32, bytes: &[u8]) -> Result<(), String> {
    unsafe {
        let hg = GlobalAlloc(GMEM_MOVEABLE, bytes.len().max(1)).map_err(|e| e.to_string())?;
        let ptr = GlobalLock(hg) as *mut u8;
        if ptr.is_null() {
            return Err("GlobalLock a échoué".into());
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr, bytes.len());
        let _ = GlobalUnlock(hg);
        SetClipboardData(fmt, Some(HANDLE(hg.0)))
            .map(|_| ())
            .map_err(|e| format!("SetClipboardData({fmt}) : {e}"))
    }
}

/// `private` : exclu de l'historique Win+V et du presse-papier cloud (collage
/// automatique, le presse-papier de l'utilisateur est ensuite restauré).
fn set_clipboard_file(file: &Path, private: bool) -> Result<(), String> {
    // DROPFILES (20 octets) puis les chemins UTF-16, terminés par un double 0.
    let mut data = Vec::new();
    for v in [20i32, 0, 0, 0, 1] {
        // pFiles, pt.x, pt.y, fNC, fWide
        data.extend_from_slice(&v.to_le_bytes());
    }
    for u in file.as_os_str().to_string_lossy().encode_utf16().chain([0, 0]) {
        data.extend_from_slice(&u.to_le_bytes());
    }
    let drop_effect = register_format("Preferred DropEffect");
    let no_history = register_format("CanIncludeInClipboardHistory");
    let no_cloud = register_format("CanUploadToCloudClipboard");

    open_clipboard()?;
    let result = unsafe {
        let _ = EmptyClipboard();
        (|| {
            put(CF_HDROP, &data)?;
            put(drop_effect, &1u32.to_le_bytes())?; // DROPEFFECT_COPY
            if private {
                put(no_history, &0u32.to_le_bytes())?; // hors historique Win+V
                put(no_cloud, &0u32.to_le_bytes())?;
            }
            Ok(())
        })()
    };
    unsafe {
        let _ = CloseClipboard();
    }
    result
}

fn restore_clipboard(saved: &[(u32, Vec<u8>)]) -> Result<(), String> {
    open_clipboard()?;
    unsafe {
        let _ = EmptyClipboard();
        for (fmt, bytes) in saved {
            if let Err(e) = put(*fmt, bytes) {
                log::warn!("Presse-papier : format {fmt} non restauré ({e})");
            }
        }
        let _ = CloseClipboard();
    }
    Ok(())
}
