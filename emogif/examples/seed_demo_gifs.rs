//! Ajoute des GIFs de démonstration dans les dossiers d'émotions qui ne
//! contiennent pas encore de vrais GIFs : demo.gif, demo-2.gif...
//! Chaque variante change de couleur, de fond, de forme et de sens.
//!
//! cargo run --release --example seed_demo_gifs [-- <bibliothèque>] [--count N]

use gif::{Encoder, Frame, Repeat};
use std::{fs::File, path::Path, path::PathBuf};

const PALETTE: [[u8; 3]; 8] = [
    [255, 200, 40],  // jaune
    [255, 90, 140],  // rose
    [255, 120, 30],  // orange
    [70, 200, 110],  // vert
    [90, 170, 255],  // bleu
    [190, 120, 255], // violet
    [235, 60, 60],   // rouge
    [120, 200, 230], // bleu clair
];
const BACKGROUNDS: [[u8; 3]; 4] = [[40, 40, 90], [30, 70, 60], [80, 35, 55], [45, 45, 45]];

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let count: usize = args
        .iter()
        .position(|a| a == "--count")
        .and_then(|i| args.get(i + 1))
        .and_then(|v| v.parse().ok())
        .unwrap_or(1);
    let root = args
        .iter()
        .find(|a| !a.starts_with("--") && a.parse::<usize>().is_err())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var_os("USERPROFILE").unwrap()).join("Emogif"));

    let mut dirs: Vec<PathBuf> = std::fs::read_dir(&root)
        .expect("bibliothèque introuvable : lance emogif une première fois")
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir() && !p.file_name().unwrap().to_string_lossy().starts_with('.'))
        .collect();
    dirs.sort();

    for (i, dir) in dirs.iter().enumerate() {
        // On ne touche pas aux dossiers qui ont déjà de vrais GIFs.
        let has_real_gif = std::fs::read_dir(dir).unwrap().flatten().any(|e| {
            let name = e.file_name().to_string_lossy().to_lowercase();
            name.ends_with(".gif") && !name.starts_with("demo")
        });
        if has_real_gif {
            continue;
        }
        for v in 0..count {
            let name = if v == 0 {
                "demo.gif".to_string()
            } else {
                format!("demo-{}.gif", v + 1)
            };
            let out = dir.join(name);
            if !out.exists() {
                write_gif(&out, i, v);
                println!("{}", out.display());
            }
        }
    }
}

fn write_gif(path: &Path, emotion: usize, variant: usize) {
    const S: u16 = 160;
    const FRAMES: usize = 24;
    let ball = PALETTE[(emotion + variant) % PALETTE.len()];
    let bg = BACKGROUNDS[variant % BACKGROUNDS.len()];
    let square = variant % 2 == 1;
    let dir = if variant % 3 == 2 { -1.0 } else { 1.0 };
    let size = 16.0 + (variant % 3) as f32 * 7.0;

    let mut file = File::create(path).unwrap();
    let mut enc = Encoder::new(&mut file, S, S, &[]).unwrap();
    enc.set_repeat(Repeat::Infinite).unwrap();
    for f in 0..FRAMES {
        let t = dir * f as f32 / FRAMES as f32 * std::f32::consts::TAU;
        let (cx, cy) = (80.0 + 48.0 * t.cos(), 80.0 + 48.0 * t.sin());
        let mut rgba = Vec::with_capacity(S as usize * S as usize * 4);
        for y in 0..S {
            for x in 0..S {
                let (dx, dy) = ((x as f32 - cx).abs(), (y as f32 - cy).abs());
                let inside = if square { dx.max(dy) < size } else { dx.hypot(dy) < size };
                let c = if inside { ball } else { bg };
                rgba.extend_from_slice(&[c[0], c[1], c[2], 255]);
            }
        }
        let mut frame = Frame::from_rgba_speed(S, S, &mut rgba, 10);
        frame.delay = 4;
        enc.write_frame(&frame).unwrap();
    }
}
