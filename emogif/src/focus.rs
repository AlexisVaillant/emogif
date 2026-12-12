//! Le curseur est-il dans une zone de texte ?
//!
//! Deux indices, du plus rapide au plus complet :
//! 1. Le curseur de texte Win32 (« caret ») du thread au premier plan :
//!    présent dans les applications classiques (Bloc-notes, Office...).
//! 2. UI Automation (l'API d'accessibilité) : l'élément qui a le focus est-il
//!    un champ modifiable ? Nécessaire pour Chrome, Edge, Electron (Discord,
//!    Slack), WebView2 (Teams)...
//!
//! UI Automation interroge l'application cible : ça peut prendre quelques
//! dizaines de ms, voire bloquer si elle ne répond plus. D'où un thread dédié :
//! la roue s'affiche tout de suite, le verdict arrive par message.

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
    /// Ce qui a été trouvé, pour le journal et `--probe`.
    pub detail: String,
}

/// Thread de détection : `request(n)` → message WM_EMO_FOCUS(n, 0 ou 1).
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
                    log::warn!("UI Automation indisponible ({e}) : détection limitée.");
                }
                for request_id in rx {
                    let v = detect(uia.as_ref().ok());
                    log::info!(
                        "Zone de texte : {} — {}",
                        if v.is_text { "oui" } else { "non" },
                        v.detail
                    );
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
            .expect("thread de détection");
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

    // 1. Curseur de texte Win32.
    unsafe {
        let tid = GetWindowThreadProcessId(fg, None);
        let mut gti = GUITHREADINFO {
            cbSize: size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        if tid != 0 && GetGUIThreadInfo(tid, &mut gti).is_ok() && !gti.hwndCaret.is_invalid() {
            return Verdict {
                is_text: true,
                detail: format!("curseur de texte Win32 ({})", class_name(gti.hwndCaret)),
            };
        }
    }

    // 2. UI Automation.
    let Some(uia) = uia else {
        return Verdict {
            is_text: false,
            detail: format!("pas de curseur de texte ({})", class_name(fg)),
        };
    };
    let first = uia_check(uia);
    // Chromium (Chrome, Edge, Electron, WebView2 : Teams, Discord, Slack...)
    // n'active son arbre d'accessibilité qu'à la première question : on lui
    // laisse un instant et on redemande. Vu en vrai avec Teams : 1re réponse
    // « ClientView », 2e réponse « Edit modifiable ».
    if !first.is_text {
        thread::sleep(Duration::from_millis(150));
        let second = uia_check(uia);
        return Verdict {
            is_text: second.is_text,
            detail: format!("{} (2e essai)", second.detail),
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
                    detail: format!("UIA : pas d'élément ({e})"),
                };
            }
        };
        let ct = el.CurrentControlType().unwrap_or(UIA_CONTROLTYPE_ID(0));
        let class = el.CurrentClassName().map(|s| s.to_string()).unwrap_or_default();
        let framework = el.CurrentFrameworkId().map(|s| s.to_string()).unwrap_or_default();
        let kind = match ct {
            EDIT => "Edit",
            DOCUMENT => "Document",
            _ => "autre",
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
            // Document sans « Value » (Word, éditeurs riches) : modifiable s'il
            // expose l'édition de texte. Une page web simple n'en fait rien.
            (DOCUMENT, None) => text_edit,
            _ => false,
        };
        let ro = match readonly {
            Some(true) => " lecture seule",
            Some(false) => " modifiable",
            None => "",
        };
        Verdict {
            is_text,
            detail: format!("UIA {kind}{ro} · {class} · {framework}"),
        }
    }
}
