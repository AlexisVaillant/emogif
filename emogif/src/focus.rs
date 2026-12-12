//! Is the caret in a text field?
//!
//! Two hints, from fastest to most thorough:
//! 1. The Win32 text caret of the foreground thread: present in classic
//!    applications (Notepad, Office...).
//! 2. UI Automation (the accessibility API): is the focused element an
//!    editable field? Needed for Chrome, Edge, Electron (Discord, Slack),
//!    WebView2 (Teams)...
//!
//! UI Automation queries the target application: it can take a few tens of
//! ms, or even block if the application hangs. Hence a dedicated thread: the
//! wheel shows up right away and the verdict arrives as a message.

use std::{sync::mpsc, thread, time::Duration};

use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, WPARAM},
        System::Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx},
        UI::{
            Accessibility::{
                CUIAutomation, IUIAutomation, IUIAutomationTextEditPattern, IUIAutomationValuePattern,
                UIA_CONTROLTYPE_ID, UIA_DocumentControlTypeId as DOCUMENT, UIA_EditControlTypeId as EDIT,
                UIA_TextEditPatternId, UIA_ValuePatternId,
            },
            WindowsAndMessaging::{
                GUITHREADINFO, GetClassNameW, GetForegroundWindow, GetGUIThreadInfo, GetWindowThreadProcessId,
                PostMessageW,
            },
        },
    },
    core::Result,
};

use crate::hook::WM_EMO_FOCUS;

pub struct Verdict {
    pub is_text: bool,
    /// What was found, for the log and `--probe`.
    pub detail: String,
}

/// Detection thread: `request(n)` → message WM_EMO_FOCUS(n, 0 or 1).
pub struct FocusProbe {
    tx: mpsc::Sender<usize>,
}

impl FocusProbe {
    pub fn new(hwnd: HWND) -> Self {
        let (tx, rx) = mpsc::channel::<usize>();
        let hwnd = hwnd.0 as isize;
        thread::Builder::new()
            .name("emogif-focus".into())
            .spawn(move || {
                let uia = init_uia();
                if let Err(e) = &uia {
                    log::warn!("UI Automation unavailable ({e}): limited detection.");
                }
                for request_id in rx {
                    let v = detect(uia.as_ref().ok());
                    log::info!("Text field: {} — {}", if v.is_text { "yes" } else { "no" }, v.detail);
                    unsafe {
                        let _ = PostMessageW(
                            Some(HWND(hwnd as *mut _)),
                            WM_EMO_FOCUS,
                            WPARAM(request_id),
                            LPARAM(v.is_text as isize),
                        );
                    }
                }
            })
            .expect("focus detection thread");
        Self { tx }
    }

    pub fn request(&self, request_id: usize) {
        let _ = self.tx.send(request_id);
    }
}

pub fn init_uia() -> Result<IUIAutomation> {
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)
    }
}

fn class_name(hwnd: HWND) -> String {
    let mut buf = [0u16; 128];
    let n = unsafe { GetClassNameW(hwnd, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

pub fn detect(uia: Option<&IUIAutomation>) -> Verdict {
    let fg = unsafe { GetForegroundWindow() };

    // 1. Win32 text caret.
    unsafe {
        let tid = GetWindowThreadProcessId(fg, None);
        let mut gti = GUITHREADINFO {
            cbSize: size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        if tid != 0 && GetGUIThreadInfo(tid, &mut gti).is_ok() && !gti.hwndCaret.is_invalid() {
            return Verdict {
                is_text: true,
                detail: format!("Win32 text caret ({})", class_name(gti.hwndCaret)),
            };
        }
    }

    // 2. UI Automation.
    let Some(uia) = uia else {
        return Verdict {
            is_text: false,
            detail: format!("no text caret ({})", class_name(fg)),
        };
    };
    let first = uia_check(uia);
    // Chromium (Chrome, Edge, Electron, WebView2: Teams, Discord, Slack...)
    // only turns on its accessibility tree when first asked: give it a moment
    // and ask again. Seen live with Teams: first answer "ClientView", second
    // answer "Edit editable".
    if !first.is_text {
        thread::sleep(Duration::from_millis(150));
        let second = uia_check(uia);
        return Verdict {
            is_text: second.is_text,
            detail: format!("{} (2nd try)", second.detail),
        };
    }
    first
}

fn uia_check(uia: &IUIAutomation) -> Verdict {
    unsafe {
        let el = match uia.GetFocusedElement() {
            Ok(el) => el,
            Err(e) => {
                return Verdict {
                    is_text: false,
                    detail: format!("UIA: no element ({e})"),
                };
            }
        };
        let ct = el.CurrentControlType().unwrap_or(UIA_CONTROLTYPE_ID(0));
        let class = el.CurrentClassName().map(|s| s.to_string()).unwrap_or_default();
        let framework = el.CurrentFrameworkId().map(|s| s.to_string()).unwrap_or_default();
        let kind = match ct {
            EDIT => "Edit",
            DOCUMENT => "Document",
            _ => "other",
        };

        let readonly = el
            .GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
            .ok()
            .and_then(|vp| vp.CurrentIsReadOnly().ok())
            .map(|b| b.as_bool());
        let text_edit = el
            .GetCurrentPatternAs::<IUIAutomationTextEditPattern>(UIA_TextEditPatternId)
            .is_ok();

        let is_text = match (ct, readonly) {
            (EDIT | DOCUMENT, Some(ro)) => !ro,
            (EDIT, None) => true,
            // Document without "Value" (Word, rich editors): editable if it
            // exposes text editing. A plain web page does not.
            (DOCUMENT, None) => text_edit,
            _ => false,
        };
        let ro = match readonly {
            Some(true) => " read-only",
            Some(false) => " editable",
            None => "",
        };
        Verdict {
            is_text,
            detail: format!("UIA {kind}{ro} · {class} · {framework}"),
        }
    }
}
