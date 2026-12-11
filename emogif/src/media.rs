//! Décodage des GIFs en images prêtes à afficher (BGRA prémultiplié,
//! réduites pour la roue).
//!
//! Les GIFs optimisés ne stockent que la zone qui change d'une image à
//! l'autre : on recompose chaque image complète sur un canevas en respectant
//! la méthode d'effacement (« disposal ») de chaque image.

use std::{fs::File, io::BufReader, path::Path};

use gif::{ColorOutput, DecodeOptions, DisposalMethod};

/// Côté maximal des images décodées, en pixels : assez pour une miniature
/// agrandie sur un écran à 150 %, sans exploser la mémoire.
pub const MAX_SIDE: u32 = 192;
/// Garde-fou mémoire pour les très longs GIFs.
const MAX_FRAMES: usize = 400;

pub struct Frame {
    pub w: u32,
    pub h: u32,
    /// BGRA, alpha prémultiplié, `w * h * 4` octets.
    pub bgra: Vec<u8>,
    pub delay_ms: u32,
}

/// Décode la première image seulement (`first_only`) ou toute l'animation.
pub fn decode(path: &Path, max_side: u32, first_only: bool) -> Result<Vec<Frame>, String> {
    let file = File::open(path).map_err(|e| e.to_string())?;
    let mut opts = DecodeOptions::new();
    opts.set_color_output(ColorOutput::RGBA);
    let mut dec = opts.read_info(BufReader::new(file)).map_err(|e| e.to_string())?;
    let (w, h) = (dec.width() as usize, dec.height() as usize);
    if w == 0 || h == 0 {
        return Err("GIF vide".into());
    }

    let mut canvas = vec![0u8; w * h * 4];
    let mut frames = Vec::new();
    while let Some(f) = dec.read_next_frame().map_err(|e| e.to_string())? {
        let (fl, ft, fw, fh) = (f.left as usize, f.top as usize, f.width as usize, f.height as usize);
        let backup = (f.dispose == DisposalMethod::Previous).then(|| canvas.clone());

        for y in 0..fh.min(h.saturating_sub(ft)) {
            for x in 0..fw.min(w.saturating_sub(fl)) {
                let s = (y * fw + x) * 4;
                if f.buffer[s + 3] == 0 {
                    continue; // pixel transparent : on garde le canevas
                }
                let d = ((ft + y) * w + fl + x) * 4;
                canvas[d..d + 4].copy_from_slice(&f.buffer[s..s + 4]);
            }
        }

        // Délai en centièmes ; 0 ou 1 = « au plus vite », que les navigateurs
        // affichent à 100 ms.
        let delay_ms = if f.delay < 2 { 100 } else { f.delay as u32 * 10 };
        frames.push(shrink(&canvas, w, h, max_side, delay_ms));
        if first_only || frames.len() >= MAX_FRAMES {
            break;
        }

        match f.dispose {
            DisposalMethod::Background => {
                for y in ft..(ft + fh).min(h) {
                    let row = y * w;
                    canvas[(row + fl) * 4..(row + (fl + fw).min(w)) * 4].fill(0);
                }
            }
            DisposalMethod::Previous => {
                if let Some(b) = backup {
                    canvas = b;
                }
            }
            _ => {}
        }
    }
    if frames.is_empty() {
        return Err("aucune image".into());
    }
    Ok(frames)
}

/// Réduit (moyenne par blocs) et convertit RGBA → BGRA prémultiplié.
fn shrink(rgba: &[u8], w: usize, h: usize, max_side: u32, delay_ms: u32) -> Frame {
    let s = (max_side as f32 / w.max(h) as f32).min(1.0);
    let nw = ((w as f32 * s).round() as usize).max(1);
    let nh = ((h as f32 * s).round() as usize).max(1);
    let mut out = vec![0u8; nw * nh * 4];
    for y in 0..nh {
        let (y0, y1) = (y * h / nh, ((y + 1) * h / nh).max(y * h / nh + 1));
        for x in 0..nw {
            let (x0, x1) = (x * w / nw, ((x + 1) * w / nw).max(x * w / nw + 1));
            let (mut r, mut g, mut b, mut a, mut n) = (0u64, 0u64, 0u64, 0u64, 0u64);
            for sy in y0..y1 {
                for sx in x0..x1 {
                    let p = &rgba[(sy * w + sx) * 4..][..4];
                    let pa = p[3] as u64;
                    r += p[0] as u64 * pa;
                    g += p[1] as u64 * pa;
                    b += p[2] as u64 * pa;
                    a += pa;
                    n += 1;
                }
            }
            let o = &mut out[(y * nw + x) * 4..][..4];
            o[0] = (b / (255 * n)) as u8;
            o[1] = (g / (255 * n)) as u8;
            o[2] = (r / (255 * n)) as u8;
            o[3] = (a / n) as u8;
        }
    }
    Frame { w: nw as u32, h: nh as u32, bgra: out, delay_ms }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shrinks_and_premultiplies() {
        // 2x2 : rouge opaque, rouge à moitié transparent, 2 transparents.
        let rgba = [255, 0, 0, 255, 255, 0, 0, 128, 0, 0, 0, 0, 0, 0, 0, 0];
        let f = shrink(&rgba, 2, 2, 192, 50);
        assert_eq!((f.w, f.h), (2, 2));
        assert_eq!(&f.bgra[0..4], &[0, 0, 255, 255]);
        assert_eq!(&f.bgra[4..8], &[0, 0, 128, 128]);
        let f = shrink(&rgba, 2, 2, 1, 50);
        assert_eq!((f.w, f.h), (1, 1));
        assert_eq!(f.bgra[3], 95); // (255 + 128) / 4
    }
}
