//! Notification area icon (next to the clock): menu and notifications. A
//! dedicated hidden window receives its messages: the wheel window cannot
//! take the focus, and a menu needs it.

use std::ffi::c_void;

use windows::{
    Win32::{
        Foundation::{HINSTANCE, HWND, POINT},
        System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW},
        UI::{
            Shell::{
                NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_INFO, NIIF_WARNING, NIM_ADD, NIM_DELETE, NIM_MODIFY,
                NOTIFYICONDATAW, Shell_NotifyIconW,
            },
            WindowsAndMessaging::{
                AppendMenuW, CreatePopupMenu, CreateWindowExW, DestroyIcon, DestroyMenu, GetCursorPos, HICON, HMENU,
                MF_CHECKED, MF_GRAYED, MF_POPUP, MF_SEPARATOR, MF_STRING, PostMessageW, RegisterClassW,
                RegisterWindowMessageW, SetForegroundWindow, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu,
                WINDOW_EX_STYLE, WM_NULL, WNDCLASSW, WNDPROC, WS_OVERLAPPED,
            },
        },
    },
    core::{HSTRING, PCWSTR, Result, w},
};

use crate::hook::WM_EMO_TRAY;

/// The taskbar uses the light theme (Settings › Personalization › Colors ›
/// "Choose your default Windows mode"). Dark when the value is missing, as on
/// a default Windows 11.
pub fn taskbar_is_light() -> bool {
    let mut value = 0u32;
    let mut size = size_of::<u32>() as u32;
    let r = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            w!("SystemUsesLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut value as *mut u32 as *mut c_void),
            Some(&mut size),
        )
    };
    r.is_ok() && value != 0
}

/// Menu entry: text, identifier (0 = grayed title), checked, grayed,
/// submenu.
pub enum Item {
    Title(String),
    Action {
        text: String,
        id: u32,
        checked: bool,
        enabled: bool,
    },
    Sub {
        text: String,
        items: Vec<Item>,
    },
    Separator,
}

pub struct Tray {
    pub hwnd: HWND,
    icon: HICON,
    /// Sent by Windows when Explorer restarts: the icon must be added again.
    pub taskbar_created: u32,
}

fn copy_into(dst: &mut [u16], s: &str) {
    let n = dst.len() - 1;
    for (d, u) in dst.iter_mut().zip(s.encode_utf16().take(n).chain([0])) {
        *d = u;
    }
}

impl Tray {
    pub fn new(hinst: HINSTANCE, icon: HICON, wndproc: WNDPROC) -> Result<Self> {
        unsafe {
            let class = w!("EmogifTray");
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: wndproc,
                hInstance: hinst,
                lpszClassName: class,
                ..Default::default()
            });
            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                class,
                w!("Emogif"),
                WS_OVERLAPPED,
                0,
                0,
                0,
                0,
                None,
                None,
                Some(hinst),
                None,
            )?;
            let tray = Self {
                hwnd,
                icon,
                taskbar_created: RegisterWindowMessageW(w!("TaskbarCreated")),
            };
            tray.add();
            Ok(tray)
        }
    }

    fn data(&self) -> NOTIFYICONDATAW {
        NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: 1,
            ..Default::default()
        }
    }

    pub fn add(&self) {
        let mut d = self.data();
        d.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        d.uCallbackMessage = WM_EMO_TRAY;
        d.hIcon = self.icon;
        copy_into(&mut d.szTip, "Emogif");
        unsafe {
            let _ = Shell_NotifyIconW(NIM_ADD, &d);
        }
    }

    pub fn remove(&self) {
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &self.data());
        }
    }

    /// Replaces the icon (taskbar theme changed) and frees the old one.
    pub fn set_icon(&mut self, icon: HICON) {
        let old = std::mem::replace(&mut self.icon, icon);
        let mut d = self.data();
        d.uFlags = NIF_ICON;
        d.hIcon = icon;
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &d);
            let _ = DestroyIcon(old);
        }
    }

    /// Windows notification coming from the icon.
    pub fn notify(&self, title: &str, text: &str, warning: bool) {
        let mut d = self.data();
        d.uFlags = NIF_INFO;
        d.dwInfoFlags = if warning { NIIF_WARNING } else { NIIF_INFO };
        copy_into(&mut d.szInfoTitle, title);
        copy_into(&mut d.szInfo, text);
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &d);
        }
    }

    /// Shows the menu at the mouse; returns the chosen identifier. Takes the
    /// window as a parameter: called without borrowing the app state.
    pub fn menu_at(hwnd: HWND, items: &[Item]) -> Option<u32> {
        unsafe {
            let menu = build(items).ok()?;
            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            // Without this, the menu does not close when clicking elsewhere.
            let _ = SetForegroundWindow(hwnd);
            let id = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, pt.x, pt.y, Some(0), hwnd, None).0;
            let _ = PostMessageW(Some(hwnd), WM_NULL, Default::default(), Default::default());
            let _ = DestroyMenu(menu);
            (id > 0).then_some(id as u32)
        }
    }
}

unsafe fn build(items: &[Item]) -> Result<HMENU> {
    unsafe {
        let menu = CreatePopupMenu()?;
        for item in items {
            match item {
                Item::Title(t) => AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, &HSTRING::from(t.as_str()))?,
                Item::Separator => AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null())?,
                Item::Action {
                    text,
                    id,
                    checked,
                    enabled,
                } => {
                    let mut flags = MF_STRING;
                    if *checked {
                        flags |= MF_CHECKED;
                    }
                    if !*enabled {
                        flags |= MF_GRAYED;
                    }
                    AppendMenuW(menu, flags, *id as usize, &HSTRING::from(text.as_str()))?
                }
                Item::Sub { text, items } => {
                    let sub = build(items)?;
                    AppendMenuW(
                        menu,
                        MF_STRING | MF_POPUP,
                        sub.0 as usize,
                        &HSTRING::from(text.as_str()),
                    )?
                }
            }
        }
        Ok(menu)
    }
}
