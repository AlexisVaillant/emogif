//! Draws the wheel with Direct2D + DirectWrite into a 32-bit image
//! (premultiplied alpha), then put on screen with UpdateLayeredWindow.

use std::{f32::consts::PI, ffi::c_void, ptr::null_mut};

use windows::{
    Win32::{
        Foundation::{COLORREF, HWND, POINT, RECT, SIZE},
        Graphics::{
            Direct2D::{
                Common::{
                    D2D_RECT_F, D2D_SIZE_F, D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F,
                    D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_CLOSED, D2D1_FIGURE_END_OPEN,
                    D2D1_PIXEL_FORMAT,
                },
                D2D1_ARC_SEGMENT, D2D1_ARC_SIZE_LARGE, D2D1_ARC_SIZE_SMALL, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                D2D1_BITMAP_PROPERTIES, D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT, D2D1_ELLIPSE,
                D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_FEATURE_LEVEL_DEFAULT, D2D1_RENDER_TARGET_PROPERTIES,
                D2D1_RENDER_TARGET_TYPE_SOFTWARE, D2D1_RENDER_TARGET_USAGE_NONE, D2D1_ROUNDED_RECT,
                D2D1_SWEEP_DIRECTION_CLOCKWISE, D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE,
                D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE, D2D1CreateFactory, ID2D1Bitmap, ID2D1DCRenderTarget, ID2D1Factory,
                ID2D1PathGeometry, ID2D1RenderTarget, ID2D1SolidColorBrush,
            },
            DirectWrite::{
                DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT,
                DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_MEASURING_MODE_NATURAL,
                DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TRIMMING,
                DWRITE_TRIMMING_GRANULARITY_CHARACTER, DWRITE_WORD_WRAPPING_NO_WRAP, DWriteCreateFactory,
                IDWriteFactory, IDWriteTextFormat,
            },
            Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
            Gdi::{
                AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION, CreateBitmap,
                CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, HBITMAP, HDC,
                SelectObject,
            },
        },
        UI::WindowsAndMessaging::{CreateIconIndirect, HICON, ICONINFO, ULW_ALPHA, UpdateLayeredWindow},
    },
    core::{PCWSTR, Result, w},
};
use windows_numerics::{Matrix3x2, Vector2};

use crate::{library::Emotion, media::Frame, wheel};

const BASE: D2D1_COLOR_F = rgba(0.10, 0.10, 0.14, 0.88);
const ACCENT: D2D1_COLOR_F = rgba(0.49, 0.36, 1.0, 0.97);
const CENTER: D2D1_COLOR_F = rgba(0.06, 0.06, 0.09, 0.95);
const OUTLINE: D2D1_COLOR_F = rgba(1.0, 1.0, 1.0, 0.10);
const SHADOW: D2D1_COLOR_F = rgba(0.0, 0.0, 0.0, 0.22);
const TEXT: D2D1_COLOR_F = rgba(1.0, 1.0, 1.0, 0.95);
const TEXT_DIM: D2D1_COLOR_F = rgba(1.0, 1.0, 1.0, 0.62);
const RING_BAND: D2D1_COLOR_F = rgba(0.10, 0.10, 0.14, 0.72);
const PLACEHOLDER: D2D1_COLOR_F = rgba(0.20, 0.20, 0.27, 0.95);
/// Copy mode (no text field): orange.
const AMBER: D2D1_COLOR_F = rgba(1.0, 0.68, 0.20, 1.0);

/// Ring of GIFs of the hovered emotion (current page).
pub struct Ring<'a> {
    pub emotion: usize,
    /// Image to draw for each GIF (None until decoded).
    pub slots: Vec<Option<&'a ID2D1Bitmap>>,
    pub hovered: Option<usize>,
}

/// Everything needed to draw the wheel.
pub struct View<'a> {
    pub emotions: &'a [Emotion],
    /// Image of each emotion, drawn instead of its emoji (None: emoji, or
    /// the first letter of its name).
    pub icons: Vec<Option<&'a ID2D1Bitmap>>,
    pub hover: Option<usize>,
    pub ring: Option<Ring<'a>>,
    pub title: String,
    pub sub: String,
    /// No text field: the GIF will be copied, not pasted.
    pub copy_mode: bool,
}

