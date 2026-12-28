#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod board;
mod chat;
mod clipboard;
mod data;
mod filters;
mod font;
mod notice;
mod platform;
mod poe1;
mod quotes;
mod raster;
mod settings;
mod settings_ui;
#[cfg(test)]
mod snapshot;
mod ui;
mod update;
mod window;
mod worker;

fn main() {
    // A second one would count its requests separately and break the limit of the trade site.
    let Some(_running) = settings::only_one() else { return };
    settings::load();
    update::start();
    window::run();
}
