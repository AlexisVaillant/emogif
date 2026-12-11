//! Emogif — prototype de collage.
//!
//! Valide le cœur du produit : coller un GIF *animé* dans l'application qui a
//! le focus (Discord, Slack, Teams, navigateur...).
//!
//! Méthode : le GIF est placé dans le presse-papier comme *fichier* (CF_HDROP),
//! exactement comme un Ctrl+C dans l'Explorateur, puis on simule Ctrl+V.
//! Le presse-papier de l'utilisateur est sauvegardé avant et restauré après.
//!
//! Usage : paste_spike <fichier.gif> [--delay <secondes>] [--keep]
//!   --delay  temps laissé pour cliquer dans la zone de texte cible (défaut 3 s)
//!   --keep   ne pas restaurer le presse-papier (pour tester un Ctrl+V manuel)
//!   --dry    ne pas envoyer Ctrl+V (test du presse-papier seul)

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

/// Formats dont le handle n'est pas un bloc mémoire (GDI, etc.) : on ne sait
/// pas les copier génériquement, on les ignore (Windows resynthétise
/// CF_BITMAP à partir de CF_DIB de toute façon).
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
        eprintln!("Erreur : {e}");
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
                    .ok_or("--delay attend un nombre de secondes")?
            }
            "--keep" => keep = true,
            "--dry" => dry = true,
            _ => file = Some(PathBuf::from(a)),
        }
    }
    let file = file.ok_or("usage : paste_spike <fichier.gif> [--delay N] [--keep]")?;
    // `absolute` et non `canonicalize` : ce dernier ajoute le préfixe \\?\
    // que beaucoup d'applications ne comprennent pas.
    let file = std::path::absolute(&file).map_err(|e| e.to_string())?;
    if !file.is_file() {
        return Err(format!("fichier introuvable : {}", file.display()));
    }

    println!("Clique dans la zone de texte cible... collage dans {delay} s");
    for s in (1..=delay).rev() {
        println!("  {s}");
        thread::sleep(Duration::from_secs(1));
    }
    println!("Fenêtre cible : « {} »", foreground_title());

    let saved = save_clipboard()?;
    println!("Presse-papier sauvegardé ({} formats)", saved.len());

    set_clipboard_file(&file)?;
    if dry {
        println!("--dry : GIF placé dans le presse-papier, pas de Ctrl+V.");
    } else {
        send_ctrl_v();
        println!("Ctrl+V envoyé : {}", file.display());
    }

    if keep {
        println!("--keep : le GIF reste dans le presse-papier.");
        return Ok(());
    }
    // L'application lit le presse-papier en réponse au Ctrl+V, de façon
    // asynchrone : on lui laisse le temps avant de restaurer.
    thread::sleep(Duration::from_millis(800));
    restore_clipboard(&saved)?;
    println!("Presse-papier restauré.");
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

/// Ouvre le presse-papier, en réessayant : une autre application peut le
/// tenir brièvement ouvert.
fn open_clipboard() -> Result<(), String> {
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

/// Copie `bytes` dans un bloc mémoire global et le confie au presse-papier
/// (qui en devient propriétaire). Le presse-papier doit être ouvert.
unsafe fn put(fmt: u32, bytes: &[u8]) -> Result<(), String> {
    unsafe {
        let hg = GlobalAlloc(GMEM_MOVEABLE, bytes.len().max(1)).map_err(|e| e.to_string())?;
        let ptr = GlobalLock(hg) as *mut u8;
        if ptr.is_null() {
            return Err("GlobalLock a échoué".into());
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr, bytes.len());
        let _ = GlobalUnlock(hg);
        SetClipboardData(fmt, Some(HANDLE(hg.0 as *mut c_void)))
            .map(|_| ())
            .map_err(|e| format!("SetClipboardData({fmt}) : {e}"))
    }
}

fn set_clipboard_file(file: &std::path::Path) -> Result<(), String> {
    // Structure DROPFILES (20 octets) suivie de la liste des chemins en UTF-16,
    // chacun terminé par un 0, la liste terminée par un 0 supplémentaire.
    let mut data = Vec::new();
    data.extend_from_slice(&20u32.to_le_bytes()); // pFiles : offset de la liste
    data.extend_from_slice(&0i32.to_le_bytes()); // pt.x
    data.extend_from_slice(&0i32.to_le_bytes()); // pt.y
    data.extend_from_slice(&0i32.to_le_bytes()); // fNC
    data.extend_from_slice(&1i32.to_le_bytes()); // fWide : chemins en UTF-16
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
            // Ne pas polluer l'historique Win+V ni le presse-papier cloud.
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
                eprintln!("  (format {fmt} non restauré : {e})");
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
