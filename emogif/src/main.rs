// Version finale : application de fond, sans fenêtre de console.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! Emogif — une roue de GIFs aussi rapide que des emojis.
//!
//! Application de fond (pas de fenêtre de console en version finale) ; lancée
//! depuis un terminal, elle y écrit quand même son journal.
//!
//! emogif [--library <dossier>]
//!        [--snapshot <image.bmp> [--hover E] [--gif G] [--page P] [--scale S]
//!                                [--copy-mode] [--toast]]
//!
//! --library   bibliothèque à utiliser (défaut : %USERPROFILE%\Emogif)
//! --snapshot  dessine la roue dans un fichier BMP et quitte (pour le
//!             développement : vérifier le rendu sans l'afficher)
//! --probe [N] affiche chaque seconde, pendant N s (défaut 20), si le
//!             curseur est dans une zone de texte : clique dans tes
//!             applications pour vérifier la détection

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
mod startup;
mod tray;
mod wheel;

use std::path::{Path, PathBuf};

use windows::{
    Win32::{
        Foundation::{ERROR_ALREADY_EXISTS, GetLastError},
        System::{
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
    // Coordonnées en pixels physiques, roue nette sur les écrans à 150 %.
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        // Lancée depuis un terminal : on y écrit le journal.
        let _ = AttachConsole(ATTACH_PARENT_PROCESS);
    }
    // Langue de Windows en attendant la configuration (messages d'erreur).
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
        log::info!("Bibliothèque créée : {}", root.display());
    }
    let cfg = config::load(&root);
    lang::set(cfg.language);

    if let Some(i) = args.iter().position(|a| a == "--probe") {
        let secs = args.get(i + 1).and_then(|v| v.parse().ok()).unwrap_or(20u64);
        let uia = focus::init_uia()
            .map_err(|e| eprintln!("UI Automation indisponible : {e}"))
            .ok();
        for _ in 0..secs {
            let v = focus::detect(uia.as_ref());
            println!("{} — {}", if v.is_text { "TEXTE    " } else { "pas texte" }, v.detail);
            std::thread::sleep(std::time::Duration::from_secs(1));
        }
        return;
    }

    if let Some(out) = arg(&args, "--snapshot") {
        let num = |name| arg(&args, name).and_then(|v| v.parse::<usize>().ok());
        let scale = arg(&args, "--scale").and_then(|s| s.parse().ok()).unwrap_or(1.0);
        let sel = (num("--hover"), num("--gif"), num("--page").unwrap_or(0));
        if let Err(e) = snapshot(&root, Path::new(&out), sel, scale) {
            eprintln!("Snapshot impossible : {e}");
            std::process::exit(1);
        }
        return;
    }

    // Une seule instance : sinon, deux roues s'ouvriraient l'une sur l'autre
    // (par ex. lancement au démarrage + lancement à la main).
    unsafe {
        let _instance = CreateMutexW(None, true, w!("Local\\Emogif.Instance"));
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let text = lang::tr(
                "Emogif is already running: its 😂 icon is next to the clock.",
                "Emogif est déjà lancé : son icône 😂 est près de l'horloge.",
            );
            MessageBoxW(None, &HSTRING::from(text), w!("Emogif"), MB_OK | MB_ICONINFORMATION);
            return;
        }
        // Le mutex vit jusqu'à la fin du processus.
        std::mem::forget(_instance);
    }

    let emotions = library::load(&root);
    log::info!(
        "Emogif {} — bibliothèque : {}",
        env!("CARGO_PKG_VERSION"),
        root.display()
    );
    for e in &emotions {
        log::info!(
            "  {} {:<12} {} GIF(s)",
            e.emoji.as_deref().unwrap_or("·"),
            e.label,
            e.gifs.len()
        );
    }
    log::info!("Déclencheur : {}", cfg.trigger_text);

    if let Err(e) = overlay::run(root, cfg) {
        logging::fatal(&e.message());
    }
}

/// Dessine la roue et l'écrit en BMP 24 bits sur fond gris.
fn snapshot(
    root: &Path,
    out: &Path,
    (hover, gif, page): (Option<usize>, Option<usize>, usize),
    scale: f32,
) -> Result<(), String> {
    let emotions = library::load(root);
    let mut r = render::Renderer::new().map_err(|e| e.to_string())?;
    r.ensure_size(scale).map_err(|e| e.to_string())?;
    // Miniatures décodées tout de suite (pas de thread ici).
    let mut thumbs = std::collections::HashMap::new();
    if let Some(e) = hover.and_then(|e| emotions.get(e)) {
        for p in e.page(page) {
            let frames = media::decode(p, media::MAX_SIDE, true)?;
            thumbs.insert(p.clone(), r.bitmap(&frames[0]).map_err(|e| e.to_string())?);
        }
    }
    let copy_mode = std::env::args().any(|a| a == "--copy-mode");
    let view = overlay::build_view(&emotions, hover, gif, page, copy_mode, |p| thumbs.get(p));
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
    bmp.extend_from_slice(&(n as i32).to_le_bytes()); // de bas en haut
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
                // Composition d'un pixel prémultiplié sur le fond.
                bmp.push((px[i + c] as u32 + bg[c] * (255 - a) / 255).min(255) as u8);
            }
        }
        bmp.extend(std::iter::repeat_n(0u8, row - n * 3));
    }
    std::fs::write(out, bmp).map_err(|e| e.to_string())
}
