//! Pastes a GIF into the focused application (method validated by the
//! `paste-spike` prototype): the GIF is put on the clipboard as a file
//! (CF_HDROP), Ctrl+V is simulated, then the clipboard is restored.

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
/// Unassigned key code, used to "mask" Alt and Win: without it, releasing
/// Alt alone activates the menu bar, Win opens Start, and Ctrl+Shift alone
/// can switch the keyboard layout.
const VK_MASK: VIRTUAL_KEY = VIRTUAL_KEY(0xE8);

/// Formats whose handle is not a memory block: they cannot be copied.
const NON_HGLOBAL_FORMATS: &[u32] = &[2, 3, 9, 14, 0x80, 0x82, 0x83, 0x8E];

/// One paste at a time.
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
    // The application reads the clipboard asynchronously in response to
    // Ctrl+V: give it time before restoring.
    thread::sleep(Duration::from_millis(800));
    restore_clipboard(&saved)
}

/// Puts the GIF on the clipboard without pasting: the user will press
/// Ctrl+V. It stays visible in the Win+V history.
pub fn copy_file(file: &Path) -> Result<(), String> {
    let _guard = PASTE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    set_clipboard_file(file, false)
}

/// Replays the trigger mouse button ("passthrough" mode) so the application
/// receives it normally. Our hooks ignore simulated events: no loop.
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

/// Types the mask key (see `VK_MASK`).
pub fn send_mask_key() {
    send(&[key(VK_MASK, false), key(VK_MASK, true)]);
}

/// Releases (logically) the modifiers the user is still holding, so that
/// Ctrl+V does not become Ctrl+Shift+V ("paste as plain text").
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
    Err("could not open the clipboard".into())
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

/// The clipboard must be open; it takes ownership of the block.
unsafe fn put(fmt: u32, bytes: &[u8]) -> Result<(), String> {
    unsafe {
        let hg = GlobalAlloc(GMEM_MOVEABLE, bytes.len().max(1)).map_err(|e| e.to_string())?;
        let ptr = GlobalLock(hg) as *mut u8;
        if ptr.is_null() {
            return Err("GlobalLock failed".into());
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr, bytes.len());
        let _ = GlobalUnlock(hg);
        SetClipboardData(fmt, Some(HANDLE(hg.0)))
            .map(|_| ())
            .map_err(|e| format!("SetClipboardData({fmt}) : {e}"))
    }
}

/// `private`: excluded from the Win+V history and the cloud clipboard
/// (automatic paste, the user's clipboard is restored afterwards).
fn set_clipboard_file(file: &Path, private: bool) -> Result<(), String> {
    // DROPFILES (20 bytes) then the UTF-16 paths, ended by a double 0.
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
                put(no_history, &0u32.to_le_bytes())?; // not in the Win+V history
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
                log::warn!("Clipboard: format {fmt} not restored ({e})");
            }
        }
        let _ = CloseClipboard();
    }
    Ok(())
}