/// Software (CPU) rendering: a hardware target is lost when the graphics
/// driver restarts (update, resume from sleep, remote desktop) and the wheel
/// would no longer show. The image is small and goes through system memory
/// anyway (`UpdateLayeredWindow`): the CPU is plenty.
const RT_PROPS: D2D1_RENDER_TARGET_PROPERTIES = D2D1_RENDER_TARGET_PROPERTIES {
    r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
    pixelFormat: D2D1_PIXEL_FORMAT {
        format: DXGI_FORMAT_B8G8R8A8_UNORM,
        alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
    },
    dpiX: 0.0,
    dpiY: 0.0,
    usage: D2D1_RENDER_TARGET_USAGE_NONE,
    minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
};

const fn rgba(r: f32, g: f32, b: f32, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r, g, b, a }
}

fn p(x: f32, y: f32) -> Vector2 {
    Vector2 { X: x, Y: y }
}

fn rect_at(cx: f32, cy: f32, w: f32, h: f32) -> D2D_RECT_F {
    D2D_RECT_F {
        left: cx - w / 2.0,
        top: cy - h / 2.0,
        right: cx + w / 2.0,
        bottom: cy + h / 2.0,
    }
}

fn utf16(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

/// Creates a Direct2D bitmap from a decoded frame, for render target `rt`.
pub fn create_bitmap(rt: &ID2D1RenderTarget, f: &Frame) -> Result<ID2D1Bitmap> {
    let props = D2D1_BITMAP_PROPERTIES {
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
        },
        dpiX: 96.0,
        dpiY: 96.0,
    };
    unsafe {
        rt.CreateBitmap(
            D2D_SIZE_U {
                width: f.w,
                height: f.h,
            },
            Some(f.bgra.as_ptr() as *const c_void),
            f.w * 4,
            &props,
        )
    }
}

