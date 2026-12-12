//! Decodes GIFs into images ready to draw (premultiplied BGRA, scaled down
//! for the wheel).
//!
//! Optimized GIFs only store the area that changes from one frame to the
//! next: each full frame is rebuilt on a canvas, following each frame's
//! disposal method.

use std::{fs::File, io::BufReader, path::Path};

use gif::{ColorOutput, DecodeOptions, DisposalMethod};
use windows::{
    Win32::{
        Foundation::GENERIC_READ,
        Graphics::Imaging::{
            CLSID_WICImagingFactory, GUID_ContainerFormatIco, GUID_WICPixelFormat32bppPBGRA, IWICBitmapFrameDecode,
            IWICImagingFactory, WICBitmapDitherTypeNone, WICBitmapInterpolationModeFant, WICBitmapPaletteTypeCustom,
            WICDecodeMetadataCacheOnDemand,
        },
        System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance},
    },
    core::HSTRING,
};

/// Maximum side of decoded images, in pixels: enough for a zoomed thumbnail
/// on a 150 % display, without blowing up memory.
pub const MAX_SIDE: u32 = 192;
/// Memory guard for very long GIFs.
const MAX_FRAMES: usize = 400;
/// Memory guard for huge or corrupt GIFs: the header can claim up to
/// 65535 × 65535 pixels (a 17 GB canvas).
const MAX_CANVAS_PX: usize = 4096 * 4096;

/// Largest side of an emotion's image, in pixels: sharp on a 200 % display.
pub const ICON_SIDE: u32 = 128;

pub struct Frame {
    pub w: u32,
    pub h: u32,
    /// BGRA, premultiplied alpha, `w * h * 4` bytes.
    pub bgra: Vec<u8>,
    pub delay_ms: u32,
}

/// Decodes the first frame only (`first_only`) or the whole animation.
pub fn decode(path: &Path, max_side: u32, first_only: bool) -> Result<Vec<Frame>, String> {
    let file = File::open(path).map_err(|e| e.to_string())?;
    let mut opts = DecodeOptions::new();
    opts.set_color_output(ColorOutput::RGBA);
    let mut dec = opts.read_info(BufReader::new(file)).map_err(|e| e.to_string())?;
    let (w, h) = (dec.width() as usize, dec.height() as usize);
    if w == 0 || h == 0 {
        return Err("empty GIF".into());
    }
    if w * h > MAX_CANVAS_PX {
        return Err(format!("GIF too large ({w} × {h})"));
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
                    continue; // transparent pixel: keep the canvas
                }
                let d = ((ft + y) * w + fl + x) * 4;
                canvas[d..d + 4].copy_from_slice(&f.buffer[s..s + 4]);
            }
        }

        // Delay in hundredths of a second; 0 or 1 means "as fast as
        // possible", which browsers show at 100 ms.
        let delay_ms = if f.delay < 2 { 100 } else { f.delay as u32 * 10 };
        frames.push(shrink(&canvas, w, h, max_side, delay_ms));
        if first_only || frames.len() >= MAX_FRAMES {
            break;
        }

        match f.dispose {
            DisposalMethod::Background => {
                // A frame can overflow the canvas, or even lie entirely
                // outside it (malformed file): clamp to the canvas.
                let (x0, x1) = (fl.min(w), (fl + fw).min(w));
                for y in ft.min(h)..(ft + fh).min(h) {
                    canvas[(y * w + x0) * 4..(y * w + x1) * 4].fill(0);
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
        return Err("no frames".into());
    }
    Ok(frames)
}

/// Scales down (box average) and converts RGBA → premultiplied BGRA.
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
    Frame {
        w: nw as u32,
        h: nh as u32,
        bgra: out,
        delay_ms,
    }
}

