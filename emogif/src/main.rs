// Release build: background application, no console window.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! Emogif — a GIF wheel as fast as emojis.
//!
//! Background application (no console window in release builds); started
//! from a terminal, it still writes its log there.
//!
//! ```text
//! emogif [--library <folder>]
//!        [--snapshot <image.bmp> [--hover E] [--gif G] [--page P] [--scale S]
//!                                [--copy-mode] [--toast]]
//!        [--probe [N]]
//!        [--export-icon <emogif.ico> [--white]]
//!
//! --library   library to use (default: %USERPROFILE%\Emogif)
//! --snapshot  draws the wheel into a BMP file and exits (for development:
//!             check the rendering without showing it)
//! --export-icon writes the badge as a multi-size ICO file (black disc, or
//!             white with --white) and exits: regenerates assets/emogif.ico,
//!             the icon of emogif.exe
//! --probe [N] prints every second, for N s (default 20), whether the caret
//!             is in a text field: click around in your applications to
//!             check the detection
//! ```

mod config;
mod decoder;
mod focus;
mod hook;
mod importer;
mod lang;
mod library;
mod logging;
mod media;
mod overlay;
mod paste;
mod recent;
mod render;
mod settings;
mod startup;
mod tray;
mod update;
mod wheel;

use std::path::{Path, PathBuf};

use windows::{
    Win32::{
        Foundation::{ERROR_ALREADY_EXISTS, GetLastError},
        System::{
            Com::{COINIT_APARTMENTTHREADED, CoInitializeEx},
            Console::{ATTACH_PARENT_PROCESS, AttachConsole},
            Threading::CreateMutexW,
        },
        UI::{
            HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext},
            WindowsAndMessaging::{MB_ICONINFORMATION, MB_OK, MessageBoxW},
        },
    },
    core::{HSTRING, w},
};

fn arg(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1).cloned())
}

fn main() {
    // Coordinates in physical pixels: a sharp wheel on 150 % displays.
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        // Started from a terminal: write the log there.
        let _ = AttachConsole(ATTACH_PARENT_PROCESS);
    }
    // Windows language until the configuration is read (error messages).
    lang::set(lang::Language::Auto);
    let args: Vec<String> = std::env::args().skip(1).collect();
    let root = arg(&args, "--library")
        .map(PathBuf::from)
        .unwrap_or_else(config::default_root);
    let first_run = match config::ensure_root(&root) {
        Ok(first_run) => first_run,
        Err(e) => logging::fatal(&format!("{} : {e}", root.display())),
    };
    logging::init(&root);
    if first_run {
        log::info!("Library created: {}", root.display());
    }
    let cfg = config::load(&root);
    lang::set(cfg.language);
    config::migrate(&root);

    if let Some(i) = args.iter().position(|a| a == "--probe") {
        let secs = args.get(i + 1).and_then(|v| v.parse().ok()).unwrap_or(20u64);
        let uia = focus::init_uia()
            .map_err(|e| eprintln!("UI Automation unavailable: {e}"))
            .ok();
        for _ in 0..secs {
            let v = focus::detect(uia.as_ref());
            println!("{} — {}", if v.is_text { "TEXT    " } else { "not text" }, v.detail);
            std::thread::sleep(std::time::Duration::from_secs(1));
        }
        return;
    }

    // COM on this thread, single-threaded as the Windows file pickers
    // require: images of the emotions, folder and image pickers.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }

    if let Some(out) = arg(&args, "--snapshot") {
        let num = |name| arg(&args, name).and_then(|v| v.parse::<usize>().ok());
        let scale = arg(&args, "--scale").and_then(|s| s.parse().ok()).unwrap_or(1.0);
        let sel = (num("--hover"), num("--gif"), num("--page").unwrap_or(0));
        if let Err(e) = snapshot(&root, Path::new(&out), sel, scale) {
            eprintln!("Snapshot failed: {e}");
            std::process::exit(1);
        }
        return;
    }

    if let Some(out) = arg(&args, "--export-icon") {
        let white = args.iter().any(|a| a == "--white");
        if let Err(e) = export_icon(Path::new(&out), !white) {
            eprintln!("Icon export failed: {e}");
            std::process::exit(1);
        }
        return;
    }

    // A single instance: otherwise two wheels would open on top of each other
    // (e.g. started with Windows + started by hand).
    unsafe {
        let _instance = CreateMutexW(None, true, w!("Local\\Emogif.Instance"));
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let text = lang::tr(
                "Emogif is already running: its icon is next to the clock.",
                "Emogif est déjà lancé : son icône est près de l'horloge.",
            );
            MessageBoxW(None, &HSTRING::from(text), w!("Emogif"), MB_OK | MB_ICONINFORMATION);
            return;
        }
        // The mutex lives until the process ends.
        std::mem::forget(_instance);
    }

    let emotions = library::load(&cfg.emotions, &root);
    log::info!("Emogif {} — library: {}", env!("CARGO_PKG_VERSION"), root.display());
    for e in &emotions {
        let icon = match (&e.emoji, &e.image) {
            (Some(emoji), _) => emoji.as_str(),
            (None, Some(_)) => "▣",
            (None, None) => "·",
        };
        log::info!(
            "  {icon} {:<12} {} GIF(s) — {}",
            e.title(),
            e.gifs.len(),
            e.folder.display()
        );
    }
    log::info!("Trigger: {}", cfg.trigger_text);

    if let Err(e) = overlay::run(root, cfg) {
        logging::fatal(&e.message());
    }
}

