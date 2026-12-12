//! Journal et filet de sécurité.
//!
//! En version finale, Emogif n'a pas de console : sans journal, une panne
//! serait invisible. Le journal va dans `<bibliothèque>/.emogif/emogif.log`
//! (et dans le terminal quand Emogif y est lancé). Une panique non rattrapée
//! y est écrite, puis un message prévient l'utilisateur et Emogif s'arrête
//! proprement plutôt que de continuer à moitié (par ex. sans ses hooks).

use std::{
    backtrace::{Backtrace, BacktraceStatus},
    cell::Cell,
    fs::{self, File, OpenOptions},
    io::Write,
    panic::UnwindSafe,
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
};

use log::{Level, LevelFilter, Log, Metadata, Record};
use windows::{
    Win32::{
        System::SystemInformation::GetLocalTime,
        UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW},
    },
    core::{HSTRING, w},
};

use crate::lang::tr;

/// Au-delà, le journal est renommé en `emogif.old.log` au lancement suivant.
const MAX_LOG_BYTES: u64 = 1024 * 1024;

struct Logger {
    file: Mutex<Option<File>>,
}

static LOGGER: Logger = Logger { file: Mutex::new(None) };
static LOG_PATH: OnceLock<PathBuf> = OnceLock::new();

thread_local! {
    /// Une panique sur ce thread sera rattrapée (`catch_panic`) : on la note
    /// sans arrêter Emogif.
    static CATCHING: Cell<bool> = const { Cell::new(false) };
}

impl Log for Logger {
    fn enabled(&self, metadata: &Metadata) -> bool {
        metadata.level() <= Level::Info
    }

    fn log(&self, record: &Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let line = format!("{} {:<5} {}\n", timestamp(), record.level(), record.args());
        // Sans console, l'écriture est ignorée par la bibliothèque standard.
        let _ = std::io::stderr().write_all(line.as_bytes());
        let mut file = self.file.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(f) = file.as_mut() {
            let _ = f.write_all(line.as_bytes());
        }
    }

    fn flush(&self) {
        let mut file = self.file.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(f) = file.as_mut() {
            let _ = f.flush();
        }
    }
}

fn timestamp() -> String {
    let t = unsafe { GetLocalTime() };
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03}",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond, t.wMilliseconds
    )
}

/// Ouvre le journal de la bibliothèque `root` et installe le filet pour les
/// paniques. À appeler une fois la bibliothèque créée.
pub fn init(root: &Path) {
    let dir = root.join(".emogif");
    let path = dir.join("emogif.log");
    let file = fs::create_dir_all(&dir).and_then(|_| {
        if fs::metadata(&path).is_ok_and(|m| m.len() > MAX_LOG_BYTES) {
            let _ = fs::rename(&path, dir.join("emogif.old.log"));
        }
        OpenOptions::new().create(true).append(true).open(&path)
    });
    match file {
        Ok(f) => {
            *LOGGER.file.lock().unwrap_or_else(|e| e.into_inner()) = Some(f);
            let _ = LOG_PATH.set(path);
        }
        Err(e) => {
            let _ = writeln!(std::io::stderr(), "Journal {} indisponible : {e}", path.display());
        }
    }
    if log::set_logger(&LOGGER).is_ok() {
        log::set_max_level(LevelFilter::Info);
    }
    std::panic::set_hook(Box::new(on_panic));
}

fn on_panic(info: &std::panic::PanicHookInfo) {
    let thread = std::thread::current();
    let name = thread.name().unwrap_or("?");
    let payload = info.payload();
    let msg = payload
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
        .unwrap_or("?");
    let at = info.location().map(|l| l.to_string()).unwrap_or_default();

    if CATCHING.get() {
        log::warn!("Panique rattrapée (thread {name}) : {msg} ({at})");
        return;
    }
    let trace = Backtrace::capture();
    if trace.status() == BacktraceStatus::Captured {
        log::error!("PANIQUE (thread {name}) : {msg} ({at})\n{trace}");
    } else {
        log::error!("PANIQUE (thread {name}) : {msg} ({at})");
    }
    fatal(&tr(format!("internal error: {msg}"), format!("erreur interne : {msg}")));
}

/// Erreur dont Emogif ne peut pas se remettre : journal, message à
/// l'utilisateur (une application de fond n'a pas d'autre moyen de le
/// prévenir), puis arrêt.
pub fn fatal(msg: &str) -> ! {
    log::error!("Arrêt : {msg}");
    log::logger().flush();
    let details = LOG_PATH.get().map(|p| p.display().to_string()).unwrap_or_default();
    let text = tr(
        format!("Emogif stopped because of an error:\n\n{msg}\n\nDetails: {details}"),
        format!("Emogif s'est arrêté à cause d'une erreur :\n\n{msg}\n\nDétails : {details}"),
    );
    unsafe {
        MessageBoxW(None, &HSTRING::from(text), w!("Emogif"), MB_OK | MB_ICONERROR);
    }
    std::process::exit(1);
}

/// Exécute `f` en rattrapant une éventuelle panique (`None`), notée au
/// journal sans arrêter Emogif.
pub fn catch_panic<T>(f: impl FnOnce() -> T + UnwindSafe) -> Option<T> {
    let was = CATCHING.replace(true);
    let result = std::panic::catch_unwind(f);
    CATCHING.set(was);
    result.ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catches_panics_and_restores_the_flag() {
        assert_eq!(catch_panic(|| 7), Some(7));
        assert_eq!(catch_panic(|| -> i32 { panic!("panique de test") }), None);
        assert!(!CATCHING.get());
    }
}
