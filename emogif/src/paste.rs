//! Pastes a GIF into the focused application (method validated by the
//! `paste-spike` prototype): the GIF is put on the clipboard as a file
//! (CF_HDROP), Ctrl+V is simulated, then the clipboard is restored.
//!
//! The application reads the clipboard only when it gets to the Ctrl+V,
//! which can take a while when it is busy. Restoring after a fixed delay
//! could make a slow application paste the user's previous clipboard (a
//! password copied earlier...) instead of the GIF. So the file list is
//! offered with delayed rendering: Windows asks for it (WM_RENDERFORMAT)
//! when an application reads it, and the clipboard is restored only after
//! that read. If something else replaces the clipboard meanwhile, it is not
//! restored at all, so as not to overwrite the new content.
//!
//! Programs that watch the clipboard read it as soon as it changes: File
//! Explorer reads every file list within a few milliseconds. Reads that come
//! before Ctrl+V are theirs, not the paste target's: they get nothing, and
//! the format stays to be rendered for the target.

use std::{
    cell::RefCell,
    os::windows::ffi::OsStrExt,
    path::Path,
    sync::{Mutex, Once},
    thread,
    time::{Duration, Instant},
};

use windows::{
    Win32::{
        Foundation::{
            GlobalFree, HANDLE, HGLOBAL, HINSTANCE, HWND, LPARAM, LRESULT, SetLastError, WIN32_ERROR, WPARAM,
        },
        System::{
            DataExchange::{
                CloseClipboard, EmptyClipboard, EnumClipboardFormats, GetClipboardData, GetClipboardOwner,
                OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
            },
            LibraryLoader::GetModuleHandleW,
            Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock},
        },
        UI::{
            Input::KeyboardAndMouse::{
                GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBD_EVENT_FLAGS, KEYBDINPUT,
                KEYEVENTF_KEYUP, MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP,
                MOUSEINPUT, SendInput, VIRTUAL_KEY, VK_CONTROL, VK_LCONTROL, VK_LMENU, VK_LSHIFT, VK_LWIN, VK_RCONTROL,
                VK_RMENU, VK_RSHIFT, VK_RWIN, VK_V,
            },
            WindowsAndMessaging::{
                CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, HWND_MESSAGE, MSG,
                MsgWaitForMultipleObjects, PM_REMOVE, PeekMessageW, QS_ALLINPUT, RegisterClassW, TranslateMessage,
                WINDOW_EX_STYLE, WINDOW_STYLE, WM_DESTROYCLIPBOARD, WM_RENDERALLFORMATS, WM_RENDERFORMAT, WNDCLASSW,
            },
        },
    },
    core::{HSTRING, PCWSTR, w},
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

/// Time given to the programs that watch the clipboard to read it, before
/// Ctrl+V (see the module documentation).
const SETTLE: Duration = Duration::from_millis(100);
/// Never restore sooner than this after Ctrl+V: an application may read the
/// clipboard more than once for a single paste.
const MIN_WAIT: Duration = Duration::from_millis(800);
/// Time left to the application after it read the GIF.
const AFTER_READ: Duration = Duration::from_millis(300);
/// The GIF was never read (a field that only takes text, a hung
/// application...): restore anyway after this delay.
const READ_TIMEOUT: Duration = Duration::from_secs(3);

/// One paste at a time.
static PASTE_LOCK: Mutex<()> = Mutex::new(());

pub fn paste_file(file: &Path) -> Result<(), String> {
    let _guard = PASTE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let saved = save_clipboard()?;
    let owner = Owner::new()?;
    if let Err(e) = owner.offer(file) {
        let _ = restore_clipboard(&saved);
        return Err(e);
    }
    owner.pump_until(Instant::now() + SETTLE);
    owner.accept_reads();
    release_modifiers();
    send(&[
        key(VK_CONTROL, false),
        key(VK_V, false),
        key(VK_V, true),
        key(VK_CONTROL, true),
    ]);
    match owner.wait(Instant::now(), READ_TIMEOUT) {
        Outcome::Read(after) => log::info!("Clipboard: GIF read {} ms after Ctrl+V", after.as_millis()),
        Outcome::Replaced => {
            log::info!("Clipboard replaced during the paste: previous content not restored");
            return Ok(());
        }
        Outcome::Timeout => log::warn!(
            "Clipboard: GIF not read within {} s, previous content restored anyway",
            READ_TIMEOUT.as_secs()
        ),
    }
    // Before `owner` is dropped: it no longer owns the clipboard then, and
    // has nothing left to render.
    restore_clipboard(&saved)
}