/// Writes the badge as an ICO file holding the sizes Windows asks for, from
/// the small icons of the taskbar to the large ones of File Explorer. Each
/// image is a 32-bit bitmap with alpha (and an empty AND mask).
fn export_icon(out: &Path, dark_disc: bool) -> Result<(), String> {
    const SIZES: [u32; 8] = [16, 20, 24, 32, 40, 48, 64, 256];
    let r = render::Renderer::new().map_err(|e| e.to_string())?;
    let mut images = Vec::new();
    for px in SIZES {
        let pixels = r.icon_pixels(px as i32, dark_disc).map_err(|e| e.to_string())?;
        let n = px as usize;
        let mask_row = n.div_ceil(32) * 4;
        let mut img = Vec::with_capacity(40 + n * n * 4 + mask_row * n);
        img.extend_from_slice(&40u32.to_le_bytes());
        img.extend_from_slice(&px.to_le_bytes());
        img.extend_from_slice(&(px * 2).to_le_bytes()); // color + mask
        img.extend_from_slice(&1u16.to_le_bytes());
        img.extend_from_slice(&32u16.to_le_bytes());
        img.extend_from_slice(&[0u8; 24]);
        for y in (0..n).rev() {
            img.extend_from_slice(&pixels[y * n * 4..(y + 1) * n * 4]); // bottom-up
        }
        img.extend(std::iter::repeat_n(0u8, mask_row * n));
        images.push((px, img));
    }

    let mut ico = Vec::new();
    ico.extend_from_slice(&0u16.to_le_bytes());
    ico.extend_from_slice(&1u16.to_le_bytes()); // icon
    ico.extend_from_slice(&(images.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * images.len() as u32;
    for (px, img) in &images {
        let side = if *px >= 256 { 0 } else { *px as u8 }; // 0 means 256
        ico.extend_from_slice(&[side, side, 0, 0]);
        ico.extend_from_slice(&1u16.to_le_bytes()); // planes
        ico.extend_from_slice(&32u16.to_le_bytes()); // bits per pixel
        ico.extend_from_slice(&(img.len() as u32).to_le_bytes());
        ico.extend_from_slice(&offset.to_le_bytes());
        offset += img.len() as u32;
    }
    for (_, img) in &images {
        ico.extend_from_slice(img);
    }
    std::fs::write(out, ico).map_err(|e| e.to_string())
}

/// Draws the wheel and writes it as a 24-bit BMP over a gray background.
fn snapshot(
    root: &Path,
    out: &Path,
    (hover, gif, page): (Option<usize>, Option<usize>, usize),
    scale: f32,
) -> Result<(), String> {
    let cfg = config::load(root);
    let emotions = library::load(&cfg.emotions, root);
    let mut r = render::Renderer::new().map_err(|e| e.to_string())?;
    let mut icons = std::collections::HashMap::new();
    for path in emotions.iter().filter_map(|e| e.image.as_ref()) {
        let frame = media::load_image(path, media::ICON_SIDE)?;
        icons.insert(path.clone(), r.bitmap(&frame).map_err(|e| e.to_string())?);
    }
    r.ensure_size(scale).map_err(|e| e.to_string())?;
    // Thumbnails decoded right away (no thread here).
    let mut thumbs = std::collections::HashMap::new();
    if let Some(e) = hover.and_then(|e| emotions.get(e)) {
        for p in e.page(page) {
            let frames = media::decode(p, media::MAX_SIDE, true)?;
            thumbs.insert(p.clone(), r.bitmap(&frames[0]).map_err(|e| e.to_string())?);
        }
    }
    let copy_mode = std::env::args().any(|a| a == "--copy-mode");
    let view = overlay::build_view(
        &emotions,
        hover,
        gif,
        page,
        copy_mode,
        |p| thumbs.get(p),
        |p| icons.get(p),
    );
    if std::env::args().any(|a| a == "--toast") {
        r.draw_toast(overlay::copied_toast()).map_err(|e| e.to_string())?;
    } else {
        r.draw(&view).map_err(|e| e.to_string())?;
    }

    let n = r.px as usize;
    let row = (n * 3).div_ceil(4) * 4;
    let mut bmp = Vec::with_capacity(54 + row * n);
    let file_size = (54 + row * n) as u32;
    bmp.extend_from_slice(b"BM");
    bmp.extend_from_slice(&file_size.to_le_bytes());
    bmp.extend_from_slice(&0u32.to_le_bytes());
    bmp.extend_from_slice(&54u32.to_le_bytes());
    bmp.extend_from_slice(&40u32.to_le_bytes());
    bmp.extend_from_slice(&(n as i32).to_le_bytes());
    bmp.extend_from_slice(&(n as i32).to_le_bytes()); // bottom-up
    bmp.extend_from_slice(&1u16.to_le_bytes());
    bmp.extend_from_slice(&24u16.to_le_bytes());
    bmp.extend_from_slice(&[0u8; 24]);
    let px = r.pixels();
    let bg = [150u32, 150, 150];
    for y in (0..n).rev() {
        for x in 0..n {
            let i = (y * n + x) * 4;
            let a = px[i + 3] as u32;
            for c in 0..3 {
                // Composite a premultiplied pixel over the background.
                bmp.push((px[i + c] as u32 + bg[c] * (255 - a) / 255).min(255) as u8);
            }
        }
        bmp.extend(std::iter::repeat_n(0u8, row - n * 3));
    }
    std::fs::write(out, bmp).map_err(|e| e.to_string())
}
