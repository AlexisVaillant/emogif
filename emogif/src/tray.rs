//! Icône dans la zone de notification (près de l'horloge) : menu et
//! notifications. Une fenêtre cachée dédiée reçoit ses messages : la fenêtre
//! de la roue ne peut pas prendre le focus, or un menu en a besoin.

use windows::{
    Win32::{
        Foundation::{HINSTANCE, HWND, POINT},
        UI::{
            Shell::{
                NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_INFO, NIIF_WARNING, NIM_ADD, NIM_DELETE, NIM_MODIFY,
                NOTIFYICONDATAW, Shell_NotifyIconW,
            },
            WindowsAndMessaging::{
                AppendMenuW, CreatePopupMenu, CreateWindowExW, DestroyMenu, GetCursorPos, HICON, HMENU, MF_CHECKED,
                MF_GRAYED, MF_POPUP, MF_SEPARATOR, MF_STRING, PostMessageW, RegisterClassW, RegisterWindowMessageW,
                SetForegroundWindow, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu, WINDOW_EX_STYLE, WM_NULL,
                WNDCLASSW, WNDPROC, WS_OVERLAPPED,
            },
        },
    },
    core::{HSTRING, PCWSTR, Result, w},
};

use crate::hook::WM_EMO_TRAY;

/// Entrée de menu : texte, identifiant (0 = titre grisé), coché, grisé,
/// sous-menu.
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
    /// Envoyé par Windows quand l'Explorateur redémarre : il faut remettre
    /// l'icône.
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

    /// Notification Windows partant de l'icône.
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

    /// Affiche le menu à la souris ; renvoie l'identifiant choisi. Fonction
    /// libre (fenêtre en paramètre) : appelée sans emprunter l'état.
    pub fn menu_at(hwnd: HWND, items: &[Item]) -> Option<u32> {
        unsafe {
            let menu = build(items).ok()?;
            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            // Sans ça, le menu ne se ferme pas quand on clique ailleurs.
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
