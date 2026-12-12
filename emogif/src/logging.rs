//! Logging and safety net.
//!
//! Release builds have no console: without a log, a failure would be
//! invisible. The log goes to `<library>/.emogif/emogif.log` (and to the
//! terminal when Emogif is started from one). An uncaught panic is written
//! there, then a message box tells the user and Emogif exits cleanly rather
//! than keep running half-broken (e.g. without its hooks).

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

/// Beyond this size, the log is renamed to `emogif.old.log` on the next launch.
const MAX_LOG_BYTES: u64 = 1024 * 1024;

struct Logger {
    file: Mutex<Option<File>>,
}

static LOGGER: Logger = Logger { file: Mutex::new(None) };
static LOG_PATH: OnceLock<PathBuf> = OnceLock::new();

thread_local! {
    /// A panic on this thread will be caught (`catch_panic`): log it without
    /// stopping Emogif.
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
        // Without a console, the standard library silently ignores the write.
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

/// Opens the log of library `root` and installs the panic safety net. Call
/// it once the library exists.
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
            let _ = writeln!(std::io::stderr(), "Log file {} unavailable: {e}", path.display());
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
        log::warn!("Caught panic (thread {name}): {msg} ({at})");
        return;
    }
    let trace = Backtrace::capture();
    if trace.status() == BacktraceStatus::Captured {
        log::error!("PANIC (thread {name}): {msg} ({at})\n{trace}");
    } else {
        log::error!("PANIC (thread {name}): {msg} ({at})");
    }
    fatal(&tr(format!("internal error: {msg}"), format!("erreur interne : {msg}")));
}

/// Error Emogif cannot recover from: log it, tell the user (a background app
/// has no other way to do so), then exit.
pub fn fatal(msg: &str) -> ! {
    log::error!("Exiting: {msg}");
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

/// Runs `f`, catching a possible panic (`None`), which is logged without
/// stopping Emogif.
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
        assert_eq!(catch_panic(|| -> i32 { panic!("test panic") }), None);
        assert!(!CATCHING.get());
    }
}