/// Draws `b` as large as fits in `area`, centered, its proportions kept.
pub fn draw_picture(rt: &ID2D1RenderTarget, b: &ID2D1Bitmap, area: D2D_RECT_F) {
    let (w, h) = (area.right - area.left, area.bottom - area.top);
    unsafe {
        let size = b.GetSize();
        let s = (w / size.width).min(h / size.height);
        let dest = rect_at(
            (area.left + area.right) / 2.0,
            (area.top + area.bottom) / 2.0,
            size.width * s,
            size.height * s,
        );
        rt.DrawBitmap(b, Some(&dest), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
    }
}

pub struct Renderer {
    factory: ID2D1Factory,
    rt: ID2D1DCRenderTarget,
    brush: ID2D1SolidColorBrush,
    emoji: IDWriteTextFormat,
    letter: IDWriteTextFormat,
    label: IDWriteTextFormat,
    title: IDWriteTextFormat,
    sub: IDWriteTextFormat,
    memdc: HDC,
    dib: Option<HBITMAP>,
    bits: *mut u8,
    /// Image side in physical pixels.
    pub px: i32,
    scale: f32,
}

fn text_format(
    dw: &IDWriteFactory,
    family: PCWSTR,
    size: f32,
    weight: DWRITE_FONT_WEIGHT,
) -> Result<IDWriteTextFormat> {
    unsafe {
        let f = dw.CreateTextFormat(
            family,
            None,
            weight,
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            size,
            w!("fr-ca"),
        )?;
        f.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
        f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
        f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
        let trimming = DWRITE_TRIMMING {
            granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
            delimiter: 0,
            delimiterCount: 0,
        };
        f.SetTrimming(&trimming, None)?;
        Ok(f)
    }
}

impl Renderer {
    pub fn new() -> Result<Self> {
        unsafe {
            let factory: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let rt = factory.CreateDCRenderTarget(&RT_PROPS)?;
            // ClearType does not work on a transparent background.
            rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let brush = rt.CreateSolidColorBrush(&TEXT, None)?;

            let dw: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let ui = w!("Segoe UI");
            let mut r = Self {
                emoji: text_format(&dw, w!("Segoe UI Emoji"), 38.0, DWRITE_FONT_WEIGHT_NORMAL)?,
                letter: text_format(&dw, ui, 32.0, DWRITE_FONT_WEIGHT_SEMI_BOLD)?,
                label: text_format(&dw, ui, 12.5, DWRITE_FONT_WEIGHT_SEMI_BOLD)?,
                title: text_format(&dw, ui, 15.0, DWRITE_FONT_WEIGHT_SEMI_BOLD)?,
                sub: text_format(&dw, ui, 11.0, DWRITE_FONT_WEIGHT_NORMAL)?,
                factory,
                rt,
                brush,
                memdc: CreateCompatibleDC(None),
                dib: None,
                bits: null_mut(),
                px: 0,
                scale: 1.0,
            };
            // Bind a target right away: Direct2D bitmaps (thumbnails) can then
            // be created before the first draw.
            r.ensure_size(1.0)?;
            r.rt.BindDC(
                r.memdc,
                &RECT {
                    left: 0,
                    top: 0,
                    right: r.px,
                    bottom: r.px,
                },
            )?;
            Ok(r)
        }
    }

    /// Fits the image to the display scale (100 %, 150 %...).
    pub fn ensure_size(&mut self, scale: f32) -> Result<()> {
        let px = (wheel::SIZE * scale).ceil() as i32;
        self.scale = scale;
        if px == self.px && self.dib.is_some() {
            return Ok(());
        }
        unsafe {
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: px,
                    biHeight: -px, // top-down
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits: *mut c_void = null_mut();
            let dib = CreateDIBSection(Some(self.memdc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)?;
            SelectObject(self.memdc, dib.into());
            if let Some(old) = self.dib.replace(dib) {
                let _ = DeleteObject(old.into());
            }
            self.bits = bits as *mut u8;
            self.px = px;
        }
        Ok(())
    }

    /// Premultiplied BGRA pixels of the last image.
    pub fn pixels(&self) -> &[u8] {
        unsafe { std::slice::from_raw_parts(self.bits, (self.px * self.px * 4) as usize) }
    }

    fn color(&self, c: D2D1_COLOR_F) -> &ID2D1SolidColorBrush {
        unsafe { self.brush.SetColor(&c) };
        &self.brush
    }

    /// Ring sector between `a0` and `a1`, with a constant gap in pixels.
    fn sector(&self, c: f32, r_in: f32, r_out: f32, a0: f32, a1: f32) -> Result<ID2D1PathGeometry> {
        let (go, gi) = (wheel::GAP / 2.0 / r_out, wheel::GAP / 2.0 / r_in);
        let (o0, o1, i0, i1) = (a0 + go, a1 - go, a0 + gi, a1 - gi);
        let at = |r: f32, a: f32| p(c + r * a.cos(), c + r * a.sin());
        let arc_size = |a: f32, b: f32| {
            if b - a > PI {
                D2D1_ARC_SIZE_LARGE
            } else {
                D2D1_ARC_SIZE_SMALL
            }
        };
        unsafe {
            let geom = self.factory.CreatePathGeometry()?;
            let sink = geom.Open()?;
            sink.BeginFigure(at(r_out, o0), D2D1_FIGURE_BEGIN_FILLED);
            sink.AddArc(&D2D1_ARC_SEGMENT {
                point: at(r_out, o1),
                size: D2D_SIZE_F {
                    width: r_out,
                    height: r_out,
                },
                rotationAngle: 0.0,
                sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                arcSize: arc_size(o0, o1),
            });
            sink.AddLine(at(r_in, i1));
            sink.AddArc(&D2D1_ARC_SEGMENT {
                point: at(r_in, i0),
                size: D2D_SIZE_F {
                    width: r_in,
                    height: r_in,
                },
                rotationAngle: 0.0,
                sweepDirection: D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE,
                arcSize: arc_size(i0, i1),
            });
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            sink.Close()?;
            Ok(geom)
        }
    }

    fn text(&self, s: &str, fmt: &IDWriteTextFormat, rect: D2D_RECT_F, color: D2D1_COLOR_F) {
        unsafe {
            self.rt.DrawText(
                &utf16(s),
                fmt,
                &rect,
                self.color(color),
                D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }
    }

    /// Creates a Direct2D bitmap from a decoded frame.
    pub fn bitmap(&self, f: &Frame) -> Result<ID2D1Bitmap> {
        create_bitmap(&self.rt, f)
    }

    /// An image scaled to fit a `side` × `side` square centered on
    /// (cx, cy), its proportions kept.
    fn picture(&self, b: &ID2D1Bitmap, cx: f32, cy: f32, side: f32) {
        draw_picture(&self.rt, b, rect_at(cx, cy, side, side));
    }

    /// Rounded square thumbnail, image cropped to fill ("cover").
    fn thumb(&self, cx: f32, cy: f32, side: f32, bmp: Option<&ID2D1Bitmap>, hovered: bool) -> Result<()> {
        let r = rect_at(cx, cy, side, side);
        let rr = D2D1_ROUNDED_RECT {
            rect: r,
            radiusX: 10.0,
            radiusY: 10.0,
        };
        unsafe {
            if hovered {
                // Glow behind the hovered thumbnail.
                let halo = D2D1_ROUNDED_RECT {
                    rect: rect_at(cx, cy + 2.0, side + 10.0, side + 10.0),
                    radiusX: 14.0,
                    radiusY: 14.0,
                };
                self.rt.FillRoundedRectangle(&halo, self.color(SHADOW));
            }
            self.rt.FillRoundedRectangle(&rr, self.color(PLACEHOLDER));
            match bmp {
                Some(b) => {
                    let size = b.GetSize();
                    let s = (side / size.width).max(side / size.height);
                    let brush = self.rt.CreateBitmapBrush(b, None, None)?;
                    brush.SetInterpolationMode(D2D1_BITMAP_INTERPOLATION_MODE_LINEAR);
                    brush.SetTransform(&Matrix3x2 {
                        M11: s,
                        M12: 0.0,
                        M21: 0.0,
                        M22: s,
                        M31: r.left + (side - size.width * s) / 2.0,
                        M32: r.top + (side - size.height * s) / 2.0,
                    });
                    self.rt.FillRoundedRectangle(&rr, &brush);
                }
                None => self.text("…", &self.title, r, TEXT_DIM),
            }
            if hovered {
                self.rt.DrawRoundedRectangle(&rr, self.color(ACCENT), 3.0, None);
            } else {
                self.rt.DrawRoundedRectangle(&rr, self.color(OUTLINE), 1.0, None);
            }
        }
        Ok(())
    }

    pub fn draw(&self, v: &View) -> Result<()> {
        let rt = &self.rt;
        let c = wheel::SIZE / 2.0;
        let n = v.emotions.len();
        unsafe {
            rt.BindDC(
                self.memdc,
                &RECT {
                    left: 0,
                    top: 0,
                    right: self.px,
                    bottom: self.px,
                },
            )?;
            rt.SetDpi(96.0 * self.scale, 96.0 * self.scale);
            rt.BeginDraw();
            rt.Clear(Some(&rgba(0.0, 0.0, 0.0, 0.0)));

            // Soft shadow under the wheel.
            for (grow, alpha) in [(14.0, 0.35), (8.0, 0.6), (3.0, 1.0)] {
                let r = wheel::R_OUT + grow;
                let mut s = SHADOW;
                s.a *= alpha;
                rt.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: p(c, c + 3.0),
                        radiusX: r,
                        radiusY: r,
                    },
                    self.color(s),
                );
            }

            // Background of the GIF ring, under the sectors.
            if let Some(ring) = &v.ring {
                let mid = wheel::mid_angle(n, ring.emotion);
                let (lo, hi) = wheel::slot_range(ring.slots.len());
                let band = self.sector(
                    c,
                    wheel::R_OUT + 6.0,
                    wheel::RING_R + wheel::THUMB * 0.72 + 6.0, // square corners included
                    mid + (lo as f32 - 0.5) * wheel::SLOT,
                    mid + (hi as f32 + 0.5) * wheel::SLOT,
                )?;
                rt.FillGeometry(&band, self.color(RING_BAND), None);
            }

            for (i, emo) in v.emotions.iter().enumerate() {
                let hovered = v.hover == Some(i);
                let (a0, a1) = wheel::span(n, i);
                let r_out = wheel::R_OUT + if hovered { 8.0 } else { 0.0 };
                let geom = self.sector(c, wheel::R_IN, r_out, a0, a1)?;
                rt.FillGeometry(&geom, self.color(if hovered { ACCENT } else { BASE }), None);
                rt.DrawGeometry(&geom, self.color(OUTLINE), 1.0, None);

                let mid = wheel::mid_angle(n, i);
                let rm = (wheel::R_IN + wheel::R_OUT) / 2.0 + 6.0 + if hovered { 4.0 } else { 0.0 };
                let (ex, ey) = (c + rm * mid.cos(), c + rm * mid.sin());
                let has_label = !emo.label.is_empty();
                let icon_y = if has_label { ey - 9.0 } else { ey };
                match (v.icons.get(i).copied().flatten(), &emo.emoji) {
                    (Some(image), _) => self.picture(image, ex, icon_y, 44.0),
                    (None, Some(e)) => self.text(e, &self.emoji, rect_at(ex, icon_y, 70.0, 52.0), TEXT),
                    (None, None) => {
                        let first: String = emo.title().chars().take(1).collect::<String>().to_uppercase();
                        self.text(&first, &self.letter, rect_at(ex, icon_y, 70.0, 52.0), TEXT)
                    }
                }
                if has_label {
                    let col = if hovered { TEXT } else { TEXT_DIM };
                    self.text(&emo.label, &self.label, rect_at(ex, ey + 24.0, 84.0, 18.0), col);
                }
            }

            // Thumbnails: the hovered one last, on top of its neighbors.
            if let Some(ring) = &v.ring {
                let mid = wheel::mid_angle(n, ring.emotion);
                let order = (0..ring.slots.len())
                    .filter(|&i| Some(i) != ring.hovered)
                    .chain(ring.hovered.filter(|&h| h < ring.slots.len()));
                for i in order {
                    let a = wheel::slot_angle(mid, i);
                    let hovered = ring.hovered == Some(i);
                    let (rr, side) = if hovered {
                        (wheel::RING_R + 6.0, wheel::THUMB * wheel::THUMB_ZOOM)
                    } else {
                        (wheel::RING_R, wheel::THUMB)
                    };
                    self.thumb(c + rr * a.cos(), c + rr * a.sin(), side, ring.slots[i], hovered)?;
                }
            }

            // Center: reminder of the selection.
            let rc = wheel::R_IN - 6.0;
            let disc = D2D1_ELLIPSE {
                point: p(c, c),
                radiusX: rc,
                radiusY: rc,
            };
            rt.FillEllipse(&disc, self.color(CENTER));
            let ring_color = match (v.copy_mode, v.hover.is_some()) {
                (true, _) => AMBER,
                (false, true) => ACCENT,
                (false, false) => OUTLINE,
            };
            rt.DrawEllipse(&disc, self.color(ring_color), if v.copy_mode { 2.5 } else { 1.5 }, None);
            let tw = 2.0 * rc - 12.0;
            self.text(&v.title, &self.title, rect_at(c, c - 7.0, tw, 22.0), TEXT);
            self.text(
                &v.sub,
                &self.sub,
                rect_at(c, c + 13.0, tw, 16.0),
                if v.copy_mode { AMBER } else { TEXT_DIM },
            );

            rt.EndDraw(None, None)?;
        }
        Ok(())
    }

    /// The Emogif face (two mirrored G's under two ^ eyes), as in the SVG
    /// logo: open strokes on a 512-unit canvas.
    /// `slit`: half the distance between the two vertical strokes (24 in
    /// the logo, wider in small icons so that the gap stays visible).
    fn face(&self, slit: f32) -> Result<ID2D1PathGeometry> {
        let arc = |x, y, sweep| D2D1_ARC_SEGMENT {
            point: p(x, y),
            size: D2D_SIZE_F {
                width: 200.0,
                height: 200.0,
            },
            rotationAngle: 0.0,
            sweepDirection: sweep,
            arcSize: D2D1_ARC_SIZE_SMALL,
        };
        unsafe {
            let geom = self.factory.CreatePathGeometry()?;
            let sink = geom.Open()?;
            // Each half of the circle runs from the top opening down to the
            // bottom, climbs up next to the center, then turns outwards.
            let bottom_y = 256.0 + (200.0f32 * 200.0 - slit * slit).sqrt();
            for (top_x, bottom_x, bar_x, sweep) in [
                (214.42, 256.0 - slit, 150.0, D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE),
                (297.58, 256.0 + slit, 362.0, D2D1_SWEEP_DIRECTION_CLOCKWISE),
            ] {
                sink.BeginFigure(p(top_x, 60.37), D2D1_FIGURE_BEGIN_HOLLOW);
                sink.AddArc(&arc(bottom_x, bottom_y, sweep));
                sink.AddLine(p(bottom_x, 330.0));
                sink.AddLine(p(bar_x, 330.0));
                sink.EndFigure(D2D1_FIGURE_END_OPEN);
            }
            for x in [184.0, 328.0] {
                sink.BeginFigure(p(x - 38.0, 210.0), D2D1_FIGURE_BEGIN_HOLLOW);
                sink.AddLine(p(x, 162.0));
                sink.AddLine(p(x + 38.0, 210.0));
                sink.EndFigure(D2D1_FIGURE_END_OPEN);
            }
            sink.Close()?;
            Ok(geom)
        }
    }

    /// Emogif badge (the face inside a disc of the opposite color), `px`
    /// pixels wide: top-down BGRA, non-premultiplied alpha. `dark_disc`:
    /// black disc and white face, for light backgrounds.
    pub fn icon_pixels(&self, px: i32, dark_disc: bool) -> Result<Vec<u8>> {
        unsafe {
            let dc = CreateCompatibleDC(None);
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: px,
                    biHeight: -px,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits: *mut c_void = null_mut();
            let dib = CreateDIBSection(Some(dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)?;
            let old = SelectObject(dc, dib.into());

            // Draw on the 512-unit canvas of the SVG logo, whatever the size.
            let rt = self.factory.CreateDCRenderTarget(&RT_PROPS)?;
            rt.BindDC(
                dc,
                &RECT {
                    left: 0,
                    top: 0,
                    right: px,
                    bottom: px,
                },
            )?;
            let dpi = 96.0 * px as f32 / 512.0;
            rt.SetDpi(dpi, dpi);
            let (black, white) = (rgba(0.0, 0.0, 0.0, 1.0), rgba(1.0, 1.0, 1.0, 1.0));
            let (disc, ink) = if dark_disc { (black, white) } else { (white, black) };
            let disc_brush = rt.CreateSolidColorBrush(&disc, None)?;
            let ink_brush = rt.CreateSolidColorBrush(&ink, None)?;
            // Stroke of the logo (28), thickened in small icons to stay
            // above about 1.25 pixel instead of turning into a blur.
            let stroke = (640.0 / px as f32).max(28.0);
            let face = self.face(stroke.max(24.0))?;
            rt.BeginDraw();
            rt.Clear(Some(&rgba(0.0, 0.0, 0.0, 0.0)));
            rt.FillEllipse(
                &D2D1_ELLIPSE {
                    point: p(256.0, 256.0),
                    radiusX: 256.0,
                    radiusY: 256.0,
                },
                &disc_brush,
            );
            // Face scaled so that the margin between its circle and the edge
            // of the disc equals the stroke width (outer edge 200 + stroke/2).
            let s = 256.0 / (200.0 + 1.5 * stroke);
            rt.SetTransform(&Matrix3x2 {
                M11: s,
                M12: 0.0,
                M21: 0.0,
                M22: s,
                M31: 256.0 * (1.0 - s),
                M32: 256.0 * (1.0 - s),
            });
            // Default stroke style: flat caps and miter joins, as in the SVG.
            rt.DrawGeometry(&face, &ink_brush, stroke, None);
            rt.EndDraw(None, None)?;

            // Icons expect non-premultiplied alpha.
            let mut pixels = std::slice::from_raw_parts(bits as *const u8, (px * px * 4) as usize).to_vec();
            for p in pixels.as_chunks_mut::<4>().0 {
                let a = p[3] as u32;
                if a > 0 && a < 255 {
                    for c in &mut p[..3] {
                        *c = ((*c as u32 * 255) / a).min(255) as u8;
                    }
                }
            }
            SelectObject(dc, old);
            let _ = DeleteObject(dib.into());
            let _ = DeleteDC(dc);
            Ok(pixels)
        }
    }

    /// Emogif badge as an icon, `px` pixels wide, for the notification area.
    pub fn make_icon(&self, px: i32, dark_disc: bool) -> Result<HICON> {
        let pixels = self.icon_pixels(px, dark_disc)?;
        unsafe {
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: px,
                    biHeight: -px,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits: *mut c_void = null_mut();
            let dib = CreateDIBSection(None, &bmi, DIB_RGB_COLORS, &mut bits, None, 0)?;
            std::ptr::copy_nonoverlapping(pixels.as_ptr(), bits as *mut u8, pixels.len());
            let mask = CreateBitmap(px, px, 1, 1, None);
            let icon = CreateIconIndirect(&ICONINFO {
                fIcon: true.into(),
                xHotspot: 0,
                yHotspot: 0,
                hbmMask: mask,
                hbmColor: dib,
            });
            let _ = DeleteObject(mask.into());
            let _ = DeleteObject(dib.into());
            icon
        }
    }

    /// Small message ("GIF copied...") in the center of the window.
    pub fn draw_toast(&self, text: &str) -> Result<()> {
        let rt = &self.rt;
        let c = wheel::SIZE / 2.0;
        let (w, h) = (300.0, 46.0);
        unsafe {
            rt.BindDC(
                self.memdc,
                &RECT {
                    left: 0,
                    top: 0,
                    right: self.px,
                    bottom: self.px,
                },
            )?;
            rt.SetDpi(96.0 * self.scale, 96.0 * self.scale);
            rt.BeginDraw();
            rt.Clear(Some(&rgba(0.0, 0.0, 0.0, 0.0)));
            let shadow = D2D1_ROUNDED_RECT {
                rect: rect_at(c, c + 3.0, w + 8.0, h + 8.0),
                radiusX: 27.0,
                radiusY: 27.0,
            };
            rt.FillRoundedRectangle(&shadow, self.color(SHADOW));
            let pill = D2D1_ROUNDED_RECT {
                rect: rect_at(c, c, w, h),
                radiusX: h / 2.0,
                radiusY: h / 2.0,
            };
            rt.FillRoundedRectangle(&pill, self.color(CENTER));
            rt.DrawRoundedRectangle(&pill, self.color(AMBER), 2.0, None);
            self.text(text, &self.title, rect_at(c, c, w - 24.0, h), TEXT);
            rt.EndDraw(None, None)?;
        }
        Ok(())
    }

    /// Puts the last image on screen, top-left corner at `origin`.
    pub fn present(&self, hwnd: HWND, origin: POINT) -> Result<()> {
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        unsafe {
            UpdateLayeredWindow(
                hwnd,
                None,
                Some(&origin),
                Some(&SIZE {
                    cx: self.px,
                    cy: self.px,
                }),
                Some(self.memdc),
                Some(&POINT { x: 0, y: 0 }),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            )
        }
    }
}
