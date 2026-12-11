#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod audio;
mod cache;
mod drag_drop;
mod library;
mod theme;
mod updater;

use std::sync::Arc;

use app::SoundBrowserApp;
use eframe::egui::IconData;

fn build_waveform_icon() -> IconData {
    let size = 64u32;
    let rgba = render_waveform_icon(size);
    IconData {
        rgba,
        width: size,
        height: size,
    }
}

fn render_waveform_icon(size: u32) -> Vec<u8> {
    let mut rgba = vec![0u8; (size * size * 4) as usize];
    let s = size as f32;
    let scale = s / 64.0;

    let blend_px = |buf: &mut [u8], x: i32, y: i32, r: f32, g: f32, b: f32, a: f32| {
        if x >= 0 && y >= 0 && (x as u32) < size && (y as u32) < size {
            let idx = ((y as u32 * size + x as u32) * 4) as usize;
            let alpha = (a / 255.0).clamp(0.0, 1.0);
            let inv = 1.0 - alpha;
            buf[idx] = (buf[idx] as f32 * inv + r * alpha).clamp(0.0, 255.0) as u8;
            buf[idx + 1] = (buf[idx + 1] as f32 * inv + g * alpha).clamp(0.0, 255.0) as u8;
            buf[idx + 2] = (buf[idx + 2] as f32 * inv + b * alpha).clamp(0.0, 255.0) as u8;
            buf[idx + 3] = buf[idx + 3].max((alpha * 255.0) as u8);
        }
    };

    // Rounded square with a bright, glowing WhatsApp-style vibrant green gradient
    let radius = 14.0 * scale;
    let border_w = (2.0 * scale).max(1.0);
    for y in 0..size {
        for x in 0..size {
            let fx = x as f32 + 0.5;
            let fy = y as f32 + 0.5;
            let dx = (radius - fx).max(0.0).max(fx - (s - radius));
            let dy = (radius - fy).max(0.0).max(fy - (s - radius));
            let dist = (dx * dx + dy * dy).sqrt();
            let edge_aa = (radius - dist + 0.5).clamp(0.0, 1.0);
            if edge_aa > 0.0 {
                let idx = ((y * size + x) * 4) as usize;
                // Diagonal + vertical luminous green gradient (#5FF77A -> #25D366 -> #14B558)
                let t = ((fy / s) * 0.72 + (fx / s) * 0.28).clamp(0.0, 1.0);
                let mut r = 95.0 * (1.0 - t) + 20.0 * t;
                let mut g = 247.0 * (1.0 - t) + 181.0 * t;
                let mut b = 122.0 * (1.0 - t) + 88.0 * t;

                // Soft central radial glow behind the waveform
                let cx = (fx / s - 0.5) * 2.0;
                let cy = (fy / s - 0.48) * 2.0;
                let center_dist = (cx * cx + cy * cy).sqrt();
                let center_glow = (1.0 - center_dist * 0.85).max(0.0).powf(1.6) * 0.42;
                r = r + (185.0 - r) * center_glow;
                g = g + (255.0 - g) * center_glow;
                b = b + (200.0 - b) * center_glow;

                // Bright luminous rim/border
                let inner_edge = radius - border_w;
                let rim = ((dist - inner_edge + 0.5) / border_w).clamp(0.0, 1.0);
                if rim > 0.0 {
                    let top_boost = (1.0 - fy / s) * 0.45 + 0.55;
                    let br = 155.0 + 75.0 * top_boost;
                    let bg = 255.0;
                    let bb = 185.0 + 55.0 * top_boost;
                    let rim_mix = rim * 0.75;
                    r = r * (1.0 - rim_mix) + br * rim_mix;
                    g = g * (1.0 - rim_mix) + bg * rim_mix;
                    b = b * (1.0 - rim_mix) + bb * rim_mix;
                }

                rgba[idx] = r.clamp(0.0, 255.0) as u8;
                rgba[idx + 1] = g.clamp(0.0, 255.0) as u8;
                rgba[idx + 2] = b.clamp(0.0, 255.0) as u8;
                rgba[idx + 3] = (edge_aa * 255.0).clamp(0.0, 255.0) as u8;
            }
        }
    }

    // Subtle luminous center line
    let mid_y = (size / 2) as i32;
    let margin = (5.0 * scale).round() as i32;
    for x in margin..(size as i32 - margin) {
        blend_px(&mut rgba, x, mid_y, 14.0, 115.0, 52.0, 130.0);
    }

    // Wide, soft white-mint glow halo behind waveform bars
    if size <= 24 {
        // Dedicated small-icon layout so bars stay separated and crisp at 16x16–24x24
        const SMALL_HEIGHTS: [f32; 5] = [0.28, 0.62, 0.80, 0.56, 0.36];
        let bar_w = (size as f32 / 16.0).round().max(1.0) as i32;
        let step = ((size as f32 - 4.0 * scale) / SMALL_HEIGHTS.len() as f32).max((bar_w + 1) as f32);
        let start_x = ((size as f32 - (SMALL_HEIGHTS.len() as f32 - 1.0) * step - bar_w as f32) * 0.5).round();
        for (i, &frac) in SMALL_HEIGHTS.iter().enumerate() {
            let bx = (start_x + i as f32 * step).round() as i32;
            let bh = (s * 0.42 * frac).max(2.0);
            let top = (s * 0.5 - bh).floor() as i32;
            let bot = (s * 0.5 + bh).ceil() as i32;
            for y in top..bot {
                for x in bx..(bx + bar_w) {
                    blend_px(&mut rgba, x + 1, y + 1, 10.0, 90.0, 40.0, 95.0);
                }
            }
            for y in top..bot {
                for x in bx..(bx + bar_w) {
                    blend_px(&mut rgba, x, y, 255.0, 255.0, 255.0, 255.0);
                }
            }
        }
    } else {
        const HEIGHTS: [f32; 13] = [5.0, 11.0, 19.0, 13.0, 24.0, 15.0, 8.0, 21.0, 26.0, 16.0, 11.0, 20.0, 8.0];
        let glow_pad = (3.5 * scale).ceil() as i32;
        let bar_w = (2.0 * scale).max(1.0);
        for (i, &h) in HEIGHTS.iter().enumerate() {
            let bx = (8.0 + i as f32 * 4.0) * scale;
            let bh = h * scale;
            let top = (s * 0.5 - bh).max(4.0 * scale);
            let bot = (s * 0.5 + bh).min(s - 4.0 * scale);
            let x0 = (bx - glow_pad as f32).floor() as i32;
            let x1 = (bx + bar_w + glow_pad as f32).ceil() as i32;
            let y0 = (top - glow_pad as f32).floor() as i32;
            let y1 = (bot + glow_pad as f32).ceil() as i32;
            for y in y0..=y1 {
                for x in x0..=x1 {
                    let fx = x as f32 + 0.5;
                    let fy = y as f32 + 0.5;
                    let dx = (bx - fx).max(0.0).max(fx - (bx + bar_w));
                    let dy = (top - fy).max(0.0).max(fy - bot);
                    let d = (dx * dx + dy * dy).sqrt() / (glow_pad as f32);
                    if d < 1.0 {
                        let falloff = (1.0 - d).powf(2.0);
                        blend_px(&mut rgba, x, y, 225.0, 255.0, 235.0, falloff * 115.0);
                    }
                }
            }
        }

        // Crisp bright white waveform bars with a soft green-tinted shadow
        let shadow_off = scale.round().max(1.0) as i32;
        for (i, &h) in HEIGHTS.iter().enumerate() {
            let bx = (8.0 + i as f32 * 4.0) * scale;
            let bh = h * scale;
            let top = (s * 0.5 - bh).max(4.0 * scale);
            let bot = (s * 0.5 + bh).min(s - 5.0 * scale);
            let x0 = bx.floor() as i32;
            let x1 = (bx + bar_w).ceil() as i32;
            let y0 = top.floor() as i32;
            let y1 = bot.ceil() as i32;
            for y in y0..y1 {
                for x in x0..x1 {
                    blend_px(&mut rgba, x + shadow_off, y + shadow_off, 10.0, 90.0, 40.0, 110.0);
                }
            }
            for y in y0..y1 {
                for x in x0..x1 {
                    blend_px(&mut rgba, x, y, 255.0, 255.0, 255.0, 255.0);
                }
            }
        }
    }

    // Vibrant glowing coral-red playhead
    let ph_x = 26.0 * scale;
    let ph_w = (2.0 * scale).max(1.0);
    let ph_top = (4.0 * scale).round() as i32;
    let ph_bot = (s - 4.0 * scale).round() as i32;
    let ph_glow = (2.0 * scale).ceil() as i32;
    for y in ph_top..ph_bot {
        for x in (ph_x.floor() as i32 - ph_glow)..=(ph_x.ceil() as i32 + ph_glow) {
            let fx = x as f32 + 0.5;
            let dx = (ph_x - fx).max(0.0).max(fx - (ph_x + ph_w));
            let d = (dx / ph_glow as f32).clamp(0.0, 1.0);
            if d < 1.0 {
                let falloff = (1.0 - d).powf(2.0);
                blend_px(&mut rgba, x, y, 255.0, 110.0, 95.0, falloff * 110.0);
            }
        }
        for x in (ph_x.floor() as i32)..(ph_x + ph_w).ceil() as i32 {
            blend_px(&mut rgba, x, y, 255.0, 72.0, 62.0, 255.0);
        }
    }

    rgba
}

