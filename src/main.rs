#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod audio;
mod cache;
mod drag_drop;
mod library;
mod updater;

use std::sync::Arc;

use app::SoundBrowserApp;
use eframe::egui::IconData;

fn build_waveform_icon() -> IconData {
    let size = 64u32;
    let mut rgba = vec![0u8; (size * size * 4) as usize];

    let blend_px = |buf: &mut [u8], x: u32, y: u32, r: u8, g: u8, b: u8, a: u8| {
        if x < size && y < size {
            let idx = ((y * size + x) * 4) as usize;
            let alpha = a as f32 / 255.0;
            let inv = 1.0 - alpha;
            buf[idx] = (buf[idx] as f32 * inv + r as f32 * alpha) as u8;
            buf[idx + 1] = (buf[idx + 1] as f32 * inv + g as f32 * alpha) as u8;
            buf[idx + 2] = (buf[idx + 2] as f32 * inv + b as f32 * alpha) as u8;
            buf[idx + 3] = buf[idx + 3].max(a);
        }
    };

    // Rounded square with a rich emerald gradient + crisp bright border
    let radius = 12.0_f32;
    let s = size as f32;
    for y in 0..size {
        for x in 0..size {
            let fx = x as f32 + 0.5;
            let fy = y as f32 + 0.5;
            let dx = (radius - fx).max(0.0).max(fx - (s - radius));
            let dy = (radius - fy).max(0.0).max(fy - (s - radius));
            let dist = (dx * dx + dy * dy).sqrt();
            if dist <= radius {
                let is_border = dist >= radius - 2.0
                    || x <= 1
                    || x >= size - 2
                    || y <= 1
                    || y >= size - 2;
                let idx = ((y * size + x) * 4) as usize;
                if is_border && dist >= radius - 2.2 {
                    rgba[idx] = 110;
                    rgba[idx + 1] = 235;
                    rgba[idx + 2] = 155;
                    rgba[idx + 3] = 255;
                } else {
                    // Radial/vertical emerald gradient
                    let v = 1.0 - (fy / s) * 0.45;
                    let r = (22.0 + 34.0 * v) as u8;
                    let g = (68.0 + 68.0 * v) as u8;
                    let b = (44.0 + 42.0 * v) as u8;
                    rgba[idx] = r;
                    rgba[idx + 1] = g;
                    rgba[idx + 2] = b;
                    rgba[idx + 3] = 255;
                }
            }
        }
    }

    // Subtle dark center line
    for x in 5..(size - 5) {
        blend_px(&mut rgba, x, size / 2, 12, 30, 20, 180);
    }

    // Soft glow behind waveform bars
    const HEIGHTS: [u32; 13] = [5, 11, 19, 13, 24, 15, 8, 21, 26, 16, 11, 20, 8];
    for (i, &h) in HEIGHTS.iter().enumerate() {
        let cx = 8 + (i as u32) * 4;
        let top = (size / 2).saturating_sub(h + 2);
        let bot = (size / 2 + h + 2).min(size - 4);
        for x in cx.saturating_sub(1)..=(cx + 2) {
            for y in top..bot {
                blend_px(&mut rgba, x, y, 120, 255, 180, 45);
            }
        }
    }

    // Crisp bright white waveform bars with a 1px dark shadow
    for (i, &h) in HEIGHTS.iter().enumerate() {
        let bx = 8 + (i as u32) * 4;
        let top = (size / 2).saturating_sub(h);
        let bot = (size / 2 + h).min(size - 5);
        for y in top..bot {
            blend_px(&mut rgba, bx + 2, y + 1, 10, 25, 16, 140);
            blend_px(&mut rgba, bx, y, 245, 255, 248, 255);
            blend_px(&mut rgba, bx + 1, y, 245, 255, 248, 255);
        }
    }

    // Vibrant coral-red playhead with dark outline
    for y in 4..(size - 4) {
        blend_px(&mut rgba, 25, y, 20, 20, 20, 180);
        blend_px(&mut rgba, 28, y, 20, 20, 20, 180);
        blend_px(&mut rgba, 26, y, 255, 68, 58, 255);
        blend_px(&mut rgba, 27, y, 255, 68, 58, 255);
    }

    IconData {
        rgba,
        width: size,
        height: size,
    }
}

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_inner_size([1280.0, 800.0])
            .with_min_inner_size([860.0, 560.0])
            .with_icon(Arc::new(build_waveform_icon()))
            .with_title("sfxlib"),
        ..Default::default()
    };

    eframe::run_native(
        "sfxlib",
        options,
        Box::new(|cc| Ok(Box::new(SoundBrowserApp::new(cc)))),
    )
}
