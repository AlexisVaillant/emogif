//! Lancement au démarrage de Windows : valeur « Emogif » de la clé
//! HKCU\Software\Microsoft\Windows\CurrentVersion\Run (pas besoin d'être
//! administrateur ; visible dans Gestionnaire des tâches › Démarrage).

use std::ffi::c_void;

use windows::{
    Win32::System::Registry::{
        HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW,
    },
    core::{HSTRING, PCWSTR, w},
};

const RUN_KEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const VALUE: PCWSTR = w!("Emogif");

fn command() -> String {
    let exe = std::env::current_exe().unwrap_or_default();
    format!("\"{}\"", exe.display())
}

/// Activé ET pointe vers cet exécutable (s'il a été déplacé, on le dit
/// désactivé : le recocher corrige le chemin).
pub fn is_enabled() -> bool {
    let mut buf = [0u16; 1024];
    let mut size = (buf.len() * 2) as u32;
    let r = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            RUN_KEY,
            VALUE,
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr() as *mut c_void),
            Some(&mut size),
        )
    };
    if r.is_err() {
        return false;
    }
    let len = buf.iter().position(|&u| u == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..len]).eq_ignore_ascii_case(&command())
}

pub fn set(enabled: bool) -> Result<(), String> {
    let r = unsafe {
        if enabled {
            let value = HSTRING::from(command());
            let bytes = (value.len() + 1) * 2;
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                RUN_KEY,
                VALUE,
                REG_SZ.0,
                Some(value.as_ptr() as *const c_void),
                bytes as u32,
            )
        } else {
            RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN_KEY, VALUE)
        }
    };
    r.ok().map_err(|e| e.message())
}