/// Puts the GIF on the clipboard without pasting: the user will press
/// Ctrl+V. It stays visible in the Win+V history.
pub fn copy_file(file: &Path) -> Result<(), String> {
    let _guard = PASTE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let drop_effect = register_format("Preferred DropEffect");
    open_clipboard()?;
    let result = unsafe {
        let _ = EmptyClipboard();
        put(CF_HDROP, &hdrop(file)).and_then(|()| put(drop_effect, &DROPEFFECT_COPY))
    };
    unsafe {
        let _ = CloseClipboard();
    }
    result
}

/// What became of the GIF offered on the clipboard.
#[derive(Debug, PartialEq)]
enum Outcome {
    /// An application read it, this long after Ctrl+V.
    Read(Duration),
    /// Something else replaced the clipboard.
    Replaced,
    /// Nobody read it in time.
    Timeout,
}

/// The GIF offered by `Owner`, shared with `owner_wndproc`: both run on the
/// pasting thread.
struct Offer {
    hdrop: Vec<u8>,
    /// False until Ctrl+V: reads are refused (watching programs).
    accept: bool,
    rendered: Option<Instant>,
    replaced: bool,
}

thread_local! {
    static OFFER: RefCell<Option<Offer>> = const { RefCell::new(None) };
}

/// Hidden message-only window that owns the clipboard during a paste.
/// Created on the pasting thread, which must pump its messages (`wait`).
struct Owner {
    hwnd: HWND,
}

impl Owner {
    fn new() -> Result<Self, String> {
        static REGISTER: Once = Once::new();
        let class = w!("EmogifClipboardOwner");
        unsafe {
            let hinst = HINSTANCE(GetModuleHandleW(None).map_err(|e| e.to_string())?.0);
            REGISTER.call_once(|| {
                RegisterClassW(&WNDCLASSW {
                    lpfnWndProc: Some(owner_wndproc),
                    hInstance: hinst,
                    lpszClassName: class,
                    ..Default::default()
                });
            });
            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                class,
                PCWSTR::null(),
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                Some(hinst),
                None,
            )
            .map_err(|e| format!("clipboard window: {e}"))?;
            Ok(Self { hwnd })
        }
    }

    /// Puts the GIF on the clipboard, its file list rendered on demand.
    fn offer(&self, file: &Path) -> Result<(), String> {
        let drop_effect = register_format("Preferred DropEffect");
        let no_history = register_format("CanIncludeInClipboardHistory");
        let no_cloud = register_format("CanUploadToCloudClipboard");
        open_clipboard_as(Some(self.hwnd))?;
        let result = unsafe {
            let _ = EmptyClipboard();
            // After EmptyClipboard: if this window already owned the
            // clipboard, it has just been told it lost it.
            OFFER.with(|o| {
                *o.borrow_mut() = Some(Offer {
                    hdrop: hdrop(file),
                    accept: false,
                    rendered: None,
                    replaced: false,
                })
            });
            (|| {
                // No data: Windows asks for it when an application reads it.
                // Success returns a null handle, which `windows` reports as
                // an error with a success code.
                SetLastError(WIN32_ERROR(0));
                if let Err(e) = SetClipboardData(CF_HDROP, None)
                    && e.code().is_err()
                {
                    return Err(format!("SetClipboardData(CF_HDROP): {e}"));
                }
                put(drop_effect, &DROPEFFECT_COPY)?;
                // Kept out of the Win+V history and the cloud clipboard: the
                // previous content comes back right after.
                put(no_history, &0u32.to_le_bytes())?;
                put(no_cloud, &0u32.to_le_bytes())
            })()
        };
        unsafe {
            let _ = CloseClipboard();
        }
        result
    }

    /// From now on, a read of the GIF is the paste target's: render it.
    fn accept_reads(&self) {
        OFFER.with(|o| {
            if let Some(o) = o.borrow_mut().as_mut() {
                o.accept = true;
            }
        });
    }

    /// Handles the messages of this thread (Windows asks for the GIF
    /// through them) until `deadline`.
    fn pump_until(&self, deadline: Instant) {
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return;
            }
            pump(left);
        }
    }

    /// Handles the messages of this thread until the GIF is read, the
    /// clipboard replaced, or `timeout` after `since`.
    fn wait(&self, since: Instant, timeout: Duration) -> Outcome {
        let deadline = since + timeout;
        loop {
            let (rendered, replaced) =
                OFFER.with(|o| o.borrow().as_ref().map_or((None, true), |o| (o.rendered, o.replaced)));
            if replaced {
                return Outcome::Replaced;
            }
            let now = Instant::now();
            let due = rendered.map(|t| (t + AFTER_READ).max(since + MIN_WAIT));
            if let (Some(t), Some(due)) = (rendered, due)
                && now >= due
            {
                return Outcome::Read(t.saturating_duration_since(since));
            }
            if now >= deadline {
                return Outcome::Timeout;
            }
            let next = due.map_or(deadline, |d| d.min(deadline));
            pump(next.saturating_duration_since(now));
        }
    }
}