#[cfg(windows)]
fn create_hicon_from_rgba(size: u32, rgba: &[u8]) -> Option<windows::Win32::UI::WindowsAndMessaging::HICON> {
    use windows::Win32::UI::WindowsAndMessaging::CreateIcon;

    let mut bgra = Vec::with_capacity(rgba.len());
    for px in rgba.chunks_exact(4) {
        bgra.push(px[2]);
        bgra.push(px[1]);
        bgra.push(px[0]);
        bgra.push(px[3]);
    }
    let and_stride = ((size + 31) / 32) * 4;
    let and_mask = vec![0u8; (and_stride * size) as usize];
    unsafe {
        CreateIcon(
            None,
            size as i32,
            size as i32,
            1,
            32,
            and_mask.as_ptr(),
            bgra.as_ptr(),
        )
        .ok()
    }
}

/// Sets native `ICON_SMALL` (title bar) and `ICON_BIG` (Alt+Tab/taskbar) at exact system metrics
/// so Windows does not downscale a single 64x64 icon into a blurry 16x16 title-bar icon.
#[cfg(windows)]
pub(crate) fn apply_crisp_titlebar_icon(cc: &eframe::CreationContext<'_>) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        GetSystemMetrics, SendMessageW, ICON_BIG, ICON_SMALL, SM_CXICON, SM_CXSMICON, WM_SETICON,
    };

    let Ok(handle) = cc.window_handle() else {
        return;
    };
    let RawWindowHandle::Win32(win32) = handle.as_raw() else {
        return;
    };
    let hwnd = HWND(win32.hwnd.get() as *mut _);

    unsafe {
        let sm_size = (GetSystemMetrics(SM_CXSMICON) as u32).max(16);
        let lg_size = (GetSystemMetrics(SM_CXICON) as u32).max(32);

        if let Some(h_small) = create_hicon_from_rgba(sm_size, &render_waveform_icon(sm_size)) {
            SendMessageW(hwnd, WM_SETICON, WPARAM(ICON_SMALL as usize), LPARAM(h_small.0 as isize));
        }
        if let Some(h_big) = create_hicon_from_rgba(lg_size, &render_waveform_icon(lg_size)) {
            SendMessageW(hwnd, WM_SETICON, WPARAM(ICON_BIG as usize), LPARAM(h_big.0 as isize));
        }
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
