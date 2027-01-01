#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod board;
mod chat;
mod clipboard;
mod coins;
mod combinations;
mod data;
mod expedition;
mod filters;
mod font;
mod gems;
mod keys;
mod login;
mod notice;
mod pictures;
mod platform;
mod poe1;
mod quotes;
mod raster;
mod runes;
mod settings;
mod settings_ui;
#[cfg(test)]
mod snapshot;
mod stash_regex;
mod ui;
mod update;
mod window;
mod worker;

fn main() {
    let mut arguments = std::env::args().skip(1);
    if arguments.next().as_deref() == Some(login::ARGUMENT) {
        settings::load();
        let shown = login::browser::run(&arguments.next().unwrap_or_default());
        std::process::exit(if shown { 0 } else { 2 });
    }
    // A second one would count its requests separately and break the limit of the trade site.
    let Some(_running) = settings::only_one() else { return };
    settings::load();
    login::load();
    update::start();
    window::run();
}