/// Waits up to `timeout` for messages, then handles the pending ones
/// (including those sent by other threads, such as WM_RENDERFORMAT).
fn pump(timeout: Duration) {
    let ms = u32::try_from(timeout.as_millis()).unwrap_or(u32::MAX).max(1);
    unsafe {
        MsgWaitForMultipleObjects(None, false, ms, QS_ALLINPUT);
        let mut msg = MSG::default();
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

impl Drop for Owner {
    fn drop(&mut self) {
        // If the window still owns an unread GIF, Windows asks to render it
        // now (WM_RENDERALLFORMATS): the GIF stays on the clipboard.
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
        OFFER.with(|o| o.borrow_mut().take());
    }
}

unsafe extern "system" fn owner_wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        // An application reads the GIF; it holds the clipboard open.
        WM_RENDERFORMAT => {
            if wp.0 == CF_HDROP as usize {
                render_offer(false);
            }
            LRESULT(0)
        }
        WM_RENDERALLFORMATS => {
            unsafe {
                if OpenClipboard(Some(hwnd)).is_ok() {
                    if GetClipboardOwner().is_ok_and(|o| o == hwnd) {
                        render_offer(true);
                    }
                    let _ = CloseClipboard();
                }
            }
            LRESULT(0)
        }
        // Someone emptied the clipboard: it is no longer ours.
        WM_DESTROYCLIPBOARD => {
            OFFER.with(|o| {
                if let Some(o) = o.borrow_mut().as_mut() {
                    o.replaced = true;
                }
            });
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

/// Hands over the file list of the offered GIF. The clipboard must be open
/// (by the reading application, or by us for WM_RENDERALLFORMATS).
/// Refused before Ctrl+V unless `always`: the reader then gets nothing, and
/// Windows asks again on the next read.
fn render_offer(always: bool) {
    let Some(hdrop) = OFFER.with(|o| {
        o.borrow()
            .as_ref()
            .filter(|o| always || o.accept)
            .map(|o| o.hdrop.clone())
    }) else {
        return;
    };
    match unsafe { put(CF_HDROP, &hdrop) } {
        Ok(()) => OFFER.with(|o| {
            if let Some(o) = o.borrow_mut().as_mut() {
                o.rendered.get_or_insert_with(Instant::now);
            }
        }),
        Err(e) => log::warn!("Clipboard: GIF not rendered ({e})"),
    }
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
    open_clipboard_as(None)
}

/// `owner`: the window that will own the clipboard after EmptyClipboard.
fn open_clipboard_as(owner: Option<HWND>) -> Result<(), String> {
    for _ in 0..20 {
        if unsafe { OpenClipboard(owner) }.is_ok() {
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
            let _ = GlobalFree(Some(hg));
            return Err("GlobalLock failed".into());
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr, bytes.len());
        let _ = GlobalUnlock(hg);
        if let Err(e) = SetClipboardData(fmt, Some(HANDLE(hg.0))) {
            // Not taken by the clipboard: still ours to free.
            let _ = GlobalFree(Some(hg));
            return Err(format!("SetClipboardData({fmt}): {e}"));
        }
        Ok(())
    }
}

const DROPEFFECT_COPY: [u8; 4] = 1u32.to_le_bytes();

/// CF_HDROP data: DROPFILES (20 bytes), then the path in UTF-16 (exactly as
/// Windows stores it, even if it is not valid Unicode), ended by a double 0.
fn hdrop(file: &Path) -> Vec<u8> {
    let mut data = Vec::new();
    // pFiles (offset of the list), pt.x, pt.y, fNC, fWide (UTF-16 paths)
    for v in [20i32, 0, 0, 0, 1] {
        data.extend_from_slice(&v.to_le_bytes());
    }
    for u in file.as_os_str().encode_wide().chain([0, 0]) {
        data.extend_from_slice(&u.to_le_bytes());
    }
    data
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

#[cfg(test)]
mod tests {
    use std::{ffi::OsString, os::windows::ffi::OsStringExt, path::PathBuf};

    use super::*;

    #[test]
    fn hdrop_keeps_the_exact_path() {
        // A lone surrogate: a valid Windows file name, but not valid Unicode.
        let mut wide: Vec<u16> = r"C:\GIFs\a".encode_utf16().collect();
        wide.push(0xD800);
        let path = PathBuf::from(OsString::from_wide(&wide));

        let data = hdrop(&path);
        let (header, list) = data.split_at(20);
        assert_eq!(header[..4], 20u32.to_le_bytes());
        assert_eq!(header[16..], 1u32.to_le_bytes()); // fWide
        let units: Vec<u16> = list.chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        wide.extend([0, 0]);
        assert_eq!(units, wide);
    }

    /// Reads CF_HDROP like a pasting application, from another thread.
    fn read_hdrop() -> Option<Vec<u8>> {
        open_clipboard().ok()?;
        let data = unsafe {
            GetClipboardData(CF_HDROP).ok().and_then(|h| {
                let hg = HGLOBAL(h.0);
                let ptr = GlobalLock(hg) as *const u8;
                (!ptr.is_null()).then(|| {
                    let v = std::slice::from_raw_parts(ptr, GlobalSize(hg)).to_vec();
                    let _ = GlobalUnlock(hg);
                    v
                })
            })
        };
        unsafe {
            let _ = CloseClipboard();
        }
        data
    }

    /// Puts the user's clipboard back, even if an assertion fails.
    struct RestoreOnDrop(Vec<(u32, Vec<u8>)>);

    impl Drop for RestoreOnDrop {
        fn drop(&mut self) {
            let _ = restore_clipboard(&self.0);
        }
    }

    #[test]
    #[ignore = "uses the Windows clipboard (saved and restored)"]
    fn offered_gif_is_rendered_when_read() {
        let _guard = PASTE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _restore = RestoreOnDrop(save_clipboard().unwrap());
        let file = Path::new(r"C:\Emogif test\😂 laugh.gif");

        // Read by another application: rendered on demand, then waited for.
        // File Explorer reads first, during SETTLE: refused, so the real
        // read is still noticed.
        let owner = Owner::new().unwrap();
        owner.offer(file).unwrap();
        owner.pump_until(Instant::now() + SETTLE);
        owner.accept_reads();
        let start = Instant::now();
        let reader = thread::spawn(|| {
            thread::sleep(Duration::from_millis(1200));
            read_hdrop()
        });
        let outcome = owner.wait(start, Duration::from_secs(5));
        assert_eq!(reader.join().unwrap(), Some(hdrop(file)));
        let Outcome::Read(after) = outcome else {
            panic!("{outcome:?}");
        };
        assert!(after >= Duration::from_millis(1200), "{after:?}");
        // Read late: restored after the read, not after a fixed delay.
        assert!(start.elapsed() >= after + AFTER_READ);
        drop(owner);

        // Replaced by another application: reported, so not restored.
        let owner = Owner::new().unwrap();
        owner.offer(file).unwrap();
        let writer = thread::spawn(|| {
            thread::sleep(Duration::from_millis(200));
            open_clipboard().unwrap();
            unsafe {
                let _ = EmptyClipboard();
                let _ = CloseClipboard();
            }
        });
        assert_eq!(owner.wait(Instant::now(), Duration::from_secs(5)), Outcome::Replaced);
        writer.join().unwrap();
        drop(owner);

        // Never read (reads not accepted, like before Ctrl+V): gives up after
        // the timeout, and the GIF stays on the clipboard once the window is
        // gone.
        let owner = Owner::new().unwrap();
        owner.offer(file).unwrap();
        assert_eq!(owner.wait(Instant::now(), Duration::from_millis(300)), Outcome::Timeout);
        drop(owner);
        assert_eq!(read_hdrop(), Some(hdrop(file)));
    }
}
