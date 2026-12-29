//! Debug builds only: a screenshot of the window for design checks, without a screen recorder.
//!
//! `PHOECORD_GUI_SHOT=<file.png>` saves the window at `PHOECORD_GUI_SHOT_AT` seconds (default 2.5)
//! and closes it. `PHOECORD_GUI_SIZE=<w>x<h>` sets the window size, `PHOECORD_GUI_TAB=<n>` opens
//! tab `n` (0-based), `PHOECORD_GUI_NOONBOARD=1` skips the onboarding and the terms, and `PHOECORD_GUI_STEP=<n>` the onboarding step `n`.
//! `PHOECORD_GUI_ANDROID=<state>` shows the Android page in a state of `crate::android::State::pretend`.
//! `PHOECORD_GUI_FLOW=dialog|downloading|blocked` shows the Flow card's question or that state.
//! `PHOECORD_GUI_UPDATE=ready|waiting` acts as if an update were downloaded. Use with `--dry-run`
//! (and `--demo`) so nothing real is touched. Release builds compile none of it.

use crate::update::Note;
use eframe::egui;

#[derive(Clone, Copy)]
struct Asked(bool);

fn var(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

/// `PHOECORD_GUI_SIZE`, as the window's inner size.
pub fn size() -> Option<[f32; 2]> {
    let v = var("PHOECORD_GUI_SIZE")?;
    let (w, h) = v.split_once('x')?;
    Some([w.trim().parse().ok()?, h.trim().parse().ok()?])
}

pub fn tab() -> Option<usize> {
    var("PHOECORD_GUI_TAB")?.parse().ok()
}

/// `PHOECORD_GUI_NOONBOARD`: straight to the main window (no onboarding, terms taken as read).
pub fn main_window() -> bool {
    var("PHOECORD_GUI_NOONBOARD").is_some()
}

/// `PHOECORD_GUI_FLOW`: the Bypass tab's Flow card in a state that needs a real download.
pub fn flow() -> Option<String> {
    var("PHOECORD_GUI_FLOW")
}

/// `PHOECORD_GUI_ANDROID`: the Android page in a state that needs a real phone.
pub fn android() -> Option<String> {
    var("PHOECORD_GUI_ANDROID")
}

/// `PHOECORD_GUI_UPDATE`: a downloaded update, or one this start skipped because Discord is open.
pub fn update() -> Option<Note> {
    let v = "9.9.9".to_string();
    match var("PHOECORD_GUI_UPDATE")?.as_str() {
        "waiting" => Some(Note::Waiting(v)),
        _ => Some(Note::Ready(v)),
    }
}

pub fn step() -> Option<u8> {
    var("PHOECORD_GUI_STEP")?.parse().ok()
}

/// Call once per frame: asks for the screenshot when it is due and saves it when it arrives.
pub fn frame(ctx: &egui::Context) {
    let Some(path) = var("PHOECORD_GUI_SHOT") else {
        return;
    };
    let at: f64 = var("PHOECORD_GUI_SHOT_AT")
        .and_then(|v| v.parse().ok())
        .unwrap_or(2.5);
    // Something (the OS restoring the last frame) may resize the window after it opens.
    if let Some([w, h]) = size() {
        let r = ctx.content_rect();
        if (r.width() - w).abs() > 0.5 || (r.height() - h).abs() > 0.5 {
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(w, h)));
        }
    }
    let id = egui::Id::new("devshot");
    let asked = ctx.data(|d| d.get_temp::<Asked>(id)).is_some_and(|a| a.0);
    if !asked {
        if ctx.input(|i| i.time) >= at {
            ctx.data_mut(|d| d.insert_temp(id, Asked(true)));
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(Default::default()));
        }
        ctx.request_repaint();
        return;
    }
    let shot = ctx.input(|i| {
        i.events.iter().find_map(|e| match e {
            egui::Event::Screenshot { image, .. } => Some(image.clone()),
            _ => None,
        })
    });
    if let Some(img) = shot {
        let [w, h] = img.size;
        let bytes: Vec<u8> = img.pixels.iter().flat_map(|c| c.to_array()).collect();
        if let Some(buf) = image::RgbaImage::from_raw(w as u32, h as u32, bytes) {
            let _ = buf.save(&path);
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }
    ctx.request_repaint();
}