/// Reads an image (PNG, ICO, JPG, BMP, GIF...) with the Windows decoders,
/// scaled down to fit `max_side`. For an ICO file, its largest image. The
/// calling thread must have initialized COM.
pub fn load_image(path: &Path, max_side: u32) -> Result<Frame, String> {
    let err = |e: windows::core::Error| e.message();
    unsafe {
        let wic: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).map_err(err)?;
        let decoder = wic
            .CreateDecoderFromFilename(
                &HSTRING::from(path.as_os_str()),
                None,
                GENERIC_READ,
                WICDecodeMetadataCacheOnDemand,
            )
            .map_err(err)?;
        let size = |f: &IWICBitmapFrameDecode| {
            let (mut w, mut h) = (0, 0);
            f.GetSize(&mut w, &mut h).map(|_| (w, h))
        };
        let mut frame = decoder.GetFrame(0).map_err(err)?;
        if decoder.GetContainerFormat().map_err(err)? == GUID_ContainerFormatIco {
            for i in 1..decoder.GetFrameCount().map_err(err)?.min(32) {
                let other = decoder.GetFrame(i).map_err(err)?;
                let (a, b) = (size(&other).map_err(err)?, size(&frame).map_err(err)?);
                if a.0 * a.1 > b.0 * b.1 {
                    frame = other;
                }
            }
        }
        let (w, h) = size(&frame).map_err(err)?;
        if w == 0 || h == 0 {
            return Err("empty image".into());
        }
        let scale = (max_side as f32 / w.max(h) as f32).min(1.0);
        let (tw, th) = (
            ((w as f32 * scale).round() as u32).max(1),
            ((h as f32 * scale).round() as u32).max(1),
        );
        let scaler = wic.CreateBitmapScaler().map_err(err)?;
        scaler
            .Initialize(&frame, tw, th, WICBitmapInterpolationModeFant)
            .map_err(err)?;
        let converter = wic.CreateFormatConverter().map_err(err)?;
        converter
            .Initialize(
                &scaler,
                &GUID_WICPixelFormat32bppPBGRA,
                WICBitmapDitherTypeNone,
                None,
                0.0,
                WICBitmapPaletteTypeCustom,
            )
            .map_err(err)?;
        let mut bgra = vec![0u8; (tw * th * 4) as usize];
        converter.CopyPixels(std::ptr::null(), tw * 4, &mut bgra).map_err(err)?;
        Ok(Frame {
            w: tw,
            h: th,
            bgra,
            delay_ms: 0,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shrinks_and_premultiplies() {
        // 2x2: opaque red, half-transparent red, 2 transparent.
        let rgba = [255, 0, 0, 255, 255, 0, 0, 128, 0, 0, 0, 0, 0, 0, 0, 0];
        let f = shrink(&rgba, 2, 2, 192, 50);
        assert_eq!((f.w, f.h), (2, 2));
        assert_eq!(&f.bgra[0..4], &[0, 0, 255, 255]);
        assert_eq!(&f.bgra[4..8], &[0, 0, 128, 128]);
        let f = shrink(&rgba, 2, 2, 1, 50);
        assert_eq!((f.w, f.h), (1, 1));
        assert_eq!(f.bgra[3], 95); // (255 + 128) / 4
    }

    /// Writes a test GIF: a `w × h` canvas, one opaque 2 × 2 frame per given
    /// `(left, top)` position.
    fn write_gif(name: &str, w: u16, h: u16, frames: &[(u16, u16)], dispose: DisposalMethod) -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!("emogif-test-{}-{name}.gif", std::process::id()));
        let file = File::create(&path).unwrap();
        let mut enc = gif::Encoder::new(file, w, h, &[0, 0, 0, 255, 0, 0]).unwrap();
        for &(left, top) in frames {
            let frame = gif::Frame {
                left,
                top,
                width: 2,
                height: 2,
                dispose,
                buffer: std::borrow::Cow::Owned(vec![1; 4]),
                ..Default::default()
            };
            enc.write_frame(&frame).unwrap();
        }
        path
    }

    #[test]
    fn tolerates_frames_outside_the_canvas() {
        // Malformed file: frames placed beyond the 4 × 4 canvas, which used
        // to make the "Background" disposal panic.
        for dispose in [
            DisposalMethod::Background,
            DisposalMethod::Previous,
            DisposalMethod::Keep,
        ] {
            let path = write_gif("outside", 4, 4, &[(10, 0), (3, 3), (0, 10), (60000, 60000)], dispose);
            let frames = decode(&path, MAX_SIDE, false);
            let _ = std::fs::remove_file(&path);
            assert_eq!(frames.map(|f| f.len()), Ok(4), "{dispose:?}");
        }
    }

    #[test]
    fn background_disposal_clears_only_the_frame() {
        // Frame 1 at (0, 0), disposed; frame 2 at (2, 2): in the end, only
        // the bottom-right corner is red.
        let path = write_gif("clear", 4, 4, &[(0, 0), (2, 2)], DisposalMethod::Background);
        let frames = decode(&path, MAX_SIDE, false).unwrap();
        let _ = std::fs::remove_file(&path);
        let alpha = |f: &Frame, x: usize, y: usize| f.bgra[(y * 4 + x) * 4 + 3];
        assert_eq!((alpha(&frames[0], 0, 0), alpha(&frames[0], 3, 3)), (255, 0));
        assert_eq!((alpha(&frames[1], 0, 0), alpha(&frames[1], 3, 3)), (0, 255));
    }

    #[test]
    fn rejects_huge_canvas_without_allocating() {
        let path = write_gif("huge", 65535, 65535, &[(0, 0)], DisposalMethod::Keep);
        let result = decode(&path, MAX_SIDE, true);
        let _ = std::fs::remove_file(&path);
        assert!(result.is_err_and(|e| e.contains("too large")));
    }

    #[test]
    fn loads_images_with_windows() {
        unsafe {
            let _ =
                windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
        }
        // 24-bit BMP, 4 × 2, bottom-up: a red row under a blue row.
        let (w, h) = (4u32, 2u32);
        let row = (w * 3).div_ceil(4) * 4;
        let mut bmp = Vec::new();
        bmp.extend_from_slice(b"BM");
        bmp.extend_from_slice(&(54 + row * h).to_le_bytes());
        bmp.extend_from_slice(&[0; 4]);
        bmp.extend_from_slice(&54u32.to_le_bytes());
        bmp.extend_from_slice(&40u32.to_le_bytes());
        bmp.extend_from_slice(&w.to_le_bytes());
        bmp.extend_from_slice(&h.to_le_bytes());
        bmp.extend_from_slice(&1u16.to_le_bytes());
        bmp.extend_from_slice(&24u16.to_le_bytes());
        bmp.extend_from_slice(&[0; 24]);
        for bgr in [[0u8, 0, 255], [255, 0, 0]] {
            for _ in 0..w {
                bmp.extend_from_slice(&bgr);
            }
            bmp.extend(std::iter::repeat_n(0, (row - w * 3) as usize));
        }
        let path = std::env::temp_dir().join(format!("emogif-test-{}-icon.bmp", std::process::id()));
        std::fs::write(&path, bmp).unwrap();

        let full = load_image(&path, 128).unwrap();
        assert_eq!((full.w, full.h), (4, 2));
        assert_eq!(&full.bgra[0..4], &[255, 0, 0, 255], "top row is blue");
        assert_eq!(&full.bgra[16..20], &[0, 0, 255, 255], "bottom row is red");
        let small = load_image(&path, 2).unwrap();
        assert_eq!((small.w, small.h), (2, 1));
        std::fs::remove_file(&path).unwrap();

        assert!(load_image(&path, 128).is_err(), "missing file");
    }
}
