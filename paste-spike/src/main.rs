//! Emogif — paste prototype.
//!
//! Validates the core of the product: pasting an *animated* GIF into the
//! focused application (Discord, Slack, Teams, browser...).
//!
//! Method: the GIF is put on the clipboard as a *file* (CF_HDROP), exactly
//! like Ctrl+C in File Explorer, then Ctrl+V is simulated. The user's
//! clipboard is saved before and restored after.
//!
//! Usage: paste_spike <file.gif> [--delay <seconds>] [--keep] [--dry]
//!   --delay  time left to click into the target text field (default 3 s)
//!   --keep   do not restore the clipboard (to try a manual Ctrl+V)
//!   --dry    do not send Ctrl+V (clipboard only test)

use std::{ffi::c_void, path::PathBuf, thread, time::Duration};

use windows::{
    Win32::{
        Foundation::{HANDLE, HGLOBAL},
        System::{
            DataExchange::{
                CloseClipboard, EmptyClipboard, EnumClipboardFormats, GetClipboardData,
                OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
            },
            Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock},
        },
        UI::{
            Input::KeyboardAndMouse::{
                INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_KEYUP,
                SendInput, VIRTUAL_KEY, VK_CONTROL, VK_V,
            },
            WindowsAndMessaging::{GetForegroundWindow, GetWindowTextW},
        },
    },
    core::{HSTRING, PCWSTR},
};

const CF_HDROP: u32 = 15;

/// Formats whose handle is not a memory block (GDI, etc.): they cannot be
/// copied generically, so they are skipped (Windows synthesizes CF_BITMAP
/// from CF_DIB anyway).
const NON_HGLOBAL_FORMATS: &[u32] = &[
    2,    // CF_BITMAP
    3,    // CF_METAFILEPICT
    9,    // CF_PALETTE
    14,   // CF_ENHMETAFILE
    0x80, // CF_OWNERDISPLAY
    0x82, // CF_DSPBITMAP
    0x83, // CF_DSPMETAFILEPICT
    0x8E, // CF_DSPENHMETAFILE
];

fn main() {
    if let Err(e) = run() {
        eprintln!("Error: {e}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let mut args = std::env::args().skip(1);
    let mut file: Option<PathBuf> = None;
    let mut delay = 3u64;
    let mut keep = false;
    let mut dry = false;
    while let Some(a) = args.next() {
        match a.as_str() {
            "--delay" => {
                delay = args
                    .next()
                    .and_then(|v| v.parse().ok())
                    .ok_or("--delay expects a number of seconds")?
            }
            "--keep" => keep = true,
            "--dry" => dry = true,
            _ => file = Some(PathBuf::from(a)),
        }
    }
    let file = file.ok_or("usage: paste_spike <file.gif> [--delay N] [--keep] [--dry]")?;
    // `absolute` rather than `canonicalize`: the latter adds the \\?\ prefix,
    // which many applications do not understand.
    let file = std::path::absolute(&file).map_err(|e| e.to_string())?;
    if !file.is_file() {
        return Err(format!("file not found: {}", file.display()));
    }

    println!("Click into the target text field... pasting in {delay} s");
    for s in (1..=delay).rev() {
        println!("  {s}");
        thread::sleep(Duration::from_secs(1));
    }
    println!("Target window: \"{}\"", foreground_title());

    let saved = save_clipboard()?;
    println!("Clipboard saved ({} formats)", saved.len());

    set_clipboard_file(&file)?;
    if dry {
        println!("--dry: GIF put on the clipboard, no Ctrl+V.");
    } else {
        send_ctrl_v();
        println!("Ctrl+V sent: {}", file.display());
    }

    if keep {
        println!("--keep: the GIF stays on the clipboard.");
        return Ok(());
    }
    // The application reads the clipboard asynchronously in response to
    // Ctrl+V: give it time before restoring.
    thread::sleep(Duration::from_millis(800));
    restore_clipboard(&saved)?;
    println!("Clipboard restored.");
    Ok(())
}

fn foreground_title() -> String {
    unsafe {
        let hwnd = GetForegroundWindow();
        let mut buf = [0u16; 256];
        let n = GetWindowTextW(hwnd, &mut buf);
        String::from_utf16_lossy(&buf[..n.max(0) as usize])
    }
}

/// Opens the clipboard, retrying: another application may hold it open
/// briefly.
fn open_clipboard() -> Result<(), String> {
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

/// Copies `bytes` into a global memory block and hands it to the clipboard
/// (which takes ownership). The clipboard must be open.
unsafe fn put(fmt: u32, bytes: &[u8]) -> Result<(), String> {
    unsafe {
        let hg = GlobalAlloc(GMEM_MOVEABLE, bytes.len().max(1)).map_err(|e| e.to_string())?;
        let ptr = GlobalLock(hg) as *mut u8;
        if ptr.is_null() {
            return Err("GlobalLock failed".into());
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr, bytes.len());
        let _ = GlobalUnlock(hg);
        SetClipboardData(fmt, Some(HANDLE(hg.0 as *mut c_void)))
            .map(|_| ())
            .map_err(|e| format!("SetClipboardData({fmt}) : {e}"))
    }
}

fn set_clipboard_file(file: &std::path::Path) -> Result<(), String> {
    // DROPFILES structure (20 bytes) followed by the list of UTF-16 paths,
    // each ended by a 0, the list ended by an extra 0.
    let mut data = Vec::new();
    data.extend_from_slice(&20u32.to_le_bytes()); // pFiles: offset of the list
    data.extend_from_slice(&0i32.to_le_bytes()); // pt.x
    data.extend_from_slice(&0i32.to_le_bytes()); // pt.y
    data.extend_from_slice(&0i32.to_le_bytes()); // fNC
    data.extend_from_slice(&1i32.to_le_bytes()); // fWide: UTF-16 paths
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
            // Keep it out of the Win+V history and the cloud clipboard.
            put(no_history, &0u32.to_le_bytes())?;
            put(no_cloud, &0u32.to_le_bytes())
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
                eprintln!("  (format {fmt} not restored: {e})");
            }
        }
        let _ = CloseClipboard();
    }
    Ok(())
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

fn send_ctrl_v() {
    let inputs = [
        key(VK_CONTROL, false),
        key(VK_V, false),
        key(VK_V, true),
        key(VK_CONTROL, true),
    ];
    unsafe {
        SendInput(&inputs, size_of::<INPUT>() as i32);
    }
}
