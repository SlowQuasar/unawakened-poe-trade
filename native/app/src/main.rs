#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod chat;
mod clipboard;
mod filters;
mod font;
mod platform;
mod raster;
mod settings;
mod settings_ui;
#[cfg(test)]
mod snapshot;
mod ui;
mod window;
mod worker;

fn main() {
    settings::load();
    window::run();
}
