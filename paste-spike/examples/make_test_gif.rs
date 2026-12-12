//! Generates assets/test.gif: an animated test GIF (a spinning ball).
//! cargo run --example make_test_gif

use gif::{Encoder, Frame, Repeat};
use std::fs::File;

fn main() {
    const W: u16 = 160;
    const H: u16 = 160;
    const FRAMES: usize = 24;
    std::fs::create_dir_all("assets").unwrap();
    let mut out = File::create("assets/test.gif").unwrap();
    let mut enc = Encoder::new(&mut out, W, H, &[]).unwrap();
    enc.set_repeat(Repeat::Infinite).unwrap();

    for f in 0..FRAMES {
        let t = f as f32 / FRAMES as f32 * std::f32::consts::TAU;
        let (cx, cy) = (80.0 + 50.0 * t.cos(), 80.0 + 50.0 * t.sin());
        let mut rgba = Vec::with_capacity(W as usize * H as usize * 4);
        for y in 0..H {
            for x in 0..W {
                let d = ((x as f32 - cx).powi(2) + (y as f32 - cy).powi(2)).sqrt();
                if d < 22.0 {
                    rgba.extend_from_slice(&[255, 200, 40, 255]); // yellow ball
                } else {
                    rgba.extend_from_slice(&[40, 40, 90, 255]); // midnight blue background
                }
            }
        }
        let mut frame = Frame::from_rgba_speed(W, H, &mut rgba, 10);
        frame.delay = 4; // in hundredths of a second
        enc.write_frame(&frame).unwrap();
    }
    println!("assets/test.gif created");
}
