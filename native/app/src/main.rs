#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod clipboard;
mod font;
mod platform;
mod ui;
mod worker;

use std::sync::mpsc;

use eframe::egui;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Unawakened PoE Trade (native)")
            .with_decorations(false)
            .with_transparent(true)
            .with_always_on_top()
            .with_taskbar(false)
            .with_active(false)
            .with_visible(false)
            .with_inner_size([platform::OVERLAY_WIDTH as f32, 800.0]),
        ..Default::default()
    };
    eframe::run_native(
        "unawakened-native",
        options,
        Box::new(|cc| {
            font::install(&cc.egui_ctx);
            cc.egui_ctx.set_visuals(egui::Visuals::dark());

            let RawWindowHandle::Win32(handle) = cc.window_handle()?.as_raw() else {
                return Err("not a Win32 window".into());
            };
            platform::set_overlay_window(handle.hwnd.get());

            let view = worker::Shared::default();
            let (jobs, queue) = mpsc::channel();
            worker::spawn(queue, view.clone(), cc.egui_ctx.clone());

            let (events, received) = mpsc::channel();
            let forward = jobs.clone();
            std::thread::spawn(move || {
                for event in received {
                    let _ = forward.send(worker::Job::Platform(event));
                }
            });
            platform::spawn(events);
            Ok(Box::new(ui::Overlay::new(view, jobs)))
        }),
    )
}
